import json
import os
import sys
import threading
import traceback
from concurrent.futures import ThreadPoolExecutor

# CRITICAL: Isolate JSON-RPC stdout from ANY Python/C/Rust library logs!
# Duplicate original fd=1 as raw binary stream for RPC frames, then redirect fd=1 to fd=2 (stderr).
_RPC_FD = os.dup(1)
os.dup2(2, 1)
_RPC_OUT = os.fdopen(_RPC_FD, "wb", buffering=0)
sys.stdout = sys.stderr

RPC_FRAME_PREFIX = "__PL_RPC__:"
_WRITE_LOCK = threading.Lock()
_TASKS_LOCK = threading.Lock()
_ACTIVE_TASKS: dict[str, threading.Event] = {}


def send_frame(obj: dict) -> None:
    # ensure_ascii=True produces pure 7-bit ASCII JSON (\uXXXX escapes),
    # completely immune to Windows locale / GBK / surrogate encoding issues.
    payload = (RPC_FRAME_PREFIX + json.dumps(obj, ensure_ascii=True) + "\n").encode("ascii")
    with _WRITE_LOCK:
        _RPC_OUT.write(payload)
        _RPC_OUT.flush()


def send_result(req_id: str, result: object) -> None:
    send_frame({"id": req_id, "result": result})


def send_error(req_id: str, message: str) -> None:
    send_frame({"id": req_id, "error": message})


def handle_request(req: dict) -> None:
    req_id = str(req.get("id", ""))
    method = str(req.get("method", ""))
    params = req.get("params") or {}

    try:
        if method == "health_check":
            from assets_helper import ensure_offline_assets_ready

            res = ensure_offline_assets_ready()
            send_result(req_id, res)
            return

        if method == "ingest_paper":
            from ingest import ingest_paper

            res = ingest_paper(
                pdf_path=params["pdf_path"],
                output_dir=params["output_dir"],
                paper_id=params.get("paper_id"),
            )
            send_result(req_id, res)
            return

        if method == "translate_pdf_inplace":
            from fast_inplace import translate_pdf_fast_inplace
            from translator import translate_pdf_inplace

            task_id = str(params.get("task_id") or req_id)
            paper_id = params.get("paper_id")
            cancel_event = threading.Event()
            with _TASKS_LOCK:
                _ACTIVE_TASKS[task_id] = cancel_event

            def emit_progress(stage: str, percent: int, message: str) -> None:
                send_frame(
                    {
                        "event": "progress",
                        "task_id": task_id,
                        "paper_id": paper_id,
                        "stage": stage,
                        "percent": percent,
                        "message": message,
                    }
                )

            try:
                opts = params.get("options") or {}
                pipeline = str(opts.get("pipeline") or "fast").lower().strip()
                if pipeline == "babeldoc":
                    res = translate_pdf_inplace(
                        task_id=task_id,
                        paper_id=paper_id,
                        pdf_path=params["pdf_path"],
                        output_pdf_path=params["output_pdf_path"],
                        api_config=params["api_config"],
                        glossary_list=params.get("glossary_list") or [],
                        options=opts,
                        cancel_event=cancel_event,
                        emit_progress=emit_progress,
                    )
                else:
                    res = translate_pdf_fast_inplace(
                        pdf_path=params["pdf_path"],
                        output_pdf_path=params["output_pdf_path"],
                        api_config=params["api_config"],
                        glossary_list=params.get("glossary_list") or [],
                        options=opts,
                        cancel_event=cancel_event,
                        emit_progress=emit_progress,
                    )
                send_result(req_id, res)
            finally:
                with _TASKS_LOCK:
                    _ACTIVE_TASKS.pop(task_id, None)
            return

        if method == "cancel_task":
            task_id = str(params.get("task_id") or "")
            with _TASKS_LOCK:
                ev = _ACTIVE_TASKS.get(task_id)
                if ev is not None:
                    ev.set()
                    send_result(req_id, {"cancelled": True, "task_id": task_id})
                else:
                    send_result(req_id, {"cancelled": False, "task_id": task_id})
            return

        if method == "shutdown":
            with _TASKS_LOCK:
                for ev in _ACTIVE_TASKS.values():
                    ev.set()
            send_result(req_id, {"ok": True})
            os._exit(0)

        send_error(req_id, f"Unknown RPC method: {method}")
    except BaseException as e:
        if isinstance(e, KeyboardInterrupt):
            raise
        tb = traceback.format_exc()
        try:
            sys.stderr.write(f"[sidecar error] {method}: {tb}\n")
            sys.stderr.flush()
        except Exception:
            pass
        send_error(req_id, f"{type(e).__name__}: {e}")


def _preload_native_modules() -> None:
    """Pre-import all heavy C/C++/Rust/OpenBLAS extensions on the main thread on Windows
    to avoid Windows DLL loader deadlocks when importing from worker threads."""
    import assets_helper

    assets_helper.configure_babeldoc_home()
    import fast_inplace  # noqa: F401
    import ingest  # noqa: F401
    import translator  # noqa: F401
    try:
        import rapidocr_onnxruntime  # noqa: F401
    except Exception:
        pass


def main() -> None:
    # Ensure multiprocessing spawn safety in frozen Windows PyInstaller builds
    import multiprocessing

    multiprocessing.freeze_support()
    _preload_native_modules()

    # CRITICAL: Read raw UTF-8 bytes from sys.stdin.buffer directly!
    # Frozen PyInstaller binaries on Chinese Windows default sys.stdin to GBK (cp936),
    # which corrupts raw UTF-8 Chinese paths (like D:\文献翻译开发\...) sent by Rust!
    stdin_buf = sys.stdin.buffer
    pool = ThreadPoolExecutor(max_workers=4, thread_name_prefix="pl-rpc")
    try:
        while True:
            raw_bytes = stdin_buf.readline()
            if not raw_bytes:
                break
            try:
                line = raw_bytes.decode("utf-8").strip()
            except UnicodeDecodeError as e:
                sys.stderr.write(f"[sidecar] invalid UTF-8 stdin line: {e}\n")
                sys.stderr.flush()
                continue
            if not line:
                continue
            try:
                req = json.loads(line)
            except json.JSONDecodeError as e:
                sys.stderr.write(f"[sidecar] invalid JSON request: {e}\n")
                sys.stderr.flush()
                continue
            if req.get("method") == "shutdown":
                handle_request(req)
                break
            pool.submit(handle_request, req)
    finally:
        with _TASKS_LOCK:
            for ev in _ACTIVE_TASKS.values():
                ev.set()
        pool.shutdown(wait=False, cancel_futures=True)


if __name__ == "__main__":
    main()
