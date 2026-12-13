//! Precise bilingual sentence, clause, and word/phrase alignment between an original
//! English paragraph and its translated Chinese overlay. Runs locally in sub-millisecond
//! time for real-time drag highlighting, with optional hint-based word-level refinement.
use super::client::Glossary;
use super::delta::Delta;
use crate::pdf::{Page, Rect};
use std::collections::HashSet;
use std::ops::Range;

#[derive(Debug, Clone)]
pub struct AlignOutput {
    pub range: Range<usize>,
    /// True when matched at word/phrase precision (exact token, glossary, or translation hint)
    /// or when the user selected a full sentence/multi-sentence span that does not need remote refinement.
    pub refined: bool,
}

fn trim_range(s: &str, mut r: Range<usize>) -> Option<Range<usize>> {
    while r.start < r.end {
        let ch = s[r.start..r.end].chars().next()?;
        if ch.is_whitespace() {
            r.start += ch.len_utf8();
        } else {
            break;
        }
    }
    while r.end > r.start {
        let ch = s[r.start..r.end].chars().next_back()?;
        if ch.is_whitespace() {
            r.end -= ch.len_utf8();
        } else {
            break;
        }
    }
    (r.start < r.end).then_some(r)
}

fn is_en_abbrev(word: &str) -> bool {
    if word.len() == 1 && word.as_bytes()[0].is_ascii_alphabetic() {
        return true;
    }
    matches!(
        word.to_ascii_lowercase().as_str(),
        "fig"
            | "figs"
            | "eq"
            | "eqs"
            | "ref"
            | "refs"
            | "sec"
            | "secs"
            | "tab"
            | "tabs"
            | "vol"
            | "no"
            | "nos"
            | "dr"
            | "prof"
            | "mr"
            | "ms"
            | "mrs"
            | "st"
            | "vs"
            | "al"
            | "eg"
            | "ie"
            | "etc"
            | "approx"
            | "ca"
            | "cf"
            | "dept"
            | "univ"
            | "inc"
            | "ltd"
            | "jan"
            | "feb"
            | "mar"
            | "apr"
            | "jun"
            | "jul"
            | "aug"
            | "sep"
            | "sept"
            | "oct"
            | "nov"
            | "dec"
            | "ch"
            | "pp"
            | "p"
            | "art"
            | "est"
            | "min"
            | "max"
    )
}

fn prev_ascii_word(s: &str, pos: usize) -> &str {
    let bytes = s.as_bytes();
    let mut start = pos;
    while start > 0 && bytes[start - 1].is_ascii_alphabetic() {
        start -= 1;
    }
    &s[start..pos]
}

fn is_decimal_dot(s: &str, pos: usize) -> bool {
    let before = s[..pos].chars().next_back();
    let after = s[pos + 1..].chars().next();
    before.is_some_and(|c| c.is_ascii_digit()) && after.is_some_and(|c| c.is_ascii_digit())
}

