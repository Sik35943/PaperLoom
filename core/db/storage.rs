use super::*;
use rusqlite::{OpenFlags, TransactionBehavior};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, MutexGuard,
};

pub(super) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.set_prepared_statement_cache_capacity(64);
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL; PRAGMA mmap_size=67108864;
        PRAGMA cache_size=-8000; PRAGMA temp_store=MEMORY; PRAGMA journal_size_limit=8388608;",
    )
}

pub struct Database {
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
    pub(super) glossary: Mutex<Option<Arc<crate::translate::client::Glossary>>>,
    pub(super) path: PathBuf,
    // Drop readers before the writer, so closing the last writable handle checkpoints the WAL.
    pub(super) conn: Mutex<Connection>,
}
impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(err)?;
        }
        let mut conn = Connection::open(path).map_err(err)?;
        configure(&conn).map_err(err)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=4096;")
            .map_err(err)?;
        let migrated = migrate(&mut conn)?;
        if migrated {
            // Free old FTS pages on disk only after the schema transaction commits.
            conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
                .map_err(err)?;
        }
        conn.execute(
            "UPDATE papers SET trans_status='none',trans_progress=0 WHERE trans_status='running'",
            [],
        )
        .map_err(err)?;
        let mut readers = vec![];
        for _ in 0..4 {
            let reader =
                Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
            configure(&reader).map_err(err)?;
            readers.push(Mutex::new(reader));
        }
        let db = Self {
            conn: Mutex::new(conn),
            readers,
            next: AtomicUsize::new(0),
            glossary: Mutex::new(None),
            path: path.to_owned(),
        };
        if let Some(parent) = path.parent() {
            db.import_cache(&parent.join("fast_trans_cache"))?;
        }
        Ok(db)
    }
    pub(super) fn reader(&self) -> Result<MutexGuard<'_, Connection>, String> {
        let n = self.readers.len();
        let start = self.next.fetch_add(1, Ordering::Relaxed) % n;
        for i in 0..n {
            if let Ok(c) = self.readers[(start + i) % n].try_lock() {
                return Ok(c);
            }
        }
        self.readers[start].lock().map_err(err)
    }
    pub fn snapshot(&self, path: &Path) -> Result<(), String> {
        self.reader()?
            .backup(rusqlite::DatabaseName::Main, path, None)
            .map_err(err)
    }
}
// v2 libraries can predate Responses. Rebuild only the constrained provider
// table, inside the same transaction as initialization. Route IDs must not move.
fn ensure_provider_formats(tx: &Connection) -> Result<(), String> {
    let schema: String = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='api_providers'",
            [],
            |row| row.get(0),
        )
        .map_err(err)?;
    if schema.contains("'responses'") {
        return Ok(());
    }
    let last_id: Option<i64> = tx
        .query_row(
            "SELECT max(seq) FROM sqlite_sequence WHERE name='api_providers'",
            [],
            |row| row.get(0),
        )
        .map_err(err)?;
    tx.execute_batch(include_str!("../migrations/provider_formats.sql"))
        .map_err(err)?;
    if let Some(seq) = last_id {
        tx.execute(
            "UPDATE sqlite_sequence SET seq=max(seq, ?1) WHERE name='api_providers'",
            [seq],
        )
        .map_err(err)?;
    }
    Ok(())
}

fn ensure_btw_threads(tx: &Connection) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS btw_threads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            paper_id INTEGER NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
            source TEXT NOT NULL DEFAULT 'pdf',
            side TEXT NOT NULL DEFAULT 'original',
            page INTEGER,
            rects TEXT NOT NULL DEFAULT '[]',
            chat_msg_id INTEGER,
            quote TEXT NOT NULL DEFAULT '',
            context TEXT NOT NULL DEFAULT '',
            messages TEXT NOT NULL DEFAULT '[]',
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_btw_paper ON btw_threads(paper_id, id);",
    )
    .map_err(err)
}

fn migrate(conn: &mut Connection) -> Result<bool, String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let version: i64 = tx
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(err)?;
    if version == 2 {
        ensure_provider_formats(&tx)?;
        corpus::ensure_index(&tx).map_err(err)?;
        ensure_btw_threads(&tx)?;
        tx.commit().map_err(err)?;
        return Ok(false);
    }
    if version > 2 {
        return Err(format!("暂不支持数据库版本 {version}"));
    }
    tx.execute_batch(INIT_SQL).map_err(err)?;
    ensure_provider_formats(&tx)?;
    tx.execute_batch(include_str!("../migrations/002_compact_v2.sql"))
        .map_err(err)?;
    corpus::ensure_index(&tx).map_err(err)?;
    ensure_btw_threads(&tx)?;
    let mut had_rows = false;
    {
        let mut papers=tx.prepare("SELECT p.id,coalesce(p.full_text,''),n.content FROM papers p LEFT JOIN notes n ON p.id=n.paper_id").map_err(err)?;
        let mut old = tx
            .prepare("SELECT page_no,text FROM pages_v1 WHERE paper_id=? ORDER BY page_no")
            .map_err(err)?;
        let mut rows = papers.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            had_rows = true;
            let id = row.get(0).map_err(err)?;
            let full: String = row.get(1).map_err(err)?;
            let pages = old
                .query_map([id], |r| {
                    Ok(PaperPageInput {
                        page_no: r.get(0)?,
                        text: r.get(1)?,
                    })
                })
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            insert_pages(&tx, id, &pages, &full)?;
            search::metadata(&tx, id).map_err(err)?;
            if let Some(note) = row.get::<_, Option<String>>(2).map_err(err)? {
                search::note(&tx, id, &note).map_err(err)?;
            }
        }
    }
    tx.execute_batch(
        "DROP TABLE pages_v1; ALTER TABLE papers DROP COLUMN full_text; PRAGMA user_version=2;",
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(had_rows)
}

