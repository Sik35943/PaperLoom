//! One node per source line, preserving Markdown and page/annotation links on edits.
#[derive(Debug)]
pub struct Node {
    pub line: usize,
    pub depth: usize,
    pub page: Option<usize>,
    pub anno_id: Option<i64>,
    pub fig_id: Option<String>,
    pub text: String,
    pub parent: Option<usize>,
}

/// Recover flattened notes where inline `## Title` / `### Sub` / ` - item`
/// were squished onto one line.
pub fn preprocess_lines(note: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (line, raw) in note.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Only split if line contains an embedded ` ## ` or ` ### ` mid-line
        if (trimmed.contains(" ## ") || trimmed.contains(" ### ")) && !trimmed.starts_with("```") {
            let mut rest = trimmed.to_owned();
            rest = rest.replace(" ### ", "\n### ").replace(" ## ", "\n## ");
            for sub in rest.lines() {
                let s = sub.trim();
                if !s.is_empty() && !s.chars().all(|c| c == '#') {
                    out.push((line, s.to_owned()));
                }
            }
        } else {
            out.push((line, raw.to_owned()));
        }
    }
    out
}

pub fn parse_jump_link(url: &str) -> (Option<usize>, Option<i64>, Option<String>) {
    let page = url
        .split_once("page=")
        .and_then(|(_, s)| s.split('&').next()?.parse::<usize>().ok());
    let anno = url
        .split_once("anno=")
        .or_else(|| url.split_once("annoId="))
        .and_then(|(_, s)| s.split('&').next()?.parse::<i64>().ok());
    let fig = url.split_once("fig=").and_then(|(_, s)| {
        let v = s.split('&').next()?.trim();
        (!v.is_empty()).then(|| v.to_owned())
    });
    (page, anno, fig)
}

pub fn tree(note: &str) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut ancestors = vec![];
    let mut heading = 0;
    for (line, raw) in preprocess_lines(note) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        let indent = (raw.len() - raw.trim_start().len()) / 2;
        let depth = if hashes > 0 {
            heading = hashes;
            hashes - 1
        } else {
            heading + indent
        };
        let mut text = trimmed
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .to_owned();
        let mut page = None;
        let mut anno_id = None;
        let mut fig_id = None;
        if let Some(start) = text.find("](pl://jump?") {
            if let Some(end) = text[start..].find(')') {
                let url = &text[start..start + end];
                let (p, a, f) = parse_jump_link(url);
                page = p;
                anno_id = a;
                fig_id = f;
                let open_bracket = text[..start].rfind('[');
                text.replace_range(start..=start + end, "");
                if let Some(ob) = open_bracket {
                    text.remove(ob);
                }
            }
        }
        while ancestors.last().is_some_and(|&(d, _)| d >= depth) {
            ancestors.pop();
        }
        let parent = ancestors.last().map(|&(_, i)| i);
        ancestors.push((depth, nodes.len()));
        nodes.push(Node {
            line,
            depth: ancestors.len() - 1,
            page,
            anno_id,
            fig_id,
            text,
            parent,
        });
    }
    nodes
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub const CARD_WIDTH: usize = 254;

#[derive(Debug)]
pub struct Card {
    pub line: usize,
    pub synthetic: bool,
    pub page: Option<usize>,
    pub anno_id: Option<i64>,
    pub fig_id: Option<String>,
    pub parent: Option<usize>,
    pub depth: usize,
    pub x: usize,
    pub y: usize,
    pub height: usize,
    pub lines: Vec<String>,
    pub descendants: usize,
}

pub struct Graph {
    pub cards: Vec<Card>,
    pub width: usize,
    pub height: usize,
}

fn wrap(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut buf = String::new();
    let mut width = 0;
    for c in text.chars() {
        let units = if c.is_ascii() { 1 } else { 2 };
        if width + units > 30 {
            result.push(std::mem::take(&mut buf));
            width = 0;
        }
        buf.push(c);
        width += units;
    }
    if !buf.is_empty() {
        result.push(buf);
    }
    // Cap card height at 4 wrapped lines so no card becomes a vertical wall of text
    if result.len() > 4 {
        result.truncate(4);
        if let Some(last) = result.last_mut() {
            last.pop();
            last.push('…');
        }
    }
    result
}

