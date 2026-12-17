use super::*;
use annotations::Annotations;
use paperloom_core::db::ChatMessage;
use paperloom_core::translate::layout::Layout as TextFlowLayout;
use pdf::renderer::Renderer;
use selection::SelectedText;
use std::collections::HashSet;
use std::rc::Rc;

const SEL_LIVE_GROUP_ID: u64 = 0x5245_4144_0000_0001;
const SEL_TRANS_GROUP_ID: u64 = 0x5245_4144_0000_0002;
const APPEND_LIVE_GROUP_ID: u64 = 0x5245_4144_0000_0003;
const APPEND_RESULT_GROUP_ID: u64 = 0x5245_4144_0000_0004;
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Tile {
    page: u32,
    width: u32,
    row: u32,
    column: u32,
    old: bool,
}
pub(super) struct PlacedBlock {
    pub(super) source: Delta,
    pub(super) layout: TextFlowLayout,
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) struct MathTile {
    id: String,
    page: u32,
    index: usize,
    source: [u32; 4],
    width: u32,
}
#[derive(Default)]
pub(super) struct Overlays(HashMap<u32, Vec<PlacedBlock>>);
impl Overlays {
    fn new(doc: &Paper, blocks: Vec<Delta>) -> Self {
        let mut result = Self::default();
        result.extend(doc, blocks);
        result
    }
    fn extend(&mut self, doc: &Paper, blocks: Vec<Delta>) {
        for source in blocks {
            let Some(page) = doc.pages.get(source.page.saturating_sub(1) as usize) else {
                continue;
            };
            let layout = source.typeset(page.width, page.height);
            self.0
                .entry(source.page)
                .or_default()
                .push(PlacedBlock { source, layout });
        }
    }
    pub(super) fn page(&self, no: u32) -> &[PlacedBlock] {
        self.0.get(&no).map_or(&[], Vec::as_slice)
    }
}
pub struct Reader {
    pub item: PaperListItem,
    pub dir: PathBuf,
    pub doc: Arc<Paper>,
    pub(super) overlays: Overlays,
    pub note: String,
    pub summary: Option<serde_json::Value>,
    pub chat: Vec<ChatMessage>,
    pub btw_threads: Vec<paperloom_core::db::BtwThread>,
    pub annotations: Annotations,
    pub target: Option<Rect>,
    pub tiles: HashMap<Tile, Arc<RenderImage>>,
    pub(super) math_tiles: HashMap<MathTile, Arc<RenderImage>>,
    pending: HashSet<Tile>,
    math_pending: HashSet<MathTile>,
    math_wanted: HashSet<MathTile>,
    math_failed: HashSet<MathTile>,
    wanted: HashSet<Tile>,
    failed: HashSet<Tile>,
    pub(super) original: Arc<Renderer>,
    legacy: Option<Arc<Renderer>>,
    legacy_text: Option<Paper>,
    pub page: usize,
    pub(super) scroll: f32,
    pub(super) x: f32,
    pub selection: Option<SelectedText>,
    pub figures: Vec<pdf::Figure>,
    pub(super) panes: [viewport::Pane; 2],
    pub(super) spread: bool,
    pub vertical: bool,
    pub(super) independent: Option<(usize, f32, f32)>,
    pub saved: usize,
    pub jump_history: Vec<(usize, f32, f32)>,
}
impl Reader {
    pub fn load(
        item: PaperListItem,
        db: Arc<Database>,
        dir: PathBuf,
        ocr: bool,
    ) -> Result<Self, String> {
        let id = item.id;
        let item = db.paper_item(id)?;
        let file = dir.join("original.pdf");
        let doc = if item.page_count > 0 {
            if let Ok(Some(cached)) = Paper::load_cached(&db, id) {
                Arc::new(cached)
            } else {
                let parsed = pdf::parser::parse(&file, ocr)?;
                let _ = parsed.save_layout(&db, id);
                let parsed_figs: Vec<pdf::Figure> = parsed
                    .pages
                    .iter()
                    .flat_map(|p| p.figures.iter().cloned())
                    .collect();
                let detail = db.metadata(id)?.ok_or("文献已删除")?;
                let existing = pdf::Figure::from_metadata(&detail.figures_json);
                let outcome = pdf::Figure::merge_refresh(parsed_figs, &existing);
                let figures_json = serde_json::to_string(&outcome.figures).map_err(err)?;
                db.refresh_paper_figures(id, &figures_json, &outcome.id_remaps)?;
                Arc::new(parsed)
            }
        } else {
            let parsed = pdf::parser::parse(&file, ocr)?;
            parsed.ingest(&db, id)?;
            let _ = parsed.save_layout(&db, id);
            Arc::new(parsed)
        };
        let original = Arc::new(Renderer::open(&file)?);
        let legacy = if !dir.join("trans_delta.zst").exists() && dir.join("translated.pdf").exists()
        {
            Some(Arc::new(Renderer::open(&dir.join("translated.pdf"))?))
        } else {
            None
        };
        let legacy_text = if legacy.is_some() {
            pdf::parser::parse(&dir.join("translated.pdf"), false).ok()
        } else {
            None
        };
        let blocks = if legacy.is_some() {
            delta::read(&dir).unwrap_or_default()
        } else {
            delta::read(&dir)?
        };
        let page = (item.last_page.max(1) as usize - 1).min(doc.pages.len() - 1);
        let note = db.get_note(id)?.content;
        let chat = db.list_chat_messages(id)?;
        let btw_threads = db.list_btw_threads(id)?;
        let annotations = Annotations::load(&db, id)?;
        let detail = db.metadata(id)?.ok_or("文献已删除")?;
        let figures = pdf::Figure::from_metadata(&detail.figures_json);
        let summary = serde_json::from_str(&detail.ai_summary).ok();
        let overlays = Overlays::new(&doc, blocks);
        Ok(Self {
            item,
            dir,
            doc,
            original,
            legacy,
            legacy_text,
            overlays,
            note,
            summary,
            chat,
            btw_threads,
            annotations,
            target: None,
            figures,
            page,
            scroll: 0.,
            x: 0.,
            selection: None,
            tiles: HashMap::new(),
            math_tiles: HashMap::new(),
            pending: HashSet::new(),
            math_pending: HashSet::new(),
            math_wanted: HashSet::new(),
            math_failed: HashSet::new(),
            wanted: HashSet::new(),
            failed: HashSet::new(),
            panes: Default::default(),
            spread: false,
            vertical: false,
            independent: None,
            saved: page,
            jump_history: Vec::new(),
        })
    }
    fn text_page(&self, no: u32, translated: bool) -> Option<&pdf::Page> {
        let page = no as usize - 1;
        if translated && self.legacy.is_some() {
            self.legacy_text.as_ref()?.pages.get(page)
        } else {
            self.doc.pages.get(page)
        }
    }
    pub fn translated(&self) -> bool {
        !self.overlays.0.is_empty() || self.legacy.is_some()
    }
    pub fn set_delta(&mut self, blocks: Vec<Delta>, replace_legacy: bool) {
        self.overlays = Overlays::new(&self.doc, blocks);
        if replace_legacy {
            self.legacy = None;
            self.legacy_text = None;
        }
    }
    pub fn preview(&mut self, batch: Vec<Delta>, first: bool) {
        if first {
            self.overlays.0.remove(&batch[0].page);
        }
        self.overlays.extend(&self.doc, batch);
    }
    pub fn push_jump_history(&mut self) {
        let entry = (self.page, self.scroll, self.x);
        if self.jump_history.last().copied() != Some(entry) {
            if self.jump_history.len() >= 32 {
                self.jump_history.remove(0);
            }
            self.jump_history.push(entry);
        }
    }
    pub fn jump_back(&mut self) -> Option<usize> {
        let (page, scroll, x) = self.jump_history.pop()?;
        let max_page = self
            .doc
            .pages
            .len()
            .saturating_sub(1 + usize::from(self.spread));
        self.page = page.min(max_page);
        self.scroll = scroll;
        self.x = x;
        if self.independent.is_some() {
            self.independent = Some((self.page, self.scroll, self.x));
        }
        self.selection = None;
        self.target = None;
        Some(self.page + 1)
    }
    pub fn jump(&mut self, no: usize) {
        self.page = no
            .saturating_sub(1)
            .min(self.doc.pages.len() - 1 - usize::from(self.spread));
        self.scroll = 0.;
        if self.independent.is_some() {
            self.independent = Some((self.page, 0., self.x));
        }
        self.selection = None;
        self.target = None;
    }
    pub fn turn(&mut self, step: isize) {
        self.jump((self.page + 1).saturating_add_signed(step));
    }
}
fn reader_button(
    cx: &mut Context<Desktop>,
    dark: bool,
    id: &'static str,
    kind: Btn,
    label: impl Into<SharedString>,
    click: impl Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    ubtn_id(cx, dark, id, kind, label, click)
        .h(px(25.))
        .px(px(6.))
        .py_0()
        .rounded_md()
}
fn frame(
    renderer: &Renderer,
    key: Tile,
    bbox: Rect,
    width: u32,
) -> Result<Arc<RenderImage>, String> {
    let data = renderer.tile(key.page, bbox, width)?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(data)])))
}
fn math_frame(
    renderer: &Renderer,
    page: u32,
    source: Rect,
    width: u32,
) -> Result<Arc<RenderImage>, String> {
    let data = renderer.tile(page, source, width)?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(data)])))
}
fn link_occluded_by_overlay(r: &Reader, no: u32, translated: bool, bbox: Rect) -> bool {
    if !translated || r.legacy.is_some() {
        return false;
    }
    let cx = bbox.x + bbox.w * 0.5;
    let cy = bbox.y + bbox.h * 0.5;
    r.overlays
        .page(no)
        .iter()
        .any(|b| !b.layout.overflow && b.source.rect.contains(cx, cy))
}

