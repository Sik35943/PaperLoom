//! FTS5 stores only token positions. Generate equivalent token sequences at
//! insertion and query time so backups also open in a stock SQLite client.
use super::*;
use rusqlite::{params_from_iter, types::Value};

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af | 0x3040..=0x30ff | 0xac00..=0xd7af)
}

pub(super) fn tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_mul(3));
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if cjk(c) {
            out.push(' ');
            out.push(c);
            out.push(' ');
            if let Some(&next) = chars.peek().filter(|&&v| cjk(v)) {
                out.push(c);
                out.push(next);
                out.push(' ');
            }
        } else if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

pub(super) fn terms(query: &str) -> impl Iterator<Item = String> + '_ {
    query.split_whitespace().filter_map(|part| {
        // A two-character Chinese term has its own exact posting list. Avoid
        // intersecting both single-character lists with the same bigram.
        if part.chars().count() == 2 && part.chars().all(cjk) {
            return Some(format!("\"{part}\""));
        }
        let raw = tokens(part);
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        let suffix = if s.ends_with(cjk) { "" } else { "*" };
        Some(format!("\"{s}\"{suffix}"))
    })
}

pub(super) fn metadata(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    let fields = conn
        .prepare_cached(
            "SELECT title,authors,journal,doi,arxiv_id,abstract FROM papers WHERE id=?",
        )?
        .query_row([id], |r| {
            (0..6)
                .map(|i| {
                    r.get::<_, Option<String>>(i)
                        .map(|s| tokens(&s.unwrap_or_default()))
                })
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
    conn.prepare_cached("INSERT OR REPLACE INTO papers_meta_fts(rowid,title,authors,journal,doi,arxiv_id,abstract,note_content) VALUES(?,?,?,?,?,?,?,NULL)")?
        .execute(params![id,fields[0],fields[1],fields[2],fields[3],fields[4],fields[5]])?;
    Ok(())
}

pub(super) fn note(conn: &Connection, id: i64, content: &str) -> rusqlite::Result<()> {
    conn.prepare_cached("INSERT OR REPLACE INTO papers_meta_fts(rowid,title,authors,journal,doi,arxiv_id,abstract,note_content) VALUES(?,NULL,NULL,NULL,NULL,NULL,NULL,?)")?
        .execute(params![-id,tokens(content)])?;
    Ok(())
}

pub(super) fn page(conn: &Connection, id: i64, text: &str) -> rusqlite::Result<()> {
    conn.prepare_cached("INSERT INTO paper_pages_fts(rowid,text) VALUES(?,?)")?
        .execute(params![id, tokens(text)])?;
    Ok(())
}

impl Database {
    fn filter_sql(filter: &PaperFilter, count: bool) -> Result<(String, Vec<Value>), String> {
        let mut args = Vec::<Value>::new();
        let mut sql = String::new();
        if let Some(folder @ 1..) = filter.folder_id {
            sql.push_str("WITH RECURSIVE sub(id) AS (SELECT ? UNION SELECT f.id FROM folders f JOIN sub s ON f.parent_id=s.id) ");
            args.push(folder.into());
        }
        let ranked = filter.limit.is_some()
            && filter
                .query
                .as_deref()
                .is_some_and(|q| !q.trim().is_empty());
        if count {
            sql.push_str("SELECT count(*) FROM papers");
        } else {
            sql.push_str("SELECT p.id,p.file_hash,p.folder_id,p.title,p.authors,p.journal,p.year,p.doi,p.arxiv_id,p.abstract,p.page_count,p.last_page,p.read_status,p.is_pinned,p.trans_status,p.trans_progress,p.trans_error,p.created_at,group_concat(t.tag_id ORDER BY t.tag_id) FROM (SELECT id FROM papers");
        }
        // Read the narrow covering index in display order for the initial page.
        // SQLite can stop as soon as LIMIT good ids have been seen.
        if ranked && !count {
            sql.push_str(" INDEXED BY idx_papers_list");
        }
        sql.push_str(" WHERE 1");
        match filter.folder_id {
            Some(-1) => sql.push_str(" AND folder_id IS NULL"),
            Some(1..) => sql.push_str(" AND folder_id IN sub"),
            _ => {}
        }
        if let Some(tag) = filter.tag_id {
            sql.push_str(" AND id IN (SELECT paper_id FROM paper_tags WHERE tag_id=?)");
            args.push(tag.into());
        }
        for &tag in &filter.tag_ids {
            sql.push_str(" AND id IN (SELECT paper_id FROM paper_tags WHERE tag_id=?)");
            args.push(tag.into());
        }
        if let Some(status) = filter.read_status.clone().filter(|s| !s.is_empty()) {
            sql.push_str(" AND read_status=?");
            args.push(status.into());
        }
        if filter.pinned_only == Some(true) {
            sql.push_str(" AND is_pinned=1");
        }
        if let Some(query) = filter.query.as_deref().filter(|q| !q.trim().is_empty()) {
            // Intersect paper IDs, not page IDs. A title and a word on page 15
            // or words on two different pages can satisfy the same query.
            let start = args.len();
            for term in terms(query) {
                if args.len() - start >= 128 {
                    return Err("搜索词数量不能超过 64 个".into());
                }
                sql.push_str(" AND id IN (SELECT abs(rowid) FROM papers_meta_fts WHERE papers_meta_fts MATCH ? UNION ALL SELECT pp.paper_id FROM paper_pages_fts JOIN paper_pages pp ON pp.id=paper_pages_fts.rowid WHERE paper_pages_fts MATCH ?)");
                args.extend([Value::Text(term.clone()), Value::Text(term)]);
            }
            if args.len() == start {
                sql.push_str(" AND 0");
            }
        }
        if count {
            return Ok((sql, args));
        }
        sql.push_str(" ORDER BY is_pinned DESC,created_at DESC,id DESC LIMIT ? OFFSET ?) hit JOIN papers p ON p.id=hit.id LEFT JOIN paper_tags t ON p.id=t.paper_id GROUP BY p.id ORDER BY p.is_pinned DESC,p.created_at DESC,p.id DESC");
        args.push(filter.limit.map(i64::from).unwrap_or(-1).into());
        args.push(i64::from(filter.offset.unwrap_or_default()).into());
        Ok((sql, args))
    }
    pub fn count_papers(&self, filter: &PaperFilter) -> Result<usize, String> {
        let conn = self.reader()?;
        let (sql, args) = Self::filter_sql(filter, true)?;
        let mut stmt = conn.prepare_cached(&sql).map_err(err)?;
        stmt.query_row(params_from_iter(args), |r| r.get(0))
            .map_err(err)
    }
    /// Returns `(total_papers, uncategorized_papers, direct_counts_by_folder_id)`.
    pub fn folder_counts(&self) -> Result<(usize, usize, HashMap<i64, usize>), String> {
        let conn = self.reader()?;
        let mut stmt = conn
            .prepare_cached("SELECT folder_id, count(*) FROM papers GROUP BY folder_id")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, usize>(1)?))
            })
            .map_err(err)?;
        let mut total = 0usize;
        let mut uncategorized = 0usize;
        let mut by_folder = HashMap::new();
        for row in rows {
            let (folder_id, count) = row.map_err(err)?;
            total += count;
            match folder_id {
                Some(id) => {
                    by_folder.insert(id, count);
                }
                None => uncategorized += count,
            }
        }
        Ok((total, uncategorized, by_folder))
    }
    pub fn list_papers(&self, filter: PaperFilter) -> Result<Vec<PaperListItem>, String> {
        let conn = self.reader()?;
        let (sql, args) = Self::filter_sql(&filter, false)?;
        let mut stmt = conn.prepare_cached(&sql).map_err(err)?;
        let rows = stmt
            .query_map(params_from_iter(args), |r| {
                let mut item = Self::paper_row(r)?;
                item.tag_ids = r
                    .get::<_, Option<String>>(18)?
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|s| s.parse().ok())
                    .collect();
                Ok(item)
            })
            .map_err(err)?;
        rows.collect::<Result<_, _>>().map_err(err)
    }

    pub fn search_paper_pages(
        &self,
        paper_id: i64,
        query: &str,
        limit: usize,
    ) -> Result<Vec<PaperPage>, String> {
        let conn = self.reader()?;
        let expr = terms(query).take(16).collect::<Vec<_>>().join(" OR ");
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut hits = Vec::new();
        if !expr.is_empty() {
            let mut stmt=conn.prepare_cached("SELECT paper_id,page_no,text_zstd FROM paper_pages WHERE id IN (
                SELECT pp.id FROM paper_pages_fts JOIN paper_pages pp ON pp.id=paper_pages_fts.rowid
                WHERE paper_pages_fts MATCH ?1 AND pp.paper_id=?2 AND pp.page_no>0 ORDER BY rank LIMIT ?3) ORDER BY page_no").map_err(err)?;
            hits = stmt
                .query_map(params![expr, paper_id, limit_i64], read_page)
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
        }
        if hits.len() < limit {
            let extra = pages(&conn, paper_id, limit_i64)?;
            for p in extra {
                if hits.len() >= limit {
                    break;
                }
                if !hits.iter().any(|h| h.page_no == p.page_no) {
                    hits.push(p);
                }
            }
            hits.sort_by_key(|p| p.page_no);
        }
        Ok(hits)
    }
}