pub(super) fn compress(text: &str) -> Result<Vec<u8>, String> {
    crate::util::zstd_compress(text.as_bytes())
}
pub(super) fn unpack(data: &[u8]) -> rusqlite::Result<String> {
    let decode = || -> std::io::Result<String> {
        let bytes = crate::util::zstd_decompress(data)?;
        String::from_utf8(bytes)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    };
    decode().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, Box::new(e))
    })
}
fn join_pages<'a>(pages: impl Iterator<Item = (i64, &'a str)>) -> String {
    use std::fmt::Write;
    let mut value = String::new();
    for (no, text) in pages.filter(|(_, t)| !t.is_empty()) {
        if !value.is_empty() {
            value.push_str("\n\n");
        }
        let _ = write!(value, "[Page {no}]\n{text}");
    }
    value
}
pub(super) fn insert_pages(
    conn: &Connection,
    id: i64,
    items: &[PaperPageInput],
    full: &str,
) -> Result<(), String> {
    let mut stmt = conn
        .prepare_cached("INSERT INTO paper_pages(paper_id,page_no,text_zstd) VALUES (?,?,?)")
        .map_err(err)?;
    let mut add = |no: i64, text: &str| -> Result<(), String> {
        let row = stmt.insert(params![id, no, compress(text)?]).map_err(err)?;
        search::page(conn, row, text).map_err(err)
    };
    for p in items {
        add(p.page_no, &p.text)?;
    }
    // Page zero is reserved for legacy text that cannot be reconstructed from pages.
    if !full.is_empty() && full != join_pages(items.iter().map(|p| (p.page_no, p.text.as_str()))) {
        add(0, full)?;
    }
    Ok(())
}
pub(super) fn read_page(row: &rusqlite::Row<'_>) -> rusqlite::Result<PaperPage> {
    Ok(PaperPage {
        paper_id: row.get(0)?,
        page_no: row.get(1)?,
        text: unpack(row.get_ref(2)?.as_blob()?)?,
    })
}
pub(super) fn pages(conn: &Connection, id: i64, limit: i64) -> Result<Vec<PaperPage>, String> {
    let mut stmt=conn.prepare_cached("SELECT paper_id,page_no,text_zstd FROM paper_pages WHERE paper_id=? AND page_no>0 ORDER BY page_no LIMIT ?").map_err(err)?;
    let rows = stmt.query_map(params![id, limit], read_page).map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}
pub(super) fn full_text(conn: &Connection, id: i64) -> Result<String, String> {
    let extra = conn
        .query_row(
            "SELECT text_zstd FROM paper_pages WHERE paper_id=? AND page_no=0",
            [id],
            |r| unpack(r.get_ref(0)?.as_blob()?),
        )
        .optional()
        .map_err(err)?;
    if let Some(text) = extra {
        return Ok(text);
    }
    Ok(join_pages(
        pages(conn, id, -1)?
            .iter()
            .map(|p| (p.page_no, p.text.as_str())),
    ))
}
impl Database {
    // Check each old value inside the UPDATE so a slow lookup never overwrites edits.
    pub(crate) fn merge_metadata(
        &self,
        p: &PaperDetail,
        m: crate::metadata::Metadata,
    ) -> Result<bool, String> {
        let mut conn = self.conn.lock().map_err(err)?;
        let tx = conn.transaction().map_err(err)?;
        let authors = if m.authors.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&m.authors).map_err(err)?
        };
        let count = tx
            .execute(
                "UPDATE papers SET
            title=CASE WHEN title=?1 THEN coalesce(nullif(?2,''),title) ELSE title END,
            authors=CASE WHEN authors=?3 THEN coalesce(nullif(?4,''),authors) ELSE authors END,
            journal=CASE WHEN journal=?5 THEN coalesce(nullif(?6,''),journal) ELSE journal END,
            year=CASE WHEN year IS ?7 THEN coalesce(?8,year) ELSE year END,
            abstract=CASE WHEN abstract=?9 THEN coalesce(nullif(?10,''),abstract) ELSE abstract END
            WHERE id=?11 AND doi=?12 AND arxiv_id=?13",
                params![
                    p.title,
                    m.title,
                    p.authors,
                    authors,
                    p.journal,
                    m.journal,
                    p.year,
                    m.year,
                    p.abstract_text,
                    m.summary,
                    p.id,
                    p.doi,
                    p.arxiv_id
                ],
            )
            .map_err(err)?;
        if count > 0 {
            search::metadata(&tx, p.id).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(count > 0)
    }
}
impl Database {
    pub(crate) fn legacy_papers(&self) -> Result<Vec<(String, i64)>, String> {
        let c = self.reader()?;
        let mut stmt = c
            .prepare("SELECT file_hash,page_count FROM papers WHERE trans_status!='none'")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?;
        rows.collect::<Result<_, _>>().map_err(err)
    }
}
