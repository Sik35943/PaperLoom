use crate::db::{Database, PaperListItem};
use crate::util::{base64_decode, hex_encode};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    crc = !crc;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB88320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

struct MiniZip<W: Write> {
    out: W,
    pos: u64,
    entries: Vec<(Vec<u8>, u16, u32, u64, u64, u64)>,
}
impl<W: Write> MiniZip<W> {
    fn new(out: W) -> Self {
        Self {
            out,
            pos: 0,
            entries: Vec::new(),
        }
    }
    fn write_all(&mut self, b: &[u8]) -> Result<(), String> {
        self.out.write_all(b).map_err(|e| e.to_string())?;
        self.pos += b.len() as u64;
        Ok(())
    }
    fn add_file(&mut self, name: &str, path: &Path, deflate: bool) -> Result<(), String> {
        let mut f = File::open(path).map_err(|e| e.to_string())?;
        let mut crc = 0u32;
        let mut raw_len = 0u64;
        let mut buf = [0u8; 65536];
        let payload: Option<Vec<u8>> = if deflate {
            use flate2::{write::DeflateEncoder, Compression};
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                crc = crc32_update(crc, &buf[..n]);
                raw_len += n as u64;
                enc.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            }
            Some(enc.finish().map_err(|e| e.to_string())?)
        } else {
            // Stream twice for Stored files (zero RAM buffering even for huge PDFs!)
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                crc = crc32_update(crc, &buf[..n]);
                raw_len += n as u64;
            }
            None
        };
        let comp_len = payload.as_ref().map_or(raw_len, |v| v.len() as u64);
        let method: u16 = if deflate { 8 } else { 0 };
        let name_b = name.as_bytes().to_vec();
        let offset = self.pos;
        let zip64 = comp_len >= 0xFFFF_FFFF || raw_len >= 0xFFFF_FFFF;
        let mut hdr = Vec::with_capacity(30 + name_b.len() + 20);
        hdr.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        hdr.extend_from_slice(&(if zip64 { 45u16 } else { 20u16 }).to_le_bytes());
        hdr.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        hdr.extend_from_slice(&method.to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes()); // time/date
        hdr.extend_from_slice(&crc.to_le_bytes());
        hdr.extend_from_slice(&(if zip64 { 0xFFFF_FFFF } else { comp_len as u32 }).to_le_bytes());
        hdr.extend_from_slice(&(if zip64 { 0xFFFF_FFFF } else { raw_len as u32 }).to_le_bytes());
        hdr.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        hdr.extend_from_slice(&(if zip64 { 20u16 } else { 0u16 }).to_le_bytes());
        hdr.extend_from_slice(&name_b);
        if zip64 {
            hdr.extend_from_slice(&0x0001u16.to_le_bytes());
            hdr.extend_from_slice(&16u16.to_le_bytes());
            hdr.extend_from_slice(&raw_len.to_le_bytes());
            hdr.extend_from_slice(&comp_len.to_le_bytes());
        }
        self.write_all(&hdr)?;
        if let Some(bytes) = payload {
            self.write_all(&bytes)?;
        } else {
            let mut f2 = File::open(path).map_err(|e| e.to_string())?;
            loop {
                let n = f2.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                self.write_all(&buf[..n])?;
            }
        }
        self.entries
            .push((name_b, method, crc, comp_len, raw_len, offset));
        Ok(())
    }
    fn finish(mut self) -> Result<W, String> {
        let cd_start = self.pos;
        let entries = std::mem::take(&mut self.entries);
        let count = entries.len() as u64;
        for (name_b, method, crc, comp_len, raw_len, offset) in entries {
            let need64 = comp_len >= 0xFFFF_FFFF || raw_len >= 0xFFFF_FFFF || offset >= 0xFFFF_FFFF;
            let mut extra = Vec::new();
            if need64 {
                extra.extend_from_slice(&0x0001u16.to_le_bytes());
                let mut payload = Vec::new();
                if raw_len >= 0xFFFF_FFFF {
                    payload.extend_from_slice(&raw_len.to_le_bytes());
                }
                if comp_len >= 0xFFFF_FFFF {
                    payload.extend_from_slice(&comp_len.to_le_bytes());
                }
                if offset >= 0xFFFF_FFFF {
                    payload.extend_from_slice(&offset.to_le_bytes());
                }
                extra.extend_from_slice(&(payload.len() as u16).to_le_bytes());
                extra.extend_from_slice(&payload);
            }
            let mut cd = Vec::with_capacity(46 + name_b.len() + extra.len());
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&(if need64 { 45u16 } else { 20u16 }).to_le_bytes());
            cd.extend_from_slice(&(if need64 { 45u16 } else { 20u16 }).to_le_bytes());
            cd.extend_from_slice(&0x0800u16.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(comp_len.min(0xFFFF_FFFF) as u32).to_le_bytes());
            cd.extend_from_slice(&(raw_len.min(0xFFFF_FFFF) as u32).to_le_bytes());
            cd.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            cd.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0u8; 10]); // comment_len(2) + disk_start(2) + int_attr(2) + ext_attr(4)
            cd.extend_from_slice(&(offset.min(0xFFFF_FFFF) as u32).to_le_bytes());
            cd.extend_from_slice(&name_b);
            cd.extend_from_slice(&extra);
            self.write_all(&cd)?;
        }
        let cd_size = self.pos - cd_start;
        if count >= 0xFFFF || cd_start >= 0xFFFF_FFFF || cd_size >= 0xFFFF_FFFF {
            let z64_off = self.pos;
            let mut z64 = Vec::with_capacity(76);
            z64.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
            z64.extend_from_slice(&44u64.to_le_bytes());
            z64.extend_from_slice(&45u16.to_le_bytes());
            z64.extend_from_slice(&45u16.to_le_bytes());
            z64.extend_from_slice(&0u64.to_le_bytes());
            z64.extend_from_slice(&count.to_le_bytes());
            z64.extend_from_slice(&count.to_le_bytes());
            z64.extend_from_slice(&cd_size.to_le_bytes());
            z64.extend_from_slice(&cd_start.to_le_bytes());
            // Zip64 EOCD locator
            z64.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
            z64.extend_from_slice(&0u32.to_le_bytes());
            z64.extend_from_slice(&z64_off.to_le_bytes());
            z64.extend_from_slice(&1u32.to_le_bytes());
            self.write_all(&z64)?;
        }
        let mut eocd = Vec::with_capacity(22);
        eocd.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        eocd.extend_from_slice(&0u32.to_le_bytes());
        eocd.extend_from_slice(&(count.min(0xFFFF) as u16).to_le_bytes());
        eocd.extend_from_slice(&(count.min(0xFFFF) as u16).to_le_bytes());
        eocd.extend_from_slice(&(cd_size.min(0xFFFF_FFFF) as u32).to_le_bytes());
        eocd.extend_from_slice(&(cd_start.min(0xFFFF_FFFF) as u32).to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());
        self.write_all(&eocd)?;
        self.out.flush().map_err(|e| e.to_string())?;
        Ok(self.out)
    }
}

