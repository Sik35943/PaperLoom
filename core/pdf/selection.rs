//! Keep hit testing in page coordinates and selection in reading order. PDF
//! content streams and OCR results can interleave the two columns of a page.
use super::{Page, Rect, Word};

#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub rects: Vec<Rect>,
    pub text: String,
}
impl Selection {
    pub fn single(rect: Rect, text: String) -> Self {
        Self {
            rects: vec![rect],
            text,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TextIndex {
    // Each line refers to a contiguous slice of the spatially sorted words.
    lines: Vec<Line>,
    order: Vec<usize>,
}
#[derive(Clone, Debug)]
struct Line {
    bbox: Rect,
    start: usize,
    end: usize,
    rank: usize,
    // Extents of the row, including any other columns on that baseline.
    row_top: f32,
    max_bottom: f32,
}
impl Line {
    fn is_vertical_strip(&self) -> bool {
        self.bbox.h > 0.08 && self.bbox.h > self.bbox.w * 2.5
    }
    fn dist_x(&self, x: f32) -> f32 {
        if x < self.bbox.x {
            self.bbox.x - x
        } else if x > self.bbox.right() {
            x - self.bbox.right()
        } else {
            0.
        }
    }
    fn dist_y(&self, y: f32) -> f32 {
        if y < self.bbox.y {
            self.bbox.y - y
        } else if y > self.bbox.bottom() {
            y - self.bbox.bottom()
        } else {
            0.
        }
    }
}

// Locate a persistent gutter, letting titles or wide figures split the page
// into independent bands. Restrict recursion to three cuts per side to avoid
// unbounded work on dense tables. No cut is made for a single isolated gap.
pub(crate) fn order_columns(lines: &[Rect], order: &mut [usize], depth: u8) {
    if order.len() < 4 || depth == 0 {
        return;
    }
    let bounds = order.iter().map(|&i| lines[i]).reduce(Rect::union).unwrap();
    if bounds.w < 0.23 {
        return;
    }
    let mut best = None;
    let mut score = 0;
    for n in 12..=38 {
        let x = bounds.x + bounds.w * n as f32 / 50.;
        let (mut left, mut right) = (0, 0);
        for &i in order.iter() {
            let b = lines[i];
            if b.right() <= x - 0.006 {
                left += 1;
            }
            if b.x >= x + 0.006 {
                right += 1;
            }
        }
        let crossings = order.len() - left - right;
        let value = (left.min(right) * 4 + left + right).saturating_sub(2 * crossings);
        if left.min(right) >= 2 && value > score {
            best = Some(x);
            score = value;
        }
    }
    let Some(x) = best else { return };
    for band in order.split_mut(|&i| {
        let b = lines[i];
        b.x < x + 0.006 && b.right() > x - 0.006
    }) {
        if band.len() < 2 {
            continue;
        }
        let on_right = |i: usize| lines[i].x >= x;
        let split = band.iter().filter(|&&i| !on_right(i)).count();
        if split == 0 || split == band.len() {
            continue;
        }
        band.sort_by_key(|&i| on_right(i));
        let (left, right) = band.split_at_mut(split);
        order_columns(lines, left, depth - 1);
        order_columns(lines, right, depth - 1);
    }
}

impl Page {
    pub(super) fn sort_words(&mut self) {
        let words = &mut self.words;
        words.sort_by(|a, b| a.bbox.y.total_cmp(&b.bbox.y));
        let mut lines = Vec::new();
        let mut start = 0;
        let mut bottom = 0_f32;
        let aspect = if self.width > 0. {
            self.height / self.width
        } else {
            1.
        };
        while start < words.len() {
            let row = words[start].bbox;
            let mut end = start + 1;
            while end < words.len() && words[end].bbox.y - row.y < row.h * 0.46 {
                end += 1;
            }
            words[start..end].sort_by(|a, b| a.bbox.x.total_cmp(&b.bbox.x));
            let mut first = start;
            let mut bbox = words[first].bbox;
            while first < end {
                let mut next = first + 1;
                while next < end {
                    let b = words[next].bbox;
                    if b.x - bbox.right() > (0.87 * row.h * aspect).clamp(0.012, 0.032) {
                        break;
                    }
                    bbox = bbox.union(b);
                    next += 1;
                }
                bottom = bottom.max(bbox.bottom());
                lines.push(Line {
                    bbox,
                    start: first,
                    end: next,
                    rank: 0,
                    row_top: row.y,
                    max_bottom: bottom,
                });
                first = next;
                if first < end {
                    bbox = words[first].bbox;
                }
            }
            start = end;
        }
        let mut order = (0..lines.len()).collect::<Vec<_>>();
        order_columns(
            &lines.iter().map(|l| l.bbox).collect::<Vec<_>>(),
            &mut order,
            3,
        );
        for (rank, &ix) in order.iter().enumerate() {
            lines[ix].rank = rank;
        }
        self.index = TextIndex { lines, order };
    }

    pub fn word_index(&self, x: f32, y: f32) -> Option<usize> {
        let lines = &self.index.lines;
        let end = lines.partition_point(|l| l.row_top <= y);
        for line in lines[..end].iter().rev().take_while(|l| l.max_bottom >= y) {
            if line.bbox.contains(x, y) {
                if let Some(ix) =
                    (line.start..line.end).find(|&ix| self.words[ix].bbox.contains(x, y))
                {
                    return Some(ix);
                }
            }
        }
        None
    }

    fn word_dist_x(b: Rect, x: f32) -> f32 {
        if x < b.x {
            b.x - x
        } else if x > b.right() {
            x - b.right()
        } else {
            0.
        }
    }

    fn nearest_word_in_line(&self, line: &Line, x: f32) -> Option<usize> {
        (line.start..line.end).min_by(|&a, &b| {
            Self::word_dist_x(self.words[a].bbox, x)
                .total_cmp(&Self::word_dist_x(self.words[b].bbox, x))
        })
    }

    /// Tolerant word hit test for starting a drag or double-clicking near a word.
    /// Bridges inter-word spaces, punctuation, and small vertical padding without
    /// crossing column gutters or snapping to rotated margin strips.
    pub fn hit_word(&self, x: f32, y: f32) -> Option<usize> {
        if let Some(ix) = self.word_index(x, y) {
            return Some(ix);
        }
        let best = self
            .index
            .lines
            .iter()
            .filter(|line| {
                if line.is_vertical_strip() {
                    return false;
                }
                let pad_y = (line.bbox.h * 0.45).clamp(0.0025, 0.009);
                let pad_x = (line.bbox.h * 0.75).clamp(0.004, 0.012);
                line.dist_y(y) <= pad_y && line.dist_x(x) <= pad_x
            })
            .min_by(|a, b| {
                let da = (
                    a.dist_y(y),
                    ((a.bbox.y + a.bbox.h * 0.5) - y).abs(),
                    a.dist_x(x),
                );
                let db = (
                    b.dist_y(y),
                    ((b.bbox.y + b.bbox.h * 0.5) - y).abs(),
                    b.dist_x(x),
                );
                da.0.total_cmp(&db.0)
                    .then_with(|| da.1.total_cmp(&db.1))
                    .then_with(|| da.2.total_cmp(&db.2))
            })?;
        self.nearest_word_in_line(best, x)
    }

    /// Smooth word lookup while dragging across spaces, punctuation, margins, or
    /// inter-line gaps, staying in the column closest to the cursor.
    pub fn drag_word(&self, x: f32, y: f32, anchor: Option<usize>) -> Option<usize> {
        if let Some(ix) = self.hit_word(x, y) {
            return Some(ix);
        }
        let anchor_vertical = anchor.is_some_and(|idx| {
            let li = self.index.lines.partition_point(|l| l.end <= idx);
            self.index
                .lines
                .get(li)
                .is_some_and(Line::is_vertical_strip)
        });
        let eligible = |line: &&Line| anchor_vertical || !line.is_vertical_strip();

        // First prefer a line in the same vertical row band (allows dragging past line ends).
        let row_line = self
            .index
            .lines
            .iter()
            .filter(eligible)
            .filter(|line| {
                let pad_y = (line.bbox.h * 0.75).clamp(0.004, 0.016);
                line.dist_y(y) <= pad_y
            })
            .min_by(|a, b| {
                a.dist_x(x).total_cmp(&b.dist_x(x)).then_with(|| {
                    ((a.bbox.y + a.bbox.h * 0.5) - y)
                        .abs()
                        .total_cmp(&((b.bbox.y + b.bbox.h * 0.5) - y).abs())
                })
            });
        if let Some(line) = row_line {
            return self.nearest_word_in_line(line, x);
        }

        // Otherwise pick the nearest line vertically in the same column region.
        let near_col = self
            .index
            .lines
            .iter()
            .filter(eligible)
            .filter(|line| line.dist_x(x) <= 0.18)
            .min_by(|a, b| {
                (a.dist_y(y) * 2. + a.dist_x(x)).total_cmp(&(b.dist_y(y) * 2. + b.dist_x(x)))
            })
            .or_else(|| {
                self.index.lines.iter().filter(eligible).min_by(|a, b| {
                    (a.dist_y(y) * 2. + a.dist_x(x)).total_cmp(&(b.dist_y(y) * 2. + b.dist_x(x)))
                })
            })?;
        self.nearest_word_in_line(near_col, x)
    }

    pub fn word(&self, x: f32, y: f32) -> Option<&Word> {
        self.words.get(self.word_index(x, y)?)
    }

    pub fn select_words(&self, a: usize, b: usize) -> Option<Selection> {
        let TextIndex { lines, order } = &self.index;
        let locate = |i| {
            lines
                .get(lines.partition_point(|l| l.end <= i))
                .map(|l| (l.rank, i))
        };
        let (a, b) = (locate(a)?, locate(b)?);
        let ((first, from), (last, to)) = (a.min(b), a.max(b));
        let mut selection = Selection::default();
        for &ix in &order[first..=last] {
            let line = &lines[ix];
            let start = if line.rank == first { from } else { line.start };
            let end = if line.rank == last { to + 1 } else { line.end };
            let words = self.words.get(start..end)?;
            selection
                .rects
                .push(words.iter().map(|w| w.bbox).reduce(Rect::union)?);
            for (offset, word) in words.iter().enumerate() {
                let text = &mut selection.text;
                if offset == 0 && text.ends_with(['-', '\u{00ad}']) {
                    text.pop();
                } else if !text.is_empty()
                    && !(text.ends_with(is_cjk) && word.text.starts_with(is_cjk))
                {
                    text.push(' ');
                }
                text.push_str(&word.text);
                if start + offset != to {
                    if let Some(ch) = word.suffix {
                        text.push(ch);
                    }
                }
            }
        }
        Some(selection)
    }

    pub fn word_range(&self, a: usize, b: usize) -> Option<(Rect, String)> {
        let selection = self.select_words(a, b)?;
        Some((
            selection.rects.into_iter().reduce(Rect::union)?,
            selection.text,
        ))
    }

    /// Collect all words inside `area` in reading order, reconstructing canonical paragraph
    /// text with each word's exact byte range and word index.
    pub fn block_word_spans(&self, area: Rect) -> (String, Vec<(std::ops::Range<usize>, usize)>) {
        let pad_x = 0.004;
        let pad_y = 0.004;
        let mut text = String::new();
        let mut spans = Vec::new();
        for &line_ix in &self.index.order {
            let line = &self.index.lines[line_ix];
            if line.bbox.right() < area.x - pad_x
                || line.bbox.x > area.right() + pad_x
                || line.bbox.bottom() < area.y - pad_y
                || line.bbox.y > area.bottom() + pad_y
            {
                continue;
            }
            for (offset, wi) in (line.start..line.end).enumerate() {
                let word = &self.words[wi];
                let cx = word.bbox.x + word.bbox.w * 0.5;
                let cy = word.bbox.y + word.bbox.h * 0.5;
                if cx < area.x - pad_x
                    || cx > area.right() + pad_x
                    || cy < area.y - pad_y
                    || cy > area.bottom() + pad_y
                {
                    continue;
                }
                if offset == 0 && text.ends_with(['-', '\u{00ad}']) {
                    text.pop();
                } else if !text.is_empty()
                    && !(text.ends_with(is_cjk) && word.text.starts_with(is_cjk))
                {
                    text.push(' ');
                }
                let start = text.len();
                text.push_str(&word.text);
                if let Some(ch) = word.suffix {
                    text.push(ch);
                }
                let end = text.len();
                spans.push((start..end, wi));
            }
        }
        (text, spans)
    }

    /// Merge a reading-order list of word indices into one tight highlight rect per visual line.
    pub fn word_rects_by_line(&self, word_indices: &[usize]) -> Vec<Rect> {
        let lines = &self.index.lines;
        let mut out: Vec<(usize, Rect)> = Vec::new();
        for &wi in word_indices {
            let Some(word) = self.words.get(wi) else {
                continue;
            };
            let li = lines.partition_point(|l| l.end <= wi);
            if let Some((prev_li, prev_rect)) = out.last_mut() {
                if *prev_li == li {
                    *prev_rect = prev_rect.union(word.bbox);
                    continue;
                }
            }
            out.push((li, word.bbox));
        }
        out.into_iter().map(|(_, r)| r).collect()
    }
}

pub(super) fn is_cjk(ch: char) -> bool {
    matches!(ch, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff01}'..='\u{ff60}' | '\u{20000}'..='\u{3134f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_uses_reading_order_and_one_rectangle_per_line() {
        let mut p = Page {
            width: 595.,
            height: 800.,
            ..Default::default()
        };
        for (text, x, y, w) in [
            ("Title", 0.10, 0.05, 0.78),
            ("Right", 0.56, 0.151, 0.33),
            ("First", 0.10, 0.15, 0.32),
            ("second", 0.10, 0.18, 0.31),
            ("next", 0.56, 0.181, 0.30),
            ("Conclusion", 0.10, 0.22, 0.78),
        ] {
            p.index_run(text, Rect { x, y, w, h: 0.018 }, &[]);
        }
        p.sort_words();
        let first = p.word_index(0.2, 0.16).unwrap();
        let second = p.word_index(0.15, 0.19).unwrap();
        let right = p.word_index(0.67, 0.157).unwrap();
        let dragged = p.select_words(second, first).unwrap();
        assert_eq!(dragged.text, "First second");
        assert_eq!(dragged.rects.len(), 2);
        assert!(dragged.rects.iter().all(|b| b.right() < 0.5));
        assert_eq!(p.select_words(right, second).unwrap().text, "second Right");
        assert_eq!(
            p.select_words(0, 5).unwrap().text,
            "Title First second Right next Conclusion"
        );
        assert!(p.word_index(0.49, 0.16).is_none());
        assert!(p.select_words(first, usize::MAX).is_none());
    }

    #[test]
    fn drag_keeps_punctuation_joins_line_breaks_and_selects_chinese_characters() {
        let mut p = Page::default();
        for (text, y) in [
            ("A short, inter-", 0.1),
            ("national study", 0.16),
            ("原文，译文", 0.25),
        ] {
            p.index_run(
                text,
                Rect {
                    x: 0.1,
                    y,
                    w: 0.24,
                    h: 0.032,
                },
                &[],
            );
        }
        p.sort_words();
        assert_eq!(
            p.select_words(0, 4).unwrap().text,
            "A short, international study"
        );
        assert_eq!(p.select_words(8, 5).unwrap().text, "原文，译文");
        assert_eq!(p.word(0.26, 0.26).unwrap().text, "译");
    }

    #[test]
    fn punctuation_splits_words_and_hit_drag_bridge_spaces() {
        let mut p = Page {
            width: 595.,
            height: 800.,
            ..Default::default()
        };
        p.index_run(
            "magnetization.However self-attention 3.14 parameters(MVI)",
            Rect {
                x: 0.10,
                y: 0.20,
                w: 0.70,
                h: 0.015,
            },
            &[],
        );
        // Rotated vertical sidebar strip on the far right margin (must not hijack normal text drag).
        p.index_run(
            "oup",
            Rect {
                x: 0.96,
                y: 0.10,
                w: 0.01,
                h: 0.40,
            },
            &[],
        );
        // Second column line to test column gutter protection.
        p.index_run(
            "LeftCol",
            Rect {
                x: 0.10,
                y: 0.30,
                w: 0.30,
                h: 0.015,
            },
            &[],
        );
        p.index_run(
            "RightCol",
            Rect {
                x: 0.56,
                y: 0.30,
                w: 0.30,
                h: 0.015,
            },
            &[],
        );
        p.sort_words();
        let texts: Vec<&str> = p.words.iter().map(|w| w.text.as_str()).collect();
        assert!(texts.contains(&"magnetization"));
        assert!(texts.contains(&"However"));
        assert!(texts.contains(&"self-attention"));
        assert!(texts.contains(&"3.14"));
        assert!(texts.contains(&"parameters"));
        assert!(texts.contains(&"MVI"));

        // Exact hit on space/period between "magnetization" and "However" is None,
        // while hit_word snaps smoothly to the adjacent word.
        let mag = p
            .words
            .iter()
            .position(|w| w.text == "magnetization")
            .unwrap();
        let how = p.words.iter().position(|w| w.text == "However").unwrap();
        let gap_x = (p.words[mag].bbox.right() + p.words[how].bbox.x) * 0.5;
        let mid_y = p.words[mag].bbox.y + p.words[mag].bbox.h * 0.5;
        assert!(p.word_index(gap_x, mid_y).is_none());
        let snapped = p.hit_word(gap_x, mid_y).unwrap();
        assert!(snapped == mag || snapped == how);

        // Column gutter at x=0.48 stays None for hit_word, but drag_word snaps to closer column.
        assert!(p.hit_word(0.48, 0.307).is_none());
        let left_ix = p.words.iter().position(|w| w.text == "LeftCol").unwrap();
        assert_eq!(p.drag_word(0.45, 0.307, Some(left_ix)), Some(left_ix));

        // Dragging past end of line 0.20 snaps to "MVI", NOT to rotated vertical strip "oup".
        let mvi = p.words.iter().position(|w| w.text == "MVI").unwrap();
        assert_eq!(p.drag_word(0.88, mid_y, Some(mag)), Some(mvi));
    }
}
