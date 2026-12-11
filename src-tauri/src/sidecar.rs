use crate::db::Database;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

const RPC_FRAME_PREFIX: &str = "__PL_RPC__:";

#[cfg(windows)]
mod win_job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    pub struct JobGuard {
        handle: HANDLE,
    }

    // Win32 HANDLE is safe to move across threads when synchronized by a Mutex
    unsafe impl Send for JobGuard {}
    unsafe impl Sync for JobGuard {}

    impl JobGuard {
        pub fn attach(child: &Child) -> Result<Self, String> {
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Err("CreateJobObjectW failed".to_string());
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const std::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    CloseHandle(job);
                    return Err("SetInformationJobObject failed".to_string());
                }
                let proc_handle = child.as_raw_handle() as HANDLE;
                let assigned = AssignProcessToJobObject(job, proc_handle);
                if assigned == 0 {
                    CloseHandle(job);
                    return Err("AssignProcessToJobObject failed".to_string());
                }
                Ok(Self { handle: job })
            }
        }
    }

    impl Drop for JobGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransProgressPayload {
    pub paper_id: Option<i64>,
    pub task_id: String,
    pub stage: String,
    pub percent: i64,
    pub message: Option<String>,
}

struct SidecarProcess {
    child: Child,
    stdin: ChildStdin,
    #[cfg(windows)]
    _job: Option<win_job::JobGuard>,
}

pub struct SidecarManager {
    app: AppHandle,
    db: Arc<Database>,
    data_dir: PathBuf,
    resource_dir: PathBuf,
    proc: Mutex<Option<SidecarProcess>>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl SidecarManager {
    pub fn new(
        app: AppHandle,
        db: Arc<Database>,
        data_dir: PathBuf,
        resource_dir: PathBuf,
    ) -> Self {
        Self {
            app,
            db,
            data_dir,
            resource_dir,
            proc: Mutex::new(None),
            pending: Arc::new(Mutex::new(HashMap::new())),
            stderr_tail: Arc::new(Mutex::new(VecDeque::with_capacity(64))),
        }
    }

    fn sidecar_binary_name() -> &'static str {
        #[cfg(windows)]
        {
            "paperloom-sidecar.exe"
        }
        #[cfg(not(windows))]
        {
            "paperloom-sidecar"
        }
    }

    fn resolve_launch_spec(&self) -> Result<(PathBuf, Vec<String>, PathBuf), String> {
        let bin_name = Self::sidecar_binary_name();
        // 1. Production bundled sidecar (--onedir) inside Tauri resource_dir
        let prod_exe = self.resource_dir.join("sidecar").join(bin_name);
        if prod_exe.exists() {
            let assets = self.resource_dir.join("offline_assets");
            return Ok((prod_exe, vec![], assets));
        }

        // 2. Alternate nested resources/sidecar layout
        let alt_exe = self
            .resource_dir
            .join("resources")
            .join("sidecar")
            .join(bin_name);
        if alt_exe.exists() {
            let assets = self.resource_dir.join("resources").join("offline_assets");
            return Ok((alt_exe, vec![], assets));
        }

        // 3. Dev mode fallback: look for sidecar-py next to workspace
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        if let Some(project_root) = manifest_dir.parent() {
            let dev_exe = manifest_dir.join("resources").join("sidecar").join(bin_name);
            let dev_assets = project_root.join("sidecar-py").join("offline_assets");
            if dev_exe.exists() {
                return Ok((dev_exe, vec![], dev_assets));
            }

            #[cfg(windows)]
            let venv_py = project_root
                .join("sidecar-py")
                .join(".venv")
                .join("Scripts")
                .join("python.exe");
            #[cfg(not(windows))]
            let venv_py = project_root
                .join("sidecar-py")
                .join(".venv")
                .join("bin")
                .join("python");
            let main_py = project_root.join("sidecar-py").join("main.py");
            if venv_py.exists() && main_py.exists() {
                return Ok((
                    venv_py,
                    vec!["-u".to_string(), main_py.to_string_lossy().to_string()],
                    dev_assets,
                ));
            }
        }

        Err(format!(
            "Python sidecar executable not found (checked resource_dir={})",
            self.resource_dir.display()
        ))
    }

