use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const INIT_SQL: &str = include_str!("../migrations/001_init.sql");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiProvider {
    pub id: i64,
    pub name: String,
    pub format: String,
    pub base_url: String,
    pub api_key: String,
    pub enabled_models: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertProviderInput {
    pub id: Option<i64>,
    pub name: String,
    pub format: String,
    pub base_url: String,
    pub api_key: String,
    pub enabled_models: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Folder {
    pub id: i64,
    pub name: String,
    pub parent_id: Option<i64>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperListItem {
    pub id: i64,
    pub file_hash: String,
    pub folder_id: Option<i64>,
    pub title: String,
    pub authors: String,
    pub journal: String,
    pub year: Option<i64>,
    pub doi: String,
    pub arxiv_id: String,
    pub abstract_text: String,
    pub page_count: i64,
    pub last_page: i64,
    pub read_status: String,
    pub is_pinned: bool,
    pub trans_status: String,
    pub trans_progress: i64,
    pub trans_error: String,
    pub created_at: String,
    pub tag_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperDetail {
    pub id: i64,
    pub file_hash: String,
    pub folder_id: Option<i64>,
    pub title: String,
    pub authors: String,
    pub journal: String,
    pub year: Option<i64>,
    pub doi: String,
    pub arxiv_id: String,
    pub abstract_text: String,
    pub full_text: String,
    pub page_count: i64,
    pub last_page: i64,
    pub read_status: String,
    pub is_pinned: bool,
    pub figures_json: String,
    pub ai_summary: String,
    pub trans_status: String,
    pub trans_progress: i64,
    pub trans_error: String,
    pub created_at: String,
    pub tag_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperPage {
    pub paper_id: i64,
    pub page_no: i64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PaperFilter {
    pub folder_id: Option<i64>,
    pub tag_id: Option<i64>,
    pub read_status: Option<String>,
    pub pinned_only: Option<bool>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePaperMetadataInput {
    pub id: i64,
    pub title: String,
    pub authors: String,
    pub journal: String,
    pub year: Option<i64>,
    pub doi: String,
    pub arxiv_id: String,
    pub abstract_text: String,
    pub folder_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestPaperDbInput {
    pub id: i64,
    pub title: Option<String>,
    pub authors: Option<String>,
    pub journal: Option<String>,
    pub year: Option<i64>,
    pub doi: Option<String>,
    pub arxiv_id: Option<String>,
    pub abstract_text: Option<String>,
    pub full_text: String,
    pub page_count: i64,
    pub figures_json: String,
    pub pages: Vec<PaperPageInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperPageInput {
    pub page_no: i64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Annotation {
    pub id: i64,
    pub paper_id: i64,
    pub page: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub side: String,
    pub rects: String,
    pub color: String,
    pub quote: String,
    pub comment: String,
    pub img_path: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAnnotationInput {
    pub paper_id: i64,
    pub page: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub side: String,
    pub rects: String,
    pub color: String,
    pub quote: String,
    pub comment: String,
    pub img_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub paper_id: i64,
    pub content: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteTemplate {
    pub id: i64,
    pub name: String,
    pub content: String,
    pub is_builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: i64,
    pub paper_id: i64,
    pub role: String,
    pub content: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlossaryEntry {
    pub id: i64,
    pub term: String,
    pub translation: String,
    pub domain: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorpusEntry {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub source_text: String,
    pub phonetic: String,
    pub translation: String,
    pub context_sentence: String,
    pub paper_id: Option<i64>,
    pub paper_title: Option<String>,
    pub page: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddCorpusInput {
    #[serde(rename = "type")]
    pub kind: String,
    pub source_text: String,
    pub phonetic: String,
    pub translation: String,
    pub context_sentence: String,
    pub paper_id: Option<i64>,
    pub page: Option<i64>,
}

pub struct Database {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create db dir failed: {e}"))?;
        }
        let conn = Connection::open(db_path).map_err(|e| format!("open sqlite failed: {e}"))?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| format!("pragma foreign_keys failed: {e}"))?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("pragma wal failed: {e}"))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| format!("pragma synchronous failed: {e}"))?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))
            .map_err(|e| format!("busy_timeout failed: {e}"))?;

        conn.execute_batch(INIT_SQL)
            .map_err(|e| format!("init migration failed: {e}"))?;
        // Reset any stale 'running' translation status left over from a previous crash/exit
        let _ = conn.execute(
            "UPDATE papers SET trans_status = 'none', trans_progress = 0 WHERE trans_status = 'running'",
            [],
        );

        Ok(Self {
            conn: Mutex::new(conn),
            path: db_path.to_path_buf(),
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.path
    }

    pub fn wal_checkpoint(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|e| format!("wal_checkpoint failed: {e}"))
    }

    // ---------- Settings ----------

    pub fn get_all_settings(&self) -> Result<HashMap<String, String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT key, value FROM app_settings")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        let mut map = HashMap::new();
        for item in rows {
            let (k, v) = item.map_err(|e| e.to_string())?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_settings_batch(&self, entries: HashMap<String, String>) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for (k, v) in entries {
            tx.execute(
                "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- API Providers ----------

    pub fn list_providers(&self) -> Result<Vec<ApiProvider>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, format, base_url, api_key, enabled_models, created_at
                 FROM api_providers ORDER BY id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ApiProvider {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    format: r.get(2)?,
                    base_url: r.get(3)?,
                    api_key: r.get(4)?,
                    enabled_models: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_provider(&self, id: i64) -> Result<Option<ApiProvider>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT id, name, format, base_url, api_key, enabled_models, created_at
             FROM api_providers WHERE id = ?1",
            params![id],
            |r| {
                Ok(ApiProvider {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    format: r.get(2)?,
                    base_url: r.get(3)?,
                    api_key: r.get(4)?,
                    enabled_models: r.get(5)?,
                    created_at: r.get(6)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn upsert_provider(&self, input: UpsertProviderInput) -> Result<ApiProvider, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let id = if let Some(existing_id) = input.id {
            conn.execute(
                "UPDATE api_providers
                 SET name = ?1, format = ?2, base_url = ?3, api_key = ?4, enabled_models = ?5
                 WHERE id = ?6",
                params![
                    input.name,
                    input.format,
                    input.base_url,
                    input.api_key,
                    input.enabled_models,
                    existing_id
                ],
            )
            .map_err(|e| e.to_string())?;
            existing_id
        } else {
            conn.execute(
                "INSERT INTO api_providers (name, format, base_url, api_key, enabled_models)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    input.name,
                    input.format,
                    input.base_url,
                    input.api_key,
                    input.enabled_models
                ],
            )
            .map_err(|e| e.to_string())?;
            conn.last_insert_rowid()
        };
        drop(conn);
        self.get_provider(id)?
            .ok_or_else(|| "provider disappeared after upsert".to_string())
    }

    pub fn delete_provider(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM api_providers WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- Folders ----------

    pub fn list_folders(&self) -> Result<Vec<Folder>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, name, parent_id, sort_order FROM folders ORDER BY sort_order ASC, id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Folder {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get(2)?,
                    sort_order: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn create_folder(&self, name: &str, parent_id: Option<i64>) -> Result<Folder, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO folders (name, parent_id) VALUES (?1, ?2)",
            params![name.trim(), parent_id],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        Ok(Folder {
            id,
            name: name.trim().to_string(),
            parent_id,
            sort_order: 0,
        })
    }

    pub fn rename_folder(&self, id: i64, name: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE folders SET name = ?1 WHERE id = ?2",
            params![name.trim(), id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn move_folder(&self, id: i64, parent_id: Option<i64>) -> Result<(), String> {
        if parent_id == Some(id) {
            return Err("folder cannot be its own parent".to_string());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        // Prevent cycles
        let mut cur = parent_id;
        while let Some(pid) = cur {
            if pid == id {
                return Err("cannot move folder into its descendant".to_string());
            }
            cur = conn
                .query_row(
                    "SELECT parent_id FROM folders WHERE id = ?1",
                    params![pid],
                    |r| r.get::<_, Option<i64>>(0),
                )
                .optional()
                .map_err(|e| e.to_string())?
                .flatten();
        }
        conn.execute(
            "UPDATE folders SET parent_id = ?1 WHERE id = ?2",
            params![parent_id, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_folder(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM folders WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- Tags ----------

    pub fn list_tags(&self) -> Result<Vec<Tag>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, name FROM tags ORDER BY name ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Tag {
                    id: r.get(0)?,
                    name: r.get(1)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn create_tag(&self, name: &str) -> Result<Tag, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("tag name cannot be empty".to_string());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO tags (name) VALUES (?1)",
            params![trimmed],
        )
        .map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT id, name FROM tags WHERE name = ?1",
            params![trimmed],
            |r| {
                Ok(Tag {
                    id: r.get(0)?,
                    name: r.get(1)?,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    pub fn delete_tag(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM tags WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_paper_tags(&self, paper_id: i64, tag_ids: Vec<i64>) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM paper_tags WHERE paper_id = ?1",
            params![paper_id],
        )
        .map_err(|e| e.to_string())?;
        for tid in tag_ids {
            tx.execute(
                "INSERT OR IGNORE INTO paper_tags (paper_id, tag_id) VALUES (?1, ?2)",
                params![paper_id, tid],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    // ---------- Papers ----------

    fn sync_paper_fts_conn(conn: &Connection, paper_id: i64) -> Result<(), String> {
        conn.execute(
            "DELETE FROM papers_fts WHERE paper_id = ?1",
            params![paper_id],
        )
        .map_err(|e| e.to_string())?;
        let row: Option<(String, String, String, String, String)> = conn
            .query_row(
                "SELECT p.title, p.authors, p.abstract, p.full_text, COALESCE(n.content, '')
                 FROM papers p
                 LEFT JOIN notes n ON n.paper_id = p.id
                 WHERE p.id = ?1",
                params![paper_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((title, authors, abstract_text, full_text, note_content)) = row {
            conn.execute(
                "INSERT INTO papers_fts (paper_id, title, authors, abstract, full_text, note_content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![paper_id, title, authors, abstract_text, full_text, note_content],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn get_paper_tag_ids_conn(conn: &Connection, paper_id: i64) -> Result<Vec<i64>, String> {
        let mut stmt = conn
            .prepare("SELECT tag_id FROM paper_tags WHERE paper_id = ?1 ORDER BY tag_id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![paper_id], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    fn collect_descendant_folders_conn(
        conn: &Connection,
        root_folder_id: i64,
    ) -> Result<Vec<i64>, String> {
        let mut stmt = conn
            .prepare("SELECT id, parent_id FROM folders")
            .map_err(|e| e.to_string())?;
        let all: Vec<(i64, Option<i64>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut result = vec![root_folder_id];
        let mut idx = 0;
        while idx < result.len() {
            let cur = result[idx];
            for (fid, pid) in &all {
                if *pid == Some(cur) && !result.contains(fid) {
                    result.push(*fid);
                }
            }
            idx += 1;
        }
        Ok(result)
    }

    fn search_paper_ids_conn(conn: &Connection, raw_query: &str) -> Result<Vec<i64>, String> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() {
            return Ok(vec![]);
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().filter(|s| !s.is_empty()).collect();
        if tokens.is_empty() {
            return Ok(vec![]);
        }
        let all_ge_3 = tokens.iter().all(|t| t.chars().count() >= 3);
        let mut ids: Vec<i64> = Vec::new();

        if all_ge_3 {
            let fts_expr = tokens
                .iter()
                .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" AND ");
            if let Ok(mut stmt) = conn.prepare(
                "SELECT DISTINCT CAST(paper_id AS INTEGER) FROM papers_fts WHERE papers_fts MATCH ?1",
            ) {
                if let Ok(rows) = stmt.query_map(params![fts_expr], |r| r.get::<_, i64>(0)) {
                    for id in rows.flatten() {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
            }
        }

        // Always complement with LIKE for short tokens (1-2 CJK/ASCII chars) or DOI/journal fields
        let mut sql = String::from(
            "SELECT DISTINCT p.id FROM papers p LEFT JOIN notes n ON n.paper_id = p.id WHERE 1=1",
        );
        let mut like_params: Vec<String> = Vec::new();
        for tok in &tokens {
            sql.push_str(
                " AND (p.title LIKE ? OR p.authors LIKE ? OR p.abstract LIKE ? OR p.full_text LIKE ? OR p.journal LIKE ? OR p.doi LIKE ? OR p.arxiv_id LIKE ? OR COALESCE(n.content, '') LIKE ?)",
            );
            let pat = format!("%{tok}%");
            for _ in 0..8 {
                like_params.push(pat.clone());
            }
        }
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let param_refs: Vec<&dyn rusqlite::ToSql> = like_params
            .iter()
            .map(|s| s as &dyn rusqlite::ToSql)
            .collect();
        let rows = stmt
            .query_map(param_refs.as_slice(), |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        for id in rows.flatten() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    pub fn create_or_get_paper_by_hash(
        &self,
        file_hash: &str,
        fallback_title: &str,
        folder_id: Option<i64>,
    ) -> Result<(PaperListItem, bool), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let existing_id: Option<i64> = conn
            .query_row(
                "SELECT id FROM papers WHERE file_hash = ?1",
                params![file_hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let (paper_id, created) = if let Some(id) = existing_id {
            (id, false)
        } else {
            conn.execute(
                "INSERT INTO papers (file_hash, folder_id, title) VALUES (?1, ?2, ?3)",
                params![file_hash, folder_id, fallback_title],
            )
            .map_err(|e| e.to_string())?;
            let id = conn.last_insert_rowid();
            Self::sync_paper_fts_conn(&conn, id)?;
            (id, true)
        };

        let item = Self::get_paper_list_item_conn(&conn, paper_id)?;
        Ok((item, created))
    }

    fn get_paper_list_item_conn(conn: &Connection, id: i64) -> Result<PaperListItem, String> {
        let mut item = conn
            .query_row(
                "SELECT id, file_hash, folder_id, title, authors, journal, year, doi, arxiv_id,
                        abstract, page_count, last_page, read_status, is_pinned,
                        trans_status, trans_progress, trans_error, created_at
                 FROM papers WHERE id = ?1",
                params![id],
                |r| {
                    Ok(PaperListItem {
                        id: r.get(0)?,
                        file_hash: r.get(1)?,
                        folder_id: r.get(2)?,
                        title: r.get(3)?,
                        authors: r.get(4)?,
                        journal: r.get(5)?,
                        year: r.get(6)?,
                        doi: r.get(7)?,
                        arxiv_id: r.get(8)?,
                        abstract_text: r.get(9)?,
                        page_count: r.get(10)?,
                        last_page: r.get(11)?,
                        read_status: r.get(12)?,
                        is_pinned: r.get::<_, i64>(13)? != 0,
                        trans_status: r.get(14)?,
                        trans_progress: r.get(15)?,
                        trans_error: r.get(16)?,
                        created_at: r.get(17)?,
                        tag_ids: vec![],
                    })
                },
            )
            .map_err(|e| e.to_string())?;
        item.tag_ids = Self::get_paper_tag_ids_conn(conn, id)?;
        Ok(item)
    }

    pub fn list_papers(&self, filter: PaperFilter) -> Result<Vec<PaperListItem>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;

        let matched_search_ids: Option<Vec<i64>> = match filter.query.as_deref() {
            Some(q) if !q.trim().is_empty() => Some(Self::search_paper_ids_conn(&conn, q)?),
            _ => None,
        };
        if let Some(ref ids) = matched_search_ids {
            if ids.is_empty() {
                return Ok(vec![]);
            }
        }

        let folder_ids: Option<Vec<i64>> = match filter.folder_id {
            Some(fid) if fid > 0 => Some(Self::collect_descendant_folders_conn(&conn, fid)?),
            _ => None,
        };

        let mut stmt = conn
            .prepare(
                "SELECT id, file_hash, folder_id, title, authors, journal, year, doi, arxiv_id,
                        abstract, page_count, last_page, read_status, is_pinned,
                        trans_status, trans_progress, trans_error, created_at
                 FROM papers
                 ORDER BY is_pinned DESC, created_at DESC, id DESC",
            )
            .map_err(|e| e.to_string())?;

        let mut all_items = stmt
            .query_map([], |r| {
                Ok(PaperListItem {
                    id: r.get(0)?,
                    file_hash: r.get(1)?,
                    folder_id: r.get(2)?,
                    title: r.get(3)?,
                    authors: r.get(4)?,
                    journal: r.get(5)?,
                    year: r.get(6)?,
                    doi: r.get(7)?,
                    arxiv_id: r.get(8)?,
                    abstract_text: r.get(9)?,
                    page_count: r.get(10)?,
                    last_page: r.get(11)?,
                    read_status: r.get(12)?,
                    is_pinned: r.get::<_, i64>(13)? != 0,
                    trans_status: r.get(14)?,
                    trans_progress: r.get(15)?,
                    trans_error: r.get(16)?,
                    created_at: r.get(17)?,
                    tag_ids: vec![],
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        for item in &mut all_items {
            item.tag_ids = Self::get_paper_tag_ids_conn(&conn, item.id)?;
        }

        let filtered = all_items
            .into_iter()
            .filter(|p| {
                if let Some(ref fids) = folder_ids {
                    match p.folder_id {
                        Some(pfid) if fids.contains(&pfid) => {}
                        _ => return false,
                    }
                } else if filter.folder_id == Some(-1) {
                    // Uncategorized
                    if p.folder_id.is_some() {
                        return false;
                    }
                }
                if let Some(tid) = filter.tag_id {
                    if !p.tag_ids.contains(&tid) {
                        return false;
                    }
                }
                if let Some(ref rs) = filter.read_status {
                    if !rs.is_empty() && p.read_status != *rs {
                        return false;
                    }
                }
                if filter.pinned_only == Some(true) && !p.is_pinned {
                    return false;
                }
                if let Some(ref sids) = matched_search_ids {
                    if !sids.contains(&p.id) {
                        return false;
                    }
                }
                true
            })
            .collect();

        Ok(filtered)
    }

    pub fn get_paper(&self, id: i64) -> Result<Option<PaperDetail>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut paper = match conn
            .query_row(
                "SELECT id, file_hash, folder_id, title, authors, journal, year, doi, arxiv_id,
                        abstract, full_text, page_count, last_page, read_status, is_pinned,
                        figures_json, ai_summary, trans_status, trans_progress, trans_error, created_at
                 FROM papers WHERE id = ?1",
                params![id],
                |r| {
                    Ok(PaperDetail {
                        id: r.get(0)?,
                        file_hash: r.get(1)?,
                        folder_id: r.get(2)?,
                        title: r.get(3)?,
                        authors: r.get(4)?,
                        journal: r.get(5)?,
                        year: r.get(6)?,
                        doi: r.get(7)?,
                        arxiv_id: r.get(8)?,
                        abstract_text: r.get(9)?,
                        full_text: r.get(10)?,
                        page_count: r.get(11)?,
                        last_page: r.get(12)?,
                        read_status: r.get(13)?,
                        is_pinned: r.get::<_, i64>(14)? != 0,
                        figures_json: r.get(15)?,
                        ai_summary: r.get(16)?,
                        trans_status: r.get(17)?,
                        trans_progress: r.get(18)?,
                        trans_error: r.get(19)?,
                        created_at: r.get(20)?,
                        tag_ids: vec![],
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())?
        {
            Some(p) => p,
            None => return Ok(None),
        };
        paper.tag_ids = Self::get_paper_tag_ids_conn(&conn, id)?;
        Ok(Some(paper))
    }

    pub fn update_paper_metadata(&self, input: UpdatePaperMetadataInput) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE papers
             SET title = ?1, authors = ?2, journal = ?3, year = ?4, doi = ?5,
                 arxiv_id = ?6, abstract = ?7, folder_id = ?8
             WHERE id = ?9",
            params![
                input.title,
                input.authors,
                input.journal,
                input.year,
                input.doi,
                input.arxiv_id,
                input.abstract_text,
                input.folder_id,
                input.id
            ],
        )
        .map_err(|e| e.to_string())?;
        Self::sync_paper_fts_conn(&conn, input.id)?;
        Ok(())
    }

    pub fn update_paper_ingest_result(&self, input: IngestPaperDbInput) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;

        if let Some(ref t) = input.title {
            if !t.trim().is_empty() {
                tx.execute(
                    "UPDATE papers SET title = ?1 WHERE id = ?2",
                    params![t.trim(), input.id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if let Some(ref a) = input.authors {
            tx.execute(
                "UPDATE papers SET authors = ?1 WHERE id = ?2",
                params![a, input.id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(ref j) = input.journal {
            tx.execute(
                "UPDATE papers SET journal = ?1 WHERE id = ?2",
                params![j, input.id],
            )
            .map_err(|e| e.to_string())?;
        }
        if input.year.is_some() {
            tx.execute(
                "UPDATE papers SET year = ?1 WHERE id = ?2",
                params![input.year, input.id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(ref d) = input.doi {
            tx.execute(
                "UPDATE papers SET doi = ?1 WHERE id = ?2",
                params![d, input.id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(ref ax) = input.arxiv_id {
            tx.execute(
                "UPDATE papers SET arxiv_id = ?1 WHERE id = ?2",
                params![ax, input.id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(ref ab) = input.abstract_text {
            tx.execute(
                "UPDATE papers SET abstract = ?1 WHERE id = ?2",
                params![ab, input.id],
            )
            .map_err(|e| e.to_string())?;
        }

        tx.execute(
            "UPDATE papers SET full_text = ?1, page_count = ?2, figures_json = ?3 WHERE id = ?4",
            params![input.full_text, input.page_count, input.figures_json, input.id],
        )
        .map_err(|e| e.to_string())?;

        // Replace pages & page FTS
        tx.execute(
            "DELETE FROM paper_pages WHERE paper_id = ?1",
            params![input.id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM paper_pages_fts WHERE paper_id = ?1",
            params![input.id],
        )
        .map_err(|e| e.to_string())?;

        for page in &input.pages {
            tx.execute(
                "INSERT INTO paper_pages (paper_id, page_no, text) VALUES (?1, ?2, ?3)",
                params![input.id, page.page_no, page.text],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO paper_pages_fts (paper_id, page_no, text) VALUES (?1, ?2, ?3)",
                params![input.id, page.page_no, page.text],
            )
            .map_err(|e| e.to_string())?;
        }

        Self::sync_paper_fts_conn(&tx, input.id)?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn update_paper_reading_state(
        &self,
        id: i64,
        last_page: Option<i64>,
        read_status: Option<String>,
        is_pinned: Option<bool>,
        folder_id: Option<Option<i64>>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        if let Some(lp) = last_page {
            conn.execute(
                "UPDATE papers SET last_page = ?1 WHERE id = ?2",
                params![lp.max(1), id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(rs) = read_status {
            conn.execute(
                "UPDATE papers SET read_status = ?1 WHERE id = ?2",
                params![rs, id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(pin) = is_pinned {
            conn.execute(
                "UPDATE papers SET is_pinned = ?1 WHERE id = ?2",
                params![if pin { 1 } else { 0 }, id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(fid) = folder_id {
            conn.execute(
                "UPDATE papers SET folder_id = ?1 WHERE id = ?2",
                params![fid, id],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn update_paper_translation_state(
        &self,
        id: i64,
        status: &str,
        progress: i64,
        error: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE papers SET trans_status = ?1, trans_progress = ?2, trans_error = ?3 WHERE id = ?4",
            params![status, progress.clamp(0, 100), error, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_paper_figures(&self, id: i64, figures_json: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE papers SET figures_json = ?1 WHERE id = ?2",
            params![figures_json, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_paper_ai_summary(&self, id: i64, ai_summary: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE papers SET ai_summary = ?1 WHERE id = ?2",
            params![ai_summary, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_paper(&self, id: i64) -> Result<Option<String>, String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let hash: Option<String> = tx
            .query_row(
                "SELECT file_hash FROM papers WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM papers_fts WHERE paper_id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM paper_pages_fts WHERE paper_id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM papers WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(hash)
    }

    // ---------- Paper Pages & Long-Document Retrieval ----------

    pub fn get_paper_pages(&self, paper_id: i64) -> Result<Vec<PaperPage>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT paper_id, page_no, text FROM paper_pages WHERE paper_id = ?1 ORDER BY page_no ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![paper_id], |r| {
                Ok(PaperPage {
                    paper_id: r.get(0)?,
                    page_no: r.get(1)?,
                    text: r.get(2)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn search_paper_pages(
        &self,
        paper_id: i64,
        query: &str,
        limit: usize,
    ) -> Result<Vec<PaperPage>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tokens: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && !('\u{4e00}'..='\u{9fff}').contains(&c))
            .filter(|s| s.chars().count() >= 2)
            .map(|s| s.to_lowercase())
            .take(8)
            .collect();

        let mut page_nos: Vec<i64> = Vec::new();
        let long_tokens: Vec<&String> = tokens.iter().filter(|t| t.chars().count() >= 3).collect();
        if !long_tokens.is_empty() {
            let expr = long_tokens
                .iter()
                .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" OR ");
            if let Ok(mut stmt) = conn.prepare(
                "SELECT CAST(page_no AS INTEGER) FROM paper_pages_fts
                 WHERE paper_id = ?1 AND paper_pages_fts MATCH ?2
                 ORDER BY bm25(paper_pages_fts) ASC LIMIT ?3",
            ) {
                if let Ok(rows) =
                    stmt.query_map(params![paper_id, expr, limit as i64], |r| r.get::<_, i64>(0))
                {
                    for p in rows.flatten() {
                        if !page_nos.contains(&p) {
                            page_nos.push(p);
                        }
                    }
                }
            }
        }

        // Fallback/supplement with LIKE scoring across all pages
        if page_nos.len() < limit {
            let mut stmt = conn
                .prepare("SELECT page_no, text FROM paper_pages WHERE paper_id = ?1 ORDER BY page_no ASC")
                .map_err(|e| e.to_string())?;
            let all_pages: Vec<(i64, String)> = stmt
                .query_map(params![paper_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;

            let mut scored: Vec<(i64, usize)> = all_pages
                .iter()
                .map(|(pno, txt)| {
                    let lower = txt.to_lowercase();
                    let score = tokens.iter().filter(|t| lower.contains(t.as_str())).count();
                    (*pno, score)
                })
                .filter(|(pno, score)| *score > 0 && !page_nos.contains(pno))
                .collect();
            scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            for (pno, _) in scored.into_iter().take(limit.saturating_sub(page_nos.len())) {
                page_nos.push(pno);
            }
            // Always ensure page 1 (title/abstract/intro) is available if nothing matched
            if page_nos.is_empty() {
                for (pno, _) in all_pages.into_iter().take(limit) {
                    page_nos.push(pno);
                }
            }
        }

        page_nos.sort_unstable();
        let mut result = Vec::new();
        for pno in page_nos {
            if let Some(text) = conn
                .query_row(
                    "SELECT text FROM paper_pages WHERE paper_id = ?1 AND page_no = ?2",
                    params![paper_id, pno],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(|e| e.to_string())?
            {
                result.push(PaperPage {
                    paper_id,
                    page_no: pno,
                    text,
                });
            }
        }
        Ok(result)
    }

    // ---------- Annotations ----------

    pub fn list_annotations(&self, paper_id: i64) -> Result<Vec<Annotation>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, paper_id, page, type, side, rects, color, quote, comment, img_path, created_at
                 FROM annotations WHERE paper_id = ?1 ORDER BY page ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![paper_id], |r| {
                Ok(Annotation {
                    id: r.get(0)?,
                    paper_id: r.get(1)?,
                    page: r.get(2)?,
                    kind: r.get(3)?,
                    side: r.get(4)?,
                    rects: r.get(5)?,
                    color: r.get(6)?,
                    quote: r.get(7)?,
                    comment: r.get(8)?,
                    img_path: r.get(9)?,
                    created_at: r.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn create_annotation(&self, input: CreateAnnotationInput) -> Result<Annotation, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO annotations (paper_id, page, type, side, rects, color, quote, comment, img_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                input.paper_id,
                input.page,
                input.kind,
                input.side,
                input.rects,
                input.color,
                input.quote,
                input.comment,
                input.img_path
            ],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        conn.query_row(
            "SELECT id, paper_id, page, type, side, rects, color, quote, comment, img_path, created_at
             FROM annotations WHERE id = ?1",
            params![id],
            |r| {
                Ok(Annotation {
                    id: r.get(0)?,
                    paper_id: r.get(1)?,
                    page: r.get(2)?,
                    kind: r.get(3)?,
                    side: r.get(4)?,
                    rects: r.get(5)?,
                    color: r.get(6)?,
                    quote: r.get(7)?,
                    comment: r.get(8)?,
                    img_path: r.get(9)?,
                    created_at: r.get(10)?,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    pub fn update_annotation(
        &self,
        id: i64,
        color: Option<String>,
        comment: Option<String>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        if let Some(c) = color {
            conn.execute(
                "UPDATE annotations SET color = ?1 WHERE id = ?2",
                params![c, id],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(cm) = comment {
            conn.execute(
                "UPDATE annotations SET comment = ?1 WHERE id = ?2",
                params![cm, id],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn delete_annotation(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM annotations WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- Notes & Templates ----------

    pub fn get_note(&self, paper_id: i64) -> Result<Note, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let existing = conn
            .query_row(
                "SELECT paper_id, content, updated_at FROM notes WHERE paper_id = ?1",
                params![paper_id],
                |r| {
                    Ok(Note {
                        paper_id: r.get(0)?,
                        content: r.get(1)?,
                        updated_at: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(existing.unwrap_or(Note {
            paper_id,
            content: String::new(),
            updated_at: String::new(),
        }))
    }

    pub fn save_note(&self, paper_id: i64, content: &str) -> Result<Note, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO notes (paper_id, content, updated_at)
             VALUES (?1, ?2, CURRENT_TIMESTAMP)
             ON CONFLICT(paper_id) DO UPDATE SET content = excluded.content, updated_at = CURRENT_TIMESTAMP",
            params![paper_id, content],
        )
        .map_err(|e| e.to_string())?;
        Self::sync_paper_fts_conn(&conn, paper_id)?;
        conn.query_row(
            "SELECT paper_id, content, updated_at FROM notes WHERE paper_id = ?1",
            params![paper_id],
            |r| {
                Ok(Note {
                    paper_id: r.get(0)?,
                    content: r.get(1)?,
                    updated_at: r.get(2)?,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    pub fn list_note_templates(&self) -> Result<Vec<NoteTemplate>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, name, content, is_builtin FROM note_templates ORDER BY is_builtin DESC, id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(NoteTemplate {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    content: r.get(2)?,
                    is_builtin: r.get::<_, i64>(3)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn upsert_note_template(
        &self,
        id: Option<i64>,
        name: &str,
        content: &str,
    ) -> Result<NoteTemplate, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tid = if let Some(existing_id) = id {
            conn.execute(
                "UPDATE note_templates SET name = ?1, content = ?2 WHERE id = ?3",
                params![name.trim(), content, existing_id],
            )
            .map_err(|e| e.to_string())?;
            existing_id
        } else {
            conn.execute(
                "INSERT INTO note_templates (name, content, is_builtin) VALUES (?1, ?2, 0)",
                params![name.trim(), content],
            )
            .map_err(|e| e.to_string())?;
            conn.last_insert_rowid()
        };
        conn.query_row(
            "SELECT id, name, content, is_builtin FROM note_templates WHERE id = ?1",
            params![tid],
            |r| {
                Ok(NoteTemplate {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    content: r.get(2)?,
                    is_builtin: r.get::<_, i64>(3)? != 0,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    pub fn delete_note_template(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM note_templates WHERE id = ?1 AND is_builtin = 0",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- Chat Messages ----------

    pub fn list_chat_messages(&self, paper_id: i64) -> Result<Vec<ChatMessage>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, paper_id, role, content, created_at
                 FROM chat_messages WHERE paper_id = ?1 ORDER BY id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![paper_id], |r| {
                Ok(ChatMessage {
                    id: r.get(0)?,
                    paper_id: r.get(1)?,
                    role: r.get(2)?,
                    content: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn add_chat_message(
        &self,
        paper_id: i64,
        role: &str,
        content: &str,
    ) -> Result<ChatMessage, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO chat_messages (paper_id, role, content) VALUES (?1, ?2, ?3)",
            params![paper_id, role, content],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        conn.query_row(
            "SELECT id, paper_id, role, content, created_at FROM chat_messages WHERE id = ?1",
            params![id],
            |r| {
                Ok(ChatMessage {
                    id: r.get(0)?,
                    paper_id: r.get(1)?,
                    role: r.get(2)?,
                    content: r.get(3)?,
                    created_at: r.get(4)?,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    pub fn clear_chat_messages(&self, paper_id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM chat_messages WHERE paper_id = ?1",
            params![paper_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- Glossary ----------

    pub fn list_glossary(&self) -> Result<Vec<GlossaryEntry>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, term, translation, domain FROM glossary ORDER BY domain ASC, term ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(GlossaryEntry {
                    id: r.get(0)?,
                    term: r.get(1)?,
                    translation: r.get(2)?,
                    domain: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn upsert_glossary_entry(
        &self,
        term: &str,
        translation: &str,
        domain: &str,
    ) -> Result<GlossaryEntry, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let t = term.trim();
        let tr = translation.trim();
        let d = if domain.trim().is_empty() {
            "custom"
        } else {
            domain.trim()
        };
        if t.is_empty() || tr.is_empty() {
            return Err("term and translation cannot be empty".to_string());
        }
        conn.execute(
            "INSERT INTO glossary (term, translation, domain) VALUES (?1, ?2, ?3)
             ON CONFLICT(term) DO UPDATE SET translation = excluded.translation, domain = excluded.domain",
            params![t, tr, d],
        )
        .map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT id, term, translation, domain FROM glossary WHERE term = ?1",
            params![t],
            |r| {
                Ok(GlossaryEntry {
                    id: r.get(0)?,
                    term: r.get(1)?,
                    translation: r.get(2)?,
                    domain: r.get(3)?,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    pub fn delete_glossary_entry(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM glossary WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn import_glossary_batch(&self, entries: Vec<(String, String, String)>) -> Result<usize, String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut count = 0;
        for (term, translation, domain) in entries {
            let t = term.trim();
            let tr = translation.trim();
            if t.is_empty() || tr.is_empty() {
                continue;
            }
            let d = if domain.trim().is_empty() {
                "custom"
            } else {
                domain.trim()
            };
            tx.execute(
                "INSERT INTO glossary (term, translation, domain) VALUES (?1, ?2, ?3)
                 ON CONFLICT(term) DO UPDATE SET translation = excluded.translation, domain = excluded.domain",
                params![t, tr, d],
            )
            .map_err(|e| e.to_string())?;
            count += 1;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(count)
    }

    // ---------- Corpus ----------

    pub fn list_corpus(
        &self,
        kind: Option<String>,
        query: Option<String>,
    ) -> Result<Vec<CorpusEntry>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT c.id, c.type, c.source_text, c.phonetic, c.translation, c.context_sentence,
                        c.paper_id, p.title, c.page, c.created_at
                 FROM corpus c
                 LEFT JOIN papers p ON p.id = c.paper_id
                 ORDER BY c.created_at DESC, c.id DESC",
            )
            .map_err(|e| e.to_string())?;
        let items = stmt
            .query_map([], |r| {
                Ok(CorpusEntry {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    source_text: r.get(2)?,
                    phonetic: r.get(3)?,
                    translation: r.get(4)?,
                    context_sentence: r.get(5)?,
                    paper_id: r.get(6)?,
                    paper_title: r.get(7)?,
                    page: r.get(8)?,
                    created_at: r.get(9)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let q_lower = query.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
        let filtered = items
            .into_iter()
            .filter(|c| {
                if let Some(ref k) = kind {
                    if !k.is_empty() && c.kind != *k {
                        return false;
                    }
                }
                if let Some(ref q) = q_lower {
                    let hay = format!(
                        "{} {} {} {}",
                        c.source_text,
                        c.translation,
                        c.context_sentence,
                        c.paper_title.as_deref().unwrap_or("")
                    )
                    .to_lowercase();
                    if !hay.contains(q) {
                        return false;
                    }
                }
                true
            })
            .collect();
        Ok(filtered)
    }

    pub fn add_corpus_entry(&self, input: AddCorpusInput) -> Result<CorpusEntry, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO corpus (type, source_text, phonetic, translation, context_sentence, paper_id, page)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                input.kind,
                input.source_text.trim(),
                input.phonetic.trim(),
                input.translation.trim(),
                input.context_sentence.trim(),
                input.paper_id,
                input.page
            ],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        conn.query_row(
            "SELECT c.id, c.type, c.source_text, c.phonetic, c.translation, c.context_sentence,
                    c.paper_id, p.title, c.page, c.created_at
             FROM corpus c
             LEFT JOIN papers p ON p.id = c.paper_id
             WHERE c.id = ?1",
            params![id],
            |r| {
                Ok(CorpusEntry {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    source_text: r.get(2)?,
                    phonetic: r.get(3)?,
                    translation: r.get(4)?,
                    context_sentence: r.get(5)?,
                    paper_id: r.get(6)?,
                    paper_title: r.get(7)?,
                    page: r.get(8)?,
                    created_at: r.get(9)?,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    pub fn delete_corpus_entry(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM corpus WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_db_init_fts_chinese_and_english_and_crud() {
        let dir = tempdir().unwrap();
        let db = Database::open(&dir.path().join("library.db")).unwrap();

        // Builtin templates seeded
        let templates = db.list_note_templates().unwrap();
        assert!(templates.len() >= 3);

        // Folders + nested descendant filtering
        let root = db.create_folder("Machine Learning", None).unwrap();
        let sub = db.create_folder("Transformers", Some(root.id)).unwrap();
        assert!(db.move_folder(root.id, Some(sub.id)).is_err());

        // Create paper & ingest pages
        let (paper, created) = db
            .create_or_get_paper_by_hash("abc123", "Attention Is All You Need", Some(sub.id))
            .unwrap();
        assert!(created);
        let (_, created2) = db
            .create_or_get_paper_by_hash("abc123", "Duplicate", Some(sub.id))
            .unwrap();
        assert!(!created2);

        db.update_paper_ingest_result(IngestPaperDbInput {
            id: paper.id,
            title: Some("Attention Is All You Need".to_string()),
            authors: Some(r#"["Ashish Vaswani","Noam Shazeer"]"#.to_string()),
            journal: Some("NeurIPS".to_string()),
            year: Some(2017),
            doi: Some("10.48550/arXiv.1706.03762".to_string()),
            arxiv_id: Some("1706.03762".to_string()),
            abstract_text: Some("The dominant sequence transduction models are based on recurrent neural networks.".to_string()),
            full_text: "Self-attention mechanism replaces recurrence completely.".to_string(),
            page_count: 2,
            figures_json: "[]".to_string(),
            pages: vec![
                PaperPageInput {
                    page_no: 1,
                    text: "Page 1 introduces multi-head self-attention architecture.".to_string(),
                },
                PaperPageInput {
                    page_no: 2,
                    text: "Page 2 reports BLEU scores on WMT 2014 English-to-German translation.".to_string(),
                },
            ],
        })
        .unwrap();

        // Save Chinese note and verify trigram FTS + short CJK search
        db.save_note(paper.id, "# 核心笔记\n注意力机制取代了循环神经网络。")
            .unwrap();

        // Search 3+ char Chinese via trigram FTS5
        let res_zh_long = db
            .list_papers(PaperFilter {
                query: Some("注意力机制".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_zh_long.len(), 1);

        // Search 2-char Chinese via LIKE fallback
        let res_zh_short = db
            .list_papers(PaperFilter {
                query: Some("循环".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_zh_short.len(), 1);

        // Search English + parent folder recursive filter
        let res_folder = db
            .list_papers(PaperFilter {
                folder_id: Some(root.id),
                query: Some("Vaswani".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_folder.len(), 1);

        // Page-level RAG retrieval
        let hit_pages = db.search_paper_pages(paper.id, "WMT BLEU translation", 1).unwrap();
        assert_eq!(hit_pages.len(), 1);
        assert_eq!(hit_pages[0].page_no, 2);

        // Chat persistence
        db.add_chat_message(paper.id, "user", "What is the BLEU score?")
            .unwrap();
        db.add_chat_message(paper.id, "assistant", "See [Page 2].")
            .unwrap();
        assert_eq!(db.list_chat_messages(paper.id).unwrap().len(), 2);

        // Glossary upsert & dedup
        db.upsert_glossary_entry("Self-Attention", "自注意力", "NLP")
            .unwrap();
        db.upsert_glossary_entry("Self-Attention", "自注意力机制", "NLP")
            .unwrap();
        let gloss = db.list_glossary().unwrap();
        assert_eq!(gloss.len(), 1);
        assert_eq!(gloss[0].translation, "自注意力机制");

        // Delete paper cascades cleanly
        let deleted_hash = db.delete_paper(paper.id).unwrap();
        assert_eq!(deleted_hash.as_deref(), Some("abc123"));
        assert!(db.list_papers(PaperFilter::default()).unwrap().is_empty());
    }
}
