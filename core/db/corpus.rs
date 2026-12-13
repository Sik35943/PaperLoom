//! Corpus results use the same word prefixes and CJK postings as library search.
use super::*;
use rusqlite::{params_from_iter, types::Value};
use std::io::Write;

// This derived index can be installed transactionally on existing v2 libraries.
// Titles are searched through papers_meta_fts to track renames and deletions.
pub(super) fn ensure_index(conn: &Connection) -> rusqlite::Result<()> {
    if conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='corpus_fts')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE VIRTUAL TABLE corpus_fts USING fts5(
            source, translation, context, content='', contentless_delete=1,
            tokenize='unicode61', prefix='2 3'
        );
        CREATE TRIGGER corpus_cleanup AFTER DELETE ON corpus BEGIN
            DELETE FROM corpus_fts WHERE rowid=old.id;
        END;
        CREATE INDEX idx_corpus_paper ON corpus(paper_id);
        CREATE INDEX idx_corpus_created ON corpus(created_at DESC, id DESC);",
    )?;
    let mut rows = conn.prepare(
        "SELECT id, source_text, translation, coalesce(context_sentence,'') FROM corpus",
    )?;
    let mut items = rows.query([])?;
    while let Some(r) = items.next()? {
        index(
            conn,
            r.get(0)?,
            r.get_ref(1)?.as_str()?,
            r.get_ref(2)?.as_str()?,
            r.get_ref(3)?.as_str()?,
        )?;
    }
    Ok(())
}
fn index(
    conn: &Connection,
    id: i64,
    source: &str,
    translation: &str,
    context: &str,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "INSERT INTO corpus_fts(rowid,source,translation,context) VALUES(?,?,?,?)",
    )?
    .execute(params![
        id,
        search::tokens(source),
        search::tokens(translation),
        search::tokens(context)
    ])?;
    Ok(())
}

const COLUMNS: &str = "SELECT c.id,c.type,c.source_text,coalesce(c.phonetic,''),c.translation,
    coalesce(c.context_sentence,''),c.paper_id,p.title,c.page,c.created_at
    FROM corpus c LEFT JOIN papers p ON p.id=c.paper_id";
fn read_entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<CorpusEntry> {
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
}
fn statement(kind: Option<&str>, query: &str, count: bool) -> Result<(String, Vec<Value>), String> {
    let mut sql = String::from(if count {
        "SELECT count(*) FROM corpus c"
    } else {
        COLUMNS
    });
    sql.push_str(" WHERE 1");
    let mut args = Vec::new();
    if let Some(k) = kind.filter(|v| !v.is_empty()) {
        sql.push_str(" AND c.type=?");
        args.push(Value::Text(k.to_owned()));
    }
    if !query.trim().is_empty() {
        let start = args.len();
        for term in search::terms(query) {
            if args.len() - start >= 128 {
                return Err("搜索词数量不能超过 64 个".into());
            }
            sql.push_str(
                " AND c.id IN (
                SELECT rowid FROM corpus_fts WHERE corpus_fts MATCH ?
                UNION ALL SELECT id FROM corpus WHERE paper_id IN (
                    SELECT rowid FROM papers_meta_fts WHERE title MATCH ?
                )
            )",
            );
            args.extend([Value::Text(term.clone()), Value::Text(term)]);
        }
        if args.len() == start {
            sql.push_str(" AND 0");
        }
    }
    if !count {
        sql.push_str(" ORDER BY c.created_at DESC,c.id DESC");
    }
    Ok((sql, args))
}
impl Database {
    pub fn count_corpus(&self, kind: Option<&str>, query: &str) -> Result<usize, String> {
        let (sql, args) = statement(kind, query, true)?;
        let conn = self.reader()?;
        let mut stmt = conn.prepare_cached(&sql).map_err(err)?;
        stmt.query_row(params_from_iter(args), |r| r.get(0))
            .map_err(err)
    }
    pub fn list_corpus(
        &self,
        kind: Option<String>,
        query: Option<String>,
    ) -> Result<Vec<CorpusEntry>, String> {
        self.corpus_page(
            kind.as_deref(),
            query.as_deref().unwrap_or_default(),
            0,
            usize::MAX,
        )
    }
    pub fn corpus_page(
        &self,
        kind: Option<&str>,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<CorpusEntry>, String> {
        let (mut sql, mut args) = statement(kind, query, false)?;
        sql.push_str(" LIMIT ? OFFSET ?");
        args.extend([
            Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)),
            Value::Integer(i64::try_from(offset).unwrap_or(i64::MAX)),
        ]);
        let conn = self.reader()?;
        let mut stmt = conn.prepare_cached(&sql).map_err(err)?;
        let items = stmt
            .query_map(params_from_iter(args), read_entry)
            .map_err(err)?;
        items.collect::<Result<Vec<_>, _>>().map_err(err)
    }
    pub fn export_corpus(
        &self,
        kind: Option<&str>,
        query: &str,
        dest: &Path,
    ) -> Result<(), String> {
        let (sql, args) = statement(kind, query, false)?;
        let conn = self.reader()?;
        let mut stmt = conn.prepare_cached(&sql).map_err(err)?;
        let rows = stmt
            .query_map(params_from_iter(args), read_entry)
            .map_err(err)?;
        let mut file = tempfile::NamedTempFile::new_in(dest.parent().unwrap_or(Path::new(".")))
            .map_err(err)?;
        {
            let mut output = std::io::BufWriter::new(&mut file);
            writeln!(output, "# PaperLoom 语料库").map_err(err)?;
            for item in rows {
                let c = item.map_err(err)?;
                writeln!(
                    output,
                    "\n- **{}** {}\n  - {}",
                    c.source_text, c.phonetic, c.translation
                )
                .map_err(err)?;
                if let Some(title) = c.paper_title {
                    writeln!(output, "  - {} P.{}", title, c.page.unwrap_or(1)).map_err(err)?;
                }
            }
            output.flush().map_err(err)?;
        }
        file.persist(dest).map_err(err)?;
        Ok(())
    }
    pub fn add_corpus_entry(&self, input: AddCorpusInput) -> Result<CorpusEntry, String> {
        let mut conn = self.conn.lock().map_err(err)?;
        let tx = conn.transaction().map_err(err)?;
        tx.execute(
            "INSERT INTO corpus (type, source_text, phonetic, translation, context_sentence, paper_id, page)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![input.kind, input.source_text.trim(), input.phonetic.trim(), input.translation.trim(), input.context_sentence.trim(), input.paper_id, input.page],
        ).map_err(err)?;
        let id = tx.last_insert_rowid();
        index(
            &tx,
            id,
            &input.source_text,
            &input.translation,
            &input.context_sentence,
        )
        .map_err(err)?;
        let row = tx
            .query_row(&format!("{COLUMNS} WHERE c.id=?"), [id], read_entry)
            .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(row)
    }
    pub fn delete_corpus_entry(&self, id: i64) -> Result<(), String> {
        self.conn
            .lock()
            .map_err(err)?
            .execute("DELETE FROM corpus WHERE id=?", [id])
            .map_err(err)?;
        Ok(())
    }
}
