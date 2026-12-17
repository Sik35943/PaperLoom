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
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let all_pages = pages(&conn, paper_id, -1)?;
        let total = all_pages.iter().map(|p| p.page_no).max().unwrap_or(0);
        let mut hits = Vec::new();
        for pg in extract_explicit_pages(query, total) {
            if hits.len() >= limit {
                break;
            }
            if let Some(found) = all_pages.iter().find(|p| p.page_no == pg) {
                hits.push(found.clone());
            }
        }
        let expr = qa_fts_terms(query).join(" OR ");
        if !expr.is_empty() && hits.len() < limit {
            let mut stmt=conn.prepare_cached("SELECT paper_id,page_no,text_zstd FROM paper_pages WHERE id IN (
                SELECT pp.id FROM paper_pages_fts JOIN paper_pages pp ON pp.id=paper_pages_fts.rowid
                WHERE paper_pages_fts MATCH ?1 AND pp.paper_id=?2 AND pp.page_no>0 ORDER BY rank LIMIT ?3) ORDER BY page_no").map_err(err)?;
            let matched = stmt
                .query_map(params![expr, paper_id, limit_i64], read_page)
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            for p in matched {
                if hits.len() >= limit {
                    break;
                }
                if !hits.iter().any(|h| h.page_no == p.page_no) {
                    hits.push(p);
                }
            }
        }
        if hits.len() < limit {
            for p in all_pages {
                if hits.len() >= limit {
                    break;
                }
                if !hits.iter().any(|h| h.page_no == p.page_no) {
                    hits.push(p);
                }
            }
        }
        hits.sort_by_key(|p| p.page_no);
        Ok(hits)
    }

    /// Build complete full-paper context across every page without page or character caps.
    pub fn build_full_paper_context(
        &self,
        paper_id: i64,
        current_page: Option<i64>,
    ) -> Result<String, String> {
        let conn = self.reader()?;
        let all = pages(&conn, paper_id, -1)?;
        if all.is_empty() {
            return Ok(String::new());
        }
        let total = all.len();
        let max_page = all.iter().map(|p| p.page_no).max().unwrap_or(total as i64);
        let cur_hint = current_page
            .filter(|&p| p >= 1 && p <= max_page)
            .map(|p| format!("；用户当前正在阅读第 {p} 页"))
            .unwrap_or_default();
        let mut out = format!("【全文共 {total} 页（已提供完整全文）{cur_hint}】\n");
        for p in &all {
            out.push_str(&format!("[Page {}]\n{}\n", p.page_no, p.text));
        }
        Ok(out)
    }
}

fn arabic_to_zh_num(n: u32) -> Option<&'static str> {
    match n {
        1 => Some("一"),
        2 => Some("二"),
        3 => Some("三"),
        4 => Some("四"),
        5 => Some("五"),
        6 => Some("六"),
        7 => Some("七"),
        8 => Some("八"),
        9 => Some("九"),
        10 => Some("十"),
        11 => Some("十一"),
        12 => Some("十二"),
        13 => Some("十三"),
        14 => Some("十四"),
        15 => Some("十五"),
        16 => Some("十六"),
        17 => Some("十七"),
        18 => Some("十八"),
        19 => Some("十九"),
        20 => Some("二十"),
        _ => None,
    }
}

fn parse_zh_num(s: &str) -> Option<i64> {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() || chars.len() > 3 {
        return None;
    }
    let digit = |c: char| -> Option<i64> {
        match c {
            '零' | '〇' => Some(0),
            '一' => Some(1),
            '二' | '两' => Some(2),
            '三' => Some(3),
            '四' => Some(4),
            '五' => Some(5),
            '六' => Some(6),
            '七' => Some(7),
            '八' => Some(8),
            '九' => Some(9),
            _ => None,
        }
    };
    if chars == ['十'] {
        return Some(10);
    }
    if chars.len() == 1 {
        return digit(chars[0]);
    }
    if chars.len() == 2 && chars[0] == '十' {
        return digit(chars[1]).map(|d| 10 + d);
    }
    if chars.len() == 2 && chars[1] == '十' {
        return digit(chars[0]).map(|d| d * 10);
    }
    if chars.len() == 3 && chars[1] == '十' {
        return Some(digit(chars[0])? * 10 + digit(chars[2])?);
    }
    None
}

