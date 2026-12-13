//! Paragraph compositor shared by the desktop reader, selections and PDF
//! exporter. All measurements use source points until the final normalization.
use super::delta::{char_advance, Delta, InlineMath, METRICS, NO_LINE_END, NO_LINE_START};
use crate::pdf::Rect;
use std::ops::Range;

#[derive(Debug, Clone)]
pub struct Run {
    pub range: Range<usize>,
    pub rect: Rect,
    pub baseline: f32,
    pub source: Option<Rect>,
    pub row: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub size: f32,
    pub runs: Vec<Run>,
    pub overflow: bool,
}

struct Atom {
    range: Range<usize>,
    width: f32,
    above: f32,
    below: f32,
    source: Option<Rect>,
    no_start: bool,
    no_end: bool,
    latin: bool,
    blank: bool,
    newline: bool,
}

fn text_atom(pos: usize, c: char) -> Atom {
    Atom {
        range: pos..pos + c.len_utf8(),
        width: char_advance(c, &METRICS),
        above: 0.85,
        below: 0.23,
        source: None,
        no_start: NO_LINE_START.contains(c),
        no_end: NO_LINE_END.contains(&c),
        latin: c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '-' | '+' | '’'),
        blank: c == ' ',
        newline: c == '\n',
    }
}

const MATH_GAP: f32 = 0.115;

fn math_atom(m: &InlineMath, w: f32, h: f32, size: f32) -> Atom {
    let source = m.source.clip();
    let above = ((m.baseline - source.y) * h / size).clamp(0., source.h * h / size);
    Atom {
        range: m.range.clone(),
        width: source.w * w / size + MATH_GAP * 2.,
        above,
        below: (source.h * h / size - above).max(0.),
        source: Some(source),
        no_start: false,
        no_end: false,
        latin: false,
        blank: false,
        newline: false,
    }
}

fn atoms(d: &Delta, w: f32, h: f32, em: f32) -> Vec<Atom> {
    let mut out = Vec::new();
    let mut start = 0;
    if let Some(flow) = &d.flow {
        for m in &flow.math {
            if m.range.start < start
                || m.range.is_empty()
                || d.zh.get(m.range.clone()).is_none()
                || m.source.w <= 0.
                || m.source.h <= 0.
            {
                continue;
            }
            out.extend(
                d.zh[start..m.range.start]
                    .char_indices()
                    .map(|(i, c)| text_atom(start + i, c)),
            );
            out.push(math_atom(m, w, h, em));
            start = m.range.end;
        }
    }
    out.extend(
        d.zh[start..]
            .char_indices()
            .map(|(i, c)| text_atom(start + i, c)),
    );
    // Western acronyms, numbers with decimals and compact bracketed
    // references travel as a unit whenever there is room on a fresh line.
    let mut inside = None;
    for i in 0..out.len() {
        let token = &d.zh[out[i].range.clone()];
        if token == "[" {
            inside = Some(i);
        }
        if let Some(open) = inside {
            if token == "]" {
                if i - open < 23 {
                    for a in &mut out[open..i] {
                        a.no_end = true;
                    }
                }
                inside = None;
            } else if i - open > 24 || out[i].source.is_some() {
                inside = None;
            }
        }
        if i > 0
            && i + 1 < out.len()
            && matches!(token, "." | "," | "–")
            && out[i - 1].latin
            && out[i + 1].latin
        {
            out[i].latin = true;
        }
    }
    keep_citations_together(&d.zh, &mut out);
    out
}