/// Split an English paragraph into sentence byte ranges, respecting academic abbreviations
/// (`Fig. 3`, `et al.`, `Eq. (1)`, `e.g.`, decimals `3.14`).
pub fn split_en_sentences(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '\n' {
            if let Some(r) = trim_range(text, start..i) {
                out.push(r);
            }
            start = i + 1;
            continue;
        }
        if !matches!(ch, '.' | '?' | '!') {
            continue;
        }
        if ch == '.' {
            if is_decimal_dot(text, i) {
                continue;
            }
            let prev = prev_ascii_word(text, i);
            if !prev.is_empty() && is_en_abbrev(prev) {
                continue;
            }
            // Handle "e.g." / "i.e." where the second dot follows a single letter after a dot
            if i >= 2 && text.as_bytes()[i - 2] == b'.' {
                continue;
            }
        }
        // Consume any immediately following closing quotes/parens (e.g. "(Fig. 3).")
        let mut end = i + ch.len_utf8();
        while let Some(&(ni, nch)) = chars.peek() {
            if matches!(nch, ')' | ']' | '"' | '\'' | '\u{201d}' | '\u{2019}') {
                end = ni + nch.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let rest = &text[end..];
        let boundary = if rest.is_empty() {
            true
        } else if let Some(first_ws) = rest.chars().next() {
            if first_ws.is_whitespace() {
                let next_sig = rest
                    .trim_start()
                    .chars()
                    .find(|c| !matches!(c, '(' | '[' | '"' | '\'' | '\u{201c}' | '\u{2018}'));
                // Don't split before a lowercase continuation after a period
                ch != '.' || next_sig.is_none_or(|c| !c.is_ascii_lowercase())
            } else {
                false
            }
        } else {
            false
        };
        if boundary {
            if let Some(r) = trim_range(text, start..end) {
                out.push(r);
            }
            start = end;
        }
    }
    if let Some(r) = trim_range(text, start..text.len()) {
        out.push(r);
    }
    if out.is_empty() {
        if let Some(r) = trim_range(text, 0..text.len()) {
            out.push(r);
        }
    }
    out
}

/// Split a Chinese paragraph into sentence byte ranges without breaking embedded English
/// references like `Fig. 3` or decimals like `3.14`.
pub fn split_zh_sentences(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '\n' {
            if let Some(r) = trim_range(text, start..i) {
                out.push(r);
            }
            start = i + 1;
            continue;
        }
        let is_end = match ch {
            '。' | '！' | '？' | '!' | '?' => true,
            '.' => {
                if is_decimal_dot(text, i) {
                    false
                } else {
                    let prev = prev_ascii_word(text, i);
                    let next = text[i + 1..].chars().next();
                    // Only treat ASCII '.' as sentence break in Chinese text if not an abbreviation
                    // and not followed directly by an ASCII letter/digit without whitespace.
                    (prev.is_empty() || !is_en_abbrev(prev))
                        && next.is_none_or(|c| c.is_whitespace() || is_cjk(c))
                }
            }
            _ => false,
        };
        if !is_end {
            continue;
        }
        let mut end = i + ch.len_utf8();
        while let Some(&(ni, nch)) = chars.peek() {
            if matches!(
                nch,
                '”' | '’' | '）' | '】' | '」' | '』' | '》' | ')' | ']' | '"' | '\''
            ) {
                end = ni + nch.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        if let Some(r) = trim_range(text, start..end) {
            out.push(r);
        }
        start = end;
    }
    if let Some(r) = trim_range(text, start..text.len()) {
        out.push(r);
    }
    if out.is_empty() {
        if let Some(r) = trim_range(text, 0..text.len()) {
            out.push(r);
        }
    }
    out
}

/// Find the Chinese sentence range containing `byte_offset` (used for single-click on translated text).
pub fn sentence_at_zh_offset(zh: &str, byte_offset: usize) -> Option<Range<usize>> {
    let sents = split_zh_sentences(zh);
    sents
        .iter()
        .find(|r| byte_offset >= r.start && byte_offset <= r.end)
        .or_else(|| {
            sents.iter().min_by_key(|r| {
                if byte_offset < r.start {
                    r.start - byte_offset
                } else {
                    byte_offset.saturating_sub(r.end)
                }
            })
        })
        .cloned()
}

fn split_clauses(text: &str, base: Range<usize>, chinese: bool) -> Vec<Range<usize>> {
    let slice = &text[base.clone()];
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut paren_depth = 0usize;
    for (i, ch) in slice.char_indices() {
        match ch {
            '(' | '（' | '[' | '【' => paren_depth += 1,
            ')' | '）' | ']' | '】' => paren_depth = paren_depth.saturating_sub(1),
            ',' | ';' | ':' | '，' | '；' | '：' | '—' | '–' if paren_depth == 0 => {
                // Skip thousand separators like 1,000 or time/ratio 1:2
                if !chinese
                    && matches!(ch, ',' | ':')
                    && slice[..i]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_digit())
                    && slice[i + ch.len_utf8()..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())
                {
                    continue;
                }
                let end = i + ch.len_utf8();
                if let Some(r) = trim_range(text, base.start + start..base.start + end) {
                    out.push(r);
                }
                start = end;
            }
            _ => {}
        }
    }
    if let Some(r) = trim_range(text, base.start + start..base.end) {
        out.push(r);
    }
    if out.is_empty() {
        out.push(base);
    }
    out
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{3000}'..='\u{303f}')
}

fn is_en_stop(w: &str) -> bool {
    matches!(
        w,
        "a" | "an"
            | "the"
            | "of"
            | "in"
            | "to"
            | "for"
            | "on"
            | "at"
            | "by"
            | "with"
            | "from"
            | "as"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "it"
            | "its"
            | "this"
            | "that"
            | "these"
            | "those"
            | "and"
            | "or"
            | "but"
            | "not"
            | "no"
            | "if"
            | "into"
            | "onto"
            | "than"
            | "then"
            | "can"
            | "may"
            | "will"
            | "would"
            | "should"
            | "could"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "order"
            | "such"
            | "so"
            | "also"
            | "very"
            | "more"
    )
}

fn extract_anchors(s: &str, glossary: Option<&Glossary>) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut tok = String::new();
    let flush = |tok: &mut String, set: &mut HashSet<String>| {
        if tok.is_empty() {
            return;
        }
        let has_digit = tok.bytes().any(|b| b.is_ascii_digit());
        let lower = tok.to_ascii_lowercase();
        if has_digit || (lower.len() >= 2 && !is_en_stop(&lower)) {
            set.insert(lower);
        }
        tok.clear();
    };
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            tok.push(ch);
        } else if ch == '.' && !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_digit()) {
            tok.push(ch);
        } else {
            flush(&mut tok, &mut set);
        }
    }
    flush(&mut tok, &mut set);
    if let Some(g) = glossary {
        let lower_s = s.to_ascii_lowercase();
        for (idx, entry) in g.entries().iter().enumerate() {
            let term = entry.term.trim();
            let zh = entry.translation.trim();
            if (!term.is_empty() && lower_s.contains(&term.to_ascii_lowercase()))
                || (!zh.is_empty() && s.contains(zh))
            {
                set.insert(format!("#g{idx}"));
            }
        }
    }
    set
}

fn text_weight(s: &str, chinese: bool) -> f32 {
    if !chinese {
        return s.chars().filter(|c| !c.is_whitespace()).count().max(1) as f32;
    }
    let mut w = 0f32;
    for ch in s.chars() {
        if ch.is_whitespace() {
            continue;
        }
        w += if ch.is_ascii() { 0.35 } else { 1.0 };
    }
    w.max(1.0)
}