fn is_cjk_stopword(s: &str) -> bool {
    matches!(
        s,
        "的" | "了" | "吗" | "呢" | "啊" | "吧" | "哦" | "是" | "在" | "有" | "和" | "与"
            | "对" | "把" | "被" | "让" | "给" | "将" | "这" | "那" | "它" | "他" | "她"
            | "我" | "你" | "请" | "帮" | "问" | "讲" | "说" | "看" | "做" | "用"
            | "讲讲" | "说说" | "聊聊" | "看看" | "帮我" | "请问" | "一下" | "什么"
            | "怎么" | "如何" | "为何" | "为什" | "介绍" | "解释" | "说明" | "总结"
            | "概括" | "分析" | "详细" | "具体" | "可以" | "能否" | "这篇"
            | "这个" | "那个" | "这些" | "那些" | "里面" | "内容" | "部分" | "问题"
    )
}

fn is_ascii_stopword(s: &str) -> bool {
    matches!(
        s,
        "the" | "and" | "for" | "that" | "this" | "with" | "from" | "what" | "how" | "why"
            | "are" | "was" | "were" | "have" | "has" | "about" | "into" | "does" | "did"
            | "can" | "could" | "would" | "should" | "tell" | "explain" | "please" | "paper"
            | "page" | "pages" | "section"
    )
}

/// Extract natural-language FTS5 OR terms (CJK bigrams, ASCII words, and Arabic<->Chinese
/// numeral variants) so full Chinese/English questions rank relevant pages instead of
/// failing exact-phrase matching and falling back to page 1.
fn qa_fts_terms(query: &str) -> Vec<String> {
    let chars: Vec<char> = query.chars().collect();
    let mut terms = Vec::<String>::new();
    let mut fallback = Vec::<String>::new();
    let push_unique = |dst: &mut Vec<String>, item: String| {
        if !dst.contains(&item) {
            dst.push(item);
        }
    };

    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if cjk(c) {
            let start = i;
            while i < chars.len() && cjk(chars[i]) {
                i += 1;
            }
            let run = &chars[start..i];
            if run.len() == 1 {
                let s: String = run.iter().collect();
                push_unique(&mut fallback, format!("\"{s}\""));
                if !is_cjk_stopword(&s) {
                    push_unique(&mut terms, format!("\"{s}\""));
                }
                if let Some(num) = parse_zh_num(&s) {
                    push_unique(&mut terms, format!("\"{num}\""));
                }
            } else {
                // Emit 2-char CJK bigrams to match tokens() index entries.
                for w in run.windows(2) {
                    let bg: String = w.iter().collect();
                    push_unique(&mut fallback, format!("\"{bg}\""));
                    if !is_cjk_stopword(&bg) {
                        push_unique(&mut terms, format!("\"{bg}\""));
                    }
                }
                // Trailing Chinese numeral (e.g. "论文二") -> also emit Arabic digit "2".
                if let Some(&last) = run.last() {
                    if let Some(num) = parse_zh_num(&last.to_string()) {
                        push_unique(&mut terms, format!("\"{num}\""));
                    }
                }
            }
            // CJK immediately followed by Arabic digits (e.g. "论文2") -> emit Chinese numeral
            // and adjacent CJK+numeral bigram (e.g. "文二") so "论文2" matches "论文二".
            if i < chars.len() && chars[i].is_ascii_digit() {
                let d_start = i;
                let mut d_end = i;
                while d_end < chars.len() && chars[d_end].is_ascii_digit() {
                    d_end += 1;
                }
                let num_str: String = chars[d_start..d_end].iter().collect();
                if let Ok(n) = num_str.parse::<u32>() {
                    if let Some(zh) = arabic_to_zh_num(n) {
                        push_unique(&mut terms, format!("\"{zh}\""));
                        if let (Some(&prev_c), Some(first_zh)) = (run.last(), zh.chars().next()) {
                            let cross = format!("{prev_c}{first_zh}");
                            if !is_cjk_stopword(&cross) {
                                push_unique(&mut terms, format!("\"{cross}\""));
                            }
                        }
                    }
                }
            }
        } else if c.is_ascii_alphanumeric() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let lower = word.to_ascii_lowercase();
            let is_digits = lower.bytes().all(|b| b.is_ascii_digit());
            if is_digits {
                push_unique(&mut fallback, format!("\"{lower}\""));
                push_unique(&mut terms, format!("\"{lower}\""));
                if let Ok(n) = lower.parse::<u32>() {
                    if let Some(zh) = arabic_to_zh_num(n) {
                        push_unique(&mut terms, format!("\"{zh}\""));
                    }
                }
            } else if lower.len() >= 2 {
                push_unique(&mut fallback, format!("\"{lower}\"*"));
                if !is_ascii_stopword(&lower) {
                    push_unique(&mut terms, format!("\"{lower}\"*"));
                }
            }
        } else {
            i += 1;
        }
    }

    if terms.is_empty() {
        fallback.truncate(24);
        fallback
    } else {
        terms.truncate(24);
        terms
    }
}