fn keep_citations_together(text: &str, atoms: &mut [Atom]) {
    const PREFIXES: [&str; 12] = [
        "supplementary figure",
        "supplementary fig.",
        "supplementary table",
        "figure",
        "section",
        "appendix",
        "algorithm",
        "equation",
        "table",
        "fig.",
        "eq.",
        "sec.",
    ];
    let lower = text.to_ascii_lowercase();
    for prefix in PREFIXES {
        for (start, _) in lower.match_indices(prefix) {
            let before_ok = start == 0
                || text[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_ascii_alphanumeric());
            if !before_ok {
                continue;
            }
            let mut end = start + prefix.len();
            if end == text.len() || !text[end..].chars().next().is_some_and(char::is_whitespace) {
                continue;
            }
            while end < text.len() {
                let Some(c) = text[end..].chars().next() else {
                    break;
                };
                if !c.is_whitespace() {
                    break;
                }
                end += c.len_utf8();
            }
            let Some(next) = text[end..].chars().next() else {
                continue;
            };
            if !(next.is_ascii_digit()
                || next == '('
                || matches!(next, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M'))
            {
                continue;
            }
            // Forbid a line break after the abbreviation or its separating
            // space, so labels such as "Fig. 3" stay readable as a unit.
            for atom in atoms.iter_mut().filter(|atom| atom.range.start < end) {
                if atom.range.end > start && atom.source.is_none() {
                    atom.no_end = true;
                }
            }
        }
    }
}

#[derive(Debug)]
struct Line {
    range: Range<usize>,
    width: f32,
    above: f32,
    below: f32,
    indent: f32,
}

fn wrap(a: &[Atom], limit: f32, indent: f32) -> Option<Vec<Line>> {
    let mut lines = vec![];
    let mut start = 0;
    while start < a.len() {
        let left = if start == 0 {
            indent.min(limit * 0.2)
        } else {
            0.
        };
        let mut end = start;
        let mut width = 0.;
        let mut last_break = None;
        while end < a.len() && !a[end].newline {
            let next = width + a[end].width;
            if next > limit - left + 0.0001 {
                if let Some((at, w)) = last_break {
                    end = at;
                    width = w;
                }
                if end == start {
                    return None;
                }
                break;
            }
            width = next;
            end += 1;
            if end < a.len()
                && !a[end].no_start
                && !a[end - 1].no_end
                && !(a[end - 1].latin && a[end].latin)
                && !a[end].blank
            {
                last_break = Some((end, width));
            }
        }
        let mut above = 0.85f32;
        let mut below = 0.23f32;
        for atom in &a[start..end] {
            above = above.max(atom.above);
            below = below.max(atom.below);
        }
        lines.push(Line {
            range: start..end,
            above,
            below,
            width,
            indent: left,
        });
        start = end + usize::from(a.get(end).is_some_and(|x| x.newline));
    }
    Some(lines)
}

impl Delta {
    pub fn area(&self) -> Rect {
        self.flow
            .as_ref()
            .map(|f| f.area.clip())
            .filter(|a| a.w > 0. && a.h > 0.)
            .unwrap_or(self.rect)
    }

    /// When no legible solution exists the reader offers a full paragraph
    /// and the exporter retains it in a PDF note. Never silently truncate.
    pub fn typeset(&self, w: f32, h: f32) -> Layout {
        let area = self.area();
        let em = if self.size > 0. { self.size } else { 12. };
        let mut result = Layout {
            size: em,
            overflow: true,
            ..Default::default()
        };
        if w <= 0. || h <= 0. || area.w <= 0. || area.h <= 0. || self.zh.is_empty() {
            return result;
        }
        let data = atoms(self, w, h, em);
        let centered = self.flow.as_ref().is_some_and(|f| f.centered);
        let indent = self.flow.as_ref().map_or(0., |f| f.indent.clamp(0., 2.));
        let width = area.w * w;
        let height = area.h * h;
        let floor = if self.flow.is_some() {
            (em * 0.79).max(7.5).min(em)
        } else {
            0.1
        };
        let target = if self.flow.as_ref().is_some_and(|f| f.heading) {
            em * 1.06
        } else {
            em
        };
        let try_size = |size: f32| -> Option<(Vec<Line>, f32)> {
            let lines = wrap(&data, (width / size - 0.08).max(0.), indent)?;
            let body = lines.iter().map(|l| l.above + l.below).sum::<f32>();
            let gaps = lines.len().saturating_sub(1) as f32;
            let available = height / size - body;
            if available + 0.002 < gaps * 0.045 {
                return None;
            }
            let leading = (available / gaps.max(1.)).clamp(0., 0.39);
            Some((lines, leading))
        };
        let (size, (lines, leading)) = if let Some(fit) = try_size(target) {
            (target, fit)
        } else {
            let Some(mut fit) = try_size(floor) else {
                return result;
            };
            let (mut lo, mut hi) = (floor, target);
            for _ in 0..9 {
                let mid = (lo + hi) * 0.5;
                if let Some(next) = try_size(mid) {
                    fit = next;
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            (lo, fit)
        };
        result.overflow = false;
        result.size = size;
        let mut top = area.y * h;
        for (row, line) in lines.iter().enumerate() {
            let mut x = area.x * w
                + if centered {
                    ((width - line.width * size) * 0.5).max(0.)
                } else {
                    line.indent * size
                };
            let baseline = top + line.above * size;
            for atom in &data[line.range.clone()] {
                let math = atom.source.is_some();
                let pad = if math { MATH_GAP * size } else { 0. };
                let rect = Rect {
                    x: (x + pad) / w,
                    y: (baseline - atom.above * size) / h,
                    w: (atom.width * size - 2. * pad) / w,
                    h: (atom.above + atom.below) * size / h,
                };
                if let Some(last) = result
                    .runs
                    .last_mut()
                    .filter(|r| !math && r.source.is_none() && r.row == row)
                {
                    last.range.end = atom.range.end;
                    last.rect.w = rect.right() - last.rect.x;
                } else {
                    result.runs.push(Run {
                        rect,
                        baseline: baseline / h,
                        range: atom.range.clone(),
                        source: atom.source,
                        row,
                    });
                }
                x += atom.width * size;
            }
            top = baseline + (line.below + leading) * size;
        }
        result
    }
}

impl Run {
    pub fn range_rect(&self, text: &str, range: &Range<usize>) -> Option<Rect> {
        if range.end <= self.range.start || range.start >= self.range.end {
            return None;
        }
        if self.source.is_some() || (range.start <= self.range.start && range.end >= self.range.end)
        {
            return Some(self.rect);
        }
        let mut total = 0.;
        let mut left = 0.;
        let mut right = 0.;
        for (i, c) in text.get(self.range.clone())?.char_indices() {
            let advance = char_advance(c, &METRICS);
            let start = i + self.range.start;
            if start + c.len_utf8() <= range.start {
                left += advance;
            }
            if start < range.end {
                right += advance;
            }
            total += advance;
        }
        (total > 0. && right > left).then_some(Rect {
            x: self.rect.x + left * self.rect.w / total,
            w: (right - left) * self.rect.w / total,
            ..self.rect
        })
    }

    pub fn offset_for_x(&self, text: &str, x: f32) -> usize {
        if self.source.is_some() {
            return self.range.start;
        }
        let s = &text[self.range.clone()];
        let total = s.chars().map(|c| char_advance(c, &METRICS)).sum::<f32>();
        let mut at = (x - self.rect.x) * total / self.rect.w.max(0.000001);
        let mut result = self.range.start;
        for (i, c) in s.char_indices() {
            result = self.range.start + i;
            at -= char_advance(c, &METRICS);
            if at <= 0. {
                break;
            }
        }
        result
    }
}

impl Layout {
    pub fn span_rects(&self, text: &str, range: Range<usize>) -> Vec<Rect> {
        let mut result = Vec::<Rect>::new();
        let mut row = None;
        for run in &self.runs {
            let Some(r) = run.range_rect(text, &range) else {
                continue;
            };
            if row == Some(run.row) {
                let last = result.last_mut().unwrap();
                *last = last.union(r);
            } else {
                row = Some(run.row);
                result.push(r);
            }
        }
        result
    }

    pub fn locate(&self, text: &str, selected: &[Rect], needle: &str) -> Option<Range<usize>> {
        let needle = needle.trim();
        let target = selected.iter().copied().reduce(Rect::union);
        if !needle.is_empty() {
            let hits = text.match_indices(needle).map(|(i, _)| i..i + needle.len());
            let distance = |r: &Range<usize>| {
                let Some(t) = target else {
                    return 0.;
                };
                let Some(a) = self
                    .span_rects(text, r.clone())
                    .into_iter()
                    .reduce(Rect::union)
                else {
                    return f32::INFINITY;
                };
                (t.x + t.w * 0.5 - a.x - a.w * 0.5).abs()
                    + 4. * (t.y + t.h * 0.5 - a.y - a.h * 0.5).abs()
            };
            if let Some(r) = hits.min_by(|a, b| distance(a).total_cmp(&distance(b))) {
                return Some(r);
            }
        }
        let mut start = usize::MAX;
        let mut end = 0;
        for run in &self.runs {
            let b = run.rect;
            for r in selected {
                if r.y > b.y + b.h * 0.5
                    || r.bottom() < b.y + b.h * 0.5
                    || r.x >= b.right()
                    || r.right() <= b.x
                {
                    continue;
                }
                let a = run.offset_for_x(text, r.x);
                let z = run.offset_for_x(text, r.right() - 0.0001);
                start = start.min(a);
                end = end.max(if run.source.is_some() {
                    run.range.end
                } else {
                    z + text[z..].chars().next()?.len_utf8()
                });
            }
        }
        (start < end).then_some(start..end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translate::delta::Flow;

    fn delta(text: &str, area: Rect) -> Delta {
        Delta {
            id: "test".into(),
            page: 1,
            rect: area,
            en: String::new(),
            zh: text.into(),
            size: 10.,
            bg: None,
            flow: Some(Flow {
                area,
                ..Default::default()
            }),
        }
    }

    #[test]
    fn wrapped_runs_cover_each_source_character_once() {
        let text = "研究结果显示，Quantum sensing methods improve the estimate. 该方法还保留引用 [12, 13]。";
        let d = delta(
            text,
            Rect {
                x: 0.1,
                y: 0.1,
                w: 0.25,
                h: 0.8,
            },
        );
        let layout = d.typeset(600., 800.);
        assert!(!layout.overflow);
        let mut runs = layout.runs.iter().collect::<Vec<_>>();
        runs.sort_by_key(|run| run.range.start);
        let mut cursor = 0;
        let mut reconstructed = String::new();
        for run in runs {
            assert_eq!(run.range.start, cursor);
            reconstructed.push_str(&d.zh[run.range.clone()]);
            cursor = run.range.end;
        }
        assert_eq!(cursor, text.len());
        assert_eq!(reconstructed, text);
        assert!(layout
            .runs
            .iter()
            .all(|run| run.rect.w > 0. && run.rect.h > 0.));
        let selected = text.find("Quantum sensing").unwrap();
        let rects = layout.span_rects(text, selected..selected + "Quantum sensing".len());
        assert!(!rects.is_empty());
        assert!(rects.iter().all(|r| r.w < d.area().w));
    }

    #[test]
    fn inline_formula_has_its_original_crop_and_semantic_selection_range() {
        let text = "测得概率 P(d|f) = 0.5 后，模型给出结果。";
        let formula = "P(d|f) = 0.5";
        let start = text.find(formula).unwrap();
        let mut d = delta(
            text,
            Rect {
                x: 0.1,
                y: 0.1,
                w: 0.8,
                h: 0.4,
            },
        );
        let source = Rect {
            x: 0.45,
            y: 0.3,
            w: 0.12,
            h: 0.025,
        };
        d.flow.as_mut().unwrap().math.push(InlineMath {
            range: start..start + formula.len(),
            source,
            baseline: 0.32,
        });
        let layout = d.typeset(600., 800.);
        assert!(!layout.overflow);
        let run = layout.runs.iter().find(|run| run.source.is_some()).unwrap();
        assert_eq!(run.range, start..start + formula.len());
        let actual = run.source.unwrap();
        assert!((actual.x - source.x).abs() < 1e-6);
        assert!((actual.y - source.y).abs() < 1e-6);
        assert!((actual.w - source.w).abs() < 1e-6);
        assert!((actual.h - source.h).abs() < 1e-6);
        assert_eq!(
            &d.zh[run.range.clone()],
            formula,
            "the semantic formula text remains selectable"
        );
        let rects = layout.span_rects(&d.zh, run.range.clone());
        assert_eq!(rects.len(), 1);
        assert!(rects[0].w < 0.2);
    }

    #[test]
    fn impossible_text_fit_reports_overflow_without_partial_runs() {
        let d = delta(
            "无法完整放入的学术段落。",
            Rect {
                x: 0.2,
                y: 0.2,
                w: 0.025,
                h: 0.02,
            },
        );
        let layout = d.typeset(600., 800.);
        assert!(layout.overflow);
        assert!(layout.runs.is_empty());
    }

    #[test]
    fn figure_and_equation_labels_are_kept_with_their_numbers() {
        let text = "See Fig. 3 and Eq. (12).";
        let parts = atoms(&delta(text, Rect::FULL), 600., 800., 10.);
        for number in ["3", "("] {
            let at = text.find(number).unwrap();
            let previous = parts.iter().find(|atom| atom.range.end == at).unwrap();
            assert!(previous.no_end, "no line break before {number}");
        }
    }
}