/// Monotonic DP segment aligner supporting 1-1, 1-2, 2-1 beads with normalized length-ratio
/// matching, position affinity, and shared anchor token bonuses (numbers, acronyms, glossary).
fn align_segments(
    en: &str,
    zh: &str,
    en_segs: &[Range<usize>],
    zh_segs: &[Range<usize>],
    glossary: Option<&Glossary>,
) -> Vec<(Range<usize>, Range<usize>)> {
    let n = en_segs.len();
    let m = zh_segs.len();
    if n == 0 || m == 0 {
        return Vec::new();
    }
    if n == 1 && m == 1 {
        return vec![(en_segs[0].clone(), zh_segs[0].clone())];
    }

    let en_w: Vec<f32> = en_segs
        .iter()
        .map(|r| text_weight(&en[r.clone()], false))
        .collect();
    let zh_w: Vec<f32> = zh_segs
        .iter()
        .map(|r| text_weight(&zh[r.clone()], true))
        .collect();
    let total_en: f32 = en_w.iter().sum::<f32>().max(1.);
    let total_zh: f32 = zh_w.iter().sum::<f32>().max(1.);

    let mut en_pref = vec![0f32; n + 1];
    for i in 0..n {
        en_pref[i + 1] = en_pref[i] + en_w[i] / total_en;
    }
    let mut zh_pref = vec![0f32; m + 1];
    for j in 0..m {
        zh_pref[j + 1] = zh_pref[j] + zh_w[j] / total_zh;
    }

    let en_anc: Vec<HashSet<String>> = en_segs
        .iter()
        .map(|r| extract_anchors(&en[r.clone()], glossary))
        .collect();
    let zh_anc: Vec<HashSet<String>> = zh_segs
        .iter()
        .map(|r| extract_anchors(&zh[r.clone()], glossary))
        .collect();

    let pair_cost = |i0: usize, i1: usize, j0: usize, j1: usize, base: f32| -> f32 {
        let we = en_pref[i1] - en_pref[i0];
        let wz = zh_pref[j1] - zh_pref[j0];
        let ce = (en_pref[i0] + en_pref[i1]) * 0.5;
        let cz = (zh_pref[j0] + zh_pref[j1]) * 0.5;
        let mut shared = 0usize;
        for a in &en_anc[i0..i1] {
            for tok in a {
                if zh_anc[j0..j1].iter().any(|b| b.contains(tok)) {
                    shared += 1;
                }
            }
        }
        let bonus = (shared as f32 * 0.35).min(1.2);
        base + (we - wz).abs() * 3.0 + (ce - cz).abs() * 1.2 - bonus
    };

    let inf = f32::INFINITY;
    let mut dp = vec![vec![inf; m + 1]; n + 1];
    let mut back = vec![vec![(0u8, 0u8); m + 1]; n + 1];
    dp[0][0] = 0.;

    for i in 0..=n {
        for j in 0..=m {
            let cur = dp[i][j];
            if !cur.is_finite() {
                continue;
            }
            let moves: &[(usize, usize, f32)] = &[
                (1, 1, 0.0),
                (1, 2, 0.16),
                (2, 1, 0.16),
                (1, 0, 0.85),
                (0, 1, 0.85),
            ];
            for &(di, dj, base) in moves {
                let ni = i + di;
                let nj = j + dj;
                if ni > n || nj > m {
                    continue;
                }
                let step = if di == 0 || dj == 0 {
                    let span_w = if di > 0 {
                        en_pref[ni] - en_pref[i]
                    } else {
                        zh_pref[nj] - zh_pref[j]
                    };
                    base + span_w * 2.5
                } else {
                    pair_cost(i, ni, j, nj, base)
                };
                let cand = cur + step;
                if cand < dp[ni][nj] {
                    dp[ni][nj] = cand;
                    back[ni][nj] = (di as u8, dj as u8);
                }
            }
        }
    }

    let mut steps = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        let (di, dj) = back[i][j];
        let (di, dj) = (di as usize, dj as usize);
        if di == 0 && dj == 0 {
            break;
        }
        steps.push((i - di, i, j - dj, j));
        i -= di;
        j -= dj;
    }
    steps.reverse();

    // Merge any orphan (1,0)/(0,1) step into its neighbor so every range has a non-empty counterpart.
    let mut beads: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    let mut pending_en: Option<Range<usize>> = None;
    let mut pending_zh: Option<Range<usize>> = None;
    for (i0, i1, j0, j1) in steps {
        let er = (i0 < i1).then(|| en_segs[i0].start..en_segs[i1 - 1].end);
        let zr = (j0 < j1).then(|| zh_segs[j0].start..zh_segs[j1 - 1].end);
        match (er, zr) {
            (Some(mut e), Some(mut z)) => {
                if let Some(pe) = pending_en.take() {
                    e.start = e.start.min(pe.start);
                }
                if let Some(pz) = pending_zh.take() {
                    z.start = z.start.min(pz.start);
                }
                beads.push((e, z));
            }
            (Some(e), None) => {
                if let Some(last) = beads.last_mut() {
                    last.0.end = last.0.end.max(e.end);
                } else {
                    pending_en = Some(match pending_en {
                        Some(p) => p.start..e.end,
                        None => e,
                    });
                }
            }
            (None, Some(z)) => {
                if let Some(last) = beads.last_mut() {
                    last.1.end = last.1.end.max(z.end);
                } else {
                    pending_zh = Some(match pending_zh {
                        Some(p) => p.start..z.end,
                        None => z,
                    });
                }
            }
            (None, None) => {}
        }
    }
    beads
}

fn stem_en(word: &str) -> String {
    let w = word.to_ascii_lowercase();
    for suf in [
        "ization", "ational", "fulness", "iveness", "ousness", "ations", "ation", "ition", "ment",
        "ness", "able", "ible", "ical", "ious", "eous", "ally", "ting", "sing", "ing", "ied",
        "ies", "ion", "ity", "ive", "ous", "ful", "ary", "ory", "ize", "ise", "ate", "al", "ed",
        "er", "es", "ly", "s",
    ] {
        if w.len() > suf.len() + 2 && w.ends_with(suf) {
            let mut root = w[..w.len() - suf.len()].to_owned();
            // Handle doubled final consonant (e.g. "setting" -> "set", "fitting" -> "fit")
            let b = root.as_bytes();
            if b.len() >= 3
                && b[b.len() - 1] == b[b.len() - 2]
                && b[b.len() - 1].is_ascii_alphabetic()
            {
                root.pop();
            }
            return root;
        }
    }
    w
}

