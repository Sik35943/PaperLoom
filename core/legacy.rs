//! On-disk v1 assets. Only remove cache files whose bytes are known from the
//! old distribution. Unrecognized files, including standalone translated PDFs,
//! remain readable even when the old engine cannot be reconstructed.
use crate::{db::Database, fs_manager::compute_file_sha256, translate::delta};
use std::{fs, path::Path};

fn normal_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}
fn cleanup_bundle(root: &Path) {
    let mut cache = root.to_path_buf();
    for part in ["babeldoc_home", ".cache", "babeldoc"] {
        cache.push(part);
        if !normal_dir(&cache) {
            return;
        }
    }
    for line in include_str!("migrations/legacy-assets.sha256").lines() {
        let Some((digest, name)) = line.split_once(' ') else {
            continue;
        };
        let path = cache.join(name);
        if !path.parent().is_some_and(normal_dir)
            || !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
        {
            continue;
        }
        if compute_file_sha256(&path).as_deref() == Ok(digest) {
            let _ = fs::remove_file(path);
        }
    }
    for part in ["fonts", "cmap", "models", "tiktoken"] {
        let _ = fs::remove_dir(cache.join(part));
    }
    // Use remove_dir to preserve any other files a user may have added.
    for _ in 0..3 {
        let _ = fs::remove_dir(&cache);
        cache.pop();
    }
}
fn convert_map(dir: &Path, pages: i64) -> Result<(), String> {
    let map = dir.join("blocks_map.json");
    if !map.is_file() || dir.join("trans_delta.zst").exists() || !dir.join("original.pdf").is_file()
    {
        return Ok(());
    }
    let blocks = delta::read(dir)?;
    if blocks.is_empty()
        || blocks.iter().any(|b| {
            b.page == 0
                || b.page as i64 > pages
                || b.rect.clip().w <= 0.
                || b.rect.clip().h <= 0.
                || b.zh.trim().is_empty()
        })
    {
        return Ok(());
    }
    delta::save_new(dir, &blocks)?;
    let verified = delta::read(dir)?;
    if blocks == verified {
        let _ = fs::remove_file(map);
    }
    Ok(())
}
pub fn upgrade(db: &Database, root: &Path) -> Result<(), String> {
    cleanup_bundle(root);
    let base = root.join("papers");
    if !normal_dir(&base) {
        return Ok(());
    }
    for (hash, count) in db.legacy_papers()? {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let dir = base.join(hash);
        if !normal_dir(&dir) {
            continue;
        }
        // Invalid alignment metadata must not prevent the rest of a library opening.
        if let Err(e) = convert_map(&dir, count) {
            eprintln!("旧译文转换跳过 {e}");
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unrecoverable_assets_and_custom_fonts() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let fonts = dir.join("babeldoc_home/.cache/babeldoc/fonts");
        fs::create_dir_all(&fonts).unwrap();
        let custom = fonts.join("NotoSans-Regular.ttf");
        fs::write(&custom, b"custom").unwrap();
        cleanup_bundle(dir);
        assert!(custom.exists());
        let map = dir.join("blocks_map.json");
        fs::write(dir.join("original.pdf"), b"pdf").unwrap();
        fs::write(map.clone(), b"invalid").unwrap();
        assert!(convert_map(dir, 1).is_err());
        assert!(map.exists());
        fs::write(
            &map,
            r#"[{"id":"a","page":1,"rect":{"x":0,"y":0,"w":1,"h":1},"en":"example","zh":"示例"}]"#,
        )
        .unwrap();
        convert_map(dir, 1).unwrap();
        assert!(!map.exists());
        assert_eq!(delta::read(dir).unwrap()[0].zh, "示例");
    }
}
