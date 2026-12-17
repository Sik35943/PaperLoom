//! Cross-block read-only text selection (`StyledText::layout()` / `TextLayout`)
//! supporting continuous drag selection across paragraphs, code blocks, tables,
//! and rasterized math formulas, plus double-click word and triple-click block selection.
use gpui::{
    AnyElement, App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, FocusHandle,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, StyledText,
    TextLayout, Window, fill, point, prelude::*, px, rgba, size,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextCursor {
    pub segment: usize,
    pub offset: usize,
}

#[derive(Clone)]
pub enum SegmentPayload {
    Text {
        layout: TextLayout,
        text: SharedString,
        bounds: Bounds<Pixels>,
        join_before: &'static str,
    },
    Formula {
        latex: String,
        bounds: Bounds<Pixels>,
        join_before: &'static str,
    },
}

impl SegmentPayload {
    fn bounds(&self) -> Bounds<Pixels> {
        match self {
            Self::Text { bounds, .. } | Self::Formula { bounds, .. } => *bounds,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Text { text, .. } => text.len(),
            Self::Formula { .. } => 1,
        }
    }
}

struct SegmentEntry {
    segment_ix: usize,
    payload: SegmentPayload,
}

#[derive(Default)]
struct SelectionState {
    active_group: Option<u64>,
    anchor: Option<TextCursor>,
    focus: Option<TextCursor>,
    dragging: bool,
    segments: HashMap<u64, Vec<SegmentEntry>>,
}

#[derive(Clone, Default)]
pub struct SelectionController(Rc<RefCell<SelectionState>>);

fn clamp_char_boundary(s: &str, ix: usize) -> usize {
    let mut i = ix.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn word_range_at(s: &str, offset: usize) -> (usize, usize) {
    if s.is_empty() {
        return (0, 0);
    }
    let off = clamp_char_boundary(s, offset);
    for (start, word) in s.unicode_word_indices() {
        let end = start + word.len();
        if off >= start && off <= end {
            return (start, end);
        }
    }
    if off < s.len() {
        let next = s[off..]
            .chars()
            .next()
            .map(|c| off + c.len_utf8())
            .unwrap_or(s.len());
        return (off, next);
    }
    let prev = s[..off]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0);
    (prev, off)
}

fn hit_in_entry(entry: &SegmentEntry, pos: Point<Pixels>) -> TextCursor {
    match &entry.payload {
        SegmentPayload::Text {
            layout,
            text,
            bounds,
            ..
        } => {
            if text.is_empty() {
                return TextCursor {
                    segment: entry.segment_ix,
                    offset: 0,
                };
            }
            let clamped = point(
                px(f32::from(pos.x).clamp(
                    f32::from(bounds.left()),
                    (f32::from(bounds.right()) - 0.5).max(f32::from(bounds.left())),
                )),
                px(f32::from(pos.y).clamp(
                    f32::from(bounds.top()) + 0.5,
                    (f32::from(bounds.bottom()) - 0.5).max(f32::from(bounds.top()) + 0.5),
                )),
            );
            let raw = match layout.index_for_position(clamped) {
                Ok(i) | Err(i) => i,
            };
            TextCursor {
                segment: entry.segment_ix,
                offset: clamp_char_boundary(text, raw),
            }
        }
        SegmentPayload::Formula { bounds, .. } => {
            let off = if f32::from(pos.x) < f32::from(bounds.center().x) {
                0
            } else {
                1
            };
            TextCursor {
                segment: entry.segment_ix,
                offset: off,
            }
        }
    }
}

fn hit_test_entries(entries: &[SegmentEntry], pos: Point<Pixels>) -> Option<TextCursor> {
    if entries.is_empty() {
        return None;
    }
    // 1. Direct bounds hit
    for entry in entries {
        if entry.payload.bounds().contains(&pos) {
            return Some(hit_in_entry(entry, pos));
        }
    }
    let py = f32::from(pos.y);
    let px_f = f32::from(pos.x);

    // 2. Vertical band overlap (e.g. horizontal margins or adjacent table cells on same row)
    let mut best_row: Option<(f32, &SegmentEntry)> = None;
    for entry in entries {
        let b = entry.payload.bounds();
        let top = f32::from(b.top()) - 2.0;
        let bot = f32::from(b.bottom()) + 2.0;
        if py >= top && py <= bot {
            let left = f32::from(b.left());
            let right = f32::from(b.right());
            let dx = if px_f < left {
                left - px_f
            } else if px_f > right {
                px_f - right
            } else {
                0.0
            };
            if best_row.is_none_or(|(best_dx, _)| dx < best_dx) {
                best_row = Some((dx, entry));
            }
        }
    }
    if let Some((_, entry)) = best_row {
        return Some(hit_in_entry(entry, pos));
    }

    // 3. Above all or below all, or in a vertical gap between blocks
    let min_top = entries
        .iter()
        .map(|e| f32::from(e.payload.bounds().top()))
        .fold(f32::INFINITY, f32::min);
    if py < min_top {
        return Some(TextCursor {
            segment: entries[0].segment_ix,
            offset: 0,
        });
    }
    let max_bot = entries
        .iter()
        .map(|e| f32::from(e.payload.bounds().bottom()))
        .fold(f32::NEG_INFINITY, f32::max);
    if py > max_bot {
        let last = entries.last().unwrap();
        return Some(TextCursor {
            segment: last.segment_ix,
            offset: last.payload.len(),
        });
    }

    // Vertical gap: pick nearest entry vertically, tie-breaking horizontally
    let mut best_gap: Option<(f32, f32, &SegmentEntry)> = None;
    for entry in entries {
        let b = entry.payload.bounds();
        let top = f32::from(b.top());
        let bot = f32::from(b.bottom());
        let dy = if py < top {
            top - py
        } else if py > bot {
            py - bot
        } else {
            0.0
        };
        let left = f32::from(b.left());
        let right = f32::from(b.right());
        let dx = if px_f < left {
            left - px_f
        } else if px_f > right {
            px_f - right
        } else {
            0.0
        };
        if best_gap.is_none_or(|(bdy, bdx, _)| dy < bdy || (dy == bdy && dx < bdx)) {
            best_gap = Some((dy, dx, entry));
        }
    }
    best_gap.map(|(_, _, entry)| hit_in_entry(entry, pos))
}

impl SelectionController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        let mut st = self.0.borrow_mut();
        st.active_group = None;
        st.anchor = None;
        st.focus = None;
        st.dragging = false;
    }

    pub fn is_dragging(&self) -> bool {
        self.0.borrow().dragging
    }

    pub fn is_dragging_group(&self, group_id: u64) -> bool {
        let st = self.0.borrow();
        st.dragging && st.active_group == Some(group_id)
    }

    pub fn end_drag(&self) {
        self.0.borrow_mut().dragging = false;
    }

    pub fn has_selection_in_group(&self, group_id: u64) -> bool {
        let st = self.0.borrow();
        st.active_group == Some(group_id)
            && matches!((st.anchor, st.focus), (Some(a), Some(f)) if a != f)
    }

    pub fn selection_bounds(&self) -> Option<(u64, Bounds<Pixels>)> {
        let st = self.0.borrow();
        let group_id = st.active_group?;
        let (a, f) = (st.anchor?, st.focus?);
        if a == f {
            return None;
        }
        let (start, end) = if a <= f { (a, f) } else { (f, a) };
        let entries = st.segments.get(&group_id)?;
        let mut union_box: Option<Bounds<Pixels>> = None;
        for entry in entries {
            if entry.segment_ix < start.segment || entry.segment_ix > end.segment {
                continue;
            }
            let seg_bounds = match &entry.payload {
                SegmentPayload::Text {
                    layout,
                    text,
                    bounds,
                    ..
                } => {
                    let len = text.len();
                    let s = if entry.segment_ix == start.segment {
                        clamp_char_boundary(text, start.offset.min(len))
                    } else {
                        0
                    };
                    let e = if entry.segment_ix == end.segment {
                        clamp_char_boundary(text, end.offset.min(len))
                    } else {
                        len
                    };
                    if s >= e {
                        continue;
                    }
                    let e_char = clamp_char_boundary(text, e.saturating_sub(1)).max(s);
                    let line_h = layout.line_height();
                    if f32::from(bounds.size.width) > 0.
                        && f32::from(bounds.size.height) > 0.
                        && layout.len() > 0
                        && let (Some(p0), Some(p1)) = (
                            layout.position_for_index(s),
                            layout.position_for_index(e).or_else(|| layout.position_for_index(e_char)),
                        )
                    {
                        let min_x = f32::from(p0.x).min(f32::from(p1.x)).max(f32::from(bounds.left()));
                        let max_x = f32::from(p0.x)
                            .max(f32::from(p1.x) + 8.)
                            .min(f32::from(bounds.right()))
                            .max(min_x + 8.);
                        let min_y = f32::from(p0.y).min(f32::from(p1.y));
                        let max_y = f32::from(p0.y).max(f32::from(p1.y)) + f32::from(line_h).max(16.);
                        Bounds {
                            origin: point(px(min_x), px(min_y)),
                            size: size(px(max_x - min_x), px((max_y - min_y).max(16.))),
                        }
                    } else {
                        *bounds
                    }
                }
                SegmentPayload::Formula { bounds, .. } => *bounds,
            };
            union_box = Some(match union_box {
                Some(prev) => prev.union(&seg_bounds),
                None => seg_bounds,
            });
        }
        union_box.map(|b| (group_id, b))
    }

    fn begin_group_frame(&self, group_id: u64) {
        let mut st = self.0.borrow_mut();
        st.segments.entry(group_id).or_default().clear();
    }

    fn register_segment(&self, group_id: u64, segment_ix: usize, payload: SegmentPayload) {
        let mut st = self.0.borrow_mut();
        st.segments
            .entry(group_id)
            .or_default()
            .push(SegmentEntry { segment_ix, payload });
    }

    fn finalize_group_frame(&self, group_id: u64) {
        let mut st = self.0.borrow_mut();
        if let Some(list) = st.segments.get_mut(&group_id) {
            list.sort_by_key(|e| e.segment_ix);
        }
    }

    fn ordered_range(&self, group_id: u64) -> Option<(TextCursor, TextCursor)> {
        let st = self.0.borrow();
        if st.active_group != Some(group_id) {
            return None;
        }
        let (a, f) = (st.anchor?, st.focus?);
        if a == f {
            return None;
        }
        Some(if a <= f { (a, f) } else { (f, a) })
    }

    fn range_for_segment(&self, group_id: u64, segment_ix: usize, len: usize) -> Option<(usize, usize)> {
        let (start, end) = self.ordered_range(group_id)?;
        if segment_ix < start.segment || segment_ix > end.segment {
            return None;
        }
        let s = if segment_ix == start.segment {
            start.offset.min(len)
        } else {
            0
        };
        let e = if segment_ix == end.segment {
            end.offset.min(len)
        } else {
            len
        };
        (s < e).then_some((s, e))
    }

    fn formula_selected(&self, group_id: u64, segment_ix: usize) -> bool {
        self.range_for_segment(group_id, segment_ix, 1).is_some()
    }

    fn handle_mouse_down(&self, group_id: u64, pos: Point<Pixels>, click_count: usize) {
        let mut st = self.0.borrow_mut();
        let hit = st
            .segments
            .get(&group_id)
            .and_then(|entries| hit_test_entries(entries, pos));
        let Some(cursor) = hit else {
            st.active_group = None;
            st.anchor = None;
            st.focus = None;
            st.dragging = false;
            return;
        };
        st.active_group = Some(group_id);
        if click_count >= 3 {
            let len = st
                .segments
                .get(&group_id)
                .and_then(|entries| entries.iter().find(|e| e.segment_ix == cursor.segment))
                .map(|e| e.payload.len())
                .unwrap_or(0);
            st.anchor = Some(TextCursor {
                segment: cursor.segment,
                offset: 0,
            });
            st.focus = Some(TextCursor {
                segment: cursor.segment,
                offset: len,
            });
            st.dragging = false;
        } else if click_count == 2 {
            let (ws, we) = st
                .segments
                .get(&group_id)
                .and_then(|entries| entries.iter().find(|e| e.segment_ix == cursor.segment))
                .map(|e| match &e.payload {
                    SegmentPayload::Text { text, .. } => word_range_at(text, cursor.offset),
                    SegmentPayload::Formula { .. } => (0, 1),
                })
                .unwrap_or((cursor.offset, cursor.offset));
            st.anchor = Some(TextCursor {
                segment: cursor.segment,
                offset: ws,
            });
            st.focus = Some(TextCursor {
                segment: cursor.segment,
                offset: we,
            });
            st.dragging = false;
        } else {
            st.anchor = Some(cursor);
            st.focus = Some(cursor);
            st.dragging = true;
        }
    }

    fn update_drag(&self, group_id: u64, pos: Point<Pixels>) {
        let mut st = self.0.borrow_mut();
        if !st.dragging || st.active_group != Some(group_id) {
            return;
        }
        if let Some(cursor) = st
            .segments
            .get(&group_id)
            .and_then(|entries| hit_test_entries(entries, pos))
        {
            st.focus = Some(cursor);
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let st = self.0.borrow();
        let group_id = st.active_group?;
        let (a, f) = (st.anchor?, st.focus?);
        if a == f {
            return None;
        }
        let (start, end) = if a <= f { (a, f) } else { (f, a) };
        let entries = st.segments.get(&group_id)?;
        let mut out = String::new();
        let mut any_emitted = false;
        for entry in entries {
            if entry.segment_ix < start.segment || entry.segment_ix > end.segment {
                continue;
            }
            match &entry.payload {
                SegmentPayload::Text {
                    text, join_before, ..
                } => {
                    let len = text.len();
                    let s = if entry.segment_ix == start.segment {
                        clamp_char_boundary(text, start.offset.min(len))
                    } else {
                        0
                    };
                    let e = if entry.segment_ix == end.segment {
                        clamp_char_boundary(text, end.offset.min(len))
                    } else {
                        len
                    };
                    if s < e {
                        if any_emitted {
                            out.push_str(join_before);
                        }
                        out.push_str(&text[s..e]);
                        any_emitted = true;
                    }
                }
                SegmentPayload::Formula {
                    latex, join_before, ..
                } => {
                    let s = if entry.segment_ix == start.segment {
                        start.offset.min(1)
                    } else {
                        0
                    };
                    let e = if entry.segment_ix == end.segment {
                        end.offset.min(1)
                    } else {
                        1
                    };
                    if s < e {
                        if any_emitted {
                            out.push_str(join_before);
                        }
                        out.push_str("$$");
                        out.push_str(latex.trim());
                        out.push_str("$$");
                        any_emitted = true;
                    }
                }
            }
        }
        any_emitted.then_some(out)
    }
}