fn tokenize_en_spans(s: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, ch) in s.char_indices() {
        if ch.is_ascii_alphanumeric() {
            start.get_or_insert(i);
        } else if let Some(a) = start.take() {
            out.push((a..i, s[a..i].to_ascii_lowercase()));
        }
    }
    if let Some(a) = start {
        out.push((a..s.len(), s[a..].to_ascii_lowercase()));
    }
    out
}

fn match_verbatim_tokens(sel: &str, tgt: &str) -> Option<Range<usize>> {
    let sel_toks = tokenize_en_spans(sel);
    if sel_toks.is_empty() {
        return None;
    }
    let latin_chars: usize = sel_toks.iter().map(|(r, _)| r.len()).sum();
    let non_ws: usize = sel.chars().filter(|c| !c.is_whitespace()).count().max(1);
    let has_cjk = sel.chars().any(is_cjk);
    // Require selected snippet to be mostly Latin/numeric tokens (e.g., "GRBF", "Fig. 4", "60 × 60", "500 m")
    if has_cjk && (latin_chars * 2 < non_ws) {
        return None;
    }
    // Only match when the selected tokens are informative (numeric, acronym, or exact multi-word in target)
    let tgt_toks = tokenize_en_spans(tgt);
    if tgt_toks.is_empty() {
        return None;
    }
    let query: Vec<&str> = sel_toks.iter().map(|(_, t)| t.as_str()).collect();
    // Exact contiguous token sequence match first
    if query.len() <= tgt_toks.len() {
        for start in 0..=tgt_toks.len() - query.len() {
            if tgt_toks[start..start + query.len()]
                .iter()
                .zip(query.iter())
                .all(|((_, a), &b)| a == b)
            {
                let span = tgt_toks[start].0.start..tgt_toks[start + query.len() - 1].0.end;
                return Some(span);
            }
        }
    }
    // Single-token or subset numeric/acronym match inside target
    let informative: Vec<&str> = query
        .iter()
        .copied()
        .filter(|t| t.bytes().any(|b| b.is_ascii_digit()) || (t.len() >= 2 && !is_en_stop(t)))
        .collect();
    if informative.is_empty() {
        return None;
    }
    let hits: Vec<usize> = tgt_toks
        .iter()
        .enumerate()
        .filter_map(|(i, (_, t))| informative.contains(&t.as_str()).then_some(i))
        .collect();
    if hits.is_empty() {
        return None;
    }
    // Pick tightest cluster containing the most informative hits
    let mut best: Option<(usize, usize, Range<usize>)> = None;
    for a in 0..hits.len() {
        for b in a..hits.len() {
            let span_words = hits[b] - hits[a] + 1;
            if span_words > informative.len() + 3 {
                break;
            }
            let count = b - a + 1;
            let range = tgt_toks[hits[a]].0.start..tgt_toks[hits[b]].0.end;
            let better = match &best {
                None => true,
                Some((bc, bw, _)) => count > *bc || (count == *bc && span_words < *bw),
            };
            if better {
                best = Some((count, span_words, range));
            }
        }
    }
    best.and_then(|(count, _, r)| {
        if count * 2 >= informative.len() {
            Some(r)
        } else {
            None
        }
    })
}

