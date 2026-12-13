//! Reconstruct a paragraph from *visual* baselines. Neither PDF operator
//! order nor a change of font is a reliable sentence/paragraph boundary.
use super::delta::{Delta, Flow, InlineMath};
use crate::pdf::{order_columns, parser::is_caption, Block, Page, Rect};

#[derive(Debug, Clone)]
pub(super) struct Anchor {
    pub text: String,
    pub source: Option<Rect>,
    pub baseline: f32,
}

#[derive(Debug, Clone)]
pub(super) struct Paragraph {
    pub delta: Delta,
    pub prompt: String,
    pub anchors: Vec<Anchor>,
    pub context: String,
}

struct Row<'a> {
    runs: Vec<&'a Block>,
    rect: Rect,
    size: f32,
    base: f32,
    bg: Option<[u8; 3]>,
    prose: bool,
}

fn cy(r: Rect) -> f32 {
    r.y + r.h * 0.5
}
fn cx(r: Rect) -> f32 {
    r.x + r.w * 0.5
}

fn function(s: &str) -> bool {
    matches!(
        s.trim_matches(|c: char| !c.is_alphabetic()),
        "sin"
            | "cos"
            | "tan"
            | "cosh"
            | "sinh"
            | "lim"
            | "exp"
            | "log"
            | "ln"
            | "det"
            | "arg"
            | "argmin"
            | "argmax"
            | "min"
            | "max"
            | "tr"
            | "Tr"
            | "diag"
            | "sgn"
            | "mod"
    )
}

fn is_word(b: &Block) -> bool {
    !b.protected
        && !function(&b.text)
        && b.text != "otherwise"
        && b.text.chars().filter(|c| c.is_alphabetic()).take(2).count() >= 2
}

fn intersects(a: Rect, b: Rect) -> bool {
    a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
}

struct Band<'a> {
    center: f32,
    size: f32,
    runs: Vec<&'a Block>,
}