/// Extract explicitly mentioned 1-based page numbers from questions such as
/// "第8页", "第8-12页", "第八页", "P.8", or "page 8-10".
fn extract_explicit_pages(query: &str, max_page: i64) -> Vec<i64> {
    if max_page <= 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut push_range = |a: i64, b: i64| {
        let lo = a.min(b).clamp(1, max_page);
        let hi = a.max(b).clamp(1, max_page).min(lo + 11);
        for p in lo..=hi {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    };

    let chars: Vec<char> = query.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        // Pattern 1: 第 <num|zh_num> [(-|~|到|至) <num>] 页
        if chars[i] == '第' {
            let mut j = i + 1;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            let num_start = j;
            while j < n && chars[j].is_ascii_digit() {
                j += 1;
            }
            let first = if j > num_start {
                chars[num_start..j]
                    .iter()
                    .collect::<String>()
                    .parse::<i64>()
                    .ok()
            } else {
                let z_start = j;
                while j < n
                    && matches!(
                        chars[j],
                        '零' | '〇'
                            | '一'
                            | '二'
                            | '两'
                            | '三'
                            | '四'
                            | '五'
                            | '六'
                            | '七'
                            | '八'
                            | '九'
                            | '十'
                    )
                {
                    j += 1;
                }
                if j > z_start {
                    let zs: String = chars[z_start..j].iter().collect();
                    parse_zh_num(&zs)
                } else {
                    None
                }
            };
            if let Some(a) = first {
                while j < n && chars[j].is_whitespace() {
                    j += 1;
                }
                let mut b = a;
                if j < n && matches!(chars[j], '-' | '~' | '—' | '–' | '到' | '至') {
                    j += 1;
                    while j < n && chars[j].is_whitespace() {
                        j += 1;
                    }
                    let b_start = j;
                    while j < n && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > b_start {
                        if let Ok(parsed_b) =
                            chars[b_start..j].iter().collect::<String>().parse::<i64>()
                        {
                            b = parsed_b;
                        }
                    }
                    while j < n && chars[j].is_whitespace() {
                        j += 1;
                    }
                }
                if j < n && chars[j] == '页' {
                    push_range(a, b);
                    i = j + 1;
                    continue;
                }
            }
        }
        // Pattern 2: P.8 / p8 / page 8 / pages 8-10
        if (chars[i] == 'p' || chars[i] == 'P')
            && (i == 0 || !chars[i - 1].is_ascii_alphanumeric())
        {
            let rest: String = chars[i..n.min(i + 8)].iter().collect();
            let rest_lower = rest.to_ascii_lowercase();
            let advance = if rest_lower.starts_with("pages") {
                Some(5)
            } else if rest_lower.starts_with("page") {
                Some(4)
            } else if rest_lower.starts_with("p.") {
                Some(2)
            } else if i + 1 < n && chars[i + 1].is_ascii_digit() {
                Some(1)
            } else {
                None
            };
            if let Some(adv) = advance {
                let mut j = i + adv;
                while j < n && (chars[j].is_whitespace() || chars[j] == '.') {
                    j += 1;
                }
                let a_start = j;
                while j < n && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j > a_start {
                    if let Ok(a) = chars[a_start..j].iter().collect::<String>().parse::<i64>() {
                        let mut b = a;
                        let mut k = j;
                        while k < n && chars[k].is_whitespace() {
                            k += 1;
                        }
                        if k < n && matches!(chars[k], '-' | '~' | '—' | '–') {
                            k += 1;
                            while k < n && chars[k].is_whitespace() {
                                k += 1;
                            }
                            let b_start = k;
                            while k < n && chars[k].is_ascii_digit() {
                                k += 1;
                            }
                            if k > b_start {
                                if let Ok(parsed_b) =
                                    chars[b_start..k].iter().collect::<String>().parse::<i64>()
                                {
                                    b = parsed_b;
                                    j = k;
                                }
                            }
                        }
                        push_range(a, b);
                        i = j;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}
