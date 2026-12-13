//! Split text runs at math boundaries before joining them into paragraphs.
//! The vector math stays in the source PDF. Only prose rectangles can be painted.
use super::{Block, Rect};

fn is_greek(c: char) -> bool {
    matches!(c, 'Α'..='Ω' | 'α'..='ω')
}

fn is_lhs_head(c: char) -> bool {
    c.is_ascii_alphabetic() || is_greek(c)
}

fn is_lhs_tail(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '²' | '³' | '^')
}

fn is_rel_op(c: char) -> bool {
    matches!(c, '=' | '≈' | '≠' | '≤' | '≥' | '±' | '∝' | '∈' | '∼')
}

fn is_rhs_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || is_greek(c)
        || matches!(
            c,
            '_' | '²' | '³' | '^' | '{' | '}' | '.' | '/' | '(' | ')' | '*' | '×'
        )
}

fn is_bin_op(c: char) -> bool {
    matches!(c, '+' | '−' | '-' | '*' | '/' | '×')
}

/// Zero-regex scanner matching the exact same inline equation grammar as before:
/// `(ident | (digits)) rel_op [+-−]? term (bin_op term)*`
fn find_equations(text: &str) -> Vec<(usize, usize)> {
    let mut matches = Vec::new();
    let bytes = text.as_bytes();
    let mut cursor = 0usize;

    while cursor < text.len() {
        let mut op_pos = None;
        for (off, ch) in text[cursor..].char_indices() {
            if is_rel_op(ch) {
                op_pos = Some((cursor + off, ch.len_utf8()));
                break;
            }
        }
        let Some((op_start, op_len)) = op_pos else {
            break;
        };

        // Scan LHS backward from op_start (skip trailing whitespace)
        let mut lhs_end = op_start;
        while lhs_end > cursor && text[..lhs_end].ends_with(char::is_whitespace) {
            let ch = text[..lhs_end].chars().next_back().unwrap();
            lhs_end -= ch.len_utf8();
        }
        let lhs_start = if lhs_end > cursor && bytes[lhs_end - 1] == b')' {
            let mut p = lhs_end - 1;
            while p > cursor && bytes[p - 1].is_ascii_digit() {
                p -= 1;
            }
            if p < lhs_end - 1 && p > cursor && bytes[p - 1] == b'(' {
                Some(p - 1)
            } else {
                None
            }
        } else {
            let mut p = lhs_end;
            while p > cursor {
                let ch = text[..p].chars().next_back().unwrap();
                if is_lhs_tail(ch) || is_greek(ch) {
                    p -= ch.len_utf8();
                } else {
                    break;
                }
            }
            if p < lhs_end {
                let head = text[p..lhs_end].chars().next().unwrap();
                let word_boundary = p == 0
                    || !text[..p]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_');
                if is_lhs_head(head) && word_boundary {
                    Some(p)
                } else {
                    None
                }
            } else {
                None
            }
        };

        let Some(start) = lhs_start else {
            cursor = op_start + op_len;
            continue;
        };

        // Scan RHS forward from op_start + op_len
        let mut p = op_start + op_len;
        while p < text.len() {
            let ch = text[p..].chars().next().unwrap();
            if ch.is_whitespace() {
                p += ch.len_utf8();
            } else {
                break;
            }
        }
        if p < text.len() {
            let ch = text[p..].chars().next().unwrap();
            if matches!(ch, '+' | '−' | '-') {
                p += ch.len_utf8();
            }
        }
        let term_start = p;
        while p < text.len() {
            let ch = text[p..].chars().next().unwrap();
            if is_rhs_char(ch) {
                p += ch.len_utf8();
            } else {
                break;
            }
        }
        if p == term_start {
            cursor = op_start + op_len;
            continue;
        }
        let mut end = p;

        // Optional repeated `bin_op term`
        loop {
            let mut q = end;
            while q < text.len() {
                let ch = text[q..].chars().next().unwrap();
                if ch.is_whitespace() {
                    q += ch.len_utf8();
                } else {
                    break;
                }
            }
            if q >= text.len() {
                break;
            }
            let op_ch = text[q..].chars().next().unwrap();
            if !is_bin_op(op_ch) {
                break;
            }
            q += op_ch.len_utf8();
            while q < text.len() {
                let ch = text[q..].chars().next().unwrap();
                if ch.is_whitespace() {
                    q += ch.len_utf8();
                } else {
                    break;
                }
            }
            let next_term = q;
            while q < text.len() {
                let ch = text[q..].chars().next().unwrap();
                if is_rhs_char(ch) {
                    q += ch.len_utf8();
                } else {
                    break;
                }
            }
            if q == next_term {
                break;
            }
            end = q;
        }

        matches.push((start, end));
        cursor = end;
    }

    matches
}

pub(super) fn split(
    text: &str,
    bbox: Rect,
    size: f32,
    advances: &[f32],
    bg: Option<[u8; 3]>,
) -> Option<Vec<Block>> {
    if !text.contains(['=', '≈', '≠', '≤', '≥', '±', '∝', '∈', '∼']) {
        return None;
    }
    let found = find_equations(text);
    if found.is_empty() {
        return None;
    }
    let mut blocks = Vec::with_capacity(found.len() * 2 + 1);
    let mut start = 0;
    let total_chars = text.chars().count();
    let has_adv = advances.len() == total_chars + 1 && advances[total_chars] > 0.;
    let mut push = |a: usize, b: usize, protected: bool| {
        let raw = &text[a..b];
        let value = raw.trim();
        if value.is_empty() {
            return;
        }
        let left = a + raw.len() - raw.trim_start().len();
        let right = left + value.len();
        let pos = |i: usize| {
            let index = text[..i].chars().count();
            if has_adv {
                advances[index] / advances[total_chars]
            } else {
                index as f32 / total_chars as f32
            }
        };
        let x = pos(left);
        let w = pos(right) - x;
        if w > 0. {
            blocks.push(Block {
                bbox: Rect {
                    x: bbox.x + bbox.w * x,
                    w: bbox.w * w,
                    ..bbox
                },
                text: value.into(),
                size,
                protected,
                bg,
            });
        }
    };
    for (m_start, m_end) in found {
        push(start, m_start, false);
        push(m_start, m_end, true);
        start = m_end;
    }
    push(start, text.len(), false);
    Some(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_math_in_original_coordinates() {
        let text = "We use E = mc^2 and α ≤ 12 for this test";
        let mut advances = vec![0.];
        for c in text.chars() {
            advances.push(advances.last().unwrap() + if c == 'W' { 2. } else { 1. });
        }
        let nodes = split(text, Rect::FULL, 10., &advances, None).unwrap();
        assert_eq!(nodes.len(), 5);
        assert_eq!(nodes[1].text, "E = mc^2");
        assert_eq!(nodes[3].text, "α ≤ 12");
        assert!(nodes[1].protected && nodes[3].protected);
        assert!((nodes[1].bbox.x - 8. / advances.last().unwrap()).abs() < 0.00001);
        assert!(nodes.windows(2).all(|p| p[0].bbox.right() <= p[1].bbox.x));
    }
}