fn rows(page: &Page) -> (Vec<Row<'_>>, Vec<Rect>) {
    let w = page.width;
    let h = page.height;
    let mut obstacles = page.obstacles.clone();
    let mut runs = page
        .text_runs()
        .iter()
        .filter(|b| {
            let r = b.bbox;
            b.size >= 2.
                && r.w > 0.
                && r.h > 0.
                && r.h * h < 3.2 * b.size
                && r.y > 0.012
                && r.bottom() < 0.987
                && !page.obstacles.iter().any(|o| o.contains(cx(r), cy(r)))
        })
        .collect::<Vec<_>>();
    // Seed rows with real words first. Decimal points, subscripts, raised
    // numerators and narrow accents should never start rows of their own.
    runs.sort_by(|a, b| cy(a.bbox).total_cmp(&cy(b.bbox)));
    let mut bands: Vec<Band> = Vec::new();
    let mut small = vec![];
    let mut unassigned = vec![];
    for &b in &runs {
        let script = is_word(b) && b.text.len() < 20 && !b.text.contains(' ') && {
            let y = cy(b.bbox);
            let low = runs.partition_point(|o| cy(o.bbox) < y - b.size / h);
            runs[low..]
                .iter()
                .take_while(|o| cy(o.bbox) < y + b.size / h)
                .any(|o| {
                    o.protected
                        && b.size < o.size * 0.83
                        && (b.bbox.x - o.bbox.right()).abs() * w < o.size * 0.25
                })
        };
        if !is_word(b) || script {
            unassigned.push(b);
            continue;
        }
        let y = cy(b.bbox);
        if let Some(last) = bands.last_mut() {
            if (y - last.center).abs() * h <= 0.14 * b.size.max(last.size) {
                if b.size > last.size {
                    last.size = b.size;
                    last.center = y;
                }
                last.runs.push(b);
                continue;
            }
        }
        bands.push(Band {
            center: y,
            size: b.size,
            runs: vec![b],
        });
    }
    // First attach full-size and baseline symbols, then attach their scripts
    // to the nearest local ink. A different column often has a closer y.
    unassigned.sort_by(|a, b| {
        b.size
            .total_cmp(&a.size)
            .then(a.bbox.x.total_cmp(&b.bbox.x))
    });
    for b in unassigned {
        let y = cy(b.bbox);
        let lo = bands.partition_point(|row| row.center < y - b.size * 1.6 / h);
        let hi = bands.partition_point(|row| row.center <= y + b.size * 1.6 / h);
        let best = (lo..hi)
            .filter_map(|i| {
                let band = &bands[i];
                let dy = (y - band.center).abs() * h;
                if dy > 0.70 * band.size.max(b.size) {
                    return None;
                }
                let dx = band
                    .runs
                    .iter()
                    .map(|o| {
                        (o.bbox.x - b.bbox.right())
                            .max(b.bbox.x - o.bbox.right())
                            .max(0.)
                            * w
                    })
                    .fold(f32::INFINITY, f32::min);
                Some((i, dy + dx.min(2. * band.size) * 0.52))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = best {
            bands[i].runs.push(b);
        } else {
            small.push(b.bbox);
        }
    }
    obstacles.extend(small);
    let mut rows = Vec::new();
    let mut caption_rows = Vec::new();
    for mut band in bands {
        band.runs.sort_by(|a, b| a.bbox.x.total_cmp(&b.bbox.x));
        let mut start = 0;
        while start < band.runs.len() {
            let mut rect = band.runs[start].bbox;
            let mut end = start + 1;
            while let Some(b) = band.runs.get(end) {
                let gap = (b.bbox.x - rect.right()) * w;
                let tall_stack = b.protected
                    && (cy(b.bbox) - band.center).abs() * h > 0.46 * band.size
                    || band.runs[end - 1].protected
                        && (cy(band.runs[end - 1].bbox) - band.center).abs() * h > 0.46 * band.size;
                // A PDF can position consecutive pieces of a wide inline
                // formula with more whitespace than ordinary words. Keep its
                // right-hand pieces and following prose on the same visual
                // row, or a sentence such as "... UΣVᵀ. The use of" becomes
                // a tiny orphan paragraph at the right edge.
                let math_sequence = b.protected && band.runs[end - 1].protected;
                let max_gap = if tall_stack || math_sequence {
                    1.52 * band.size
                } else {
                    (1.17 * band.size).min(w * 0.022)
                };
                if gap > max_gap || b.bg != band.runs[start].bg {
                    break;
                }
                rect = rect.union(b.bbox);
                end += 1;
            }
            let slice = &band.runs[start..end];
            start = end;
            let Some(main) = slice
                .iter()
                .filter(|b| is_word(b) && b.size >= band.size * 0.82)
                .max_by(|a, b| a.bbox.w.total_cmp(&b.bbox.w))
            else {
                obstacles.push(rect);
                continue;
            };
            let base = main.bbox.y + 0.85 * main.size / h;
            let prose_count = slice
                .iter()
                .filter(|b| is_word(b) && b.size >= main.size * 0.84)
                .map(|b| b.text.chars().filter(|c| c.is_alphabetic()).count())
                .sum::<usize>();
            let is_display = slice.iter().any(|b| b.protected)
                && (prose_count < 5
                    && slice.iter().filter(|b| is_word(b)).all(|b| {
                        !matches!(
                            b.text.trim_matches(|c: char| !c.is_alphabetic()),
                            "is" | "are"
                                | "as"
                                | "for"
                                | "if"
                                | "where"
                                | "with"
                                | "then"
                                | "by"
                                | "of"
                                | "Here"
                                | "and"
                                | "or"
                        )
                    })
                    || (prose_count < 9
                        && slice.len() > 12
                        && slice.iter().any(|b| b.text.contains('='))));
            let prose = !is_display
                && !slice.iter().any(|b| {
                    b.text.contains('@') || b.text.contains("://") || b.text.starts_with("arXiv:")
                })
                && !slice.iter().any(|b| b.text.contains("{v"))
                && rect.h * h < 2.5 * main.size
                && main.size >= 4.5
                && !(page.no == 1
                    && rect.y < 0.28
                    && slice
                        .iter()
                        .filter(|b| {
                            b.size < 0.84 * main.size
                                && b.text.contains(|c: char| c.is_ascii_digit())
                        })
                        .count()
                        >= 2);
            if !prose {
                obstacles.push(rect);
                continue;
            }
            let row = Row {
                runs: slice.to_vec(),
                rect,
                base,
                size: main.size,
                bg: main.bg,
                prose: prose_count >= 4,
            };
            if is_caption(&compose(&row, page, &mut Vec::new())) {
                caption_rows.push(rows.len());
            }
            rows.push(row);
        }
    }

    // Labels such as "Figure 1." may be emitted as separate PDF text runs.
    // Reconstruct their visual row first, then exclude contiguous wrapped
    // caption lines from the translation corpus.
    let mut excluded = std::collections::HashSet::new();
    for first_index in caption_rows {
        if excluded.contains(&first_index) {
            continue;
        }
        let first = &rows[first_index];
        let mut last = first.rect;
        let mut bbox = first.rect;
        excluded.insert(first_index);
        for (index, next) in rows.iter().enumerate().skip(first_index + 1) {
            if excluded.contains(&index) {
                continue;
            }
            let rect = next.rect;
            let inline = (rect.y - last.y).abs() < first.rect.h * 0.6
                && (rect.x - last.right()).abs() < 0.035;
            let wrapped = (rect.x - first.rect.x).abs() < 0.025
                && (rect.y - last.bottom()).abs() < first.rect.h * 0.52
                && (next.size - first.size).abs() < 0.65;
            if inline || wrapped {
                excluded.insert(index);
                bbox = bbox.union(rect);
                last = rect;
            }
        }
        obstacles.push(bbox);
    }
    (
        rows.into_iter()
            .enumerate()
            .filter_map(|(index, row)| (!excluded.contains(&index)).then_some(row))
            .collect(),
        obstacles,
    )
}

fn cohere(prev: &Row<'_>, next: &Row<'_>, rect: Rect, page: &Page) -> bool {
    let em = prev.size;
    let pitch = (next.base - prev.base) * page.height / em;
    let offset = (next.rect.x - rect.x) * page.width / em;
    let overlap = next.rect.right().min(rect.right()) - next.rect.x.max(rect.x);
    if (next.size - em).abs() > 0.078 * em
        || next.bg != prev.bg
        || !(0.79..=1.68).contains(&pitch)
        || offset < -2.35
        || (offset > 0.55
            && !((next.rect.x - prev.rect.x).abs() * page.width < 0.35 * em
                || prev.runs[0].text == "•" && offset < 1.8))
        || overlap * page.width < 0.4 * em
        || (is_caption(&next.runs[0].text) && next.runs[0].text.len() > 14)
        || next.runs[0].text == "•"
    {
        return false;
    }
    let ending = prev.runs.last().unwrap().text.trim_end();
    if ending.ends_with(['.', '!', '?', ':']) && prev.rect.w < rect.w.max(next.rect.w) * 0.78 {
        return false;
    }
    if prev.rect.w < next.rect.w * 0.56 && !ending.ends_with('-') {
        return false;
    }
    true
}

fn punctuation(s: &str) -> bool {
    matches!(s, "." | "," | ";" | ":" | "!" | "?" | "，" | "。" | "–")
}
fn math_flags(row: &Row<'_>) -> Vec<bool> {
    let r = &row.runs;
    let mut flags = r
        .iter()
        .map(|b| {
            b.protected
                || b.text.contains([
                    '∫', '∏', '∂', '∑', '∞', '√', '∇', '∈', '≪', '≫', '∝', 'ℏ', '≃',
                ])
                || b.text
                    .chars()
                    .all(|c| matches!(c,'α'..='ω' | 'Α'..='Ω' | 'ϕ'))
        })
        .collect::<Vec<_>>();
    // Promote adjacent roman operators/numbers to the math island. Exclude
    // sentence punctuation and brackets that enclose prose, e.g. "(we take …)".
    let mut weak = vec![false; r.len()];
    for (i, b) in r.iter().enumerate() {
        let t = b.text.as_str();
        let script = b.size < row.size * 0.86;
        let alone =
            t.len() == 1 && t.as_bytes()[0].is_ascii_alphabetic() && !matches!(t, "a" | "A" | "I");
        weak[i] = script
            || function(t)
            || alone
            || t.contains(['ˆ', '˜', '⃗', '̄'])
            || (!t.chars().any(char::is_alphabetic) && !punctuation(t) && !t.contains(['[', ']']));
        if t == "•" {
            weak[i] = false;
            flags[i] = false;
        }
        if (t.starts_with('[') && i > 0 && r[i - 1].text.contains('∈'))
            || (t == "]"
                && r[..i]
                    .iter()
                    .rev()
                    .take_while(|b| !is_word(b))
                    .any(|b| b.text.contains('∈')))
        {
            weak[i] = true;
        }
        if !b.protected
            && t.chars().all(|c| c.is_ascii_digit())
            && i > 0
            && r[i - 1].text.ends_with('[')
        {
            weak[i] = false;
        }
        if !b.protected && matches!(t, "(" | ")") {
            let paired = |b: &&Block| !is_word(b) || b.size < row.size * 0.85;
            let has_pair = if t == "(" {
                r[i + 1..]
                    .iter()
                    .take_while(|b| paired(b))
                    .any(|b| b.text.contains(')'))
            } else {
                r[..i]
                    .iter()
                    .rev()
                    .take_while(|b| paired(b))
                    .any(|b| b.text.contains('('))
            };
            weak[i] = has_pair;
        }
    }
    for i in 1..r.len() {
        if weak[i] && flags[i - 1] {
            flags[i] = true;
        }
    }
    for i in (0..r.len().saturating_sub(1)).rev() {
        if weak[i] && flags[i + 1] {
            flags[i] = true;
        }
    }
    for i in 0..r.len() {
        if punctuation(&r[i].text)
            && !((r[i].protected || r[i].text == ";")
                && i > 0
                && i + 1 < r.len()
                && flags[i - 1]
                && flags[i + 1])
        {
            flags[i] = false;
        } else if r[i].text == ";" && i > 0 && i + 1 < r.len() && flags[i - 1] && flags[i + 1] {
            flags[i] = true;
        }
    }
    flags
}

fn join_text(s: &mut String, t: &str, space: bool) {
    if space
        && !s.is_empty()
        && !s.ends_with([' ', '(', '[', '{', '“', '/'])
        && !t.starts_with([',', '.', ')', ']', ';', ':', '!', '?', '”', '/'])
    {
        s.push(' ');
    }
    s.push_str(t);
}

fn formula_text(group: &[&Block], row: &Row<'_>, h: f32) -> String {
    let mut s = String::new();
    let mut prev_script = ' ';
    let mut i = 0;
    while i < group.len() {
        let b = group[i];
        i += 1;
        // Stacked numerator over a radical, e.g. the normalization of a
        // quantum state. The visual form always comes from the original PDF.
        if b.text == "√" && i + 1 < group.len() {
            let (top, btm) = (group[i], group[i + 1]);
            if cy(top.bbox) < cy(b.bbox)
                && cy(btm.bbox) > cy(b.bbox)
                && top.bbox.right() > btm.bbox.x
                && top.bbox.x < btm.bbox.right()
            {
                s.push_str(&format!("{}/√{}", top.text, btm.text));
                i += 2;
                continue;
            }
        }
        let base = b.bbox.y + 0.85 * b.size / h;
        let script = if b.size < row.size * 0.86 && (base - row.base).abs() * h > row.size * 0.08 {
            if base > row.base {
                '_'
            } else {
                '^'
            }
        } else {
            ' '
        };
        if script != ' ' && script != prev_script && !s.is_empty() {
            s.push(script);
        }
        s.push_str(&b.text);
        prev_script = script;
    }
    s
}

fn push_wrapped(text: &mut String, next: &str) {
    if text.ends_with(['-', '\u{ad}']) && next.starts_with(|c: char| c.is_ascii_lowercase()) {
        // Soft hyphenation, except common genuine compound prefixes.
        let prefix = text
            .trim_end_matches(['-', '\u{ad}'])
            .split_whitespace()
            .last()
            .unwrap_or("");
        if prefix.ends_with("ly") {
            text.pop();
            text.push(' ');
        } else if !matches!(
            prefix,
            "non"
                | "self"
                | "time"
                | "data"
                | "single"
                | "multi"
                | "two"
                | "three"
                | "high"
                | "low"
                | "state"
                | "first"
                | "second"
                | "well"
                | "real"
                | "room"
                | "spin"
                | "few"
                | "long"
                | "short"
                | "pre"
                | "post"
                | "physics"
                | "machine"
        ) {
            text.pop();
        }
        text.push_str(next);
    } else {
        join_text(text, next, true);
    }
}

fn compose(row: &Row<'_>, page: &Page, anchors: &mut Vec<Anchor>) -> String {
    let r = &row.runs;
    let flags = math_flags(row);
    let mut s = String::new();
    let mut i = 0;
    while i < r.len() {
        let b = r[i];
        let gap = if i == 0 {
            0.
        } else {
            (b.bbox.x - r[i - 1].bbox.right()) * page.width / row.size
        };
        if !flags[i] {
            join_text(
                &mut s,
                &b.text,
                gap > 0.12 || (i > 0 && flags[i - 1] && b.text.starts_with(char::is_alphabetic)),
            );
            i += 1;
            continue;
        }
        let start = i;
        let mut rect = b.bbox;
        i += 1;
        while i < r.len() && flags[i] && (r[i].bbox.x - rect.right()) * page.width < row.size * 0.78
        {
            rect = rect.union(r[i].bbox);
            i += 1;
        }
        // A slanted glyph can overhang its nominal advance. Limit padding to
        // half the adjacent whitespace, especially before commas and periods.
        let left = if start > 0 {
            r[start - 1].bbox.right()
        } else {
            0.
        };
        let right = r.get(i).map_or(1., |b| b.bbox.x);
        let pad = 0.10 * row.size / page.width;
        let dx = pad.min((rect.x - left).max(0.) * 0.74);
        rect.w += dx + pad.min((right - rect.right()).max(0.) * 0.74);
        rect.x -= dx;
        let marker = format!("{{v{}}}", anchors.len());
        let space = gap > 0.09 || s.ends_with(char::is_alphabetic);
        join_text(&mut s, &marker, space);
        anchors.push(Anchor {
            text: formula_text(&r[start..i], row, page.height),
            source: Some(rect.clip()),
            baseline: row.base,
        });
    }
    s
}

fn citations(text: &str, anchors: &mut Vec<Anchor>) -> String {
    let mut s = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('[') {
        let Some((inside, tail)) = after.split_once(']') else {
            break;
        };
        s.push_str(before);
        if inside.len() < 100
            && inside.contains(|c: char| c.is_ascii_digit())
            && inside
                .chars()
                .all(|c| c.is_ascii_digit() || " ,–—-;".contains(c))
        {
            s.push_str(&format!("{{v{}}}", anchors.len()));
            anchors.push(Anchor {
                text: format!("[{inside}]"),
                source: None,
                baseline: 0.,
            });
            rest = tail;
        } else {
            s.push('[');
            rest = after;
        }
    }
    s.push_str(rest);
    s
}

fn is_heading(t: &str) -> bool {
    let head = t.split_whitespace().next().unwrap_or_default();
    let numbered = head.ends_with('.')
        && head.len() < 7
        && head[..head.len() - 1]
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        || head.starts_with(|c: char| c.is_ascii_digit())
            && head.chars().all(|c| c.is_ascii_digit() || c == '.');
    t.len() < 140
        && !t.ends_with(['.', ',', ';'])
        && (numbered
            || !t.contains(|c: char| c.is_ascii_lowercase())
            || matches!(
                t.to_ascii_lowercase().as_str(),
                "introduction"
                    | "abstract"
                    | "discussion"
                    | "results"
                    | "background"
                    | "methods"
                    | "conclusions"
                    | "references"
                    | "acknowledgments"
                    | "conclusion"
            ))
}

pub(super) fn paragraphs(page: &Page) -> Vec<Paragraph> {
    let (rows, obstacles) = rows(page);
    let bounds = rows.iter().map(|r| r.rect).collect::<Vec<_>>();
    let mut order = (0..rows.len()).collect::<Vec<_>>();
    order_columns(&bounds, &mut order, 3);
    let mut out = vec![];
    let mut pos = 0;
    let mut section = String::new();
    while pos < order.len() {
        let start = pos;
        let first = &rows[order[start]];
        let mut rect = first.rect;
        let mut count = first.runs.iter().map(|b| b.text.len()).sum::<usize>();
        pos += 1;
        while pos < order.len() {
            let next = &rows[order[pos]];
            let prev = &rows[order[pos - 1]];
            if !cohere(prev, next, rect, page) {
                break;
            }
            let union = rect.union(next.rect);
            if obstacles
                .iter()
                .any(|&r| intersects(union, r) && union.contains(cx(r), cy(r)))
            {
                break;
            }
            let n = next.runs.iter().map(|b| b.text.len()).sum::<usize>();
            if count + n > 3000 || (count > 1600 && prev.runs.last().unwrap().text.ends_with('.')) {
                break;
            }
            rect = union;
            count += n;
            pos += 1;
        }
        let ids = &order[start..pos];
        if !ids.iter().any(|&i| rows[i].prose) {
            continue;
        }
        let mut anchors = vec![];
        let mut raw = String::new();
        for &i in ids {
            push_wrapped(&mut raw, &compose(&rows[i], page, &mut anchors));
        }
        if raw.trim().is_empty() || super::client::is_mostly_cjk(&raw) {
            continue;
        }
        let prompt = citations(&raw, &mut anchors);
        let Some((en, _)) = expand(&prompt, &anchors) else {
            continue;
        };
        let title = page.no == 1 && rect.y < 0.22 && first.size >= 11.5;
        let heading = (ids.len() == 1 && is_heading(&en)) || title;
        let centered = heading
            && ([0.5, 0.285, 0.715]
                .iter()
                .any(|x| (cx(rect) - x).abs() < 0.036));
        if heading {
            section = en.clone();
        }
        let indent = if ids.len() > 1 && (first.rect.x - rect.x) * page.width > first.size * 0.45 {
            (first.rect.x - rect.x) * page.width / first.size
        } else {
            0.
        };
        let mut area = rect;
        // If the last source line is short, use only confirmed free space
        // on its own side of the gutter. Never grow into a figure/equation.
        if ids.len() == 1 && !centered && first.bg.is_none() {
            let mut right = rect.right();
            for other in &bounds {
                if (other.x - rect.x).abs() * page.width < first.size * 0.44
                    && other.w >= rect.w
                    && (other.y - rect.y).abs() < 0.22
                    && !(rect.right() < 0.5 && other.right() > 0.51)
                {
                    right = right.max(other.right());
                }
            }
            for o in obstacles.iter().chain(&bounds) {
                if o.x >= rect.right() && o.y < rect.bottom() && o.bottom() > rect.y {
                    right = right.min(o.x - 0.22 * first.size / page.width);
                }
            }
            area.w = area.w.max(right - rect.x);
        }
        // Only the lower paragraph may claim the top of a gap. Keep the
        // extra leading modest so source and translation stay synchronized.
        if first.bg.is_none() {
            let mut bottom = (rect.bottom() + first.size * 0.54 / page.height).min(1.);
            for o in obstacles.iter().chain(&bounds) {
                if o.y >= rect.bottom() && o.x < area.right() && o.right() > area.x {
                    bottom = bottom.min(o.y - 0.03 * first.size / page.height);
                }
            }
            area.h = area.h.max(bottom - area.y);
        }
        for anchor in &anchors {
            if let Some(r) = anchor.source {
                rect = rect.union(r);
            }
        }
        let delta = Delta {
            id: format!("p_{}_{start:05}", page.no),
            page: page.no,
            rect,
            en,
            zh: String::new(),
            size: first.size,
            bg: first.bg,
            flow: Some(Flow {
                math: vec![],
                indent,
                centered,
                heading,
                area,
            }),
        };
        out.push(Paragraph {
            delta,
            prompt,
            anchors,
            context: section.clone(),
        });
    }
    out
}

/// Permit genuine reordering, adjacent markers and markers at either end.
/// A missing, foreign or repeated marker invalidates the whole answer.
fn expand(text: &str, anchors: &[Anchor]) -> Option<(String, Vec<InlineMath>)> {
    let mut out = String::new();
    let mut used = vec![false; anchors.len()];
    let mut math = vec![];
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once("{v") {
        let (id, after) = tail.split_once('}')?;
        let n = id.parse::<usize>().ok()?;
        let a = anchors.get(n)?;
        if used[n] || id != n.to_string() {
            return None;
        }
        used[n] = true;
        out.push_str(before);
        let start = out.len();
        out.push_str(&a.text);
        if let Some(source) = a.source {
            math.push(InlineMath {
                range: start..out.len(),
                source,
                baseline: a.baseline,
            });
        }
        rest = after;
    }
    out.push_str(rest);
    used.iter().all(|x| *x).then_some((out, math))
}

impl Paragraph {
    pub fn assign(&mut self, answer: &str) -> bool {
        let normalized = answer.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some((zh, math)) = expand(&normalized, &self.anchors) else {
            return false;
        };
        if zh.is_empty() {
            return false;
        }
        self.delta.zh = zh;
        self.delta.flow.as_mut().unwrap().math = math;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(text: &str, x: f32, y: f32, w: f32) -> Block {
        Block {
            bbox: Rect { x, y, w, h: 0.012 },
            text: text.into(),
            size: 10.,
            protected: false,
            bg: None,
        }
    }

    #[test]
    fn captions_split_across_pdf_runs_and_wrapped_lines_are_excluded() {
        let blocks = vec![
            block("Figure", 0.1, 0.25, 0.04),
            block("1.", 0.145, 0.25, 0.012),
            block("Comparison", 0.162, 0.25, 0.09),
            block("between two methods", 0.1, 0.267, 0.15),
            block("We estimate the magnetic field", 0.1, 0.29, 0.22),
        ];
        let page = Page {
            no: 3,
            width: 600.,
            height: 800.,
            runs: blocks.clone(),
            blocks,
            ..Default::default()
        };
        let (rows, obstacles) = rows(&page);
        assert_eq!(rows.len(), 1);
        assert!(rows[0]
            .runs
            .iter()
            .any(|run| run.text == "We estimate the magnetic field"));
        assert!(obstacles
            .iter()
            .any(|rect| rect.y <= 0.25 && rect.bottom() >= 0.278));
    }

    #[test]
    fn spaced_formula_fragments_do_not_orphan_same_line_prose() {
        let mut blocks = vec![
            block("The decomposition algorithm gives", 0.10, 0.78, 0.35),
            block("G~=U", 0.455, 0.78, 0.035),
            block("V^T", 0.510, 0.78, 0.035),
            block(".", 0.550, 0.78, 0.006),
            block("The use of", 0.560, 0.78, 0.10),
            block("RSVD reduces computational overhead.", 0.10, 0.795, 0.40),
        ];
        blocks[1].protected = true;
        blocks[2].protected = true;
        for b in &mut blocks {
            b.size = 8.97;
        }
        let page = Page {
            no: 4,
            width: 600.,
            height: 800.,
            runs: blocks.clone(),
            blocks,
            ..Default::default()
        };

        let paragraphs = paragraphs(&page);
        assert_eq!(paragraphs.len(), 1);
        assert!(paragraphs[0].prompt.contains("The use of RSVD"));
        assert_eq!(paragraphs[0].anchors.len(), 2);
    }

    #[test]
    fn numeric_citations_remain_reorderable_anchors() {
        let mut anchors = Vec::new();
        let prompt = citations(
            "Earlier studies [12, 13] established this result.",
            &mut anchors,
        );
        assert_eq!(prompt, "Earlier studies {v0} established this result.");
        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0].text, "[12, 13]");

        let (translated, math) = expand("该结果已由相关研究{v0}证实。", &anchors).unwrap();
        assert_eq!(translated, "该结果已由相关研究[12, 13]证实。");
        assert!(math.is_empty());
    }
}