pub struct SelectableText {
    group_id: u64,
    segment_ix: usize,
    styled: StyledText,
    join_before: &'static str,
    ctrl: SelectionController,
    dark: bool,
}

impl SelectableText {
    pub fn new(
        group_id: u64,
        segment_ix: usize,
        styled: StyledText,
        join_before: &'static str,
        ctrl: SelectionController,
        dark: bool,
    ) -> Self {
        Self {
            group_id,
            segment_ix,
            styled,
            join_before,
            ctrl,
            dark,
        }
    }
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.styled.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(None, inspector_id, bounds, state, window, cx);
        let layout = self.styled.layout().clone();
        let text: SharedString = layout.text().into();
        self.ctrl.register_segment(
            self.group_id,
            self.segment_ix,
            SegmentPayload::Text {
                layout,
                text,
                bounds,
                join_before: self.join_before,
            },
        );
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let _ = layout.paint_background(window, cx);

        let len = layout.len();
        if let Some((sel_start, sel_end)) =
            self.ctrl
                .range_for_segment(self.group_id, self.segment_ix, len)
        {
            let line_height = layout.line_height();
            let bounds = layout.bounds();
            let lines = layout.line_layouts();
            let mut line_origin = bounds.origin;
            let mut line_start_ix = 0usize;
            let sel_bg = rgba(if self.dark { 0x6366f155 } else { 0x4f46e533 });

            for line in &lines {
                let line_len = line.len();
                let line_end_ix = line_start_ix + line_len;
                if sel_end > line_start_ix && sel_start <= line_end_ix {
                    let mut sub_start_rel = 0usize;
                    let wrap_count = line.wrap_boundaries.len();
                    for wrap_ix in 0..=wrap_count {
                        let sub_end_rel = if wrap_ix < wrap_count {
                            let wb = line.wrap_boundaries[wrap_ix];
                            line.unwrapped_layout.runs[wb.run_ix].glyphs[wb.glyph_ix].index
                        } else {
                            line_len
                        };
                        let sub_start = line_start_ix + sub_start_rel;
                        let sub_end = line_start_ix + sub_end_rel;
                        let ov_start = sel_start.max(sub_start);
                        let ov_end = sel_end.min(sub_end);
                        let spans_newline =
                            sel_end > sub_end && sel_start <= sub_end && sub_end == line_end_ix;
                        if ov_start < ov_end
                            || (ov_start == ov_end && spans_newline && sub_start == sub_end)
                        {
                            let base_x = line.unwrapped_layout.x_for_index(sub_start_rel);
                            let x0 = line.unwrapped_layout.x_for_index(ov_start - line_start_ix)
                                - base_x;
                            let mut x1 =
                                line.unwrapped_layout.x_for_index(ov_end - line_start_ix) - base_x;
                            if spans_newline && x1 <= x0 + px(1.) {
                                x1 = x0 + px(4.);
                            }
                            if x1 > x0 {
                                let rect = Bounds {
                                    origin: point(
                                        line_origin.x + x0,
                                        line_origin.y + line_height * (wrap_ix as f32),
                                    ),
                                    size: size(x1 - x0, line_height),
                                };
                                window.paint_quad(fill(rect, sel_bg));
                            }
                        }
                        sub_start_rel = sub_end_rel;
                    }
                }
                line_origin.y += line.size(line_height).height;
                line_start_ix = line_end_ix + 1;
            }
        }