/// Split overly long leaf paragraphs (> 68 chars) on colon/dash/sentence boundaries
/// into a concise parent card + compact child leaves for cleaner mindmap layout.
fn split_long_leaf(text: &str) -> Option<(String, Vec<String>)> {
    if text.chars().count() <= 68 {
        return None;
    }
    for sep in ['：', ':'] {
        if let Some((head, tail)) = text.split_once(sep) {
            let hc = head.trim().chars().count();
            if (2..=26).contains(&hc) {
                let leaves: Vec<String> = tail
                    .split(['。', '；', ';'])
                    .map(str::trim)
                    .filter(|s| s.chars().count() >= 2)
                    .take(5)
                    .map(|s| s.to_owned())
                    .collect();
                if !leaves.is_empty() {
                    return Some((head.trim().to_owned(), leaves));
                }
            }
        }
    }
    let parts: Vec<String> = text
        .split(['。', '；', ';'])
        .map(str::trim)
        .filter(|s| s.chars().count() >= 2)
        .take(5)
        .map(|s| s.to_owned())
        .collect();
    if parts.len() >= 2 {
        return Some((parts[0].clone(), parts[1..].to_vec()));
    }
    None
}

/// A bottom-up pass computes subtree heights. The second pass assigns disjoint
/// vertical intervals, centering parents on the combined height of their children.
pub fn layout(note: &str, collapsed: &std::collections::HashSet<usize>) -> Graph {
    layout_with_previews(note, collapsed, |_| false)
}

pub const PREVIEW_HEIGHT: usize = 122;
pub fn layout_with_previews(
    note: &str,
    collapsed: &std::collections::HashSet<usize>,
    has_preview: impl Fn(&str) -> bool,
) -> Graph {
    let mut nodes = tree(note);
    // Expand long leaf nodes (depth >= 1 with no children) into concise parent + leaves
    let has_child: Vec<bool> = (0..nodes.len())
        .map(|i| nodes.iter().any(|n| n.parent == Some(i)))
        .collect();
    let orig_len = nodes.len();
    for i in 0..orig_len {
        if nodes[i].depth >= 1 && !has_child[i] {
            if let Some((head, leaves)) = split_long_leaf(&nodes[i].text) {
                let line = nodes[i].line;
                let depth = nodes[i].depth + 1;
                nodes[i].text = head;
                for leaf in leaves {
                    nodes.push(Node {
                        line,
                        depth,
                        page: None,
                        anno_id: None,
                        fig_id: None,
                        text: leaf,
                        parent: Some(i),
                    });
                }
            }
        }
    }

    let mut counts = vec![0usize; nodes.len()];
    for (i, n) in nodes.iter().enumerate().rev() {
        if let Some(p) = n.parent {
            counts[p] += counts[i] + 1;
        }
    }
    let mut ids = vec![None; nodes.len()];
    let mut cards = vec![];
    let mut width = 0;
    for (i, node) in nodes.iter().enumerate() {
        let parent = if let Some(p) = node.parent {
            if collapsed.contains(&nodes[p].line) || ids[p].is_none() {
                continue;
            }
            ids[p]
        } else {
            None
        };
        let lines = wrap(&node.text);
        let preview = node.fig_id.as_deref().is_some_and(&has_preview);
        let h = lines.len().max(1) * 20 + 24 + if preview { PREVIEW_HEIGHT + 6 } else { 0 };
        let x = 18 + node.depth * (CARD_WIDTH + 48);
        width = width.max(x + CARD_WIDTH + 20);
        ids[i] = Some(cards.len());
        cards.push(Card {
            line: node.line,
            synthetic: i >= orig_len,
            page: node.page,
            anno_id: node.anno_id,
            fig_id: node.fig_id.clone(),
            parent,
            depth: node.depth,
            x,
            y: 0,
            height: h,
            lines,
            descendants: counts[i],
        });
    }
    let mut child_sum = vec![0; cards.len()];
    let mut spans = vec![0; cards.len()];
    for (i, c) in cards.iter().enumerate().rev() {
        spans[i] = child_sum[i].max(c.height + 18);
        if let Some(p) = c.parent {
            child_sum[p] += spans[i];
        }
    }
    let mut cursor = vec![0; cards.len()];
    let mut height = 10;
    for (i, c) in cards.iter_mut().enumerate() {
        let top = if let Some(p) = c.parent {
            let top = cursor[p];
            cursor[p] += spans[i];
            top
        } else {
            let top = height;
            height += spans[i];
            top
        };
        c.y = top + (spans[i] - c.height) / 2;
        cursor[i] = top + (spans[i] - child_sum[i]) / 2;
    }
    Graph {
        cards,
        width: width.max(1),
        height: height + 10,
    }
}