impl Desktop {
    pub(super) fn activate_pdf_link(
        &mut self,
        target: &pdf::LinkTarget,
        cx: &mut Context<Self>,
    ) {
        self.hover_link = None;
        match target {
            pdf::LinkTarget::Uri(url) => {
                cx.open_url(url);
                self.toast(format!("正在打开链接：{url}"), cx);
            }
            pdf::LinkTarget::Page { page, y } => {
                if let Some(r) = &mut self.reader {
                    let target_page = (*page as usize).clamp(1, r.doc.pages.len().max(1));
                    r.push_jump_history();
                    r.jump(target_page);
                    if let Some(ny) = *y {
                        r.target = Some(Rect {
                            x: 0.,
                            y: ny,
                            w: 1.,
                            h: 0.04,
                        });
                    }
                    self.status =
                        format!("已跳转至第 {target_page} 页（点「← 返回」或 Alt+← 回到原位）");
                }
            }
        }
    }

    pub(super) fn jump_back(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader
            && let Some(page) = r.jump_back()
        {
            self.hover_link = None;
            self.status = format!("已返回第 {page} 页");
            cx.notify();
        }
    }

    fn schedule(&mut self, visible: HashMap<Tile, (Rect, u32)>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else {
            return;
        };
        let revision = self.generation;
        r.wanted = visible.keys().copied().collect();
        r.failed.retain(|k| r.wanted.contains(k));
        r.tiles.retain(|key, image| {
            if r.wanted.contains(key) {
                true
            } else {
                cx.drop_image(image.clone(), None);
                false
            }
        });
        for (key, (bbox, width)) in visible {
            if r.pending.len() >= 2 {
                break;
            }
            if r.tiles.contains_key(&key) || r.failed.contains(&key) || !r.pending.insert(key) {
                continue;
            }
            let engine = if key.old {
                r.legacy.as_ref().unwrap_or(&r.original)
            } else {
                &r.original
            }
            .clone();
            let task = cx
                .background_executor()
                .spawn(async move { frame(&engine, key, bbox, width) });
            cx.spawn(async move |view, cx| {
                let result = task.await;
                let _ = view.update(cx, |this, cx| {
                    if this.generation != revision {
                        return;
                    }
                    if let Some(reader) = &mut this.reader {
                        reader.pending.remove(&key);
                        if reader.wanted.contains(&key) {
                            match result {
                                Ok(img) => {
                                    reader.tiles.insert(key, img);
                                }
                                Err(e) => {
                                    reader.failed.insert(key);
                                    this.status = e;
                                }
                            }
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
    fn schedule_math(&mut self, visible: HashMap<MathTile, (u32, Rect)>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else {
            return;
        };
        let revision = self.generation;
        r.math_wanted = visible.keys().cloned().collect();
        r.math_failed.retain(|key| r.math_wanted.contains(key));
        r.math_tiles.retain(|key, image| {
            if r.math_wanted.contains(key) {
                true
            } else {
                cx.drop_image(image.clone(), None);
                false
            }
        });
        for (key, (page, source)) in visible {
            if r.math_pending.len() >= 2 {
                break;
            }
            if r.math_tiles.contains_key(&key)
                || r.math_failed.contains(&key)
                || !r.math_pending.insert(key.clone())
            {
                continue;
            }
            let engine = r.original.clone();
            let task_key = key.clone();
            let task = cx
                .background_executor()
                .spawn(async move { math_frame(&engine, page, source, task_key.width) });
            cx.spawn(async move |view, cx| {
                let result = task.await;
                let _ = view.update(cx, |this, cx| {
                    if this.generation != revision {
                        return;
                    }
                    if let Some(reader) = &mut this.reader {
                        reader.math_pending.remove(&key);
                        if reader.math_wanted.contains(&key) {
                            match result {
                                Ok(img) => {
                                    reader.math_tiles.insert(key, img);
                                }
                                Err(e) => {
                                    reader.math_failed.insert(key);
                                    this.status = e;
                                }
                            }
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
    }
    pub(super) fn document(
        &mut self,
        left_w: f32,
        right_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let Some(r) = &mut self.reader else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(pal.text))
                        .child(if self.busy {
                            "正在打开文献…"
                        } else {
                            "从一篇论文开始"
                        }),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(pal.muted))
                        .child(if self.busy {
                            "正在读取页面与目录"
                        } else {
                            "拖入 PDF 或文件夹，或从左侧文献库选择论文"
                        }),
                )
                .when(!self.busy, |d| {
                    d.child(ubtn(
                        cx,
                        dark,
                        Btn::Primary,
                        "+ 选择 PDF",
                        |this, _, _, cx| {
                            if let Some(paths) = rfd::FileDialog::new()
                                .add_filter("PDF", &["pdf"])
                                .pick_files()
                            {
                                this.import(paths, cx);
                            }
                        },
                    ))
                })
                .into_any_element();
        };
        let size = window.viewport_size();
        let dual = self.mode == 1;
        let vertical = dual && r.vertical;
        let pages = r.doc.pages.len();
        let spread = !dual && self.spread && pages > 1;
        r.spread = spread;
        if spread {
            r.page = r.page.min(pages - 2);
        }
        let paired = dual || spread;
        let total_reader_w = (f32::from(size.width)
            - if self.left {
                left_w + LEFT_HANDLE_W
            } else {
                0.
            }
            - if self.right {
                right_w + RIGHT_HANDLE_W
            } else {
                0.
            })
        .max(120.);
        let compact_bar = total_reader_w < 940.;
        let two_rows = total_reader_w < 676.;
        let tool_h = if two_rows { 68. } else { 39. };
        let tabs_h = if self.tabs.is_empty() { 0. } else { 36. };
        let crop_h = if self.gesture.crop || self.gesture.captured.is_some() {
            if total_reader_w < 400. { 68. } else { 39. }
        } else {
            0.
        };
        let dock_h = if self.gesture.append {
            (f32::from(size.height) * 0.24).clamp(105., 210.)
        } else {
            0.
        };
        let header_h = 48. + tabs_h + tool_h + crop_h;
        let total_reader_h = (f32::from(size.height) - header_h - 26. - dock_h).max(100.);
        let span = (if vertical {
            total_reader_h
        } else {
            total_reader_w
        }) - viewport::GAP;
        let limit: f32 = if vertical { 72. } else { 112. };
        let split = if dual {
            let min = limit.min(span * 0.45);
            (span * self.split[usize::from(vertical)])
                .round()
                .clamp(min, span - min)
        } else {
            span * 0.5
        };
        for i in 0..if paired { 2 } else { 1 } {
            let extent = if i == 0 { split } else { span - split };
            let w = if paired && !vertical {
                extent
            } else {
                total_reader_w
            };
            let h = if vertical { extent } else { total_reader_h };
            r.panes[i].layout(&r.doc, w, h, self.zoom, spread);
        }
        let primary = &r.panes[0];
        if let Some(area) = r.target.take() {
            let row = primary.row(r.page);
            r.scroll = (area.y * (row - 14.) - primary.h * 0.24)
                .clamp(0., (row - primary.h).max(0.))
                / row;
            r.x = if primary.max_x() > 0. {
                (((area.x + area.w * 0.5) * primary.width - primary.w / 2.) / primary.max_x())
                    .clamp(0., 1.)
            } else {
                0.
            };
            if r.independent.is_some() {
                r.independent = Some((r.page, r.scroll, r.x));
            }
        }
        let linked = r.independent.is_none();
        let page = r.page + 1;
        let pinned = r.item.is_pinned;
        if r.saved != r.page {
            r.saved = r.page;
            r.item.last_page = page as i64;
            if let Some(item) = self.papers.iter_mut().find(|p| p.id == r.item.id) {
                item.last_page = page as i64;
            }
            let _ =
                self.db
                    .update_paper_reading_state(r.item.id, Some(page as i64), None, None, None);
            if let Some(job) = self.jobs.get(&r.item.id) {
                job.focus(page as u32);
            }
        }
        let mut view = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(vertical, |d| d.flex_col());
        let mut visible = HashMap::new();
        let mut visible_math: HashMap<MathTile, (u32, Rect)> = HashMap::new();
        let mut sel_anchor: Option<(f32, f32, f32)> = None;
        for pane_ix in 0..if paired { 2 } else { 1 } {
            let translated = self.mode == 2 || (dual && pane_ix == 1);
            let (start_page, fraction, pan_x) = r.position(pane_ix);
            let current = start_page + if spread { pane_ix } else { 0 };
            let geom = &mut r.panes[pane_ix];
            let (vw, vh, width) = (geom.w, geom.h, geom.width);
            let scroll = geom.top(start_page, fraction);
            let x = ((vw - width) / 2.).max(0.) - pan_x * geom.max_x();
            let rel_pane_x = if pane_ix == 1 && !vertical {
                split + viewport::GAP
            } else {
                0.
            };
            let rel_pane_y = if pane_ix == 1 && vertical {
                split + viewport::GAP
            } else {
                0.
            };
            let pane_x = if self.left {
                left_w + LEFT_HANDLE_W
            } else {
                0.
            } + rel_pane_x;
            let pane_y = header_h + rel_pane_y;
            let density = window.scale_factor().min((2_000_000. / (vw * vh)).sqrt());
            if (self.zoom_timer.is_none()
                && !matches!(self.reader_drag, Some(viewport::Drag::Divider { .. })))
                || geom.raster == 0
            {
                geom.raster = (width * density).round().clamp(1., 8192.) as u32;
            }
            let raster = geom.raster;
            let pane_height = if vertical {
                if pane_ix == 0 { split } else { span - split }
            } else {
                total_reader_h
            };
            let mut sheet_boxes: Vec<std::rc::Rc<std::cell::Cell<selection::PageBox>>> = Vec::new();
            let mut pages_layer = div().size_full().relative();
            let mut pane = theme::dmousedown(
                theme::dmousedown(
                    div()
                        .id(("pdf-pane", pane_ix))
                        .relative()
                        .flex_none()
                        .w(px(vw))
                        .h(px(pane_height))
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden(),
                    MouseButton::Middle,
                    cx,
                    |this, e, _, _| this.gesture.pan = Some(e.position),
                ),
                MouseButton::Left,
                cx,
                |this, e, _, cx| {
                    if this.gesture.hand {
                        this.gesture.pan = Some(e.position)
                    } else if !this.gesture.crop && this.gesture.press_pos.is_none() {
                        let had_ro = this.ro_selection.selected_text().is_some();
                        this.ro_selection.clear();
                        if let Some(r) = &mut this.reader
                            && r.selection.is_some()
                        {
                            r.selection = None;
                            cx.notify();
                        } else if had_ro {
                            cx.notify();
                        }
                    }
                },
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if this.reader_drag.is_some() || this.gesture.drag.is_some() {
                    return;
                }
                if e.pressed_button == Some(MouseButton::Middle)
                    || (e.pressed_button == Some(MouseButton::Left) && this.gesture.hand)
                {
                    if let (Some(pos), Some(r)) =
                        (this.gesture.pan.replace(e.position), &mut this.reader)
                    {
                        let d = e.position - pos;
                        r.pan(pane_ix, d.y.into(), d.x.into());
                        cx.notify();
                    }
                } else {
                    this.gesture.pan = None;
                }
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                if this.gesture.drag.is_some() || this.reader_drag.is_some() {
                    return;
                }
                let delta = event.delta.pixel_delta(px(36.));
                let dy = f32::from(delta.y);
                let dx = f32::from(delta.x);
                if event.modifiers.control || event.modifiers.platform {
                    this.set_zoom(this.zoom + dy.signum() * 0.1, cx);
                } else if let Some(r) = &mut this.reader {
                    if event.modifiers.shift {
                        r.pan(pane_ix, 0., dy);
                    } else {
                        r.pan(pane_ix, dy, dx);
                    }
                    cx.notify();
                }
            }));
            let mut y = 8. - scroll;
            for p in r
                .doc
                .pages
                .iter()
                .skip(current)
                .take(if spread { 1 } else { pages })
            {
                if y > vh {
                    break;
                }
                let h = (width * p.height / p.width).round().max(1.);
                let no = p.no;
                let mut sheet = div()
                    .id(("page", no as usize))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(width))
                    .h(px(h))
                    .overflow_hidden()
                    .shadow_sm()
                    .bg(white());
                let bounds = std::rc::Rc::new(std::cell::Cell::new(selection::PageBox {
                    x: pane_x + x,
                    y: pane_y + y,
                    w: width,
                    h,
                    no,
                }));
                sheet_boxes.push(bounds.clone());
                let scale = raster as f32 / width;
                let tile = 768. / scale;
                let mut top = (-y / tile).floor().max(0.) as u32;
                while (top as f32) * tile < h.min(vh - y) {
                    let ty = top as f32 * tile;
                    let th = tile.min(h - ty);
                    let mut col = (-x / tile).floor().max(0.) as u32;
                    while (col as f32) * tile < width.min(vw - x) {
                        let tx = col as f32 * tile;
                        let tw = tile.min(width - tx);
                        let key = Tile {
                            page: no,
                            width: raster,
                            row: top,
                            column: col,
                            old: translated && r.legacy.is_some(),
                        };
                        let bbox = Rect {
                            x: tx / width,
                            y: ty / h,
                            w: tw / width,
                            h: th / h,
                        };
                        visible.insert(key, (bbox, (tw * scale).round().max(1.) as u32));
                        if let Some(bitmap) = r.tiles.get(&key) {
                            sheet = sheet.child(
                                img(bitmap.clone())
                                    .absolute()
                                    .left(px(tx))
                                    .top(px(ty))
                                    .w(px(tw))
                                    .h(px(th)),
                            );
                        }
                        col += 1;
                    }
                    top += 1;
                }
                if translated && r.legacy.is_none() {
                    for block in r.overlays.page(no) {
                        let bbox = block.source.rect;
                        if bbox.bottom() * h + y < 0.
                            || bbox.y * h + y > vh
                            || bbox.right() * width + x < 0.
                            || bbox.x * width + x > vw
                        {
                            continue;
                        }
                        if block.layout.overflow {
                            sheet = sheet.child(
                                div()
                                    .absolute()
                                    .left(px(bbox.x * width + 4.))
                                    .top(px(bbox.y * h + 4.))
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(0xb45309))
                                    .text_color(white())
                                    .text_size(px(11.))
                                    .child("原文保留 · 译文排版空间不足"),
                            );
                            continue;
                        }
                        let font = block.layout.size * width / p.width;
                        let bg_col = match block.source.bg {
                            Some([r, g, b]) => {
                                rgb(((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
                            }
                            None => rgb(0xffffff),
                        };
                        // White-masking the paragraph, then paint each text run
                        // and a fresh crop of each immutable source equation.
                        sheet = sheet.child(region(bbox, width, h).bg(bg_col).overflow_hidden());
                        for (mi, run) in block.layout.runs.iter().enumerate() {
                            if run.source.is_some() {
                                let Some(src) = run.source else { continue };
                                let area = run.rect;
                                if area.bottom() * h + y < 0. || area.y * h + y > vh {
                                    continue;
                                }
                                let src = src.clip();
                                let key = MathTile {
                                    id: block.source.id.clone(),
                                    page: no,
                                    index: mi,
                                    source: [
                                        src.x.to_bits(),
                                        src.y.to_bits(),
                                        src.w.to_bits(),
                                        src.h.to_bits(),
                                    ],
                                    width: (run.rect.w * width * density).round().clamp(12., 4096.)
                                        as u32,
                                };
                                visible_math.insert(key.clone(), (no, src));
                                if let Some(bitmap) = r.math_tiles.get(&key) {
                                    sheet = sheet.child(
                                        img(bitmap.clone())
                                            .absolute()
                                            .left(px(area.x * width))
                                            .top(px(area.y * h))
                                            .w(px(area.w * width))
                                            .h(px(area.h * h)),
                                    );
                                } else {
                                    sheet = sheet.child(region(area, width, h).bg(bg_col));
                                }
                            } else if let Some(text) = block.source.zh.get(run.range.clone()) {
                                let mut label = div()
                                    .absolute()
                                    .left(px(run.rect.x * width))
                                    .top(px(run.rect.y * h))
                                    .w(px((run.rect.w * width).max(1.)))
                                    .h(px((run.rect.h * h).max(1.)))
                                    .overflow_hidden()
                                    .text_color(black())
                                    .font_family(if cfg!(windows) { "SimSun" } else { "Songti SC" })
                                    .text_size(px(font))
                                    .line_height(px(font * 1.16))
                                    .whitespace_nowrap()
                                    .child(StyledText::new(text.to_owned()));
                                if block.source.flow.as_ref().is_some_and(|f| f.heading) {
                                    label = label.font_weight(FontWeight::SEMIBOLD);
                                }
                                sheet = sheet.child(label);
                            }
                        }
                    }
                }
                if !self.gesture.crop && !self.gesture.hand {
                    for (li, link) in p.links.iter().enumerate() {
                        let lbox = link.bbox;
                        if lbox.bottom() * h + y < 0. || lbox.y * h + y > vh {
                            continue;
                        }
                        if link_occluded_by_overlay(r, no, translated, lbox) {
                            continue;
                        }
                        let hint = match &link.target {
                            pdf::LinkTarget::Uri(u) => format!("打开链接：{u}"),
                            pdf::LinkTarget::Page { page, .. } => format!("跳转至第 {page} 页"),
                        };
                        let hint_clear = hint.clone();
                        sheet = sheet.child(
                            region(lbox, width, h)
                                .id(("pdflink", (pane_ix << 24) ^ ((no as usize) << 12) ^ li))
                                .cursor_pointer()
                                .rounded_xs()
                                .hover(|s| {
                                    s.bg(rgba(0x4f46e522))
                                        .border_b_1()
                                        .border_color(rgba(0x4f46e599))
                                })
                                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                    if *hovered {
                                        if this.hover_link.as_deref() != Some(hint.as_str()) {
                                            this.hover_link = Some(hint.clone());
                                            cx.notify();
                                        }
                                    } else if this.hover_link.as_deref()
                                        == Some(hint_clear.as_str())
                                    {
                                        this.hover_link = None;
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                }
                for mark in r.annotations.page(no, translated) {
                    let aid = mark.data.id;
                    for (ri, &bbox) in mark.rects.iter().enumerate() {
                        if bbox.bottom() * h + y < 0. || bbox.y * h + y > vh {
                            continue;
                        }
                        let color = mark.color;
                        let base = dclick(
                            region(bbox, width, h)
                                .id(("amark", (aid as usize) * 64 + ri))
                                .cursor_pointer(),
                            cx,
                            move |this, _, window, cx| {
                                if this.gesture.dragged
                                    || this.gesture.crop
                                    || this.gesture.drag.is_some()
                                {
                                    return;
                                }
                                cx.stop_propagation();
                                this.gesture.press_pos = None;
                                this.gesture.start_word = None;
                                this.gesture.last_word = None;
                                this.left = true;
                                this.left_tab = 2;
                                this.gesture.edit_comment = Some(aid);
                                if let Some(r) = &this.reader
                                    && let Some(a) = r.annotations.iter().find(|a| a.id == aid)
                                {
                                    this.forms
                                        .comment
                                        .update(cx, |entry, cx| entry.set(a.comment.clone(), cx));
                                    window.focus(&this.forms.comment.focus_handle(cx), cx);
                                }
                                cx.notify();
                            },
                        );
                        sheet = sheet.child(match mark.data.kind.as_str() {
                            "area" => base.border_1().border_dashed().border_color(rgb(color)),
                            "underline" => base.border_b_2().border_color(rgb(color)),
                            _ => base.bg(rgba((color << 8) | 0x66)),
                        });
                        if self.gesture.pulse == Some(aid) {
                            sheet = sheet.child(
                                region(bbox, width, h)
                                    .border_2()
                                    .border_color(rgb(ACCENT))
                                    .bg(rgba(0x818cf84a)),
                            );
                        }
                    }
                }
                if !self.gesture.crop && !self.gesture.hand {
                    sheet = sheet.cursor(CursorStyle::IBeam);
                } else if self.gesture.hand {
                    sheet = sheet.cursor(CursorStyle::OpenHand);
                }
                if translated && r.legacy.is_none() && !r.overlays.page(no).is_empty() {
                    let b_down = bounds.clone();
                    let b_up = bounds.clone();
                    let layout_runs = r
                        .overlays
                        .page(no)
                        .iter()
                        .enumerate()
                        .map(|(index, b)| (index, b.source.zh.clone(), b.layout.clone()))
                        .collect::<Vec<_>>();
                    sheet = theme::dmousedown(
                        sheet,
                        MouseButton::Left,
                        cx,
                        move |this, e, window, cx| {
                            if this.gesture.hand || this.gesture.crop {
                                return;
                            }
                            this.ro_selection.clear();
                            this.cancel_lookup();
                            this.gesture.cancel_drag();
                            let Some(reader) = &mut this.reader else {
                                return;
                            };
                            reader.selection = None;
                            if let Some(drag) = translated_selection::TextDrag::start_flow(
                                b_down.get(),
                                &layout_runs,
                                e.position,
                            ) {
                                this.gesture.translation = Some(drag);
                                this.gesture.press_pos = Some(e.position);
                            } else {
                                this.gesture.press_pos = Some(e.position);
                                this.gesture.dragged = false;
                            }
                            window.focus(&this.focus, cx);
                            cx.notify();
                        },
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseUpEvent, window, cx| {
                            if this.gesture.translation.is_some()
                                || this.gesture.crop
                                || this.gesture.hand
                                || this.gesture.dragged
                                || this.gesture.append
                                || e.click_count != 1
                            {
                                return;
                            }
                            let Some(press) = this.gesture.press_pos.take() else {
                                return;
                            };
                            if (e.position - press).magnitude() >= 4. {
                                return;
                            }
                            let (u, v) = b_up.get().normalized(e.position);
                            let hit_target = this.reader.as_ref().and_then(|r| {
                                let p = r.doc.pages.get(no.saturating_sub(1) as usize)?;
                                let link = p.hit_link(u, v)?;
                                (!link_occluded_by_overlay(r, no, true, link.bbox))
                                    .then(|| link.target.clone())
                            });
                            if let Some(target) = hit_target {
                                this.activate_pdf_link(&target, cx);
                                window.focus(&this.focus, cx);
                                cx.notify();
                            }
                        }),
                    );
                } else {
                    let b_down = bounds.clone();
                    let b_move = bounds.clone();
                    let b_up = bounds.clone();
                    sheet = theme::dmousedown(
                        sheet,
                        MouseButton::Left,
                        cx,
                        move |this, e, window, cx| {
                            if this.gesture.crop || this.gesture.hand {
                                return;
                            }
                            this.ro_selection.clear();
                            this.cancel_lookup();
                            this.gesture.cancel_drag();
                            let (u, v) = b_down.get().normalized(e.position);
                            this.gesture.press_pos = Some(e.position);
                            this.gesture.dragged = false;
                            this.gesture.last_word = None;
                            this.gesture.start_word = this
                                .reader
                                .as_ref()
                                .and_then(|r| r.text_page(no, translated))
                                .and_then(|p| p.hit_word(u, v))
                                .map(|i| (no, i));
                            window.focus(&this.focus, cx);
                            cx.notify();
                        },
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        if this.gesture.translation.is_some()
                            || this.gesture.crop
                            || this.gesture.hand
                            || event.pressed_button != Some(MouseButton::Left)
                        {
                            return;
                        }
                        let Some(press) = this.gesture.press_pos else {
                            return;
                        };
                        let Some(reader) = &mut this.reader else {
                            return;
                        };
                        let Some(p) = reader.text_page(no, translated) else {
                            return;
                        };
                        let (u, v) = b_move.get().normalized(event.position);
                        let start = match this.gesture.start_word {
                            Some((page, idx)) if page == no => idx,
                            Some(_) => return,
                            None => {
                                let Some(idx) = p.hit_word(u, v) else {
                                    return;
                                };
                                this.gesture.start_word = Some((no, idx));
                                idx
                            }
                        };
                        let moved = (event.position - press).magnitude() >= 3.;
                        if let Some(end) = p.drag_word(u, v, Some(start))
                            && (end != start || moved || this.gesture.dragged)
                            && (this.gesture.last_word != Some(end) || !this.gesture.dragged)
                            && let Some(content) = p.select_words(start, end)
                        {
                            this.gesture.last_word = Some(end);
                            this.gesture.dragged = true;
                            reader.selection = Some(SelectedText {
                                page: no as usize,
                                translated,
                                content,
                                linked_rects: Vec::new(),
                            });
                            this.refresh_selection_links(false, cx);
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseUpEvent, window, cx| {
                            if this.gesture.translation.is_some()
                                || this.gesture.crop
                                || this.gesture.hand
                                || this.gesture.dragged
                            {
                                return;
                            }
                            let Some(press) = this.gesture.press_pos.take() else {
                                return;
                            };
                            this.gesture.start_word = None;
                            this.gesture.last_word = None;
                            this.cancel_lookup();
                            let (u, v) = b_up.get().normalized(e.position);
                            if e.click_count == 1
                                && !this.gesture.append
                                && (e.position - press).magnitude() < 4.
                            {
                                let hit_target = this.reader.as_ref().and_then(|r| {
                                    let p = r.doc.pages.get(no.saturating_sub(1) as usize)?;
                                    let link = p.hit_link(u, v)?;
                                    (!link_occluded_by_overlay(r, no, translated, link.bbox))
                                        .then(|| link.target.clone())
                                });
                                if let Some(target) = hit_target {
                                    if let Some(r) = &mut this.reader {
                                        r.selection = None;
                                    }
                                    this.activate_pdf_link(&target, cx);
                                    window.focus(&this.focus, cx);
                                    cx.notify();
                                    return;
                                }
                            }
                            let mut auto_translate = false;
                            if let Some(r) = &mut this.reader
                                && let Some(p) = r.text_page(no, translated)
                            {
                                if e.click_count >= 3 {
                                    if let Some(block) =
                                        p.blocks.iter().find(|b| b.bbox.contains(u, v))
                                    {
                                        let text = block.text.clone();
                                        let area = block.bbox;
                                        if this.gesture.append {
                                            this.gesture
                                                .fragments
                                                .push((no as usize, text.clone()));
                                        }
                                        r.selection =
                                            Some(SelectedText::single(no, translated, area, text));
                                    }
                                } else if e.click_count == 2 {
                                    if let Some(ix) = p.hit_word(u, v) {
                                        let w = &p.words[ix];
                                        r.selection = Some(SelectedText::single(
                                            no,
                                            translated,
                                            w.bbox,
                                            w.text.clone(),
                                        ));
                                        auto_translate = true;
                                    }
                                } else if let Some(ix) = p.word_index(u, v) {
                                    let w = &p.words[ix];
                                    let same_single = r.selection.as_ref().is_some_and(|s| {
                                        s.page == no as usize
                                            && s.translated == translated
                                            && s.content.rects.len() == 1
                                            && s.content.rects[0] == w.bbox
                                    });
                                    if same_single && !this.gesture.append {
                                        r.selection = None;
                                    } else {
                                        if this.gesture.append {
                                            this.gesture
                                                .fragments
                                                .push((no as usize, w.text.clone()));
                                        }
                                        r.selection = Some(SelectedText::single(
                                            no,
                                            translated,
                                            w.bbox,
                                            w.text.clone(),
                                        ));
                                    }
                                } else {
                                    r.selection = None;
                                }
                            }
                            window.focus(&this.focus, cx);
                            this.refresh_selection_links(!auto_translate, cx);
                            cx.notify();
                            if auto_translate {
                                this.translate_selection(cx);
                            }
                        }),
                    );
                }
                if let Some(selected) = r.selection.as_ref().filter(|s| s.page == no as usize) {
                    let rects = &selected.content.rects;
                    if selected.translated == translated && !rects.is_empty() {
                        let min_x = rects.iter().map(|rc| rc.x).fold(1.0f32, f32::min);
                        let max_x = rects.iter().map(|rc| rc.right()).fold(0.0f32, f32::max);
                        let min_y = rects.iter().map(|rc| rc.y).fold(1.0f32, f32::min);
                        let max_y = rects.iter().map(|rc| rc.bottom()).fold(0.0f32, f32::max);
                        let cx_rel = rel_pane_x + x + ((min_x + max_x) * 0.5) * width;
                        let top_rel = tool_h + crop_h + rel_pane_y + y + min_y * h;
                        let bot_rel = tool_h + crop_h + rel_pane_y + y + max_y * h;
                        sel_anchor = Some((cx_rel, top_rel, bot_rel));
                    }
                    if translated != selected.translated {
                        if !selected.linked_rects.is_empty() {
                            for &rect in &selected.linked_rects {
                                sheet = sheet.child(region(rect, width, h).bg(rgba(0x805ad538)));
                            }
                        } else if r.overlays.page(no).is_empty() {
                            for &rect in rects {
                                sheet = sheet.child(region(rect, width, h).bg(rgba(0x805ad52a)));
                            }
                        }
                    } else {
                        for &rect in rects {
                            sheet = sheet.child(region(rect, width, h).bg(rgba(0x805ad54a)));
                        }
                    }
                }
                let show_fig_badges = !self.gesture.crop && self.gesture.captured.is_none();
                if show_fig_badges {
                    for (ix, fig) in r.figures.iter().enumerate().filter(|(_, f)| f.page == no) {
                        let running = self
                            .assistant
                            .figures
                            .contains_key(&(r.item.id, fig.id.clone()));
                        let chat_count = fig
                            .ai_chat
                            .len()
                            .max(usize::from(!fig.ai_analysis.trim().is_empty()));
                        let (label, badge_w): (SharedString, f32) = if running {
                            ("⏳ 解读中".into(), 66.)
                        } else if chat_count == 0 {
                            ("✨ 解读".into(), 54.)
                        } else {
                            (format!("图解({chat_count})").into(), 60.)
                        };
                        let area = fig.bbox;
                        if area.right() * width + x < 0.
                            || area.x * width + x >= vw - viewport::TRACK
                            || area.bottom() * h + y < 0.
                            || area.y * h + y >= vh
                        {
                            continue;
                        }
                        let bx = (area.right() * width - badge_w - 4.)
                            .min(vw - x - viewport::TRACK - badge_w - 5.)
                            .clamp(
                                (4. - x).max(4.),
                                (width - badge_w - 4.).max((4. - x).max(4.)),
                            );
                        let by = (area.y * h - 22.).max(4. - y).clamp(4., (h - 24.).max(4.));
                        sheet = sheet.child(
                            div()
                                .id(("figure", ix))
                                .absolute()
                                .left(px(bx))
                                .top(px(by))
                                .child(theme::fig_badge_box(
                                    cx,
                                    dark,
                                    ix,
                                    running,
                                    chat_count > 0,
                                    label,
                                    Box::new(move |this, _, _, cx| this.open_figure(ix, cx)),
                                )),
                        );
                    }
                    for thread in r.btw_threads.iter().filter(|t| {
                        t.source == "pdf"
                            && t.page == Some(no as i64)
                            && (t.side == "translated") == translated
                    }) {
                        let rects = thread.parsed_rects();
                        if rects.is_empty() {
                            continue;
                        }
                        let tid = thread.id;
                        let pulsed = self.gesture.pulse_btw == Some(tid);
                        let mut x0 = f32::INFINITY;
                        let mut y0 = f32::INFINITY;
                        let mut x1 = 0.0f32;
                        let mut y1 = 0.0f32;
                        for &rc in &rects {
                            x0 = x0.min(rc.x);
                            y0 = y0.min(rc.y);
                            x1 = x1.max(rc.right());
                            y1 = y1.max(rc.bottom());
                            let mut hl = region(rc, width, h)
                                .bg(rgba(if pulsed { 0x0d948844 } else { 0x0d94881c }))
                                .border_b_2()
                                .border_color(rgba(0x0d9488bb));
                            if pulsed {
                                hl = hl.border_2().border_color(rgb(0x0d9488));
                            }
                            sheet = sheet.child(hl);
                        }
                        let area = Rect {
                            x: x0,
                            y: y0,
                            w: (x1 - x0).max(0.01),
                            h: (y1 - y0).max(0.01),
                        };
                        if area.right() * width + x < 0.
                            || area.x * width + x >= vw - viewport::TRACK
                            || area.bottom() * h + y < 0.
                            || area.y * h + y >= vh
                        {
                            continue;
                        }
                        let running = self.assistant.btw_tasks.contains_key(&tid);
                        let turn_count = thread.turns().len();
                        let (label, badge_w): (SharedString, f32) = if running {
                            ("⏳ BTW".into(), 58.)
                        } else if turn_count > 0 {
                            (format!("💬 BTW({turn_count})").into(), 72.)
                        } else {
                            ("💬 BTW".into(), 58.)
                        };
                        let bx = (area.right() * width - badge_w - 2.)
                            .min(vw - x - viewport::TRACK - badge_w - 5.)
                            .clamp(
                                (4. - x).max(4.),
                                (width - badge_w - 4.).max((4. - x).max(4.)),
                            );
                        let by = (area.y * h - 22.).max(4. - y).clamp(4., (h - 24.).max(4.));
                        let badge_key = (tid as usize) * 2 + usize::from(translated);
                        sheet = sheet.child(
                            div()
                                .id(("btw-anchor", badge_key))
                                .absolute()
                                .left(px(bx))
                                .top(px(by))
                                .child(theme::btw_badge_box(
                                    cx,
                                    dark,
                                    badge_key,
                                    running,
                                    turn_count > 0,
                                    label,
                                    Box::new(move |this, _, _, cx| this.open_btw_window(tid, cx)),
                                )),
                        );
                    }
                }
                if !translated {
                    if let Some((n, bbox)) = self.gesture.captured
                        && n == no
                    {
                        sheet = sheet.child(
                            region(bbox, width, h)
                                .border_2()
                                .border_color(rgb(ACCENT))
                                .bg(rgba(0x4f46e518)),
                        );
                    }
                    if self.gesture.crop {
                        sheet = sheet.child(Self::mask(&self.gesture, bounds.clone(), cx));
                    }
                }
                pages_layer = pages_layer.child(sheet);
                y += h + 14.;
            }
            if !sheet_boxes.is_empty() {
                pages_layer = pages_layer.on_children_prepainted(move |children_bounds, _, _| {
                    for (cell, b) in sheet_boxes.iter().zip(children_bounds.iter()) {
                        let mut pb = cell.get();
                        pb.x = f32::from(b.origin.x);
                        pb.y = f32::from(b.origin.y);
                        pb.w = f32::from(b.size.width).max(1.);
                        pb.h = f32::from(b.size.height).max(1.);
                        cell.set(pb);
                    }
                });
            }
            pane = pane.child(pages_layer);
            if translated && !r.translated() {
                pane = pane.child(
                    div()
                        .absolute()
                        .top_2()
                        .left_2()
                        .rounded_md()
                        .bg(rgb(0x4338ca))
                        .text_color(white())
                        .p_2()
                        .child("尚无译文 · 点击上方翻译"),
                );
            }
            for horizontal in [false, true] {
                if let Some(track) = viewport::scrollbar(r, pane_ix, horizontal, dark, cx) {
                    pane = pane.child(track);
                }
            }
            view = view.child(pane);
            if pane_ix == 0 && dual {
                view = view.child(viewport::divider(vertical, span, split, dark, cx));
            } else if pane_ix == 0 && spread {
                view = view.child(div().flex_none().w(px(viewport::GAP)).bg(rgb(pal.border)));
            }
        }
        let paper_id = r.item.id;
        let sel_text = r.selection.as_ref().map(|s| s.content.text.clone());
        let sel_translated = r.selection.as_ref().is_some_and(|s| s.translated);
        let sel_page = r.selection.as_ref().map(|s| s.page).unwrap_or(page);
        let back_page = r.jump_history.last().map(|(pg, _, _)| *pg + 1);
        let can_mark = r
            .selection
            .as_ref()
            .is_some_and(|s| !s.content.rects.is_empty());
        self.schedule(visible, cx);
        self.schedule_math(visible_math, cx);
        let group = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(if compact_bar { 3. } else { 5. }))
        };
        let mut nav = group()
            .child(reader_button(
                cx,
                dark,
                "pg-prev",
                Btn::Ghost,
                "‹",
                |this, _, _, cx| {
                    if let Some(r) = &mut this.reader {
                        r.turn(-1);
                    }
                    cx.notify();
                },
            ))
            .child(reader_button(
                cx,
                dark,
                "pg-jump",
                Btn::Outline,
                if spread {
                    format!("{page}–{} / {pages}", page + 1)
                } else {
                    format!("{page} / {pages}")
                },
                |this, _, window, cx| this.open_page_jump(window, cx),
            ))
            .child(reader_button(
                cx,
                dark,
                "pg-next",
                Btn::Ghost,
                "›",
                |this, _, _, cx| {
                    if let Some(r) = &mut this.reader {
                        r.turn(1);
                    }
                    cx.notify();
                },
            ))
            .when_some(back_page, |d, prev| {
                d.child(reader_button(
                    cx,
                    dark,
                    "pg-back",
                    Btn::Soft,
                    format!("← P.{prev}"),
                    |this, _, _, cx| this.jump_back(cx),
                ))
            })
            .child(div().w(px(1.)).h(px(16.)).flex_none().bg(rgb(pal.border)))
            .child(reader_button(
                cx,
                dark,
                "zm-out",
                Btn::Ghost,
                "−",
                |this, _, _, cx| this.set_zoom(this.zoom - 0.1, cx),
            ))
            .child(reader_button(
                cx,
                dark,
                "zm-reset",
                Btn::Outline,
                format!("{:.0}%", self.zoom * 100.),
                |this, _, _, cx| this.set_zoom(1., cx),
            ))
            .child(reader_button(
                cx,
                dark,
                "zm-in",
                Btn::Ghost,
                "+",
                |this, _, _, cx| this.set_zoom(this.zoom + 0.1, cx),
            ))
            .when(
                total_reader_w >= 762. || (two_rows && total_reader_w >= 460.),
                |d| {
                    d.child(reader_button(
                        cx,
                        dark,
                        "fit-width",
                        Btn::Outline,
                        "适宽",
                        |this, _, _, cx| {
                            if let Some(r) = &mut this.reader {
                                r.x = 0.;
                            }
                            this.set_zoom(1., cx);
                        },
                    ))
                    .child(reader_button(
                        cx,
                        dark,
                        "fit-page",
                        Btn::Outline,
                        "适页",
                        |this, _, _, cx| {
                            if let Some(r) = &mut this.reader {
                                let zoom = r
                                    .panes
                                    .iter()
                                    .take(if this.mode == 1 || r.spread { 2 } else { 1 })
                                    .map(|p| {
                                        ((p.h - 16.) / (p.row(r.page) - 14.) * this.zoom).min(1.)
                                    })
                                    .fold(1f32, f32::min);
                                r.jump(r.page + 1);
                                r.x = 0.;
                                this.set_zoom(zoom, cx);
                            }
                        },
                    ))
                },
            )
            .child(reader_button(
                cx,
                dark,
                "hand-toggle",
                if self.gesture.hand {
                    Btn::Soft
                } else {
                    Btn::Outline
                },
                "抓手",
                |this, _, _, cx| {
                    this.gesture.crop = false;
                    this.gesture.cancel_drag();
                    this.gesture.hand = !this.gesture.hand;
                    if !this.gesture.hand {
                        this.gesture.pan = None;
                    }
                    cx.notify();
                },
            ));
        if !dual && pages > 1 {
            nav = nav.child(reader_button(
                cx,
                dark,
                "spread-toggle",
                if spread { Btn::Soft } else { Btn::Outline },
                if spread {
                    "单页阅读"
                } else {
                    "双页平铺"
                },
                |this, _, window, cx| {
                    this.spread = !this.spread;
                    if let Some(r) = &mut this.reader {
                        r.spread = this.spread && r.doc.pages.len() > 1;
                        r.jump(r.page + 1);
                    }
                    window.focus(&this.focus, cx);
                    cx.notify();
                },
            ));
        }
        if dual {
            nav = nav
                .child(div().w(px(1.)).h(px(16.)).flex_none().bg(rgb(pal.border)))
                .child(reader_button(
                    cx,
                    dark,
                    "dual-sync",
                    if linked { Btn::Soft } else { Btn::Outline },
                    if compact_bar {
                        if linked { "同步" } else { "独立" }
                    } else if linked {
                        "双屏关联"
                    } else {
                        "独立滚动"
                    },
                    |this, _, _, cx| {
                        this.dual_sync = !this.dual_sync;
                        if let Some(r) = &mut this.reader {
                            r.independent = if this.dual_sync {
                                None
                            } else {
                                Some((r.page, r.scroll, r.x))
                            };
                        }
                        cx.notify();
                    },
                ))
                .child(reader_button(
                    cx,
                    dark,
                    "dual-dir",
                    if vertical { Btn::Soft } else { Btn::Outline },
                    if compact_bar {
                        if vertical { "左右" } else { "上下" }
                    } else if vertical {
                        "左右对照"
                    } else {
                        "上下对照"
                    },
                    |this, _, _, cx| {
                        this.dual_vertical = !this.dual_vertical;
                        if let Some(r) = &mut this.reader {
                            r.vertical = this.dual_vertical;
                        }
                        cx.notify();
                    },
                ));
        }
        let mut toolbar = group();
        // 5-color highlight palette + highlight/underline tool + continuous lock (连标)
        for col in [0xffe066u32, 0x86efac, 0x93c5fd, 0xfca5a5, 0xddd6fe] {
            let mut dot = div()
                .id(("hlc", col as usize))
                .size(px(15.))
                .flex_none()
                .rounded_full()
                .cursor_pointer()
                .bg(rgb(col));
            if self.highlight_color == col {
                dot = dot.border_2().border_color(rgb(pal.text));
            }
            toolbar = toolbar.child(dclick(dot, cx, move |this, _, _, cx| {
                this.highlight_color = col;
                cx.notify();
            }));
        }
        toolbar = toolbar
            .child(reader_button(
                cx,
                dark,
                "hl-kind",
                if self.highlight_underline {
                    Btn::Soft
                } else {
                    Btn::Amber
                },
                if self.highlight_underline {
                    "下划线"
                } else {
                    "高亮"
                },
                |this, _, _, cx| {
                    this.highlight_underline = !this.highlight_underline;
                    cx.notify();
                },
            ))
            .child(reader_button(
                cx,
                dark,
                "hl-lock",
                if self.highlight_lock {
                    Btn::Amber
                } else {
                    Btn::Outline
                },
                if self.highlight_lock {
                    "连标 ✓"
                } else {
                    "连标"
                },
                |this, _, _, cx| {
                    this.highlight_lock = !this.highlight_lock;
                    cx.notify();
                },
            ))
            .child(div().w(px(1.)).h(px(16.)).bg(rgb(pal.border)))
            .child(reader_button(
                cx,
                dark,
                "rdr-pin",
                if pinned { Btn::Amber } else { Btn::Ghost },
                if compact_bar {
                    if pinned { "★" } else { "☆" }
                } else if pinned {
                    "★ 已置顶"
                } else {
                    "☆ 置顶"
                },
                |this, _, _, cx| {
                    if let Some(r) = &mut this.reader {
                        let next = !r.item.is_pinned;
                        if this
                            .db
                            .update_paper_reading_state(r.item.id, None, None, Some(next), None)
                            .is_ok()
                        {
                            r.item.is_pinned = next;
                            this.refresh(cx);
                        }
                    }
                },
            ))
            .child(reader_button(
                cx,
                dark,
                "rdr-meta",
                Btn::Ghost,
                "信息",
                move |this, _, _, cx| {
                    this.open_metadata_modal(paper_id, cx);
                },
            ))
            .child(reader_button(
                cx,
                dark,
                "rdr-export",
                Btn::Soft,
                if compact_bar {
                    "导出"
                } else {
                    "导出译文"
                },
                |this, _, _, cx| this.export(cx),
            ));
        let toolbar = div()
            .id("reader-tools")
            .overflow_x_scroll()
            .flex()
            .flex_none()
            .h(px(tool_h))
            .items_center()
            .justify_between()
            .px(px(if compact_bar { 6. } else { 10. }))
            .when(two_rows, |el| el.flex_col().py(px(5.)).items_start())
            .bg(rgb(pal.surface))
            .border_b_1()
            .border_color(rgb(pal.border))
            .child(nav)
            .child(toolbar);
        let mut container = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(toolbar)
            .when(self.gesture.captured.is_some(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .h(px(crop_h))
                        .px_2()
                        .flex()
                        .items_center()
                        .bg(rgb(pal.accent_soft))
                        .child(self.gesture_bar(cx)),
                )
            })
            .when(self.gesture.crop, |d| {
                d.child(
                    div()
                        .h(px(crop_h))
                        .flex_none()
                        .px_3()
                        .py_1()
                        .bg(rgb(pal.accent_soft))
                        .border_b_1()
                        .border_color(rgb(pal.accent_border))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(11.5))
                        .text_color(rgb(pal.accent_text))
                        .child("在原文上拖动框选公式、图表或文字，Esc 退出")
                        .child(ubtn_id(
                            cx,
                            dark,
                            "crop-exit",
                            Btn::Ghost,
                            "退出",
                            |this, _, _, cx| {
                                this.gesture.crop = false;
                                this.gesture.drag = None;
                                cx.notify();
                            },
                        )),
                )
            })
            .child(view);
        // Floating Selection Translation & Quick-Action Card anchored near selection with edge avoidance
        if let Some(text) = sel_text
            && !self.gesture.append
            && !self.gesture.crop
            && self.gesture.press_pos.is_none()
        {
            let trans_hit = self
                .assistant
                .translated
                .as_ref()
                .filter(|v| v.0 == paper_id && v.1 == sel_page && v.2 == text)
                .map(|v| (v.2.clone(), v.3.clone()));
            let busy_lookup = self.assistant.lookup.is_some();
            let live = self
                .assistant
                .lookup_stream
                .as_ref()
                .filter(|v| v.0 == paper_id && v.1 == sel_page && v.2 == text)
                .map(|v| v.3.as_str());
            let src_for_speak = text.clone();
            let src_for_copy = text.clone();
            let src_for_append = text.clone();
            let src_for_edit = text.clone();
            let card_w = (total_reader_w - 24.).clamp(290., 428.);
            let est_h = if live.is_some() {
                240.
            } else if busy_lookup {
                138.
            } else if trans_hit.is_some() {
                250.
            } else {
                92.
            };
            let container_h = total_reader_h + tool_h + crop_h;
            let (pop_left, pop_top) = if let Some((cx_rel, top_rel, bot_rel)) = sel_anchor {
                let left =
                    (cx_rel - card_w * 0.5).clamp(12., (total_reader_w - card_w - 12.).max(12.));
                let below = bot_rel + 10.;
                let top = if below + est_h <= container_h - 10. {
                    below
                } else if top_rel - est_h - 10. >= 46. {
                    top_rel - est_h - 10.
                } else {
                    (container_h - est_h - 12.).max(46.)
                };
                (left, top)
            } else {
                (16., (container_h - est_h - 12.).max(46.))
            };
            let mut popup = div()
                .id("selection-popup-card")
                .absolute()
                .left(px(pop_left))
                .top(px(pop_top))
                .w(px(card_w))
                .p_2p5()
                .rounded_xl()
                .bg(rgb(pal.surface))
                .border_1()
                .border_color(rgb(pal.accent_border))
                .shadow_xl()
                .flex()
                .flex_col()
                .gap_2()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap_1()
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "sel-fast",
                                    Btn::Primary,
                                    "⚡ 极速译",
                                    |this, _, _, cx| this.translate_selection(cx),
                                ))
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "sel-ai",
                                    Btn::Soft,
                                    "✨ AI 精翻",
                                    move |this, _, _, cx| {
                                        if let Some(s) =
                                            this.reader.as_ref().and_then(|r| r.selection.as_ref())
                                        {
                                            this.start_append_lookup(
                                                s.content.text.clone(),
                                                s.page,
                                                true,
                                                cx,
                                            );
                                        }
                                    },
                                ))
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "sel-btw",
                                    Btn::Soft,
                                    "💬 BTW",
                                    |this, _, _, cx| this.start_btw_from_pdf(cx),
                                ))
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "sel-say",
                                    Btn::Outline,
                                    "朗读",
                                    move |this, _, _, cx| {
                                        let s = src_for_speak.clone();
                                        this.background(
                                            "朗读",
                                            move || {
                                                pdf::renderer::speak(&s).map(|_| "朗读中".into())
                                            },
                                            cx,
                                        );
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "sel-append",
                                    Btn::Amber,
                                    "连翻",
                                    move |this, _, _, cx| {
                                        this.gesture.append = true;
                                        this.gesture
                                            .fragments
                                            .push((sel_page, src_for_append.clone()));
                                        if let Some(r) = &mut this.reader {
                                            r.selection = None;
                                        }
                                        cx.notify();
                                    },
                                ))
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "sel-close",
                                    Btn::Ghost,
                                    "✕",
                                    |this, _, _, cx| {
                                        this.cancel_lookup();
                                        this.ro_selection.clear();
                                        if let Some(r) = &mut this.reader {
                                            r.selection = None;
                                        }
                                        cx.notify();
                                    },
                                )),
                        ),
                );
            if busy_lookup {
                popup = popup.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded_lg()
                        .bg(rgb(pal.subtle))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.accent_text))
                                        .child(if live.is_some() {
                                            "AI 精翻中…"
                                        } else {
                                            "正在查询选段…"
                                        }),
                                )
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "sel-stop",
                                    Btn::Outline,
                                    "停止",
                                    |this, _, _, cx| {
                                        this.cancel_lookup();
                                        this.status = "已停止选段翻译".into();
                                        cx.notify();
                                    },
                                )),
                        )
                        .when_some(live.filter(|part| !part.is_empty()), |d, part| {
                            let fs = self.assistant_font_size;
                            let inner = div()
                                .id("sel-live")
                                .max_h(px(116.))
                                .overflow_y_scroll()
                                .pr_3()
                                .text_size(px(fs))
                                .child(markdown::selectable_message_sized(
                                    "sel-live-md",
                                    SEL_LIVE_GROUP_ID,
                                    part,
                                    dark,
                                    self.scale_factor,
                                    fs,
                                    self.ro_selection.clone(),
                                    self.focus.clone(),
                                    None,
                                    cx,
                                ));
                            d.child(
                                scrollbar::vscroll_box(
                                    "sel-live-scroll",
                                    &self.sel_live_scroll,
                                    dark,
                                    true,
                                    inner,
                                )
                                .max_h(px(116.)),
                            )
                        }),
                );
            } else if let Some((_, zh)) = trans_hit {
                let zh_copy = zh.clone();
                let zh_corpus = zh.clone();
                let src_corpus = text.clone();
                let has_math = markdown::has_latex(&zh);
                let mut res_btns = div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(ubtn_id(
                        cx,
                        dark,
                        "sel-copy-zh",
                        Btn::Outline,
                        if sel_translated {
                            "复制对照"
                        } else {
                            "复制译文"
                        },
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(zh_copy.clone()));
                            this.toast("已复制译文", cx);
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "sel-corpus",
                        Btn::Outline,
                        "收藏语料",
                        move |this, _, _, cx| {
                            let input = paperloom_core::db::AddCorpusInput {
                                kind: if src_corpus.split_whitespace().count() == 1 {
                                    "word"
                                } else {
                                    "sentence"
                                }
                                .into(),
                                source_text: src_corpus.clone(),
                                translation: zh_corpus.clone(),
                                context_sentence: String::new(),
                                phonetic: String::new(),
                                paper_id: Some(paper_id),
                                page: Some(sel_page as i64),
                            };
                            match this.db.add_corpus_entry(input) {
                                Ok(_) => this.toast("已收藏到语料库", cx),
                                Err(e) => this.toast(e, cx),
                            }
                            cx.notify();
                        },
                    ));
                if has_math {
                    let latex = markdown::extract_latex(&zh);
                    res_btns = res_btns.child(ubtn_id(
                        cx,
                        dark,
                        "sel-latex",
                        Btn::Soft,
                        "复制 LaTeX",
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(latex.clone()));
                            this.toast("已复制原始 LaTeX 公式", cx);
                        },
                    ));
                }
                let fs = self.assistant_font_size;
                let trans_inner = div()
                    .id("sel-trans-body")
                    .max_h(px(134.))
                    .overflow_y_scroll()
                    .p_2()
                    .pr_3()
                    .text_size(px(fs))
                    .child(markdown::selectable_message_sized(
                        "sel-trans-md",
                        SEL_TRANS_GROUP_ID,
                        &zh,
                        dark,
                        self.scale_factor,
                        fs,
                        self.ro_selection.clone(),
                        self.focus.clone(),
                        None,
                        cx,
                    ));
                popup = popup
                    .child(
                        scrollbar::vscroll_box(
                            "sel-trans-scroll",
                            &self.sel_trans_scroll,
                            dark,
                            true,
                            trans_inner,
                        )
                        .max_h(px(136.))
                        .rounded_lg()
                        .bg(rgb(pal.subtle))
                        .border_1()
                        .border_color(rgb(pal.border))
                        .overflow_hidden(),
                    )
                    .child(res_btns);
            }
            popup = popup.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .pt_1()
                    .border_t_1()
                    .border_color(rgb(pal.border))
                    .when(can_mark, |d| {
                        d.child(ubtn_id(
                            cx,
                            dark,
                            "sel-hl",
                            Btn::Outline,
                            "高亮",
                            |this, _, _, cx| this.highlight(false, cx),
                        ))
                        .child(ubtn_id(
                            cx,
                            dark,
                            "sel-ul",
                            Btn::Outline,
                            "下划线",
                            |this, _, _, cx| this.highlight(true, cx),
                        ))
                    })
                    .child(ubtn_id(
                        cx,
                        dark,
                        "sel-note",
                        Btn::Outline,
                        "摘录笔记",
                        |this, _, _, cx| this.append(true, cx),
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "sel-edit-src",
                        Btn::Outline,
                        "改原文",
                        move |this, _, window, cx| {
                            this.panel = Panel::Chat;
                            this.right = true;
                            this.forms
                                .question
                                .update(cx, |f, cx| f.set(src_for_edit.clone(), cx));
                            window.focus(&this.forms.question.focus_handle(cx), cx);
                            this.toast("在右侧输入框修改原文后点「重译」", cx);
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "sel-copy",
                        Btn::Outline,
                        if sel_translated {
                            "复制选文"
                        } else {
                            "复制原文"
                        },
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(src_for_copy.clone()));
                            this.toast("已复制选中文本", cx);
                        },
                    )),
            );
            container = container.child(popup);
        }
        // Docked bottom Cross-Page Append-Translate bar (Alt+C)
        if self.gesture.append {
            let merged_preview = selection::merge_fragments(&self.gesture.fragments);
            let append_hit = self
                .assistant
                .translated
                .as_ref()
                .filter(|v| v.0 == paper_id && !merged_preview.is_empty() && v.2 == merged_preview)
                .map(|v| v.3.clone());
            let mut dock = div()
                .id("append-dock")
                .overflow_y_scroll()
                .p_2p5()
                .pr_3p5()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(12.))
                                .child(format!(
                                    "跨页连翻模式（已暂存 {} 段，划选自动累加）",
                                    self.gesture.fragments.len()
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "app-fast",
                                    Btn::Primary,
                                    "⚡ 极速合并翻译",
                                    |this, _, _, cx| {
                                        this.run_append_translate(false, cx);
                                    },
                                ))
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "app-ai",
                                    Btn::Soft,
                                    "✨ AI 精翻",
                                    |this, _, _, cx| {
                                        this.run_append_translate(true, cx);
                                    },
                                ))
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "app-clr",
                                    Btn::Outline,
                                    "清空",
                                    |this, _, _, cx| {
                                        this.cancel_lookup();
                                        this.gesture.fragments.clear();
                                        this.gesture.append_result = None;
                                        cx.notify();
                                    },
                                ))
                                .child(ubtn_id(
                                    cx,
                                    dark,
                                    "app-exit",
                                    Btn::Ghost,
                                    "退出",
                                    |this, _, _, cx| {
                                        this.gesture.append = false;
                                        cx.notify();
                                    },
                                )),
                        ),
                );
            for (fi, (pg, frag)) in self.gesture.fragments.iter().enumerate() {
                dock = dock.child(
                    div()
                        .id(("app-frag", fi))
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(pal.subtle))
                        .text_size(px(11.))
                        .child(chip(
                            format!("#{} P.{pg}", fi + 1),
                            pal.accent_soft,
                            pal.accent_text,
                        ))
                        .child(div().flex_1().min_w_0().truncate().child(frag.clone()))
                        .child(ubtn_id(
                            cx,
                            dark,
                            ("app-rm", fi),
                            Btn::Ghost,
                            "×",
                            move |this, _, _, cx| {
                                if fi < this.gesture.fragments.len() {
                                    this.gesture.fragments.remove(fi);
                                    cx.notify();
                                }
                            },
                        )),
                );
            }
            let append_view = cx.entity().downgrade();
            let append_select_start: Option<Rc<dyn Fn(&mut Window, &mut App)>> =
                Some(Rc::new(move |_, cx| {
                    let _ = append_view.update(cx, |this, _| {
                        if let Some(r) = &mut this.reader {
                            r.selection = None;
                        }
                    });
                }));
            let fs = self.assistant_font_size;
            if let Some((_, _, _, partial)) = self
                .assistant
                .lookup_stream
                .as_ref()
                .filter(|v| v.0 == paper_id && v.2 == merged_preview)
            {
                let live_body = markdown::selectable_message_sized(
                    "append-live-md",
                    APPEND_LIVE_GROUP_ID,
                    if partial.is_empty() {
                        "等待模型回复…"
                    } else {
                        partial
                    },
                    dark,
                    self.scale_factor,
                    fs,
                    self.ro_selection.clone(),
                    self.focus.clone(),
                    append_select_start,
                    cx,
                );
                dock = dock.child(
                    div()
                        .p_2()
                        .text_size(px(fs))
                        .rounded_lg()
                        .bg(rgb(pal.accent_soft))
                        .child(live_body),
                );
            } else if let Some(zh) = append_hit {
                let zh_copy = zh.clone();
                let result_body = markdown::selectable_message_sized(
                    "append-result-md",
                    APPEND_RESULT_GROUP_ID,
                    &zh,
                    dark,
                    self.scale_factor,
                    fs,
                    self.ro_selection.clone(),
                    self.focus.clone(),
                    append_select_start,
                    cx,
                );
                dock = dock.child(
                    div()
                        .p_2()
                        .rounded_lg()
                        .bg(rgb(pal.accent_soft))
                        .border_1()
                        .border_color(rgb(pal.accent_border))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_size(px(fs)).child(result_body))
                        .child(div().flex().justify_end().child(ubtn_id(
                            cx,
                            dark,
                            "app-copy",
                            Btn::Outline,
                            "复制译文",
                            move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(zh_copy.clone()));
                                this.toast("已复制合并译文", cx);
                            },
                        ))),
                );
            }
            container = container.child(
                scrollbar::vscroll_box(
                    "append-dock-scroll",
                    &self.append_dock_scroll,
                    dark,
                    true,
                    dock,
                )
                .h(px(dock_h))
                .flex_none()
                .bg(rgb(pal.surface))
                .border_t_2()
                .border_color(rgb(0xf59e0b)),
            );
        }
        container.into_any_element()
    }
}
pub(super) fn region(r: Rect, w: f32, h: f32) -> Div {
    div()
        .absolute()
        .left(px(r.x * w))
        .top(px(r.y * h))
        .w(px(r.w * w))
        .h(px(r.h * h))
}
