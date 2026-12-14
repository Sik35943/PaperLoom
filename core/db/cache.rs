use super::*;
use md5::{Digest, Md5};
use serde_json::Value;
use xxhash_rust::xxh64::xxh64;

fn key(s: &str) -> i64 {
    xxh64(s.as_bytes(), 0) as i64
}
fn source_key(text: &str) -> i64 {
    key(&crate::util::hex_encode(&Md5::digest(text.as_bytes())))
}
impl Database {
    pub fn cached(&self, bucket: &str, text: &str) -> Result<Option<String>, String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT zh_zstd FROM translation_cache WHERE bucket_hash=? AND text_hash=?",
            )
            .map_err(err)?;
        stmt.query_row(params![key(bucket), source_key(text)], |r| {
            unpack(r.get_ref(0)?.as_blob()?)
        })
        .optional()
        .map_err(err)
    }
    pub fn cache_translations(
        &self,
        bucket: &str,
        items: &[(String, String)],
    ) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(err)?;
        let tx = conn.transaction().map_err(err)?;
        let hash = key(bucket);
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO translation_cache VALUES(?,?,?,unixepoch())",
                )
                .map_err(err)?;
            for (src, zh) in items {
                stmt.execute(params![hash, source_key(src), compress(zh)?])
                    .map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }
    pub(super) fn import_cache(&self, dir: &Path) -> Result<(), String> {
        if !dir.is_dir() {
            return Ok(());
        }
        for file in std::fs::read_dir(dir).map_err(err)? {
            let path = file.map_err(err)?.path();
            let Some(sig) = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("cache_"))
                .and_then(|s| s.strip_suffix(".json"))
            else {
                continue;
            };
            if sig.len() != 16 || !sig.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Ok(items) = serde_json::from_slice::<HashMap<String, String>>(&bytes) else {
                continue;
            };
            if !items
                .keys()
                .all(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                continue;
            }
            let mut conn = self.conn.lock().map_err(err)?;
            let tx = conn.transaction().map_err(err)?;
            for (digest, value) in items {
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO translation_cache VALUES(?,?,?,unixepoch())",
                )
                .map_err(err)?
                .execute(params![key(sig), key(&digest), compress(&value)?])
                .map_err(err)?;
            }
            tx.commit().map_err(err)?;
            if std::fs::read(&path).ok().as_ref() == Some(&bytes) {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(())
    }
    pub fn update_figure(
        &self,
        paper_id: i64,
        fig_id: &str,
        chat: Option<&str>,
        caption: Option<&str>,
    ) -> Result<(), String> {
        if let Some(json) = chat {
            serde_json::from_str::<Vec<Value>>(json).map_err(err)?;
        }
        self.conn.lock().map_err(err)?.execute("INSERT INTO figure_state(paper_id,fig_id,chat,caption_zh) VALUES(?,?,?,?)
            ON CONFLICT(paper_id,fig_id) DO UPDATE SET chat=coalesce(excluded.chat,chat),caption_zh=coalesce(excluded.caption_zh,caption_zh)",params![paper_id,fig_id,chat,caption]).map_err(err)?;
        Ok(())
    }

    pub fn refresh_paper_figures(
        &self,
        paper_id: i64,
        figures_json: &str,
        id_remaps: &[(String, String)],
    ) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(err)?;
        let tx = conn.transaction().map_err(err)?;
        if !id_remaps.is_empty() {
            let mut staged = Vec::with_capacity(id_remaps.len());
            for (idx, (old_id, new_id)) in id_remaps.iter().enumerate() {
                if old_id == new_id {
                    continue;
                }
                let tmp_id = format!("__pl_remap_{idx}__{old_id}");
                let moved = tx
                    .execute(
                        "UPDATE figure_state SET fig_id = ?3 WHERE paper_id = ?1 AND fig_id = ?2",
                        params![paper_id, old_id, &tmp_id],
                    )
                    .map_err(err)?;
                if moved > 0 {
                    staged.push((tmp_id, old_id.as_str(), new_id.as_str()));
                }
            }
            for (tmp_id, old_id, new_id) in staged {
                let exists: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM figure_state WHERE paper_id = ?1 AND fig_id = ?2)",
                        params![paper_id, new_id],
                        |r| r.get(0),
                    )
                    .map_err(err)?;
                if !exists {
                    tx.execute(
                        "UPDATE figure_state SET fig_id = ?3 WHERE paper_id = ?1 AND fig_id = ?2",
                        params![paper_id, &tmp_id, new_id],
                    )
                    .map_err(err)?;
                } else {
                    let old_exists: bool = tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM figure_state WHERE paper_id = ?1 AND fig_id = ?2)",
                            params![paper_id, old_id],
                            |r| r.get(0),
                        )
                        .map_err(err)?;
                    if !old_exists {
                        tx.execute(
                            "UPDATE figure_state SET fig_id = ?3 WHERE paper_id = ?1 AND fig_id = ?2",
                            params![paper_id, &tmp_id, old_id],
                        )
                        .map_err(err)?;
                    } else {
                        tx.execute(
                            "DELETE FROM figure_state WHERE paper_id = ?1 AND fig_id = ?2",
                            params![paper_id, &tmp_id],
                        )
                        .map_err(err)?;
                    }
                }
            }
        }
        tx.execute(
            "UPDATE papers SET figures_json = ?1 WHERE id = ?2",
            params![figures_json, paper_id],
        )
        .map_err(err)?;
        tx.commit().map_err(err)
    }
}
pub(super) fn overlay_figures(conn: &Connection, p: &mut PaperDetail) -> Result<(), String> {
    let mut stmt = conn
        .prepare_cached("SELECT fig_id,chat,caption_zh FROM figure_state WHERE paper_id=?")
        .map_err(err)?;
    let mut rows = stmt.query([p.id]).map_err(err)?;
    let Some(mut row) = rows.next().map_err(err)? else {
        return Ok(());
    };
    let mut figs = serde_json::from_str::<Vec<Value>>(&p.figures_json).map_err(err)?;
    loop {
        let id: String = row.get(0).map_err(err)?;
        if let Some(fig) = figs.iter_mut().find(|v| v["id"] == id) {
            if let Some(raw) = row.get::<_, Option<String>>(1).map_err(err)? {
                let chat: Vec<Value> = serde_json::from_str(&raw).map_err(err)?;
                fig["ai_analysis"] = chat
                    .iter()
                    .rev()
                    .find(|m| m["role"] == "assistant")
                    .map(|m| m["content"].clone())
                    .unwrap_or(Value::from(""));
                fig["ai_chat"] = Value::Array(chat);
            }
            if let Some(text) = row.get::<_, Option<String>>(2).map_err(err)? {
                fig["caption_zh"] = text.into();
            }
        }
        match rows.next().map_err(err)? {
            Some(next) => row = next,
            None => break,
        }
    }
    p.figures_json = serde_json::to_string(&figs).map_err(err)?;
    Ok(())
}
