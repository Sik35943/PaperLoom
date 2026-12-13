//! Select the same glyphs that GPUI painted, including punctuation, Latin
//! runs and wrapping. Keep line layouts for the duration of one drag only.
use super::*;
use selection::{PageBox, SelectedText};

struct Row {
    block: usize,
    zh_start: usize,
    text: String,
    rect: Rect,
    line: Arc<LineLayout>,
    hard_break: bool,
}

pub(super) struct TextDrag {
    page: PageBox,
    rows: Vec<Row>,
    anchor: (usize, usize),
}
impl TextDrag {
    pub fn start(
        page: PageBox,
        layouts: &[(usize, TextLayout)],
        blocks: &[reader::PlacedBlock],
        at: Point<Pixels>,
    ) -> Option<Self> {
        let mut rows = Vec::new();
        for (block, layout) in layouts {
            let placed = blocks.get(*block)?;
            let bounds = layout.bounds();
            let h = f32::from(layout.line_height());
            let zh_base = placed.source.zh.as_ptr() as usize;
            let mut remaining = placed.source.zh.as_str();
            for (i, (text, line)) in placed
                .lines
                .split('\n')
                .zip(layout.line_layouts())
                .enumerate()
            {
                let hard_break = i > 0 && remaining.starts_with('\n');
                if hard_break {
                    remaining = &remaining[1..];
                }
                let zh_start = (remaining.as_ptr() as usize).saturating_sub(zh_base);
                remaining = remaining.strip_prefix(text).unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                let rect = Rect {
                    x: (f32::from(bounds.left()) - page.x) / page.w,
                    y: (f32::from(bounds.top()) + i as f32 * h - page.y) / page.h,
                    w: f32::from(line.unwrapped_layout.width) / page.w,
                    h: h / page.h,
                };
                rows.push(Row {
                    block: *block,
                    zh_start,
                    text: text.to_owned(),
                    rect,
                    line: line.unwrapped_layout.clone(),
                    hard_break,
                });
            }
        }
        if rows.is_empty() {
            return None;
        }
        let mut drag = Self {
            page,
            rows,
            anchor: (0, 0),
        };
        drag.anchor = drag.hit(at, true)?;
        Some(drag)
    }
    fn hit(&self, at: Point<Pixels>, strict: bool) -> Option<(usize, usize)> {
        let (x, y) = self.page.normalized(at);
        let (i, row) = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let r = row.rect;
                let dx = (r.x - x).max(x - r.right()).max(0.) * self.page.w;
                let dy = (y - r.y - r.h * 0.5).abs() * self.page.h;
                if strict && (dx > 6. || dy > r.h * self.page.h * 0.8) {
                    return None;
                }
                // Prefer the current line even when dragging beyond its last glyph.
                Some((i, row, dy * 4. + dx.min(64.) * 0.35))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(i, r, _)| (i, r))?;
        let offset = row
            .line
            .index_for_x(px((x - row.rect.x) * self.page.w))
            .unwrap_or_else(|| row.text.char_indices().next_back().unwrap().0);
        Some((i, offset))
    }
    fn selected(&self, end: (usize, usize)) -> Option<SelectedText> {
        let (first, start) = self.anchor.min(end);
        let (last, stop) = self.anchor.max(end);
        let mut content = pdf::Selection::default();
        for (i, row) in self.rows.iter().enumerate().take(last + 1).skip(first) {
            let a = if i == first { start } else { 0 };
            let b = if i == last {
                stop + row.text.get(stop..)?.chars().next()?.len_utf8()
            } else {
                row.text.len()
            };
            if i > first && (row.block != self.rows[i - 1].block || row.hard_break) {
                content.text.push('\n');
            }
            content.text.push_str(row.text.get(a..b)?);
            let left = f32::from(row.line.x_for_index(a)) / self.page.w;
            let right = f32::from(row.line.x_for_index(b)) / self.page.w;
            content.rects.push(
                Rect {
                    x: row.rect.x + left,
                    w: right - left,
                    ..row.rect
                }
                .clip(),
            );
        }
        Some(SelectedText {
            page: self.page.no as usize,
            translated: true,
            content,
            linked_rects: Vec::new(),
        })
    }
}
impl Desktop {
    pub(super) fn move_translation(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &self.gesture.translation else {
            return;
        };
        if let Some(press) = self.gesture.press_pos
            && (pos - press).magnitude() < 3.
            && !self.gesture.dragged
        {
            return;
        }
        if let Some(r) = &mut self.reader
            && let Some(hit) = drag.hit(pos, false)
            && let Some(selection) = drag.selected(hit)
        {
            self.gesture.dragged = true;
            r.selection = Some(selection);
            self.refresh_selection_links(false, cx);
            cx.notify();
        }
    }
    pub(super) fn finish_translation(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        self.move_translation(e.position, cx);
        let Some(mut drag) = self.gesture.translation.take() else {
            return;
        };
        let Some(r) = &mut self.reader else { return };
        if !self.gesture.dragged {
            let (i, offset) = drag.anchor;
            let row = &drag.rows[i];
            let no = drag.page.no;
            if e.click_count >= 3 {
                if let Some(block) = r.overlays.page(no).get(row.block) {
                    let b = &block.source;
                    self.assistant.translated =
                        Some((r.item.id, no as usize, b.zh.clone(), b.en.clone()));
                    r.selection = Some(SelectedText::single(no, true, b.rect, b.zh.clone()));
                }
            } else if e.click_count == 2 {
                let mut stop = offset;
                if row
                    .text
                    .as_bytes()
                    .get(offset)
                    .is_some_and(u8::is_ascii_alphanumeric)
                {
                    while drag.anchor.1 > 0
                        && row.text.as_bytes()[drag.anchor.1 - 1].is_ascii_alphanumeric()
                    {
                        drag.anchor.1 -= 1;
                    }
                    while row
                        .text
                        .as_bytes()
                        .get(stop + 1)
                        .is_some_and(u8::is_ascii_alphanumeric)
                    {
                        stop += 1;
                    }
                }
                r.selection = drag.selected((i, stop));
            } else if let Some(block) = r.overlays.page(no).get(row.block) {
                let b = &block.source;
                let byte_offset = (row.zh_start + offset).min(b.zh.len());
                if let Some(sent_range) =
                    translate::align::sentence_at_zh_offset(&b.zh, byte_offset)
                {
                    let sent_zh = b.zh[sent_range.clone()].to_owned();
                    let same_sent = r.selection.as_ref().is_some_and(|s| {
                        s.page == no as usize && s.translated && s.content.text == sent_zh
                    });
                    if same_sent && !self.gesture.append {
                        r.selection = None;
                    } else {
                        let page_geom = r.doc.pages.get(no.saturating_sub(1) as usize);
                        let rects = page_geom
                            .map(|p| {
                                b.span_rects(
                                    p.width,
                                    p.height,
                                    block.size,
                                    block.lines.as_ref(),
                                    sent_range.clone(),
                                )
                            })
                            .filter(|v| !v.is_empty())
                            .unwrap_or_else(|| vec![row.rect]);
                        let en_sent = page_geom
                            .map(|p| {
                                let (canon, _) = p.block_word_spans(b.rect);
                                if canon.is_empty() {
                                    b.en.clone()
                                } else {
                                    canon
                                }
                            })
                            .unwrap_or_else(|| b.en.clone());
                        let glossary = self.db.glossary().ok();
                        let matched_en = translate::align::align_span(
                            &en_sent,
                            &b.zh,
                            false,
                            sent_range,
                            glossary.as_deref(),
                            None,
                        )
                        .map(|a| en_sent[a.range].to_owned())
                        .unwrap_or_else(|| b.en.clone());
                        self.assistant.translated =
                            Some((r.item.id, no as usize, sent_zh.clone(), matched_en));
                        r.selection = Some(SelectedText {
                            page: no as usize,
                            translated: true,
                            content: pdf::Selection {
                                rects,
                                text: sent_zh,
                            },
                            linked_rects: Vec::new(),
                        });
                    }
                }
            }
        }
        self.gesture.press_pos = None;
        let dragged = std::mem::take(&mut self.gesture.dragged);
        self.refresh_selection_links(dragged || e.click_count == 2, cx);
        if self.gesture.append
            && let Some(r) = &self.reader
            && let Some(s) = &r.selection
        {
            self.gesture
                .fragments
                .push((s.page, s.content.text.clone()));
        } else if dragged && self.highlight_lock {
            self.highlight(self.highlight_underline, cx);
        }
        cx.notify();
    }
}