        let _ = layout.paint_foreground(window, cx);
    }
}

pub struct SelectableFormulaBox {
    group_id: u64,
    segment_ix: usize,
    latex: String,
    join_before: &'static str,
    ctrl: SelectionController,
    dark: bool,
    child: AnyElement,
}

impl SelectableFormulaBox {
    pub fn new(
        group_id: u64,
        segment_ix: usize,
        latex: impl Into<String>,
        join_before: &'static str,
        ctrl: SelectionController,
        dark: bool,
        child: AnyElement,
    ) -> Self {
        Self {
            group_id,
            segment_ix,
            latex: latex.into(),
            join_before,
            ctrl,
            dark,
            child,
        }
    }
}

impl Element for SelectableFormulaBox {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, _cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
        self.ctrl.register_segment(
            self.group_id,
            self.segment_ix,
            SegmentPayload::Formula {
                latex: self.latex.clone(),
                bounds,
                join_before: self.join_before,
            },
        );
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        if self.ctrl.formula_selected(self.group_id, self.segment_ix) {
            let sel_bg = rgba(if self.dark { 0x6366f144 } else { 0x4f46e529 });
            window.paint_quad(fill(bounds, sel_bg).corner_radii(px(6.)));
        }
    }
}

struct SelectableGroupElement {
    id: ElementId,
    group_id: u64,
    ctrl: SelectionController,
    host_focus: FocusHandle,
    on_select_start: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    child: AnyElement,
}