    fn ensure_running_locked(&self, guard: &mut Option<SidecarProcess>) -> Result<(), String> {
        if let Some(ref mut proc_ref) = guard {
            match proc_ref.child.try_wait() {
                Ok(None) => return Ok(()),
                Ok(Some(_)) | Err(_) => {
                    *guard = None;
                }
            }
        }

        let (exe, args, offline_assets_dir) = self.resolve_launch_spec()?;
        let babeldoc_home = self.data_dir.join("babeldoc_home");
        let _ = std::fs::create_dir_all(&babeldoc_home);

        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONUTF8", "1")
            .env("PAPERLOOM_DATA_DIR", self.data_dir.as_os_str())
            .env("PAPERLOOM_OFFLINE_ASSETS_DIR", offline_assets_dir.as_os_str())
            .env("USERPROFILE", babeldoc_home.as_os_str())
            .env("HOME", babeldoc_home.as_os_str());

        if let Some(parent) = exe.parent() {
            cmd.current_dir(parent);
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn sidecar '{}': {e}", exe.display()))?;

        #[cfg(windows)]
        let job = win_job::JobGuard::attach(&child).ok();

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "failed to open sidecar stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "failed to open sidecar stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "failed to open sidecar stderr".to_string())?;

        // Stdout reader thread (framed JSON-RPC; byte-safe read_until so GBK/non-UTF8 bytes never abort)
        let pending_clone = self.pending.clone();
        let app_clone = self.app.clone();
        let db_clone = self.db.clone();
        let stderr_clone_for_eof = self.stderr_tail.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::with_capacity(4096);
            loop {
                buf.clear();
                let n = match reader.read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(_) => break,
                };
                if n == 0 {
                    break;
                }
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches(&['\r', '\n'][..]);
                if let Some(payload_str) = line.strip_prefix(RPC_FRAME_PREFIX) {
                    if let Ok(val) = serde_json::from_str::<Value>(payload_str) {
                        if val.get("event").and_then(|v| v.as_str()) == Some("progress") {
                            let paper_id = val.get("paper_id").and_then(|v| v.as_i64());
                            let task_id = val
                                .get("task_id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let stage = val
                                .get("stage")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let percent = val
                                .get("percent")
                                .and_then(|v| v.as_i64())
                                .unwrap_or(0)
                                .clamp(0, 100);
                            let message = val
                                .get("message")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());

                            if let Some(pid) = paper_id {
                                let _ = db_clone.update_paper_translation_state(
                                    pid, "running", percent, "",
                                );
                            }
                            let _ = app_clone.emit(
                                "trans-progress",
                                TransProgressPayload {
                                    paper_id,
                                    task_id,
                                    stage,
                                    percent,
                                    message,
                                },
                            );
                        } else if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
                            let tx = pending_clone
                                .lock()
                                .ok()
                                .and_then(|mut map| map.remove(id));
                            if let Some(tx) = tx {
                                if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
                                    let _ = tx.send(Err(err.to_string()));
                                } else {
                                    let res = val.get("result").cloned().unwrap_or(Value::Null);
                                    let _ = tx.send(Ok(res));
                                }
                            }
                        }
                    }
                }
            }

            // Sidecar exited: fail all pending RPC calls with stderr diagnostics
            let tail = stderr_clone_for_eof
                .lock()
                .ok()
                .map(|q| q.iter().cloned().collect::<Vec<_>>().join("\n"))
                .unwrap_or_default();
            if let Ok(mut map) = pending_clone.lock() {
                for (_, tx) in map.drain() {
                    let msg = if tail.is_empty() {
                        "Sidecar process terminated unexpectedly".to_string()
                    } else {
                        format!("Sidecar process terminated unexpectedly:\n{tail}")
                    };
                    let _ = tx.send(Err(msg));
                }
            }
        });

        // Stderr drain thread (byte-safe read_until so Windows GBK C-library paths NEVER crash drain loop!)
        let stderr_tail = self.stderr_tail.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::with_capacity(1024);
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf)
                            .trim_end_matches(&['\r', '\n'][..])
                            .to_string();
                        if let Ok(mut q) = stderr_tail.lock() {
                            if q.len() >= 80 {
                                q.pop_front();
                            }
                            q.push_back(line);
                        }
                    }
                }
            }
        });

        *guard = Some(SidecarProcess {
            child,
            stdin,
            #[cfg(windows)]
            _job: job,
        });
        Ok(())
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout_secs: u64,
    ) -> Result<Value, String> {
        let req_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().map_err(|e| e.to_string())?;
            map.insert(req_id.clone(), tx);
        }

        let req_line = serde_json::to_string(&json!({
            "id": req_id,
            "method": method,
            "params": params,
        }))
        .map_err(|e| e.to_string())?;

        {
            let mut guard = self.proc.lock().map_err(|e| e.to_string())?;
            if let Err(e) = self.ensure_running_locked(&mut guard) {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&req_id);
                }
                return Err(e);
            }
            if let Some(ref mut proc_ref) = *guard {
                if let Err(e) = writeln!(proc_ref.stdin, "{req_line}")
                    .and_then(|_| proc_ref.stdin.flush())
                {
                    *guard = None;
                    if let Ok(mut map) = self.pending.lock() {
                        map.remove(&req_id);
                    }
                    return Err(format!("failed writing to sidecar stdin: {e}"));
                }
            }
        }

        match tokio::time::timeout(Duration::from_secs(timeout_secs), rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("sidecar RPC channel dropped".to_string()),
            Err(_) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&req_id);
                }
                Err(format!("sidecar RPC '{method}' timed out after {timeout_secs}s"))
            }
        }
    }

    pub fn get_recent_logs(&self) -> Vec<String> {
        self.stderr_tail
            .lock()
            .ok()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.proc.lock() {
            if let Some(mut proc_ref) = guard.take() {
                let _ = writeln!(
                    proc_ref.stdin,
                    "{}",
                    json!({"id": "shutdown", "method": "shutdown", "params": {}})
                );
                let _ = proc_ref.stdin.flush();
                drop(proc_ref.stdin);
                for _ in 0..20 {
                    if let Ok(Some(_)) = proc_ref.child.try_wait() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = proc_ref.child.kill();
                let _ = proc_ref.child.wait();
                // Dropping proc_ref drops Windows JobGuard, terminating any descendants
            }
        }
    }
}

pub fn check_sidecar_paths_summary(resource_dir: &Path) -> Value {
    let prod_exe = resource_dir
        .join("sidecar")
        .join(SidecarManager::sidecar_binary_name());
    let prod_assets = resource_dir.join("offline_assets");
    json!({
        "resource_dir": resource_dir.to_string_lossy(),
        "bundled_sidecar_exists": prod_exe.exists(),
        "bundled_offline_assets_exists": prod_assets.exists(),
    })
}
