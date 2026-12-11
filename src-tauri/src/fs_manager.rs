use crate::db::{Database, PaperListItem};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;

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
    fs::write(config_dir.join("bootstrap.json"), json)
        .map_err(|e| format!("write bootstrap.json failed: {e}"))
}

pub fn compute_file_sha256(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("open file for sha256 failed: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("read file for sha256 failed: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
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
            for entry in WalkDir::new(&p).into_iter().flatten() {
                let ep = entry.path();
                if ep.is_file()
                    && ep
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("pdf"))
                        .unwrap_or(false)
                {
                    result.push(ep.to_path_buf());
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

    for pdf_path in pdfs {
        let file_hash = compute_file_sha256(&pdf_path)?;
        let fallback_title = pdf_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled Paper")
            .to_string();

        let paper_dir = data_dir.join("papers").join(&file_hash);
        let figures_dir = paper_dir.join("figures");
        let clips_dir = paper_dir.join("clips");
        fs::create_dir_all(&figures_dir).map_err(|e| format!("create figures dir failed: {e}"))?;
        fs::create_dir_all(&clips_dir).map_err(|e| format!("create clips dir failed: {e}"))?;

        let dest_pdf = paper_dir.join("original.pdf");
        if !dest_pdf.exists() {
            fs::copy(&pdf_path, &dest_pdf)
                .map_err(|e| format!("copy pdf to library failed: {e}"))?;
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
        translated_exists: translated_pdf.exists(),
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
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(stripped.trim())
        .map_err(|e| format!("decode base64 image failed: {e}"))?;

    let clips_dir = data_dir.join("papers").join(file_hash).join("clips");
    fs::create_dir_all(&clips_dir).map_err(|e| format!("create clips dir failed: {e}"))?;
    let filename = format!("clip_{}.png", uuid::Uuid::new_v4().simple());
    let dest = clips_dir.join(&filename);
    fs::write(&dest, bytes).map_err(|e| format!("write clip image failed: {e}"))?;

    Ok(format!("clips/{filename}"))
}

pub fn read_paper_relative_bytes(
    data_dir: &Path,
    file_hash: &str,
    rel_path: &str,
) -> Result<Vec<u8>, String> {
    // Prevent path traversal
    if rel_path.contains("..") {
        return Err("invalid relative path".to_string());
    }
    let full = data_dir.join("papers").join(file_hash).join(rel_path);
    fs::read(&full).map_err(|e| format!("read file '{}' failed: {e}", full.display()))
}

pub fn remove_paper_files(data_dir: &Path, file_hash: &str) -> Result<(), String> {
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
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(stripped.trim())
        .map_err(|e| format!("decode base64 export failed: {e}"))?;
    fs::write(dest_path, bytes).map_err(|e| format!("export binary file failed: {e}"))
}

pub fn backup_library_zip(db: &Database, data_dir: &Path, dest_path: &str) -> Result<u64, String> {
    db.wal_checkpoint()?;
    let file = File::create(dest_path).map_err(|e| format!("create backup zip failed: {e}"))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let db_path = db.db_path();
    if db_path.exists() {
        zip.start_file("library.db", options)
            .map_err(|e| e.to_string())?;
        let mut f = File::open(db_path).map_err(|e| e.to_string())?;
        std::io::copy(&mut f, &mut zip).map_err(|e| e.to_string())?;
    }

    let papers_dir = data_dir.join("papers");
    if papers_dir.exists() {
        for entry in WalkDir::new(&papers_dir).into_iter().flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Ok(rel) = p.strip_prefix(data_dir) {
                    let name = rel.to_string_lossy().replace('\\', "/");
                    zip.start_file(name, options).map_err(|e| e.to_string())?;
                    let mut f = File::open(p).map_err(|e| e.to_string())?;
                    std::io::copy(&mut f, &mut zip).map_err(|e| e.to_string())?;
                }
            }
        }
    }

    zip.finish().map_err(|e| e.to_string())?;
    let meta = fs::metadata(dest_path).map_err(|e| e.to_string())?;
    Ok(meta.len())
}

pub fn migrate_data_dir(
    db: &Database,
    config_dir: &Path,
    old_dir: &Path,
    new_dir: &Path,
) -> Result<(), String> {
    if old_dir == new_dir {
        return Ok(());
    }
    db.wal_checkpoint()?;
    fs::create_dir_all(new_dir).map_err(|e| format!("create target data dir failed: {e}"))?;

    let old_db = old_dir.join("library.db");
    let new_db = new_dir.join("library.db");
    if old_db.exists() && !new_db.exists() {
        fs::copy(&old_db, &new_db).map_err(|e| format!("copy library.db failed: {e}"))?;
    }

    let old_papers = old_dir.join("papers");
    if old_papers.exists() {
        for entry in WalkDir::new(&old_papers).into_iter().flatten() {
            let p = entry.path();
            if let Ok(rel) = p.strip_prefix(old_dir) {
                let dst = new_dir.join(rel);
                if p.is_dir() {
                    let _ = fs::create_dir_all(&dst);
                } else if p.is_file() && !dst.exists() {
                    if let Some(parent) = dst.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    fs::copy(p, &dst).map_err(|e| format!("copy paper asset failed: {e}"))?;
                }
            }
        }
    }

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

        let imported =
            import_pdf_paths(&db, &data_dir, &[src_pdf.to_string_lossy().to_string()], None)
                .unwrap();
        assert_eq!(imported.len(), 1);
        assert!(!imported[0].already_existed);

        // Re-importing same file deduplicates by SHA-256
        let imported2 =
            import_pdf_paths(&db, &data_dir, &[src_pdf.to_string_lossy().to_string()], None)
                .unwrap();
        assert_eq!(imported2.len(), 1);
        assert!(imported2[0].already_existed);
        assert_eq!(imported[0].paper.file_hash, imported2[0].paper.file_hash);

        // Save clip image
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nfake");
        let rel = save_clip_image(&data_dir, &imported[0].paper.file_hash, &png_b64).unwrap();
        assert!(rel.starts_with("clips/clip_"));
        let bytes =
            read_paper_relative_bytes(&data_dir, &imported[0].paper.file_hash, &rel).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));

        // Backup library zip
        let backup_zip = dir.path().join("backup.zip");
        let sz = backup_library_zip(&db, &data_dir, &backup_zip.to_string_lossy()).unwrap();
        assert!(sz > 0);
    }
}