impl Element for SelectableGroupElement {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.ctrl.begin_group_frame(self.group_id);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        self.ctrl.finalize_group_frame(self.group_id);
        hitbox
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        window.set_cursor_style(CursorStyle::IBeam, hitbox);

        let hitbox_down = hitbox.clone();
        let ctrl_down = self.ctrl.clone();
        let group_id = self.group_id;
        let host_focus = self.host_focus.clone();
        let on_select_start = self.on_select_start.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if !hitbox_down.is_hovered(window) {
                return;
            }
            window.focus(&host_focus, cx);
            if let Some(cb) = &on_select_start {
                cb(window, cx);
            }
            ctrl_down.handle_mouse_down(group_id, event.position, event.click_count);
            cx.stop_propagation();
            window.refresh();
        });

        if self.ctrl.is_dragging_group(self.group_id) {
            let ctrl_move = self.ctrl.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                if phase != DispatchPhase::Capture || !ctrl_move.is_dragging_group(group_id) {
                    return;
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    ctrl_move.end_drag();
                    window.refresh();
                    return;
                }
                ctrl_move.update_drag(group_id, event.position);
                window.refresh();
            });

            let ctrl_up = self.ctrl.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                    return;
                }
                if ctrl_up.is_dragging_group(group_id) {
                    ctrl_up.end_drag();
                    cx.stop_propagation();
                    window.refresh();
                }
            });
        }
    }
}