fn match_glossary(
    sel: &str,
    tgt: &str,
    en_to_zh: bool,
    glossary: &Glossary,
) -> Option<Range<usize>> {
    let sel_trim = sel.trim();
    if sel_trim.is_empty() {
        return None;
    }
    let sel_lower = sel_trim.to_ascii_lowercase();
    let tgt_lower = tgt.to_ascii_lowercase();
    let mut best: Option<(usize, Range<usize>)> = None;
    for entry in glossary.entries() {
        let en = entry.term.trim();
        let zh = entry.translation.trim();
        if en.is_empty() || zh.is_empty() {
            continue;
        }
        if en_to_zh {
            let en_l = en.to_ascii_lowercase();
            let covers = sel_lower == en_l
                || (sel_lower.contains(&en_l) && en_l.len() * 2 >= sel_lower.len())
                || (en_l.contains(&sel_lower) && sel_lower.len() * 2 >= en_l.len());
            if covers {
                if let Some(pos) = tgt.find(zh) {
                    let score = zh.len();
                    if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                        best = Some((score, pos..pos + zh.len()));
                    }
                }
            }
        } else {
            let covers = sel_trim == zh
                || (sel_trim.contains(zh) && zh.len() * 2 >= sel_trim.len())
                || (zh.contains(sel_trim) && sel_trim.len() * 2 >= zh.len());
            if covers {
                let en_l = en.to_ascii_lowercase();
                if let Some(pos) = tgt_lower.find(&en_l) {
                    // `en_l` is ASCII or same-byte-length; verify UTF-8 char boundaries in `tgt`.
                    let end = pos + en_l.len();
                    if tgt.is_char_boundary(pos) && tgt.is_char_boundary(end) {
                        let score = en_l.len();
                        if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                            best = Some((score, pos..end));
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, r)| r)
}

fn match_hint_in_zh(hint: &str, zh_tgt: &str) -> Option<Range<usize>> {
    // Extract candidate Chinese phrases from dictionary / translation hint text.
    let mut candidates: Vec<String> = Vec::new();
    for raw_part in hint.split([
        '\n', '；', ';', '，', ',', '|', '：', ':', '。', '、', '(', ')', '（', '）',
    ]) {
        let mut s = raw_part.trim();
        // Strip leading phonetic / POS markers like "/.../" or "n. " or "adj. "
        if let Some(rest) = s.strip_prefix('/') {
            if let Some((_, after)) = rest.split_once('/') {
                s = after.trim();
            }
        }
        for pos in [
            "adj.", "adv.", "prep.", "conj.", "pron.", "vt.", "vi.", "n.", "v.",
        ] {
            if let Some(rest) = s.strip_prefix(pos) {
                s = rest.trim();
            }
        }
        let cjk_only: String = s
            .chars()
            .filter(|c| is_cjk(*c) && !matches!(c, '，' | '。' | '；' | '：' | '、'))
            .collect();
        if !cjk_only.is_empty() {
            candidates.push(cjk_only);
        }
        if !s.is_empty() && s.chars().any(is_cjk) {
            candidates.push(s.to_owned());
        }
    }

    // 1) Exact substring match (prefer longest candidate found inside zh_tgt).
    let mut best_exact: Option<(usize, Range<usize>)> = None;
    for cand in &candidates {
        if cand.chars().count() < 1 {
            continue;
        }
        if let Some(pos) = zh_tgt.find(cand.as_str()) {
            let len = cand.chars().count();
            if best_exact.as_ref().is_none_or(|(bl, _)| len > *bl) {
                best_exact = Some((len, pos..pos + cand.len()));
            }
        }
    }
    if let Some((len, range)) = best_exact {
        if len >= 2 || candidates.iter().all(|c| c.chars().count() <= 2) {
            return Some(range);
        }
    }

    // 2) Best contiguous character window in zh_tgt maximizing CJK overlap with the primary hint.
    let hint_chars: Vec<char> = candidates
        .first()
        .map(|s| s.chars().filter(|c| is_cjk(*c)).collect())
        .unwrap_or_default();
    if hint_chars.is_empty() {
        return None;
    }
    let hint_set: HashSet<char> = hint_chars.iter().copied().collect();
    let tgt_chars: Vec<(usize, char)> = zh_tgt.char_indices().collect();
    let min_hits = if hint_set.len() <= 2 { 1 } else { 2 };
    let max_win = (hint_chars.len() * 2 + 2).min(tgt_chars.len());
    let mut best: Option<(f32, Range<usize>)> = None;
    for a in 0..tgt_chars.len() {
        if !hint_set.contains(&tgt_chars[a].1) {
            continue;
        }
        let mut seen = HashSet::new();
        let mut bigrams = 0usize;
        for b in a..(a + max_win).min(tgt_chars.len()) {
            let ch = tgt_chars[b].1;
            if hint_set.contains(&ch) {
                seen.insert(ch);
                if b > a && hint_chars.windows(2).any(|w| w == [tgt_chars[b - 1].1, ch]) {
                    bigrams += 1;
                }
            }
            if !hint_set.contains(&ch) {
                continue;
            }
            if seen.len() < min_hits {
                continue;
            }
            let win_len = (b - a + 1) as f32;
            let recall = seen.len() as f32 / hint_set.len() as f32;
            let prec = seen.len() as f32 / win_len;
            let score = recall * 2.0 + prec * 1.5 + bigrams as f32 * 0.6;
            if recall >= 0.45 && prec >= 0.4 {
                let end = tgt_chars[b].0 + ch.len_utf8();
                let r = tgt_chars[a].0..end;
                if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                    best = Some((score, r));
                }
            }
        }
    }
    best.map(|(_, r)| r)
}

fn match_hint_in_en(hint: &str, en_tgt: &str) -> Option<Range<usize>> {
    let hint_toks = tokenize_en_spans(hint);
    let tgt_toks = tokenize_en_spans(en_tgt);
    if hint_toks.is_empty() || tgt_toks.is_empty() {
        return None;
    }
    let content_hint: Vec<(String, String)> = hint_toks
        .iter()
        .filter(|(_, w)| w.len() >= 2 && !is_en_stop(w))
        .map(|(_, w)| (w.clone(), stem_en(w)))
        .collect();
    let all_hint: HashSet<String> = hint_toks.iter().map(|(_, w)| w.clone()).collect();
    if content_hint.is_empty() {
        return None;
    }

    let scores: Vec<f32> = tgt_toks
        .iter()
        .map(|(_, tw)| {
            let tstem = stem_en(tw);
            let mut s = 0f32;
            for (hw, hstem) in &content_hint {
                if tw == hw {
                    s = s.max(3.0);
                } else if tstem == *hstem && tstem.len() >= 3 {
                    s = s.max(2.3);
                } else if tw.len() >= 4
                    && hw.len() >= 4
                    && (tw.starts_with(hstem.as_str()) || hw.starts_with(tstem.as_str()))
                {
                    s = s.max(1.6);
                }
            }
            if s == 0. && all_hint.contains(tw) {
                s = 0.4;
            }
            s
        })
        .collect();

    let max_span = (content_hint.len() * 3 + 3).min(tgt_toks.len());
    let mut best: Option<(f32, usize, usize)> = None;
    for a in 0..tgt_toks.len() {
        if scores[a] < 1.5 {
            continue;
        }
        for b in a..(a + max_span).min(tgt_toks.len()) {
            if scores[b] < 1.5 {
                continue;
            }
            let mut sum = 0f32;
            let mut content_hits = 0usize;
            let mut unmatched = 0usize;
            for &sc in &scores[a..=b] {
                if sc >= 1.5 {
                    sum += sc;
                    content_hits += 1;
                } else if sc > 0. {
                    sum += sc;
                } else {
                    unmatched += 1;
                }
            }
            let score = sum - unmatched as f32 * 0.65;
            if content_hits > 0 && score >= 1.6 {
                let better = match best {
                    None => true,
                    Some((bs, ba, bb)) => {
                        score > bs + 0.05 || ((score - bs).abs() <= 0.05 && (b - a) < (bb - ba))
                    }
                };
                if better {
                    best = Some((score, a, b));
                }
            }
        }
    }
    let (_, mut a, b) = best?;
    // Include one immediately preceding matching function word (e.g. "to ensure", "while ensuring")
    if a > 0 && scores[a - 1] > 0. {
        a -= 1;
    }
    Some(tgt_toks[a].0.start..tgt_toks[b].0.end)
}

/// Align a byte range inside one side of a bilingual paragraph to the most precise
/// matching byte range on the opposite side (word/phrase -> clause -> sentence).
pub fn align_span(
    en: &str,
    zh: &str,
    en_to_zh: bool,
    src_range: Range<usize>,
    glossary: Option<&Glossary>,
    hint: Option<&str>,
) -> Option<AlignOutput> {
    let (src_full, tgt_full) = if en_to_zh { (en, zh) } else { (zh, en) };
    let src_range = trim_range(
        src_full,
        src_range.start.min(src_full.len())..src_range.end.min(src_full.len()),
    )?;
    let en_sents = split_en_sentences(en);
    let zh_sents = split_zh_sentences(zh);
    let beads = align_segments(en, zh, &en_sents, &zh_sents, glossary);
    if beads.is_empty() {
        return trim_range(tgt_full, 0..tgt_full.len()).map(|range| AlignOutput {
            range,
            refined: false,
        });
    }

    let mut touched: Vec<usize> = Vec::new();
    for (idx, (er, zr)) in beads.iter().enumerate() {
        let sr = if en_to_zh { er } else { zr };
        let overlap = sr
            .end
            .min(src_range.end)
            .saturating_sub(sr.start.max(src_range.start));
        if overlap > 0 {
            touched.push(idx);
        }
    }
    if touched.is_empty() {
        // Fallback to nearest bead by midpoint
        let mid = (src_range.start + src_range.end) / 2;
        if let Some((idx, _)) = beads.iter().enumerate().min_by_key(|(_, (er, zr))| {
            let sr = if en_to_zh { er } else { zr };
            ((sr.start + sr.end) / 2).abs_diff(mid)
        }) {
            touched.push(idx);
        } else {
            return None;
        }
    }

    let first_b = touched[0];
    let last_b = *touched.last().unwrap();
    let tgt_union = if en_to_zh {
        beads[first_b].1.start..beads[last_b].1.end
    } else {
        beads[first_b].0.start..beads[last_b].0.end
    };

    // Multi-sentence selection -> exact union of aligned sentences.
    if touched.len() > 1 {
        return trim_range(tgt_full, tgt_union).map(|range| AlignOutput {
            range,
            refined: true,
        });
    }

    // Single sentence bead: check if full sentence or sub-sentence word/phrase/clause.
    let (en_bead, zh_bead) = beads[first_b].clone();
    let src_bead = if en_to_zh { &en_bead } else { &zh_bead };
    let tgt_bead = if en_to_zh { &zh_bead } else { &en_bead };
    let src_len = src_full[src_bead.clone()]
        .chars()
        .filter(|c| !c.is_whitespace())
        .count()
        .max(1);
    let sel_len = src_full[src_range.clone()]
        .chars()
        .filter(|c| !c.is_whitespace())
        .count();
    if sel_len * 100 >= src_len * 72 {
        return trim_range(tgt_full, tgt_bead.clone()).map(|range| AlignOutput {
            range,
            refined: true,
        });
    }

    let sel_str = &src_full[src_range.clone()];
    let tgt_str = &tgt_full[tgt_bead.clone()];

    // Priority 1: Exact verbatim shared tokens (numbers, acronyms, Fig. N, formulas)
    if let Some(rel) = match_verbatim_tokens(sel_str, tgt_str) {
        return Some(AlignOutput {
            range: tgt_bead.start + rel.start..tgt_bead.start + rel.end,
            refined: true,
        });
    }

    // Priority 2: User glossary bidirectional match
    if let Some(g) = glossary {
        if let Some(rel) = match_glossary(sel_str, tgt_str, en_to_zh, g) {
            return Some(AlignOutput {
                range: tgt_bead.start + rel.start..tgt_bead.start + rel.end,
                refined: true,
            });
        }
    }

    // Priority 3: Translation / dictionary hint match
    if let Some(h) = hint.map(str::trim).filter(|s| !s.is_empty()) {
        let rel = if en_to_zh {
            match_hint_in_zh(h, tgt_str)
        } else {
            match_hint_in_en(h, tgt_str)
        };
        if let Some(rel) = rel {
            return Some(AlignOutput {
                range: tgt_bead.start + rel.start..tgt_bead.start + rel.end,
                refined: true,
            });
        }
    }

    // Priority 4: Clause-level alignment within the sentence (0ms offline fallback)
    let en_clauses = split_clauses(en, en_bead.clone(), false);
    let zh_clauses = split_clauses(zh, zh_bead.clone(), true);
    if en_clauses.len() >= 2 && zh_clauses.len() >= 2 {
        let cbeads = align_segments(en, zh, &en_clauses, &zh_clauses, glossary);
        let mut ctouched: Vec<usize> = Vec::new();
        for (idx, (er, zr)) in cbeads.iter().enumerate() {
            let sr = if en_to_zh { er } else { zr };
            if sr.end.min(src_range.end) > sr.start.max(src_range.start) {
                ctouched.push(idx);
            }
        }
        if let (Some(&cf), Some(&cl)) = (ctouched.first(), ctouched.last()) {
            let cr = if en_to_zh {
                cbeads[cf].1.start..cbeads[cl].1.end
            } else {
                cbeads[cf].0.start..cbeads[cl].0.end
            };
            if let Some(range) = trim_range(tgt_full, cr) {
                return Some(AlignOutput {
                    range,
                    refined: false,
                });
            }
        }
    }

    trim_range(tgt_full, tgt_bead.clone()).map(|range| AlignOutput {
        range,
        refined: false,
    })
}

/// Result of mapping a selection on one pane to tight highlight rects on the opposite pane.
pub struct LinkedResult {
    pub rects: Vec<Rect>,
    /// True if all overlapped blocks already achieved exact/full-sentence alignment without needing a remote hint.
    pub refined: bool,
}

/// Compute tight opposite-pane highlight rectangles for a selection on `page`.
pub fn linked_selection_rects(
    page: &Page,
    blocks: &[(&Delta, f32, &str)],
    selected_translated: bool,
    selected_rects: &[Rect],
    selected_text: &str,
    glossary: Option<&Glossary>,
    hint: Option<&str>,
) -> LinkedResult {
    if selected_rects.is_empty() || blocks.is_empty() {
        return LinkedResult {
            rects: Vec::new(),
            refined: true,
        };
    }
    let mut out = Vec::new();
    let mut all_refined = true;
    let mut matched_blocks = 0usize;

    for &(delta, size, lines) in blocks {
        let area = delta.rect;
        let overlaps = selected_rects.iter().any(|r| {
            let cx = r.x + r.w * 0.5;
            let cy = r.y + r.h * 0.5;
            cx >= area.x - 0.004
                && cx <= area.right() + 0.004
                && cy >= area.y - 0.004
                && cy <= area.bottom() + 0.004
        });
        if !overlaps {
            continue;
        }
        matched_blocks += 1;

        let (en_canonical, word_spans) = page.block_word_spans(area);
        let en_text = if en_canonical.is_empty() {
            delta.en.as_str()
        } else {
            en_canonical.as_str()
        };

        if selected_translated {
            // Translated Chinese -> Original English
            let Some(zh_range) = delta.locate_zh_range(
                page.width,
                page.height,
                size,
                lines,
                selected_rects,
                selected_text,
            ) else {
                out.push(area);
                continue;
            };
            let Some(aligned) = align_span(en_text, &delta.zh, false, zh_range, glossary, hint)
            else {
                out.push(area);
                continue;
            };
            all_refined &= aligned.refined;
            if !word_spans.is_empty() {
                let word_ids: Vec<usize> = word_spans
                    .iter()
                    .filter_map(|(r, wi)| {
                        (r.end > aligned.range.start && r.start < aligned.range.end).then_some(*wi)
                    })
                    .collect();
                let rects = page.word_rects_by_line(&word_ids);
                if !rects.is_empty() {
                    out.extend(rects);
                    continue;
                }
            }
            out.push(area);
        } else {
            // Original English -> Translated Chinese
            let en_range = if !word_spans.is_empty() {
                let mut first: Option<usize> = None;
                let mut last = 0usize;
                for (span, wi) in &word_spans {
                    let wb = page.words[*wi].bbox;
                    let cx = wb.x + wb.w * 0.5;
                    let cy = wb.y + wb.h * 0.5;
                    if selected_rects.iter().any(|r| {
                        cx >= r.x - 0.003
                            && cx <= r.right() + 0.003
                            && cy >= r.y - 0.003
                            && cy <= r.bottom() + 0.003
                    }) {
                        first.get_or_insert(span.start);
                        last = span.end;
                    }
                }
                first.filter(|&a| last > a).map(|a| a..last)
            } else {
                let needle = selected_text.trim();
                en_text.find(needle).map(|p| p..p + needle.len())
            };
            let Some(en_range) = en_range else {
                out.push(area);
                continue;
            };
            let Some(aligned) = align_span(en_text, &delta.zh, true, en_range, glossary, hint)
            else {
                out.push(area);
                continue;
            };
            all_refined &= aligned.refined;
            let rects = delta.span_rects(page.width, page.height, size, lines, aligned.range);
            if !rects.is_empty() {
                out.extend(rects);
            } else {
                out.push(area);
            }
        }
    }

    // Multi-block selections span full paragraphs/sentences so remote hint refinement isn't needed.
    if matched_blocks != 1 {
        all_refined = true;
    }
    LinkedResult {
        rects: out,
        refined: all_refined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_EN: &str = "To maximize computational efficiency while ensuring inversion accuracy, it is desirable to minimize the number of GRBF nodes involved in the inversion process. This section presents synthetic experiments to examine the relationship between the number of nodes used in the GRBF-based inversion method and the inversion quality. In the experiment, a vertical magnetized cube with a side length of 100 m and a centre depth coordinate of (500 m, 250 m) was set (Fig. 3). For the inversion, the subsurface space was divided into 60 x 60 regular squares. Fig. 4 presents the inversion results with different numbers of regular GRBF nodes. When a small number of nodes is selected, the GRBF method loses its ability to fit the true model. This study considers that setting the number of GRBF nodes to at least 4 per cent of the model parameters yields relatively ideal inversion results.";

    const SAMPLE_ZH: &str = "为在保证反演精度的同时最大限度地提高计算效率，反演过程中应尽可能减少所用 GRBF 节点的数量。本节通过合成实验，考察基于 GRBF 的反演方法中函数节点数量与反演质量之间的关系。实验中设置了一个边长为 100 m、中心深度坐标为 (500 m, 250 m) 的垂直磁化立方体 (Fig. 3)。反演中，将地下空间划分为 60 x 60 个规则网格。Fig. 4 展示了不同数量规则 GRBF 节点的反演结果。节点数量较少时，GRBF 方法无法有效拟合真实模型。本研究认为，将 GRBF 节点数量设置为至少占模型参数数量的 4 per cent，可获得较为理想的反演结果。";

    #[test]
    fn sentence_splitter_keeps_fig_abbreviations_intact() {
        let en_s = split_en_sentences(SAMPLE_EN);
        let zh_s = split_zh_sentences(SAMPLE_ZH);
        assert_eq!(
            en_s.len(),
            7,
            "en sentences: {:?}",
            en_s.iter()
                .map(|r| &SAMPLE_EN[r.clone()])
                .collect::<Vec<_>>()
        );
        assert_eq!(
            zh_s.len(),
            7,
            "zh sentences: {:?}",
            zh_s.iter()
                .map(|r| &SAMPLE_ZH[r.clone()])
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn aligns_sentences_clauses_tokens_and_hint_phrases_precisely() {
        // 1. Selecting 4 Chinese chars "为在保证" without hint narrows to clause 1 (NOT full paragraph!)
        let p0 = SAMPLE_ZH.find("为在保证").unwrap();
        let clause_out = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            false,
            p0..p0 + "为在保证".len(),
            None,
            None,
        )
        .unwrap();
        let clause_en = &SAMPLE_EN[clause_out.range];
        assert_eq!(
            clause_en,
            "To maximize computational efficiency while ensuring inversion accuracy,"
        );
        assert!(!clause_out.refined);

        // 2. With translation hint "In order to ensure", snaps precisely to "ensuring" / "while ensuring"
        let hint_out = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            false,
            p0..p0 + "为在保证".len(),
            None,
            Some("In order to ensure"),
        )
        .unwrap();
        assert_eq!(&SAMPLE_EN[hint_out.range], "ensuring");
        assert!(hint_out.refined);

        // 3. Selecting Chinese sentence 6 maps ONLY to English sentence 6
        let s6 = "节点数量较少时，GRBF 方法无法有效拟合真实模型。";
        let ps6 = SAMPLE_ZH.find(s6).unwrap();
        let out6 =
            align_span(SAMPLE_EN, SAMPLE_ZH, false, ps6..ps6 + s6.len(), None, None).unwrap();
        assert_eq!(
            &SAMPLE_EN[out6.range],
            "When a small number of nodes is selected, the GRBF method loses its ability to fit the true model."
        );

        // 4. Selecting English phrase "inversion accuracy" with hint "反演精度" highlights ONLY "反演精度"
        let pe = SAMPLE_EN.find("inversion accuracy").unwrap();
        let out_zh = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            true,
            pe..pe + "inversion accuracy".len(),
            None,
            Some("反演精度"),
        )
        .unwrap();
        assert_eq!(&SAMPLE_ZH[out_zh.range], "反演精度");
        assert!(out_zh.refined);

        // 5. Selecting verbatim acronym/number "60 x 60" highlights ONLY "60 x 60" without any hint
        let p60 = SAMPLE_EN.find("60 x 60").unwrap();
        let out60 = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            true,
            p60..p60 + "60 x 60".len(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(&SAMPLE_ZH[out60.range], "60 x 60");
        assert!(out60.refined);

        // 6. Selecting English sentence 4 maps ONLY to Chinese sentence 4
        let es4 =
            "For the inversion, the subsurface space was divided into 60 x 60 regular squares.";
        let pes4 = SAMPLE_EN.find(es4).unwrap();
        let out4 = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            true,
            pes4..pes4 + es4.len(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            &SAMPLE_ZH[out4.range],
            "反演中，将地下空间划分为 60 x 60 个规则网格。"
        );

        // 7. Youdao dictionary hint for single word "efficiency" matches exact word "效率"
        let peff = SAMPLE_EN.find("efficiency").unwrap();
        let out_eff = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            true,
            peff..peff + "efficiency".len(),
            None,
            Some("/ɪˈfɪʃnsi/\nn. 效率；效能；功效"),
        )
        .unwrap();
        assert_eq!(&SAMPLE_ZH[out_eff.range], "效率");
        assert!(out_eff.refined);

        // 8. Glossary bidirectional match works without remote hints
        let glossary = Glossary::new(vec![crate::db::GlossaryEntry {
            id: 1,
            term: "subsurface space".into(),
            translation: "地下空间".into(),
            domain: "geophysics".into(),
        }])
        .unwrap();
        let psub = SAMPLE_EN.find("subsurface space").unwrap();
        let g_en2zh = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            true,
            psub..psub + "subsurface space".len(),
            Some(&glossary),
            None,
        )
        .unwrap();
        assert_eq!(&SAMPLE_ZH[g_en2zh.range], "地下空间");
        assert!(g_en2zh.refined);

        let pzh_sub = SAMPLE_ZH.find("地下空间").unwrap();
        let g_zh2en = align_span(
            SAMPLE_EN,
            SAMPLE_ZH,
            false,
            pzh_sub..pzh_sub + "地下空间".len(),
            Some(&glossary),
            None,
        )
        .unwrap();
        assert_eq!(&SAMPLE_EN[g_zh2en.range], "subsurface space");
        assert!(g_zh2en.refined);

        // 9. Delta::span_rects produces strictly smaller rects than the whole paragraph rect
        let delta = Delta {
            id: "b1".into(),
            page: 1,
            rect: Rect {
                x: 0.08,
                y: 0.20,
                w: 0.84,
                h: 0.25,
            },
            en: SAMPLE_EN.into(),
            zh: SAMPLE_ZH.into(),
            size: 10.5,
            bg: None,
        };
        let (size, lines_vec) = delta.layout(595., 842.);
        let lines = lines_vec.join("\n");
        let rects = delta.span_rects(595., 842., size, &lines, p0..p0 + "为在保证".len());
        assert_eq!(rects.len(), 1);
        assert!(
            rects[0].w < delta.rect.w * 0.25 && rects[0].h < delta.rect.h * 0.25,
            "span rect {:?} should be tight compared to paragraph {:?}",
            rects[0],
            delta.rect
        );
        let located = delta
            .locate_zh_range(595., 842., size, &lines, &rects, "为在保证")
            .unwrap();
        assert_eq!(&delta.zh[located], "为在保证");
    }
}
