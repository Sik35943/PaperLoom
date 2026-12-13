//! Translation units with fixed source-PDF gaps for inline math. Only the
//! prose regions become deltas, so the same geometry is used when reading,
//! previewing and exporting a document.
use super::delta::Delta;
use crate::pdf::{Block, Page, Rect};

pub(super) struct Unit {
    pub spans: Vec<Delta>,
    joint_source: Option<String>,
}
fn text_span(page: &Page, i: usize) -> Delta {
    let b = &page.blocks[i];
    Delta {
        id: format!("b_{}_{i}", page.no),
        page: page.no,
        rect: b.bbox,
        en: b.text.clone(),
        zh: String::new(),
        size: b.size,
        bg: b.bg,
        flow: None,
    }
}

fn prose(b: &Block, precise: bool) -> bool {
    if b.protected || !b.text.chars().any(char::is_alphabetic) {
        return false;
    }
    let n = b.text.chars().count();
    n >= 4
        && (!precise
            || !(b.text.contains(['=', '±', '∝', '≤', '≥', '∈', '∼']) || (n < 12 && b.size < 9.)))
}

// A box may consist of several font runs, including elevated and lowered
// scripts. Keep it only if the next prose starts on the same baseline and
// neither prose mask would overlap the original vector content.
fn next_span(page: &Page, start: usize) -> Option<usize> {
    let left = &page.blocks[start];
    let line = left.bbox;
    let em = left.size / page.width.max(1.);
    let mut math: Option<Rect> = None;
    for (i, item) in page.blocks.iter().enumerate().skip(start + 1).take(32) {
        let b = item.bbox;
        let edge = math.map_or(line.right(), Rect::right);
        if b.x < line.right() - 0.00001
            || b.x - edge > 1.2 * em
            || b.bottom() < line.y - line.h * 0.45
            || b.y > line.bottom() + line.h * 0.45
        {
            return None;
        }
        if item.protected {
            if b.h > line.h * 2.5 || b.w > 0.45 {
                return None;
            }
            math = Some(math.map_or(b, |r| r.union(b)));
        } else {
            let slot = math?;
            return (b.x + 0.00001 >= slot.right()
                && (line.y - b.y).abs() <= line.h * 0.35
                && (line.h - b.h).abs() <= line.h * 0.35
                && !item.text.contains("{v")
                && item.text.chars().any(char::is_alphabetic))
            .then_some(i);
        }
    }
    None
}

impl Unit {
    pub fn at(page: &Page, i: &mut usize, precise: bool) -> Option<Self> {
        let mut j = *i;
        *i += 1;
        let first = &page.blocks[j];
        if !prose(first, precise) {
            return None;
        }
        let mut joint_source = None;
        let mut spans = vec![text_span(page, j)];
        if precise && !first.text.contains("{v") {
            while let Some(next) = next_span(page, j) {
                let source = joint_source.get_or_insert_with(|| first.text.clone());
                source.push_str(&format!(" {{v{}}} ", spans.len() - 1));
                source.push_str(&page.blocks[next].text);
                spans.push(text_span(page, next));
                j = next;
                *i = next + 1;
            }
        }
        Some(Self {
            spans,
            joint_source,
        })
    }
    pub fn source(&self) -> &str {
        self.joint_source.as_deref().unwrap_or(&self.spans[0].en)
    }
    pub fn assign(&mut self, answer: &str) -> bool {
        if self.spans.len() == 1 {
            self.spans[0].zh = answer.to_owned();
            return !answer.trim().is_empty();
        }
        let mut rest = answer;
        let last = self.spans.len() - 1;
        for (ix, slot) in self.spans.iter_mut().enumerate() {
            let part = if ix < last {
                let Some((left, right)) = rest.split_once(&format!("{{v{ix}}}")) else {
                    return false;
                };
                rest = right;
                left.trim()
            } else {
                rest.trim()
            };
            if part.is_empty() || part.contains("{v") {
                return false;
            }
            slot.zh = part.to_owned();
        }
        true
    }
}