fn walk_entries(root: &Path, out: &mut Vec<(PathBuf, bool)>) -> Result<(), String> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|e| e.to_string())?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let ft = entry.file_type().map_err(|e| e.to_string())?;
            if ft.is_symlink() {
                return Err(format!("无法处理符号链接 {}", path.display()));
            }
            if ft.is_dir() {
                out.push((path.clone(), true));
                stack.push(path);
            } else if ft.is_file() {
                out.push((path, false));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BootstrapConfig {
    data_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportedPaperResult {
    pub paper: PaperListItem,
    pub already_existed: bool,
    pub original_path: String,
    pub paper_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperFilePaths {
    pub paper_dir: String,
    pub original_pdf: String,
    pub translated_pdf: String,
    pub translated_exists: bool,
    pub has_delta: bool,
    pub delta_version: Option<String>,
    pub figures_dir: String,
    pub clips_dir: String,
}

pub fn resolve_data_dir(config_dir: &Path, default_app_data: &Path) -> PathBuf {
    if let Ok(env_dir) = std::env::var("PAPERLOOM_DATA_DIR") {
        if !env_dir.trim().is_empty() {
            let p = PathBuf::from(env_dir);
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    let bootstrap_path = config_dir.join("bootstrap.json");
    if let Ok(raw) = fs::read_to_string(&bootstrap_path) {
        if let Ok(cfg) = serde_json::from_str::<BootstrapConfig>(&raw) {
            if !cfg.data_dir.trim().is_empty() {
                let p = PathBuf::from(&cfg.data_dir);
                if fs::create_dir_all(&p).is_ok() {
                    return p;
                }
            }
        }
    }
    let default_dir = default_app_data.join("PaperLoomData");
    let _ = fs::create_dir_all(&default_dir);
    default_dir
}

pub fn save_bootstrap_data_dir(config_dir: &Path, new_data_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(config_dir).map_err(|e| format!("create config dir failed: {e}"))?;
    let cfg = BootstrapConfig {
        data_dir: new_data_dir.to_string_lossy().to_string(),
    };
    let json = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(config_dir).map_err(|e| e.to_string())?;
    tmp.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(config_dir.join("bootstrap.json"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn compute_file_sha256(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("open file for sha256 failed: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("read file for sha256 failed: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

pub fn collect_pdf_files(paths: &[String]) -> Vec<PathBuf> {
    let mut result = Vec::new();
    for raw in paths {
        let p = PathBuf::from(raw);
        if p.is_file() {
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("pdf"))
                .unwrap_or(false)
            {
                result.push(p);
            }
        } else if p.is_dir() {
            let mut entries = Vec::new();
            let _ = walk_entries(&p, &mut entries);
            for (ep, is_dir) in entries {
                if !is_dir
                    && ep
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("pdf"))
                        .unwrap_or(false)
                {
                    result.push(ep);
                }
            }
        }
    }
    result
}

pub fn import_pdf_paths(
    db: &Database,
    data_dir: &Path,
    paths: &[String],
    folder_id: Option<i64>,
) -> Result<Vec<ImportedPaperResult>, String> {
    let pdfs = collect_pdf_files(paths);
    let mut imported = Vec::new();

    let hashes = pdfs
        .par_iter()
        .map(|p| compute_file_sha256(p))
        .collect::<Result<Vec<_>, _>>()?;
    for (pdf_path, file_hash) in pdfs.into_iter().zip(hashes) {
        let fallback_title = pdf_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled Paper")
            .to_string();

        let paper_dir = data_dir.join("papers").join(&file_hash);
        fs::create_dir_all(&paper_dir).map_err(|e| e.to_string())?;
        let dest_pdf = paper_dir.join("original.pdf");
        if !dest_pdf.exists() {
            let mut tmp = tempfile::NamedTempFile::new_in(&paper_dir).map_err(|e| e.to_string())?;
            std::io::copy(
                &mut File::open(&pdf_path).map_err(|e| e.to_string())?,
                &mut tmp,
            )
            .map_err(|e| e.to_string())?;
            if let Err(e) = tmp.persist_noclobber(&dest_pdf) {
                if !dest_pdf.is_file() {
                    return Err(e.to_string());
                }
            }
        }

        let (paper, created) =
            db.create_or_get_paper_by_hash(&file_hash, &fallback_title, folder_id)?;

        imported.push(ImportedPaperResult {
            paper,
            already_existed: !created,
            original_path: dest_pdf.to_string_lossy().to_string(),
            paper_dir: paper_dir.to_string_lossy().to_string(),
        });
    }

    Ok(imported)
}

pub fn get_paper_file_paths(data_dir: &Path, file_hash: &str) -> PaperFilePaths {
    let paper_dir = data_dir.join("papers").join(file_hash);
    let original_pdf = paper_dir.join("original.pdf");
    let translated_pdf = paper_dir.join("translated.pdf");
    let figures_dir = paper_dir.join("figures");
    let clips_dir = paper_dir.join("clips");
    PaperFilePaths {
        paper_dir: paper_dir.to_string_lossy().to_string(),
        original_pdf: original_pdf.to_string_lossy().to_string(),
        translated_pdf: translated_pdf.to_string_lossy().to_string(),
        translated_exists: translated_pdf.exists() || paper_dir.join("trans_delta.zst").is_file(),
        has_delta: paper_dir.join("trans_delta.zst").is_file(),
        delta_version: paper_dir
            .join("trans_delta.zst")
            .metadata()
            .ok()
            .and_then(|meta| {
                let mtime = meta
                    .modified()
                    .ok()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?;
                Some(format!("{}-{}", mtime.as_nanos(), meta.len()))
            }),
        figures_dir: figures_dir.to_string_lossy().to_string(),
        clips_dir: clips_dir.to_string_lossy().to_string(),
    }
}

pub fn save_clip_image(
    data_dir: &Path,
    file_hash: &str,
    base64_png: &str,
) -> Result<String, String> {
    let stripped = base64_png
        .split_once(",")
        .map(|(_, b)| b)
        .unwrap_or(base64_png);
    let bytes =
        base64_decode(stripped.trim()).map_err(|e| format!("decode base64 image failed: {e}"))?;

    save_clip_bytes(data_dir, file_hash, &bytes)
}

pub fn save_clip_bytes(data_dir: &Path, file_hash: &str, bytes: &[u8]) -> Result<String, String> {
    let clips_dir = data_dir.join("papers").join(file_hash).join("clips");
    fs::create_dir_all(&clips_dir).map_err(|e| format!("create clips dir failed: {e}"))?;
    let is_webp = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP");
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    let ext = if is_webp {
        "webp"
    } else if is_jpeg {
        "jpg"
    } else {
        "png"
    };
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let filename = format!("clip_{nanos:x}_{seq:x}.{ext}");
    let dest = clips_dir.join(&filename);
    fs::write(&dest, bytes).map_err(|e| format!("write clip image failed: {e}"))?;

    Ok(format!("clips/{filename}"))
}

pub fn read_paper_relative_bytes(
    data_dir: &Path,
    file_hash: &str,
    rel_path: &str,
) -> Result<Vec<u8>, String> {
    if let Some(spec) = rel_path.strip_prefix("@crop/") {
        let mut parts = spec.split('/');
        let no = parts
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v > 0)
            .ok_or("invalid page")?;
        let mut next = || {
            parts
                .next()
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .ok_or("invalid crop")
        };
        let rect = crate::pdf::Rect {
            x: next()?,
            y: next()?,
            w: next()?,
            h: next()?,
        };
        let width = if parts.next() == Some("thumb") {
            360
        } else {
            (rect.w * 1600.).clamp(360., 2000.) as u32
        };
        let file = data_dir.join("papers").join(file_hash).join("original.pdf");
        return crate::pdf::renderer::Renderer::open(&file)?.png(no, rect, width);
    }
    if rel_path == "blocks_map.json" {
        let dir = data_dir.join("papers").join(file_hash);
        if dir.join("trans_delta.zst").exists() {
            return serde_json::to_vec(&crate::translate::delta::read(&dir)?)
                .map_err(|e| e.to_string());
        }
    }
    // Prevent path traversal
    if !Path::new(rel_path)
        .components()
        .all(|p| matches!(p, std::path::Component::Normal(_)))
    {
        return Err("invalid relative path".to_string());
    }
    let full = data_dir.join("papers").join(file_hash).join(rel_path);
    fs::read(&full).map_err(|e| format!("read file '{}' failed: {e}", full.display()))
}

pub fn remove_paper_files(data_dir: &Path, file_hash: &str) -> Result<(), String> {
    if file_hash.len() != 64 || !file_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid file hash".into());
    }
    let dir = data_dir.join("papers").join(file_hash);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("remove paper dir failed: {e}"))?;
    }
    Ok(())
}

pub fn export_translated_pdf(
    data_dir: &Path,
    file_hash: &str,
    dest_path: &str,
) -> Result<(), String> {
    let dir = data_dir.join("papers").join(file_hash);
    if dir.join("trans_delta.zst").exists() {
        let blocks = crate::translate::delta::read(&dir)?;
        return crate::pdf::exporter::synthesize_translated_pdf(
            &dir.join("original.pdf"),
            &blocks,
            Path::new(dest_path),
        );
    }
    let src = data_dir
        .join("papers")
        .join(file_hash)
        .join("translated.pdf");
    if !src.exists() {
        return Err("translated.pdf does not exist yet".to_string());
    }
    fs::copy(&src, dest_path).map_err(|e| format!("export translated pdf failed: {e}"))?;
    Ok(())
}

pub fn export_text_file(content: &str, dest_path: &str) -> Result<(), String> {
    fs::write(dest_path, content.as_bytes()).map_err(|e| format!("export text file failed: {e}"))
}

pub fn export_binary_file(base64_data: &str, dest_path: &str) -> Result<(), String> {
    let stripped = base64_data
        .split_once(",")
        .map(|(_, b)| b)
        .unwrap_or(base64_data);
    let bytes =
        base64_decode(stripped.trim()).map_err(|e| format!("decode base64 export failed: {e}"))?;
    fs::write(dest_path, bytes).map_err(|e| format!("export binary file failed: {e}"))
}

pub fn backup_library_zip(db: &Database, data_dir: &Path, dest_path: &str) -> Result<u64, String> {
    let dest = Path::new(dest_path);
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let snapshot = tempfile::tempdir().map_err(|e| e.to_string())?;
    let db_path = snapshot.path().join("library.db");
    db.snapshot(&db_path)?;
    let temp_path = tmp.path().to_owned();
    let mut zip = MiniZip::new(std::io::BufWriter::with_capacity(256 * 1024, tmp));
    zip.add_file("library.db", &db_path, true)?;
    let papers_dir = data_dir.join("papers");
    if papers_dir.exists() {
        let mut entries = Vec::new();
        walk_entries(&papers_dir, &mut entries)?;
        for (p, is_dir) in entries {
            if is_dir || p == dest || p == temp_path {
                continue;
            }
            if let Ok(rel) = p.strip_prefix(data_dir) {
                let name = rel.to_string_lossy().replace('\\', "/");
                zip.add_file(&name, &p, false)?;
            }
        }
    }

    zip.finish()?
        .into_inner()
        .map_err(|e| e.to_string())?
        .persist(dest)
        .map_err(|e| e.to_string())?;
    let meta = fs::metadata(dest_path).map_err(|e| e.to_string())?;
    Ok(meta.len())
}

pub fn migrate_data_dir(
    db: &Database,
    config_dir: &Path,
    old_dir: &Path,
    new_dir: &Path,
) -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    fs::create_dir_all(new_dir).map_err(err)?;
    let src = old_dir.canonicalize().map_err(err)?;
    let dest = new_dir.canonicalize().map_err(err)?;
    if src == dest {
        return Ok(());
    }
    if dest.starts_with(&src) || src.starts_with(&dest) {
        return Err("新旧数据目录不能相互嵌套".into());
    }
    if dest.join("library.db").exists() || dest.join("papers").exists() {
        return Err("目标目录已有文献库，请选择空目录".into());
    }
    // A failed copy cannot become the active library. Publish files before the
    // snapshot, then update the bootstrap pointer using an atomic replacement.
    let stage = tempfile::tempdir_in(&dest).map_err(err)?;
    let papers = src.join("papers");
    if papers.is_dir() {
        let mut entries = Vec::new();
        walk_entries(&papers, &mut entries)?;
        fs::create_dir_all(stage.path().join("papers")).map_err(err)?;
        for (path, is_dir) in entries {
            let rel = path.strip_prefix(&src).map_err(|e| e.to_string())?;
            let target = stage.path().join(rel);
            if is_dir {
                fs::create_dir_all(target).map_err(err)?;
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(err)?;
                }
                fs::copy(&path, target).map_err(err)?;
            }
        }
    }
    db.snapshot(&stage.path().join("library.db"))?;
    if papers.is_dir() {
        fs::rename(stage.path().join("papers"), dest.join("papers")).map_err(err)?;
    }
    fs::rename(stage.path().join("library.db"), dest.join("library.db")).map_err(err)?;
    save_bootstrap_data_dir(config_dir, new_dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_import_dedup_clip_and_backup() {
        let dir = tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let db = Database::open(&data_dir.join("library.db")).unwrap();

        let src_pdf = dir.path().join("sample.pdf");
        fs::write(&src_pdf, b"%PDF-1.4\n%mock pdf content\n").unwrap();

        let imported = import_pdf_paths(
            &db,
            &data_dir,
            &[src_pdf.to_string_lossy().to_string()],
            None,
        )
        .unwrap();
        assert_eq!(imported.len(), 1);
        assert!(!imported[0].already_existed);

        // Re-importing same file deduplicates by SHA-256
        let imported2 = import_pdf_paths(
            &db,
            &data_dir,
            &[src_pdf.to_string_lossy().to_string()],
            None,
        )
        .unwrap();
        assert_eq!(imported2.len(), 1);
        assert!(imported2[0].already_existed);
        assert_eq!(imported[0].paper.file_hash, imported2[0].paper.file_hash);

        // Save clip image
        let png_b64 = crate::util::base64_encode(b"\x89PNG\r\n\x1a\nfake");
        let rel = save_clip_image(&data_dir, &imported[0].paper.file_hash, &png_b64).unwrap();
        assert!(rel.starts_with("clips/clip_"));
        let bytes =
            read_paper_relative_bytes(&data_dir, &imported[0].paper.file_hash, &rel).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));

        // Backup library zip
        let backup_zip = dir.path().join("backup.zip");
        let sz = backup_library_zip(&db, &data_dir, &backup_zip.to_string_lossy()).unwrap();
        assert!(sz > 0);
        let mut archive = zip::ZipArchive::new(File::open(backup_zip).unwrap()).unwrap();
        let path = format!("papers/{}/original.pdf", imported[0].paper.file_hash);
        assert_eq!(
            archive.by_name(&path).unwrap().compression(),
            zip::CompressionMethod::Stored
        );
        let copy = dir.path().join("restored.db");
        std::io::copy(
            &mut archive.by_name("library.db").unwrap(),
            &mut File::create(&copy).unwrap(),
        )
        .unwrap();
        assert_eq!(
            Database::open(&copy)
                .unwrap()
                .list_papers(Default::default())
                .unwrap()
                .len(),
            1
        );
    }
}

#[cfg(test)]
mod migration {
    use super::*;
    #[test]
    fn switch_only_after_complete_copy() -> Result<(), String> {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path().join("old");
        let config = temp.path().join("config");
        let next = temp.path().join("new");
        let db = Database::open(&current.join("library.db"))?;
        let (paper, _) = db.create_or_get_paper_by_hash("test", "document", None)?;
        db.save_note(paper.id, "近期编辑")?;
        fs::create_dir_all(current.join("papers/test")).unwrap();
        fs::write(current.join("papers/test/original.pdf"), b"original").unwrap();
        assert!(migrate_data_dir(&db, &config, &current, &current.join("papers/copy")).is_err());
        assert!(!config.join("bootstrap.json").exists());
        migrate_data_dir(&db, &config, &current, &next)?;
        assert_eq!(
            Database::open(&next.join("library.db"))?
                .get_note(paper.id)?
                .content,
            "近期编辑"
        );
        assert_eq!(
            fs::read(next.join("papers/test/original.pdf")).unwrap(),
            b"original"
        );
        assert!(migrate_data_dir(&db, &config, &current, &next).is_err());
        Ok(())
    }
}
