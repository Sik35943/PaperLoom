//! Selection geometry comes from the same paragraph compositor used to paint
//! translated text and formulas. This keeps text, formulas and linked highlights
//! on one coordinate model.
use super::*;
use paperloom_core::translate::layout::{Layout as TextFlowLayout, Run};
use selection::{PageBox, SelectedText};
use std::ops::Range;

#[derive(Clone)]
pub(super) struct FlowHit {
    block: usize,
    overlay: usize,
    range: Range<usize>,
}

struct BlockFlow {
    overlay: usize,
    text: String,
    layout: TextFlowLayout,
}

struct Segment {
    block: usize,
    run: Run,
}

pub(super) struct TextDrag {
    pub page: PageBox,
    blocks: Vec<BlockFlow>,
    segments: Vec<Segment>,
    pub anchor: FlowHit,
}
impl TextDrag {
    pub fn start_flow(
        page: PageBox,
        blocks: &[(usize, String, TextFlowLayout)],
        at: Point<Pixels>,
    ) -> Option<Self> {
        let mut flow_blocks = Vec::with_capacity(blocks.len());
        let mut segments = Vec::new();
        for (overlay, text, layout) in blocks {
            let block = flow_blocks.len();
            for run in &layout.runs {
                if text.get(run.range.clone()).is_some() {
                    segments.push(Segment {
                        block,
                        run: run.clone(),
                    });
                }
            }
            flow_blocks.push(BlockFlow {
                overlay: *overlay,
                text: text.clone(),
                layout: layout.clone(),
            });
        }
        if segments.is_empty() {
            return None;
        }
        let mut drag = Self {
            page,
            blocks: flow_blocks,
            segments,
            anchor: FlowHit {
                block: 0,
                overlay: 0,
                range: 0..0,
            },
        };
        drag.anchor = drag.hit(at, true)?;
        Some(drag)
    }

    fn hit(&self, at: Point<Pixels>, strict: bool) -> Option<FlowHit> {
        let (x, y) = self.page.normalized(at);
        let (_, segment, _) = self
            .segments
            .iter()
            .enumerate()
            .filter_map(|(i, segment)| {
                let rect = segment.run.rect;
                let dx = (rect.x - x).max(x - rect.right()).max(0.) * self.page.w;
                let dy = (y - rect.y - rect.h * 0.5).abs() * self.page.h;
                if strict && (dx > 6. || dy > rect.h * self.page.h * 0.8) {
                    return None;
                }
                Some((i, segment, dy * 4. + dx.min(64.) * 0.35))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let block = &self.blocks[segment.block];
        let run = &segment.run;
        let range = if run.source.is_some() {
            run.range.clone()
        } else {
            let offset = run.offset_for_x(&block.text, x);
            let end = offset + block.text.get(offset..)?.chars().next()?.len_utf8();
            offset..end
        };
        Some(FlowHit {
            block: segment.block,
            overlay: block.overlay,
            range,
        })
    }

    fn selected(&self, end: &FlowHit) -> Option<SelectedText> {
        let (first, first_range, last, last_range) =
            if (self.anchor.block, self.anchor.range.start) <= (end.block, end.range.start) {
                (self.anchor.block, &self.anchor.range, end.block, &end.range)
            } else {
                (end.block, &end.range, self.anchor.block, &self.anchor.range)
            };
        let mut content = pdf::Selection::default();
        for index in first..=last {
            let block = self.blocks.get(index)?;
            let start = if index == first { first_range.start } else { 0 };
            let stop = if index == last {
                last_range.end
            } else {
                block.text.len()
            };
            if index > first {
                content.text.push('\n');
            }
            content.text.push_str(block.text.get(start..stop)?);
            content
                .rects
                .extend(block.layout.span_rects(&block.text, start..stop));
        }
        Some(SelectedText {
            page: self.page.no as usize,
            translated: true,
            content,
            linked_rects: Vec::new(),
        })
    }

    fn word_hit(&self, hit: &FlowHit) -> FlowHit {
        let Some(block) = self.blocks.get(hit.block) else {
            return hit.clone();
        };
        let Some(ch) = block.text[hit.range.clone()].chars().next() else {
            return hit.clone();
        };
        if !ch.is_ascii_alphanumeric() {
            return hit.clone();
        }
        let mut start = hit.range.start;
        let mut end = hit.range.end;
        while start > 0 {
            let Some((prev, ch)) = block.text[..start].char_indices().next_back() else {
                break;
            };
            if !ch.is_ascii_alphanumeric() {
                break;
            }
            start = prev;
        }
        while end < block.text.len() {
            let Some(ch) = block.text[end..].chars().next() else {
                break;
            };
            if !ch.is_ascii_alphanumeric() {
                break;
            }
            end += ch.len_utf8();
        }
        FlowHit {
            block: hit.block,
            overlay: hit.overlay,
            range: start..end,
        }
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
            && let Some(selection) = drag.selected(&hit)
        {
            self.gesture.dragged = true;
            r.selection = Some(selection);
            self.refresh_selection_links(false, cx);
            cx.notify();
        }
    }

    pub(super) fn finish_translation(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        self.move_translation(e.position, cx);
        let Some(drag) = self.gesture.translation.take() else {
            return;
        };
        let Some(r) = &mut self.reader else { return };
        if !self.gesture.dragged {
            let hit = drag.anchor.clone();
            let no = drag.page.no;
            if e.click_count >= 3 {
                if let Some(block) = r.overlays.page(no).get(hit.overlay) {
                    let source = &block.source;
                    self.assistant.translated =
                        Some((r.item.id, no as usize, source.zh.clone(), source.en.clone()));
                    r.selection = Some(SelectedText::single(
                        no,
                        true,
                        source.rect,
                        source.zh.clone(),
                    ));
                }
            } else if e.click_count == 2 {
                r.selection = drag.selected(&drag.word_hit(&hit));
            } else if let Some(block) = r.overlays.page(no).get(hit.overlay) {
                let source = &block.source;
                if let Some(sent_range) =
                    translate::align::sentence_at_zh_offset(&source.zh, hit.range.start)
                {
                    let sent_zh = source.zh[sent_range.clone()].to_owned();
                    let same_sent = r.selection.as_ref().is_some_and(|s| {
                        s.page == no as usize && s.translated && s.content.text == sent_zh
                    });
                    if same_sent && !self.gesture.append {
                        r.selection = None;
                    } else {
                        let rects = block.layout.span_rects(&source.zh, sent_range.clone());
                        let page_geom = r.doc.pages.get(no.saturating_sub(1) as usize);
                        let en_sent = page_geom
                            .map(|p| {
                                let (canon, _) = p.block_word_spans(source.rect);
                                if canon.is_empty() {
                                    source.en.clone()
                                } else {
                                    canon
                                }
                            })
                            .unwrap_or_else(|| source.en.clone());
                        let glossary = self.db.glossary().ok();
                        let matched_en = translate::align::align_span(
                            &en_sent,
                            &source.zh,
                            false,
                            sent_range,
                            glossary.as_deref(),
                            None,
                        )
                        .map(|a| en_sent[a.range].to_owned())
                        .unwrap_or_else(|| source.en.clone());
                        self.assistant.translated =
                            Some((r.item.id, no as usize, sent_zh.clone(), matched_en));
                        r.selection = Some(SelectedText {
                            page: no as usize,
                            translated: true,
                            content: pdf::Selection {
                                rects: if rects.is_empty() {
                                    vec![source.rect]
                                } else {
                                    rects
                                },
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