pub fn selectable_group(
    id: impl Into<ElementId>,
    group_id: u64,
    ctrl: SelectionController,
    host_focus: FocusHandle,
    on_select_start: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    child: AnyElement,
) -> AnyElement {
    SelectableGroupElement {
        id: id.into(),
        group_id,
        ctrl,
        host_focus,
        on_select_start,
        child,
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_seg(s: &str, join_before: &'static str) -> SegmentPayload {
        SegmentPayload::Text {
            layout: TextLayout::default(),
            text: SharedString::from(s.to_owned()),
            bounds: Bounds::default(),
            join_before,
        }
    }

    fn formula_seg(latex: &str, join_before: &'static str) -> SegmentPayload {
        SegmentPayload::Formula {
            latex: latex.to_owned(),
            bounds: Bounds::default(),
            join_before,
        }
    }

    #[test]
    fn cross_segment_selection_serializes_paragraphs_tables_and_formulas() {
        let ctrl = SelectionController::new();
        let gid = 42;
        ctrl.begin_group_frame(gid);
        ctrl.register_segment(gid, 0, text_seg("实验结论如下：", ""));
        ctrl.register_segment(gid, 1, formula_seg(r"\boxed{磁场B \rightarrow 能级差}", "\n"));
        // Table row 0: col 0 (2 sub-segments), col 1 (1 sub-segment)
        ctrl.register_segment(gid, 2, text_seg("能量", "\n"));
        ctrl.register_segment(gid, 3, formula_seg("E_n", " "));
        ctrl.register_segment(gid, 4, text_seg("10 meV", "\t"));
        // Table row 1: col 0, col 1
        ctrl.register_segment(gid, 5, text_seg("状态", "\n"));
        ctrl.register_segment(gid, 6, text_seg("收敛", "\t"));
        ctrl.finalize_group_frame(gid);

        // Partial start in seg 0 across formula seg 1 into table row 1 col 0
        {
            let mut st = ctrl.0.borrow_mut();
            st.active_group = Some(gid);
            st.anchor = Some(TextCursor {
                segment: 0,
                offset: "实验".len(),
            });
            st.focus = Some(TextCursor {
                segment: 5,
                offset: "状态".len(),
            });
        }
        assert_eq!(
            ctrl.selected_text().as_deref(),
            Some("结论如下：\n$$\\boxed{磁场B \\rightarrow 能级差}$$\n能量 $$E_n$$\t10 meV\n状态")
        );

        // Reverse drag (anchor > focus) should produce the exact same selection
        {
            let mut st = ctrl.0.borrow_mut();
            let a = st.anchor;
            st.anchor = st.focus;
            st.focus = a;
        }
        assert_eq!(
            ctrl.selected_text().as_deref(),
            Some("结论如下：\n$$\\boxed{磁场B \\rightarrow 能级差}$$\n能量 $$E_n$$\t10 meV\n状态")
        );

        // Collapsed cursor returns None
        {
            let mut st = ctrl.0.borrow_mut();
            st.focus = st.anchor;
        }
        assert_eq!(ctrl.selected_text(), None);

        // Word range helper handles ASCII and CJK Unicode word boundaries
        let sample = "hello 世界 world";
        let (ws, we) = word_range_at(sample, 1);
        assert_eq!(&sample[ws..we], "hello");
        let (ws2, we2) = word_range_at(sample, "hello ".len() + 1);
        assert_eq!(&sample[ws2..we2], "世");

        ctrl.clear();
        assert!(!ctrl.has_selection_in_group(gid));
    }

    #[test]
    fn double_triple_click_group_switch_and_gpui_cross_block_drag_work() {
        use gpui::{AppContext, Context, InputEvent, Render, TestAppContext};

        // 1. Multi-run table cell ("") vs column boundary ("\t"), triple-click on real/formula, and multi-group isolation
        let ctrl = SelectionController::new();
        let g1 = 101u64;
        let g2 = 202u64;
        ctrl.begin_group_frame(g1);
        ctrl.register_segment(g1, 0, text_seg("fn code() {}", "\n"));
        // Table row with multi-run cell ("") + second column ("\t")
        ctrl.register_segment(g1, 1, text_seg("cell", "\n"));
        ctrl.register_segment(g1, 2, formula_seg("x^2", ""));
        ctrl.register_segment(g1, 3, text_seg("right", "\t"));
        ctrl.finalize_group_frame(g1);

        // Multi-run cell with join_before == "" joins without tab, column boundary uses "\t"
        {
            let mut st = ctrl.0.borrow_mut();
            st.active_group = Some(g1);
            st.anchor = Some(TextCursor { segment: 1, offset: 0 });
            st.focus = Some(TextCursor { segment: 3, offset: 5 });
        }
        assert_eq!(ctrl.selected_text().as_deref(), Some("cell$$x^2$$\tright"));

        // Double-click on formula segment in g2 clears g1 and selects the formula
        ctrl.begin_group_frame(g2);
        ctrl.register_segment(
            g2,
            0,
            SegmentPayload::Formula {
                latex: r"\alpha + \beta".into(),
                bounds: Bounds {
                    origin: point(px(10.), px(100.)),
                    size: size(px(120.), px(30.)),
                },
                join_before: "",
            },
        );
        ctrl.finalize_group_frame(g2);
        ctrl.handle_mouse_down(g2, point(px(40.), px(110.)), 2);
        assert!(!ctrl.has_selection_in_group(g1));
        assert!(ctrl.has_selection_in_group(g2));
        assert_eq!(ctrl.selected_text().as_deref(), Some(r"$$\alpha + \beta$$"));

        // 2. Real GPUI TestAppContext cross-block mouse drag + double/triple-click on markdown::selectable_message
        use gpui::div;
        struct SelTestView {
            ctrl: SelectionController,
            focus: FocusHandle,
        }
        impl Render for SelTestView {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let md = "alpha beta gamma\n\n```rust\nlet k = 1;\n```\n\n| ColA | ColB |\n| :--- | :--- |\n| v1 | v2 |\n\n$$\nE = mc^2\n$$";
                div()
                    .size_full()
                    .p_2()
                    .child(crate::markdown::selectable_message(
                        "sel-e2e",
                        777,
                        md,
                        false,
                        window.scale_factor(),
                        self.ctrl.clone(),
                        self.focus.clone(),
                        None,
                        cx,
                    ))
            }
        }
        let mut cx = TestAppContext::single();
        let ctrl_ui = SelectionController::new();
        let win = cx.add_window(|_, cx| {
            let focus = cx.focus_handle();
            SelTestView {
                ctrl: ctrl_ui.clone(),
                focus,
            }
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();

        let (top_left, bot_right, para_mid) = {
            let st = ctrl_ui.0.borrow();
            let entries = st.segments.get(&777).expect("group 777 registered");
            assert!(entries.len() >= 5, "expected paragraph, code, table, formula segments");
            let first = entries.first().unwrap().payload.bounds();
            let last = entries.last().unwrap().payload.bounds();
            (
                point(first.left() + px(2.), first.center().y),
                point(last.right() - px(2.), last.center().y),
                point(first.left() + px(12.), first.center().y),
            )
        };

        // Double-click word selection in real TextLayout
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: para_mid,
                    click_count: 2,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: para_mid,
                    click_count: 2,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(ctrl_ui.selected_text().as_deref(), Some("alpha"));

        // Triple-click paragraph selection in real TextLayout
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: para_mid,
                    click_count: 3,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: para_mid,
                    click_count: 3,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(ctrl_ui.selected_text().as_deref(), Some("alpha beta gamma"));

        // Continuous cross-block drag across paragraph -> code -> table -> rasterized formula
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: top_left,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(
                MouseMoveEvent {
                    pressed_button: Some(MouseButton::Left),
                    position: bot_right,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: bot_right,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let copied = ctrl_ui.selected_text().expect("cross-block selection text");
        assert!(copied.contains("alpha beta gamma"), "got: {copied}");
        assert!(copied.contains("let k = 1;"), "got: {copied}");
        assert!(copied.contains("ColA\tColB"), "got: {copied}");
        assert!(copied.contains("v1\tv2"), "got: {copied}");
        assert!(copied.contains("$$E = mc^2$$"), "got: {copied}");
    }
}
