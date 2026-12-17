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
    #[serde(default)]
    pub tag_ids: Vec<i64>,
    pub read_status: Option<String>,
    pub pinned_only: Option<bool>,
    pub query: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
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

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BtwTurn {
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stopped: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BtwThread {
    pub id: i64,
    pub paper_id: i64,
    pub source: String,
    pub side: String,
    pub page: Option<i64>,
    pub rects: String,
    pub chat_msg_id: Option<i64>,
    pub quote: String,
    pub context: String,
    pub messages: String,
    pub created_at: String,
    pub updated_at: String,
}

impl BtwThread {
    pub fn turns(&self) -> Vec<BtwTurn> {
        serde_json::from_str(&self.messages).unwrap_or_default()
    }

    pub fn parsed_rects(&self) -> Vec<crate::pdf::Rect> {
        serde_json::from_str(&self.rects).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateBtwThreadInput {
    pub paper_id: i64,
    pub source: String,
    pub side: String,
    pub page: Option<i64>,
    pub rects: String,
    pub chat_msg_id: Option<i64>,
    pub quote: String,
    pub context: String,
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

mod cache;
mod corpus;
pub mod providers;
mod search;
mod storage;
pub use storage::Database;
use storage::{compress, err, insert_pages, pages, read_page, unpack};
impl Database {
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
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached("SELECT key, value FROM app_settings")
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
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached(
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
        Self::provider_by_id(&*self.reader()?, id)
    }
    fn provider_by_id(conn: &Connection, id: i64) -> Result<Option<ApiProvider>, String> {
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
        Self::store_provider(&conn, input)
    }
    fn store_provider(
        conn: &Connection,
        input: UpsertProviderInput,
    ) -> Result<ApiProvider, String> {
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
        Self::provider_by_id(conn, id)?
            .ok_or_else(|| "provider disappeared after upsert".to_string())
    }

    pub fn delete_provider(&self, id: i64) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(err)?;
        let tx = conn.transaction().map_err(err)?;
        for (_, key) in providers::ROUTES {
            tx.execute("DELETE FROM app_settings WHERE key=?1 AND CASE WHEN json_valid(value) THEN json_extract(value,'$.provider_id')=?2 ELSE 0 END",params![key,id]).map_err(err)?;
        }
        tx.execute("DELETE FROM api_providers WHERE id = ?1", params![id])
            .map_err(err)?;
        tx.commit().map_err(err)
    }

    // ---------- Folders ----------

    pub fn list_folders(&self) -> Result<Vec<Folder>, String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached("SELECT id, name, parent_id, sort_order FROM folders ORDER BY sort_order ASC, id ASC")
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
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached("SELECT id, name FROM tags ORDER BY name ASC")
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

    fn get_paper_tag_ids_conn(conn: &Connection, paper_id: i64) -> Result<Vec<i64>, String> {
        let mut stmt = conn
            .prepare_cached("SELECT tag_id FROM paper_tags WHERE paper_id = ?1 ORDER BY tag_id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![paper_id], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn create_or_get_paper_by_hash(
        &self,
        file_hash: &str,
        fallback_title: &str,
        folder_id: Option<i64>,
    ) -> Result<(PaperListItem, bool), String> {
        let mut guard = self.conn.lock().map_err(|e| e.to_string())?;
        let conn = guard.transaction().map_err(err)?;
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
            search::metadata(&conn, id).map_err(err)?;
            (id, true)
        };

        let item = Self::get_paper_list_item_conn(&conn, paper_id)?;
        conn.commit().map_err(err)?;
        Ok((item, created))
    }

    fn paper_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PaperListItem> {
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
    }
    pub fn paper_item(&self, id: i64) -> Result<PaperListItem, String> {
        Self::get_paper_list_item_conn(&*self.reader()?, id)
    }
    fn get_paper_list_item_conn(conn: &Connection, id: i64) -> Result<PaperListItem, String> {
        let mut item = conn
            .query_row(
                "SELECT id, file_hash, folder_id, title, authors, journal, year, doi, arxiv_id,
                        abstract, page_count, last_page, read_status, is_pinned,
                        trans_status, trans_progress, trans_error, created_at
                 FROM papers WHERE id = ?1",
                params![id],
                Self::paper_row,
            )
            .map_err(|e| e.to_string())?;
        item.tag_ids = Self::get_paper_tag_ids_conn(conn, id)?;
        Ok(item)
    }

    pub fn get_paper(&self, id: i64) -> Result<Option<PaperDetail>, String> {
        self.detail(id, true)
    }
    pub fn metadata(&self, id: i64) -> Result<Option<PaperDetail>, String> {
        self.detail(id, false)
    }
    fn detail(&self, id: i64, with_text: bool) -> Result<Option<PaperDetail>, String> {
        let mut guard = self.reader()?;
        let conn = guard.transaction().map_err(err)?;
        let mut paper = match conn
            .query_row(
                "SELECT id, file_hash, folder_id, title, authors, journal, year, doi, arxiv_id,
                        abstract, '', page_count, last_page, read_status, is_pinned,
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
        cache::overlay_figures(&conn, &mut paper)?;
        if with_text {
            paper.full_text = storage::full_text(&conn, id)?;
        }
        conn.commit().map_err(err)?;
        Ok(Some(paper))
    }

    pub fn update_paper_metadata(&self, input: UpdatePaperMetadataInput) -> Result<(), String> {
        let mut guard = self.conn.lock().map_err(|e| e.to_string())?;
        let conn = guard.transaction().map_err(err)?;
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
        search::metadata(&conn, input.id).map_err(err)?;
        conn.commit().map_err(err)?;
        Ok(())
    }

    pub fn update_paper_ingest_result(&self, input: IngestPaperDbInput) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;

        let title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        tx.execute("UPDATE papers SET title=coalesce(?,title),authors=coalesce(?,authors),journal=coalesce(?,journal),year=coalesce(?,year),doi=coalesce(?,doi),arxiv_id=coalesce(?,arxiv_id),abstract=coalesce(?,abstract),page_count=?, figures_json=? WHERE id=?",
            params![title,input.authors,input.journal,input.year,input.doi,input.arxiv_id,input.abstract_text,input.page_count,input.figures_json,input.id]).map_err(err)?;
        tx.execute("DELETE FROM paper_pages WHERE paper_id=?", [input.id])
            .map_err(err)?;
        insert_pages(&tx, input.id, &input.pages, &input.full_text)?;
        search::metadata(&tx, input.id).map_err(err)?;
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
        conn.execute("UPDATE papers SET last_page=coalesce(?,last_page),read_status=coalesce(?,read_status),is_pinned=coalesce(?,is_pinned),folder_id=CASE WHEN ? THEN ? ELSE folder_id END WHERE id=?",params![last_page.map(|p|p.max(1)),read_status,is_pinned,folder_id.is_some(),folder_id.flatten(),id]).map_err(err)?;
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

    pub fn shrink_memory(&self) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute_batch("PRAGMA shrink_memory;");
        }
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
        tx.execute("DELETE FROM papers WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(hash)
    }

    // ---------- Paper Pages & Long-Document Retrieval ----------

    pub fn get_paper_pages(&self, paper_id: i64) -> Result<Vec<PaperPage>, String> {
        pages(&*self.reader()?, paper_id, -1)
    }

    pub fn save_page_layouts(
        &self,
        paper_id: i64,
        layouts: &[(i64, Vec<u8>)],
    ) -> Result<(), String> {
        let mut guard = self.conn.lock().map_err(err)?;
        let tx = guard.transaction().map_err(err)?;
        {
            let mut stmt = tx
                .prepare_cached(
                    "UPDATE paper_pages SET page_layout_zstd = ?1 WHERE paper_id = ?2 AND page_no = ?3",
                )
                .map_err(err)?;
            for (page_no, blob) in layouts {
                stmt.execute(params![blob, paper_id, page_no])
                    .map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }

    pub fn load_page_layouts(&self, paper_id: i64) -> Result<Vec<(i64, Vec<u8>)>, String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT page_no, page_layout_zstd FROM paper_pages WHERE paper_id = ?1 AND page_no > 0 ORDER BY page_no ASC",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map([paper_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?))
            })
            .map_err(err)?;
        let mut out = Vec::new();
        for row in rows {
            let (no, blob) = row.map_err(err)?;
            let Some(blob) = blob else {
                return Ok(vec![]);
            };
            out.push((no, blob));
        }
        Ok(out)
    }

    // ---------- Annotations ----------

    pub fn list_annotations(&self, paper_id: i64) -> Result<Vec<Annotation>, String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached(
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
        let conn = self.reader()?;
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
        self.store_note(paper_id, content, false)
    }
    /// Append under the writer transaction. A background summary must not
    /// overwrite changes made while the model was generating a response.
    pub fn append_note(&self, paper_id: i64, snippet: &str) -> Result<Note, String> {
        self.store_note(paper_id, snippet, true)
    }
    fn store_note(&self, paper_id: i64, text: &str, append: bool) -> Result<Note, String> {
        let mut guard = self.conn.lock().map_err(err)?;
        let tx_behavior = if append {
            rusqlite::TransactionBehavior::Immediate
        } else {
            rusqlite::TransactionBehavior::Deferred
        };
        let conn = guard.transaction_with_behavior(tx_behavior).map_err(err)?;
        let owned;
        let content: &str = if append {
            let previous = conn
                .prepare_cached("SELECT coalesce(content,'') FROM notes WHERE paper_id=?")
                .map_err(err)?
                .query_row([paper_id], |row| row.get::<_, String>(0))
                .optional()
                .map_err(err)?
                .unwrap_or_default();
            if previous.is_empty() {
                text
            } else {
                owned = format!("{}\n\n{}", previous.trim_end(), text);
                &owned
            }
        } else {
            text
        };
        conn.prepare_cached(
            "INSERT INTO notes(paper_id,content,updated_at) VALUES(?,?,CURRENT_TIMESTAMP)
             ON CONFLICT(paper_id) DO UPDATE SET content=excluded.content, updated_at=CURRENT_TIMESTAMP",
        )
        .map_err(err)?
        .execute(params![paper_id, content])
        .map_err(err)?;
        search::note(&conn, paper_id, content).map_err(err)?;
        conn.commit().map_err(err)?;
        Ok(Note {
            paper_id,
            content: content.to_owned(),
            updated_at: String::new(),
        })
    }

    pub fn list_note_templates(&self) -> Result<Vec<NoteTemplate>, String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached("SELECT id, name, content, is_builtin FROM note_templates ORDER BY is_builtin DESC, id ASC")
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
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached(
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

    // ---------- BTW Side Conversation Threads ----------

    fn read_btw_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BtwThread> {
        Ok(BtwThread {
            id: r.get(0)?,
            paper_id: r.get(1)?,
            source: r.get(2)?,
            side: r.get(3)?,
            page: r.get(4)?,
            rects: r.get(5)?,
            chat_msg_id: r.get(6)?,
            quote: r.get(7)?,
            context: r.get(8)?,
            messages: r.get(9)?,
            created_at: r.get(10)?,
            updated_at: r.get(11)?,
        })
    }

    pub fn list_btw_threads(&self, paper_id: i64) -> Result<Vec<BtwThread>, String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT id, paper_id, source, side, page, rects, chat_msg_id, quote, context, messages, created_at, updated_at
                 FROM btw_threads WHERE paper_id = ?1 ORDER BY id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![paper_id], Self::read_btw_row)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_btw_thread(&self, id: i64) -> Result<Option<BtwThread>, String> {
        let conn = self.reader()?;
        conn.query_row(
            "SELECT id, paper_id, source, side, page, rects, chat_msg_id, quote, context, messages, created_at, updated_at
             FROM btw_threads WHERE id = ?1",
            params![id],
            Self::read_btw_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn create_btw_thread(&self, input: CreateBtwThreadInput) -> Result<BtwThread, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO btw_threads (paper_id, source, side, page, rects, chat_msg_id, quote, context, messages)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '[]')",
            params![
                input.paper_id,
                input.source,
                input.side,
                input.page,
                input.rects,
                input.chat_msg_id,
                input.quote,
                input.context,
            ],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        conn.query_row(
            "SELECT id, paper_id, source, side, page, rects, chat_msg_id, quote, context, messages, created_at, updated_at
             FROM btw_threads WHERE id = ?1",
            params![id],
            Self::read_btw_row,
        )
        .map_err(|e| e.to_string())
    }

    pub fn update_btw_messages(&self, id: i64, messages: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE btw_threads SET messages = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![messages, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_btw_thread(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM btw_threads WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- Glossary ----------

    // A translation already in progress keeps its own immutable glossary and
    // cache signature. Only the first reader after an edit needs to rebuild.
    pub fn glossary(&self) -> Result<std::sync::Arc<crate::translate::client::Glossary>, String> {
        let mut cached = self.glossary.lock().map_err(err)?;
        if let Some(matcher) = cached.as_ref() {
            return Ok(matcher.clone());
        }
        let compiled = std::sync::Arc::new(crate::translate::client::Glossary::new(
            self.list_glossary()?,
        )?);
        *cached = Some(compiled.clone());
        Ok(compiled)
    }

    pub fn list_glossary(&self) -> Result<Vec<GlossaryEntry>, String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached(
                "SELECT id, term, translation, domain FROM glossary ORDER BY domain ASC, term ASC",
            )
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
        self.glossary.lock().map_err(err)?.take();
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
        self.glossary.lock().map_err(err)?.take();
        Ok(())
    }

    pub fn import_glossary_batch(
        &self,
        entries: Vec<(String, String, String)>,
    ) -> Result<usize, String> {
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
        self.glossary.lock().map_err(err)?.take();
        Ok(count)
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
            abstract_text: Some(
                "The dominant sequence transduction models are based on recurrent neural networks."
                    .to_string(),
            ),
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
                    text: "Page 2 reports BLEU scores on WMT 2014 English-to-German translation."
                        .to_string(),
                },
            ],
        })
        .unwrap();

        // Save Chinese note and verify bilingual FTS + short CJK search
        db.save_note(paper.id, "# 核心笔记\n注意力机制取代了循环神经网络。")
            .unwrap();

        // Search 3+ char Chinese via bilingual FTS5
        let res_zh_long = db
            .list_papers(PaperFilter {
                query: Some("注意力机制".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_zh_long.len(), 1);

        // Search 2-char Chinese via FTS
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
        let hit_pages = db
            .search_paper_pages(paper.id, "WMT BLEU translation", 1)
            .unwrap();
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

    #[test]
    fn metadata_tags_templates_chat_and_glossary_persist_across_reopen() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("library.db");
        let (paper_id, folder_id, tag_a, tag_b, tpl_id) = {
            let db = Database::open(&db_path).unwrap();
            let folder = db.create_folder("Geophysics", None).unwrap();
            let (paper, _) = db
                .create_or_get_paper_by_hash("meta_hash_1", "Initial Title", None)
                .unwrap();
            let t1 = db.create_tag("Inversion").unwrap();
            let t2 = db.create_tag("3D").unwrap();

            db.update_paper_metadata(UpdatePaperMetadataInput {
                id: paper.id,
                title: "Refined Title".into(),
                authors: r#"["Alice","Bob"]"#.into(),
                journal: "Geophysics".into(),
                year: Some(2025),
                doi: "10.1190/test.1".into(),
                arxiv_id: String::new(),
                abstract_text: "Updated abstract".into(),
                folder_id: Some(folder.id),
            })
            .unwrap();
            db.set_paper_tags(paper.id, vec![t1.id, t2.id]).unwrap();
            db.update_paper_reading_state(paper.id, Some(5), Some("done".into()), Some(true), None)
                .unwrap();

            let tpl = db
                .upsert_note_template(None, "实验复现模板", "## 数据\n## 指标\n")
                .unwrap();
            db.add_chat_message(paper.id, "user", "Q1").unwrap();
            db.clear_chat_messages(paper.id).unwrap();
            let imported = db
                .import_glossary_batch(vec![
                    ("gravity".into(), "重力".into(), "geo".into()),
                    ("magnetic".into(), "磁场".into(), "geo".into()),
                ])
                .unwrap();
            assert_eq!(imported, 2);
            (paper.id, folder.id, t1.id, t2.id, tpl.id)
        };

        let db = Database::open(&db_path).unwrap();
        let loaded = db.get_paper(paper_id).unwrap().unwrap();
        assert_eq!(loaded.title, "Refined Title");
        assert_eq!(loaded.folder_id, Some(folder_id));
        assert_eq!(loaded.read_status, "done");
        assert!(loaded.is_pinned);
        assert_eq!(loaded.last_page, 5);
        let listed = db.list_papers(PaperFilter::default()).unwrap();
        let item = listed.iter().find(|p| p.id == paper_id).unwrap();
        let tag_ids = &item.tag_ids;
        assert!(tag_ids.contains(&tag_a) && tag_ids.contains(&tag_b));
        assert!(db.list_chat_messages(paper_id).unwrap().is_empty());
        assert!(db
            .list_note_templates()
            .unwrap()
            .iter()
            .any(|t| t.id == tpl_id && t.name == "实验复现模板"));
        db.delete_note_template(tpl_id).unwrap();
        assert!(!db
            .list_note_templates()
            .unwrap()
            .iter()
            .any(|t| t.id == tpl_id));
        assert_eq!(db.list_glossary().unwrap().len(), 2);
    }

    #[test]
    fn btw_threads_crud_and_cascade_on_paper_delete() {
        let dir = tempdir().unwrap();
        let db = Database::open(&dir.path().join("library.db")).unwrap();
        let (paper, _) = db
            .create_or_get_paper_by_hash("btw_hash_1", "BTW Paper", None)
            .unwrap();
        let chat_msg = db.add_chat_message(paper.id, "assistant", "Some AI reply").unwrap();

        let pdf_thread = db
            .create_btw_thread(CreateBtwThreadInput {
                paper_id: paper.id,
                source: "pdf".into(),
                side: "original".into(),
                page: Some(2),
                rects: r#"[{"x":0.1,"y":0.2,"w":0.4,"h":0.03}]"#.into(),
                chat_msg_id: None,
                quote: "Attention is all you need".into(),
                context: "Page 2 full context".into(),
            })
            .unwrap();
        assert_eq!(pdf_thread.source, "pdf");
        assert_eq!(pdf_thread.page, Some(2));
        assert_eq!(pdf_thread.parsed_rects().len(), 1);
        assert!(pdf_thread.turns().is_empty());

        let chat_thread = db
            .create_btw_thread(CreateBtwThreadInput {
                paper_id: paper.id,
                source: "chat".into(),
                side: "chat".into(),
                page: None,
                rects: "[]".into(),
                chat_msg_id: Some(chat_msg.id),
                quote: "Some AI".into(),
                context: "Some AI reply".into(),
            })
            .unwrap();
        assert_eq!(chat_thread.chat_msg_id, Some(chat_msg.id));

        let turns = vec![
            BtwTurn {
                role: "user".into(),
                content: "Explain this?".into(),
                stopped: false,
            },
            BtwTurn {
                role: "assistant".into(),
                content: "Here is why $E=mc^2$.".into(),
                stopped: false,
            },
        ];
        db.update_btw_messages(pdf_thread.id, &serde_json::to_string(&turns).unwrap())
            .unwrap();

        let fetched = db.get_btw_thread(pdf_thread.id).unwrap().unwrap();
        assert_eq!(fetched.turns().len(), 2);
        assert_eq!(fetched.turns()[1].content, "Here is why $E=mc^2$.");
        assert_eq!(db.list_btw_threads(paper.id).unwrap().len(), 2);

        db.delete_btw_thread(chat_thread.id).unwrap();
        assert_eq!(db.list_btw_threads(paper.id).unwrap().len(), 1);
        assert!(db.get_btw_thread(chat_thread.id).unwrap().is_none());

        // Deleting paper cascades to remaining BTW threads.
        db.delete_paper(paper.id).unwrap();
        assert!(db.get_btw_thread(pdf_thread.id).unwrap().is_none());
        assert!(db.list_btw_threads(paper.id).unwrap().is_empty());
    }

    #[test]
    fn qa_retrieval_handles_chinese_sentences_numerals_full_text_and_long_docs() {
        let dir = tempdir().unwrap();
        let db = Database::open(&dir.path().join("library.db")).unwrap();
        let (paper, _) = db
            .create_or_get_paper_by_hash("handout_hash", "反演讲义", None)
            .unwrap();
        let mut pages = Vec::new();
        for p in 1..=12i64 {
            let text = match p {
                1 => "三维磁反演结果的不确定性导论与课程安排。".to_owned(),
                2 => "本讲义精读部分从第8页开始，包含两篇核心论文。".to_owned(),
                8 => "论文二 | 选读\nConfidence Intervals for Functionals in Constrained Inverse Problems via Data-Adaptive Sampling-Based Calibration\n通过数据自适应抽样校准构造置信区间。".to_owned(),
                10 => "论文二实验结论：约束逆问题下置信区间覆盖率达到 95%。".to_owned(),
                _ => format!("第 {p} 页常规推导与背景说明，介绍线性代数基础与矩阵分解。"),
            };
            pages.push(PaperPageInput { page_no: p, text });
        }
        let full_text = pages
            .iter()
            .map(|p| format!("[Page {}]\n{}", p.page_no, p.text))
            .collect::<Vec<_>>()
            .join("\n");
        db.update_paper_ingest_result(IngestPaperDbInput {
            id: paper.id,
            title: Some("反演讲义".into()),
            authors: None,
            journal: None,
            year: None,
            doi: None,
            arxiv_id: None,
            abstract_text: None,
            page_count: 12,
            full_text,
            figures_json: "[]".into(),
            pages,
        })
        .unwrap();

        // Natural-language Chinese question "讲讲论文2" must hit Page 8 ("论文二") and Page 10,
        // instead of failing exact-phrase matching and falling back to pages 1-6.
        let hits = db.search_paper_pages(paper.id, "讲讲论文2", 6).unwrap();
        assert!(
            hits.iter().any(|p| p.page_no == 8),
            "expected Page 8 ('论文二') in hits, got: {:?}",
            hits.iter().map(|p| p.page_no).collect::<Vec<_>>()
        );

        // Explicit page reference "第10页讲了什么" must include Page 10 even with limit=2.
        let explicit = db.search_paper_pages(paper.id, "第10页讲了什么", 2).unwrap();
        assert!(explicit.iter().any(|p| p.page_no == 10));

        // Full paper context provides ALL pages without any page or character truncation.
        let ctx_full = db.build_full_paper_context(paper.id, Some(8)).unwrap();
        assert!(ctx_full.contains("全文共 12 页"));
        assert!(ctx_full.contains("当前正在阅读第 8 页"));
        for p in 1..=12 {
            assert!(ctx_full.contains(&format!("[Page {p}]")), "missing Page {p}");
        }
        assert!(ctx_full.contains("Confidence Intervals for Functionals"));
    }
}
#[cfg(test)]
mod migration_tests {
    use super::*;
    fn hits(db: &Database, q: &str) -> usize {
        db.list_papers(PaperFilter {
            query: Some(q.into()),
            ..Default::default()
        })
        .unwrap()
        .len()
    }
    #[test]
    fn v1_upgrade_and_concurrent_figures() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("library.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(INIT_SQL).unwrap();
        old.execute_batch(r#"INSERT INTO papers(id,file_hash,title,doi,full_text,figures_json) VALUES(2,'hash','Gravity','10.5555/abcd.11','旧正文','[{"id":"a"},{"id":"b"}]');
        INSERT INTO paper_pages VALUES(2,1,'重力反演'),(2,2,'geodesy');
        INSERT INTO notes(paper_id,content) VALUES(2,'初稿');
        INSERT INTO chat_messages(paper_id,role,content) VALUES(2,'user','hello');"#).unwrap();
        drop(old);
        let dir = tmp.path().join("fast_trans_cache");
        std::fs::create_dir(&dir).unwrap();
        let cache = dir.join("cache_0123456789abcdef.json");
        std::fs::write(&cache, r#"{"5d41402abc4b2a76b9719d911017c592":"你好"}"#).unwrap();
        let db = Database::open(&path).unwrap();
        assert!(!cache.exists());
        assert_eq!(
            db.cached("0123456789abcdef", "hello").unwrap().as_deref(),
            Some("你好")
        );
        for q in [
            "演",
            "反演",
            "重力反演",
            "gravity geod 反演 初",
            "10.5555/abcd.11",
            "旧正文",
        ] {
            assert_eq!(hits(&db, q), 1, "{q}");
        }
        assert_eq!(hits(&db, "力重"), 0);
        assert_eq!(db.search_paper_pages(2, "反演", 1).unwrap()[0].page_no, 1);
        db.save_note(2, "新稿").unwrap();
        assert_eq!(hits(&db, "初稿"), 0);
        assert_eq!(hits(&db, "新稿"), 1);
        std::thread::scope(|scope| {
            for id in ["a", "b"] {
                scope.spawn(|| db.update_figure(2, "a", None, Some("图注")).unwrap());
                let db = &db;
                scope.spawn(move || {
                    db.update_figure(
                        2,
                        id,
                        Some(r#"[{"role":"assistant","content":"解读"}]"#),
                        None,
                    )
                    .unwrap()
                });
            }
        });
        drop(db);
        let db = Database::open(&path).unwrap();
        let paper = db.get_paper(2).unwrap().unwrap();
        assert_eq!(paper.full_text, "旧正文");
        let figs: serde_json::Value = serde_json::from_str(&paper.figures_json).unwrap();
        assert_eq!(figs[0]["caption_zh"], "图注");
        assert_eq!(figs[0]["ai_analysis"], "解读");
        assert_eq!(figs[1]["ai_analysis"], "解读");
        assert_eq!(db.list_chat_messages(2).unwrap()[0].content, "hello");
        db.delete_paper(2).unwrap();
        let c = db.reader().unwrap();
        for table in ["papers_meta_fts", "paper_pages_fts", "figure_state"] {
            assert_eq!(
                c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
    }
}