pub fn color(theme: usize, depth: usize) -> u32 {
    let colors = [
        [0x4f46e5, 0x0891b2, 0x7c3aed, 0x059669],
        [0x1d4ed8, 0x0284c7, 0x0891b2, 0x0d9488],
        [0x475569, 0x64748b, 0x475569, 0x64748b],
    ];
    colors[theme % 3][depth % 4]
}

pub fn svg(note: &str) -> String {
    svg_theme(note, 0)
}

pub fn svg_theme(note: &str, theme: usize) -> String {
    svg_with_previews(note, theme, &Default::default())
}

pub fn svg_with_previews(
    note: &str,
    theme: usize,
    images: &std::collections::HashMap<String, String>,
) -> String {
    use std::fmt::Write;
    let graph = layout_with_previews(note, &Default::default(), |id| images.contains_key(id));
    let (width, height) = (graph.width, graph.height);
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="sans-serif" font-size="14">"#
    );
    for card in &graph.cards {
        let (x, y, h) = (card.x, card.y, card.height);
        let cy = y + h / 2;
        let color = format!("#{:06x}", color(theme, card.depth));
        if let Some(parent) = card.parent {
            let p = &graph.cards[parent];
            let sx = p.x + CARD_WIDTH;
            let sy = p.y + p.height / 2;
            let mx = (sx + x) / 2;
            write!(
                out,
                r#"<path d="M{sx} {sy} C{mx} {sy} {mx} {cy} {x} {cy}" stroke="{color}" fill="none"/>"#
            )
            .unwrap();
        }
        write!(
            out,
            r#"<rect x="{x}" y="{y}" width="{CARD_WIDTH}" height="{h}" fill="white" rx="8" stroke="{color}"/>"#
        )
        .unwrap();
        if let Some(data) = card.fig_id.as_ref().and_then(|id| images.get(id)) {
            write!(out, r#"<image x="{}" y="{}" width="{}" height="{PREVIEW_HEIGHT}" preserveAspectRatio="xMidYMid meet" href="data:image/png;base64,{}"/>"#,
                x + 10, y + h - PREVIEW_HEIGHT - 10, CARD_WIDTH - 20, escape(data)).unwrap();
        }
        for (row, line) in card.lines.iter().enumerate() {
            write!(
                out,
                r#"<text x="{}" y="{}">{}</text>"#,
                x + 12,
                y + 25 + row * 20,
                escape(line)
            )
            .unwrap();
        }
    }
    out.push_str("</svg>");
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn links_survive_nested_branches() {
        let md = "# A&B\n## 方法\n- [ ] [结果](pl://jump?page=4&anno=2)\n  - 1 < 2\n## 局限\n- [图1](pl://jump?page=6&fig=fig_1)";
        let t = super::tree(md);
        assert_eq!(t[2].page, Some(4));
        assert_eq!(t[2].anno_id, Some(2));
        assert_eq!(t[2].text, "[ ] 结果");
        assert_eq!(t[3].parent, Some(2));
        assert_eq!(t[4].parent, Some(0));
        assert_eq!(t[5].page, Some(6));
        assert_eq!(t[5].fig_id.as_deref(), Some("fig_1"));
        let full = super::layout(md, &Default::default());
        let folded = super::layout(md, &[1].into_iter().collect());
        assert_eq!(folded.cards.len(), 4);
        assert_eq!(folded.cards[1].descendants, 2);
        assert!(full.cards[1].y + full.cards[1].height < full.cards[4].y);
        assert!(full.cards[0].y > full.cards[1].y && full.cards[0].y < full.cards[4].y);
        let svg = super::svg(md);
        assert!(svg.contains("A&amp;B") && svg.contains("1 &lt; 2"));
    }
}
