use super::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
enum FigDrag {
    Split,
    DockHeight,
    PendingPhoto {
        start: Point<Pixels>,
        dock_w: f32,
        dock_h: f32,
    },
    MovePhoto {
        last: Point<Pixels>,
    },
    ResizePhoto {
        start_mouse: Point<Pixels>,
        start_w: f32,
        base_w: f32,
        dock_w: f32,
        dock_h: f32,
    },
}

struct RecropState {
    page: u32,
    page_count: u32,
    page_image: Option<Arc<RenderImage>>,
    page_aspect: f32,
    rect: pdf::Rect,
    drag_start: Option<(f32, f32)>,
    page_box: Rc<Cell<(f32, f32, f32, f32)>>,
}

fn fit_size(box_w: f32, box_h: f32, aspect: f32) -> (f32, f32) {
    let aspect = aspect.clamp(0.15, 8.0);
    let bw = (box_w - 22.).max(40.);
    let bh = (box_h - 22.).max(40.);
    if bw / bh > aspect {
        (bh * aspect, bh)
    } else {
        (bw, bw / aspect)
    }
}

fn fit_page_box(box_w: f32, box_h: f32, aspect: f32) -> (f32, f32) {
    let aspect = aspect.clamp(0.2, 5.0);
    let bw = (box_w - 4.).max(40.);
    let bh = (box_h - 4.).max(40.);
    if bw / bh > aspect {
        (bh * aspect, bh)
    } else {
        (bw, bw / aspect)
    }
}

fn norm_in_box(pos: Point<Pixels>, b: (f32, f32, f32, f32)) -> (f32, f32) {
    let nx = ((f32::from(pos.x) - b.0) / b.2.max(1.)).clamp(0., 1.);
    let ny = ((f32::from(pos.y) - b.1) / b.3.max(1.)).clamp(0., 1.);
    (nx, ny)
}

// Only the main view owns analysis tasks. A popout can be closed, reopened, or
// resized without cancelling a request or starting a second one for the same figure.
struct FigureWindow {
    desktop: WeakEntity<Desktop>,
    renderer: Arc<pdf::renderer::Renderer>,
    dark: bool,
    font_size: f32,
    paper: i64,
    fig: pdf::Figure,
    focus: FocusHandle,
    input: Entity<TextInput>,
    scroll: ScrollHandle,
    ro_selection: selectable_text::SelectionController,
    image: Option<Arc<RenderImage>>,
    img_aspect: f32,
    rendered_width: u32,
    pending_render: Option<u32>,
    render_gen: u64,
    height: f32,
    zoom: f32,
    floating: bool,
    float_pos: Point<Pixels>,
    base_w: f32,
    base_h: f32,
    drag: Option<FigDrag>,
    split: f32,
    large: bool,
    recrop: Option<RecropState>,
    busy: bool,
    caption_busy: bool,
    was_busy: bool,
    last_chat_len: usize,
    text: String,
    status: String,
}
impl Desktop {
    pub(super) fn open_figure(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else {
            return;
        };
        let Some(fig) = r.figures.get(ix).cloned() else {
            return;
        };
        let paper = r.item.id;
        let dark = self.dark;
        let font_size = self.assistant_font_size;
        let renderer = r.original.clone();
        let desktop = cx.entity();
        let bounds = Bounds::centered(None, size(px(960.), px(672.)), cx);
        let title = format!("PaperLoom · {} · P.{}", fig.id, fig.page);
        let init_aspect = (fig.bbox.w / fig.bbox.h.max(0.01)).clamp(0.2, 6.0);
        let options = WindowOptions {
            show: true,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(440.), px(410.))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opening = cx.open_window(options, move |_, cx| {
            cx.new(|cx: &mut Context<FigureWindow>| {
                let input = cx.new(|cx| TextInput::new("基于这张图继续追问，Enter 发送", dark, cx));
                let focus = cx.focus_handle();
                let mut view = FigureWindow {
                    desktop: desktop.downgrade(),
                    renderer,
                    dark,
                    font_size,
                    paper,
                    fig,
                    focus,
                    input,
                    scroll: ScrollHandle::new(),
                    ro_selection: selectable_text::SelectionController::new(),
                    image: None,
                    img_aspect: init_aspect,
                    rendered_width: 0,
                    pending_render: None,
                    render_gen: 0,
                    height: 300.,
                    zoom: 1.,
                    floating: false,
                    float_pos: point(px(0.), px(0.)),
                    base_w: 360.,
                    base_h: 260.,
                    drag: None,
                    split: 0.42,
                    large: false,
                    recrop: None,
                    busy: false,
                    caption_busy: false,
                    was_busy: false,
                    last_chat_len: 0,
                    text: String::new(),
                    status: String::new(),
                };
                view.dark = desktop.read(cx).dark;
                view.font_size = desktop.read(cx).assistant_font_size;
                view.input
                    .update(cx, |field, cx| field.set_dark(view.dark, cx));
                view.sync(desktop.read(cx));
                cx.observe(&desktop, |this, desktop, cx| {
                    let parent = desktop.read(cx);
                    let dark = parent.dark;
                    this.dark = dark;
                    this.font_size = parent.assistant_font_size;
                    this.sync(parent);
                    this.input.update(cx, |field, cx| field.set_dark(dark, cx));
                    cx.notify();
                })
                .detach();
                cx.observe_release(&desktop, |this, _, cx| {
                    this.status = "主窗口已关闭".into();
                    cx.notify();
                })
                .detach();
                cx.on_release(|this, cx| {
                    if let Some(image) = this.image.take() {
                        cx.drop_image(image, None);
                    }
                    if let Some(mut rc) = this.recrop.take()
                        && let Some(img) = rc.page_image.take()
                    {
                        cx.drop_image(img, None);
                    }
                })
                .detach();
                view
            })
        });
        opening.detach_and_log_err(cx);
    }
}
impl FigureWindow {
    fn sync(&mut self, parent: &Desktop) {
        let key = (self.paper, self.fig.id.clone());
        let prev_busy = self.was_busy;
        let prev_chat_len = self.last_chat_len;
        let prev_text_len = self.text.len();

        self.busy = parent.assistant.figures.contains_key(&key);
        self.caption_busy = parent
            .assistant
            .figures
            .get(&key)
            .is_some_and(|t| t.caption);
        self.text = parent
            .assistant
            .figure_streams
            .get(&key)
            .cloned()
            .unwrap_or_default();
        if prev_busy && !self.busy {
            self.status = parent.status.clone();
        }
        if let Some(r) = parent.reader.as_ref().filter(|r| r.item.id == self.paper)
            && let Some(fig) = r.figures.iter().find(|f| f.id == self.fig.id)
        {
            self.fig = fig.clone();
        } else if prev_busy
            && !self.busy
            && let Ok(Some(meta)) = parent.db.metadata(self.paper)
            && let Some(f) = pdf::Figure::from_metadata(&meta.figures_json)
                .into_iter()
                .find(|f| f.id == self.fig.id)
        {
            self.fig = f;
        }

        let new_turn = self.fig.ai_chat.len() > prev_chat_len;
        let stream_started = !prev_busy && self.busy;
        if new_turn || stream_started {
            self.scroll.scroll_to_bottom();
        } else if self.busy && self.text.len() > prev_text_len {
            let max_y = f32::from(self.scroll.max_offset().y);
            if max_y <= 0.5
                || f32::from(self.scroll.max_offset().y + self.scroll.offset().y) < 48.
            {
                self.scroll.scroll_to_bottom();
            }
        }
        self.last_chat_len = self.fig.ai_chat.len();
        self.was_busy = self.busy;
    }

    fn ensure_crisp_image(&mut self, target_px: u32, cx: &mut Context<Self>) {
        if self.drag.is_some() || self.recrop.is_some() {
            return;
        }
        let target_px = target_px.clamp(480, 3840);
        let need = self.rendered_width == 0
            || target_px > (self.rendered_width as f32 * 1.25) as u32
            || (target_px as f32 * 1.35) < self.rendered_width as f32;
        if !need || self.pending_render.is_some() {
            return;
        }
        self.pending_render = Some(target_px);
        let seq = self.render_gen;
        let renderer = self.renderer.clone();
        let page = self.fig.page;
        let rect = self.fig.bbox;
        let task = cx
            .background_executor()
            .spawn(async move { renderer.tile(page, rect, target_px) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            let _ = entity.update(cx, |this, cx| {
                if this.render_gen != seq {
                    return;
                }
                this.pending_render = None;
                match result {
                    Ok(data) => {
                        let w = data.width().max(1) as f32;
                        let h = data.height().max(1) as f32;
                        this.img_aspect = (w / h).clamp(0.15, 8.0);
                        let next_img = Arc::new(RenderImage::new(vec![image::Frame::new(data)]));
                        if let Some(old) = this.image.replace(next_img) {
                            cx.drop_image(old, None);
                        }
                        this.rendered_width = target_px;
                    }
                    Err(e) => {
                        this.status = e;
                        this.rendered_width = target_px;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_recrop(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.large = false;
        self.drag = None;
        let mut page_count = self.fig.page.max(1);
        let mut page_aspect = 0.75;
        if let Some(desktop) = self.desktop.upgrade() {
            let d = desktop.read(cx);
            if let Some(r) = d.reader.as_ref().filter(|r| r.item.id == self.paper) {
                page_count = (r.doc.pages.len() as u32).max(page_count);
                if let Some(p) = r.doc.pages.get(self.fig.page.saturating_sub(1) as usize)
                    && p.height > 0.
                {
                    page_aspect = (p.width / p.height).clamp(0.2, 5.0);
                }
            }
        }
        let page = self.fig.page.clamp(1, page_count);
        if let Some(mut old_rc) = self.recrop.take()
            && let Some(img) = old_rc.page_image.take()
        {
            cx.drop_image(img, None);
        }
        self.recrop = Some(RecropState {
            page,
            page_count,
            page_image: None,
            page_aspect,
            rect: self.fig.bbox,
            drag_start: None,
            page_box: Rc::new(Cell::new((0., 0., 0., 0.))),
        });
        self.load_recrop_page(page, window.scale_factor(), cx);
        cx.notify();
    }

    fn load_recrop_page(&mut self, page: u32, scale_factor: f32, cx: &mut Context<Self>) {
        let Some(rc) = &mut self.recrop else {
            return;
        };
        let page = page.clamp(1, rc.page_count.max(1));
        rc.page = page;
        rc.drag_start = None;
        rc.rect = if page == self.fig.page {
            self.fig.bbox
        } else {
            pdf::Rect::default()
        };
        if let Some(old) = rc.page_image.take() {
            cx.drop_image(old, None);
        }
        if let Some(desktop) = self.desktop.upgrade() {
            let d = desktop.read(cx);
            if let Some(r) = d.reader.as_ref().filter(|r| r.item.id == self.paper)
                && let Some(p) = r.doc.pages.get(page.saturating_sub(1) as usize)
                && p.height > 0.
            {
                rc.page_aspect = (p.width / p.height).clamp(0.2, 5.0);
            }
        }
        let width = ((1400.0 * scale_factor).round() as u32).clamp(960, 2800);
        let renderer = self.renderer.clone();
        let task = cx
            .background_executor()
            .spawn(async move { renderer.tile(page, pdf::Rect::FULL, width) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            let _ = entity.update(cx, |this, cx| {
                if let Some(rc) = &mut this.recrop
                    && rc.page == page
                {
                    match result {
                        Ok(data) => {
                            let w = data.width().max(1) as f32;
                            let h = data.height().max(1) as f32;
                            rc.page_aspect = (w / h).clamp(0.2, 5.0);
                            let img = Arc::new(RenderImage::new(vec![image::Frame::new(data)]));
                            if let Some(old) = rc.page_image.replace(img) {
                                cx.drop_image(old, None);
                            }
                        }
                        Err(e) => this.status = e,
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn cancel_recrop(&mut self, cx: &mut Context<Self>) {
        if let Some(mut rc) = self.recrop.take()
            && let Some(img) = rc.page_image.take()
        {
            cx.drop_image(img, None);
        }
    }

    fn save_recrop(&mut self, cx: &mut Context<Self>) {
        let Some(rc_ref) = &self.recrop else {
            return;
        };
        let (_, _, bw, bh) = rc_ref.page_box.get();
        let px_w = rc_ref.rect.w * bw.max(1.);
        let px_h = rc_ref.rect.h * bh.max(1.);
        if px_w < 6. || px_h < 6. {
            self.status = "请先在页面上拖拽框选有效区域（至少 6px）".into();
            cx.notify();
            return;
        }
        let mut rc = self.recrop.take().unwrap();
        if let Some(img) = rc.page_image.take() {
            cx.drop_image(img, None);
        }
        let new_page = rc.page;
        let new_bbox = rc.rect.clip();
        let new_img_path = format!(
            "@crop/{}/{:.4},{:.4},{:.4},{:.4}",
            new_page, new_bbox.x, new_bbox.y, new_bbox.w, new_bbox.h
        );
        self.fig.page = new_page;
        self.fig.bbox = new_bbox;
        self.fig.img_path = new_img_path.clone();
        self.fig.manual_bbox = true;
        self.img_aspect = (new_bbox.w * rc.page_aspect / new_bbox.h.max(0.001)).clamp(0.15, 8.0);
        self.floating = false;
        self.zoom = 1.;
        self.float_pos = point(px(0.), px(0.));
        self.render_gen = self.render_gen.wrapping_add(1);
        self.rendered_width = 0;
        self.pending_render = None;

        let paper = self.paper;
        let fig_id = self.fig.id.clone();
        let mut save_err: Option<String> = None;
        if let Some(desktop) = self.desktop.upgrade() {
            desktop.update(cx, |d, cx| {
                if let Some(r) = d.reader.as_mut().filter(|r| r.item.id == paper)
                    && let Some(ix) = r.figures.iter().position(|f| f.id == fig_id)
                {
                    r.figures[ix].page = new_page;
                    r.figures[ix].bbox = new_bbox;
                    r.figures[ix].img_path = new_img_path.clone();
                    r.figures[ix].manual_bbox = true;
                    match serde_json::to_string(&r.figures) {
                        Ok(json) => {
                            if let Err(e) = d.db.update_paper_figures(paper, &json) {
                                save_err = Some(e);
                            }
                        }
                        Err(e) => save_err = Some(e.to_string()),
                    }
                    if let Some(old_thumb) = d.assistant.thumbs.remove(&ix) {
                        cx.drop_image(old_thumb, None);
                    }
                    d.assistant.failed.remove(&ix);
                    cx.notify();
                }
            });
        }
        self.status = save_err.unwrap_or_else(|| "已更新图表选区".into());
        cx.notify();
    }

    fn reset_photo(&mut self, content_w: f32, content_h: f32) {
        self.zoom = 1.;
        self.drag = None;
        if self.large {
            let (fw, fh) = fit_size(content_w - 24., content_h - 24., self.img_aspect);
            self.base_w = fw;
            self.base_h = fh;
            self.float_pos = point(
                px((content_w - (fw + 20.)) * 0.5),
                px((content_h - (fh + 20.)) * 0.5),
            );
        } else {
            self.floating = false;
            self.float_pos = point(px(0.), px(0.));
        }
    }
    fn ensure_floating(&mut self, dock_w: f32, dock_h: f32) {
        if !self.floating && !self.large {
            let (fw, fh) = fit_size(dock_w, dock_h, self.img_aspect);
            self.base_w = fw;
            self.base_h = fh;
            let vis_w = fw * self.zoom + 20.;
            let vis_h = fh * self.zoom + 20.;
            self.float_pos = point(px((dock_w - vis_w) * 0.5), px((dock_h - vis_h) * 0.5));
            self.floating = true;
        }
    }
    fn clamp_float_pos(&mut self, content_w: f32, content_h: f32) {
        let fw = self.base_w * self.zoom + 20.;
        let fh = self.base_h * self.zoom + 20.;
        let margin = 56f32.min(fw * 0.5).min(fh * 0.5).max(24.);
        let min_x = margin - fw;
        let max_x = (content_w - margin).max(min_x);
        let min_y = margin - fh;
        let max_y = (content_h - margin).max(min_y);
        self.float_pos = point(
            px(f32::from(self.float_pos.x).clamp(min_x, max_x)),
            px(f32::from(self.float_pos.y).clamp(min_y, max_y)),
        );
    }
    fn zoom_at(
        &mut self,
        next_zoom: f32,
        anchor_local: Point<Pixels>,
        dock_w: f32,
        dock_h: f32,
        content_w: f32,
        content_h: f32,
    ) {
        let min_z = if self.large { 0.25 } else { 0.35 };
        let max_z = if self.large { 8.0 } else { 6.0 };
        let new_zoom = next_zoom.clamp(min_z, max_z);
        if !self.large && !self.floating && new_zoom <= 1.0 {
            self.zoom = new_zoom;
            return;
        }
        self.ensure_floating(dock_w, dock_h);
        let old_zoom = self.zoom.max(0.01);
        let scale = new_zoom / old_zoom;
        let ax = f32::from(anchor_local.x);
        let ay = f32::from(anchor_local.y);
        let mut nx = ax - (ax - f32::from(self.float_pos.x)) * scale;
        let mut ny = ay - (ay - f32::from(self.float_pos.y)) * scale;
        let fw = self.base_w * new_zoom + 20.;
        let fh = self.base_h * new_zoom + 20.;
        if fw <= content_w {
            nx = nx.clamp(0., content_w - fw);
        }
        if fh <= content_h {
            ny = ny.clamp(0., content_h - fh);
        }
        self.float_pos = point(px(nx), px(ny));
        self.zoom = new_zoom;
        self.clamp_float_pos(content_w, content_h);
    }
    fn clear_chat(&mut self, cx: &mut Context<Self>) {
        let Some(parent) = self.desktop.upgrade() else {
            return;
        };
        if self.busy {
            return;
        }
        if rfd::MessageDialog::new()
            .set_title("清空图解")
            .set_description("确定清空此图的解读和全部追问？")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            != rfd::MessageDialogResult::Yes
        {
            return;
        }
        let paper = self.paper;
        let id = self.fig.id.clone();
        let result = parent.update(cx, |this, cx| {
            if this.assistant.figures.contains_key(&(paper, id.clone())) {
                return Err("请先停止图解任务".to_owned());
            }
            this.db.update_figure(paper, &id, Some("[]"), None)?;
            if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == paper)
                && let Some(f) = r.figures.iter_mut().find(|f| f.id == id)
            {
                f.ai_chat.clear();
                f.ai_analysis.clear();
            }
            cx.notify();
            Ok(())
        });
        match result {
            Ok(()) => {
                self.fig.ai_chat.clear();
                self.fig.ai_analysis.clear();
                self.last_chat_len = 0;
                self.status = "已清空图解".into();
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }
    fn send(&mut self, prompt: &str, cx: &mut Context<Self>) {
        let Some(parent) = self.desktop.upgrade() else {
            return;
        };
        let paper = self.paper;
        let fig = self.fig.clone();
        let key = (paper, fig.id.clone());
        let mut clear_input = false;
        let mut should_sync = false;
        self.status = parent.update(cx, |desktop, cx| {
            if desktop.reader.as_ref().is_none_or(|r| r.item.id != paper) {
                return "请在主窗口切回该文献后追问".into();
            }
            if desktop.assistant.figures.contains_key(&key) {
                desktop.stop_figure_task(&key);
                should_sync = true;
                cx.notify();
                return "已停止".into();
            }
            desktop.submit_figure(fig, false, prompt.to_owned(), cx);
            if desktop.assistant.figures.contains_key(&key) {
                clear_input = true;
                should_sync = true;
                "正在解读…".into()
            } else {
                desktop.right = true;
                desktop.status.clone()
            }
        });
        if clear_input {
            self.input.update(cx, |f, cx| f.set(String::new(), cx));
        }
        if should_sync {
            self.sync(parent.read(cx));
            if clear_input {
                self.scroll.scroll_to_bottom();
            }
        }
        cx.notify();
    }
}
#[inline(never)]
fn fbtn_box(
    cx: &mut Context<FigureWindow>,
    dark: bool,
    id: ElementId,
    kind: theme::Btn,
    label: SharedString,
    click: Box<
        dyn Fn(&mut FigureWindow, &ClickEvent, &mut Window, &mut Context<FigureWindow>) + 'static,
    >,
) -> Stateful<Div> {
    let p = theme::Palette::of(dark);
    let listener = cx.listener(move |this, e: &ClickEvent, w, cx| click(this, e, w, cx));
    let (bg, fg, bd, hbg, hfg) = match kind {
        theme::Btn::Primary => (p.accent, 0xffffff, p.accent, p.accent_hover, 0xffffff),
        theme::Btn::Soft => (
            p.accent_soft,
            p.accent_text,
            p.accent_border,
            p.accent_border,
            p.accent_text,
        ),
        theme::Btn::Danger => (
            p.surface,
            if dark { 0xf87171 } else { 0xdc2626 },
            if dark { 0x7f1d1d } else { 0xfecaca },
            if dark { 0x450a0a } else { 0xfef2f2 },
            if dark { 0xfca5a5 } else { 0xb91c1c },
        ),
        _ => (p.surface, p.text_sec, p.border_strong, p.hover, p.text),
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .rounded_lg()
        .px_2p5()
        .py_1()
        .text_size(px(12.))
        .font_weight(if kind == theme::Btn::Primary || kind == theme::Btn::Soft {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(bd))
        .text_color(rgb(fg))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hbg)).text_color(rgb(hfg)))
        .on_click(listener)
        .child(label)
}
fn fbtn(
    cx: &mut Context<FigureWindow>,
    dark: bool,
    kind: theme::Btn,
    label: impl Into<SharedString>,
    click: impl Fn(&mut FigureWindow, &ClickEvent, &mut Window, &mut Context<FigureWindow>) + 'static,
) -> Stateful<Div> {
    let lbl: SharedString = label.into();
    fbtn_box(cx, dark, lbl.clone().into(), kind, lbl, Box::new(click))
}
fn fbtn_id(
    cx: &mut Context<FigureWindow>,
    dark: bool,
    id: impl Into<ElementId>,
    kind: theme::Btn,
    label: impl Into<SharedString>,
    click: impl Fn(&mut FigureWindow, &ClickEvent, &mut Window, &mut Context<FigureWindow>) + 'static,
) -> Stateful<Div> {
    fbtn_box(cx, dark, id.into(), kind, label.into(), Box::new(click))
}
impl Render for FigureWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = self.dark;
        let pal = theme::Palette::of(dark);
        let scale_factor = window.scale_factor();
        let view = window.viewport_size();
        let w = f32::from(view.width);
        let h = f32::from(view.height);
        // Root has p_3() (12px) and top toolbar (~28px) + gap_2() (8px).
        let content_x = 12.;
        let content_y = 48.;
        let content_w = (w - 24.).max(200.);
        let content_h = (h - 60.).max(160.);
        let wide = w >= 800. && !self.large;
        let photo_w = if wide {
            (content_w * self.split - 8.).clamp(260., (content_w - 340.).max(260.))
        } else {
            content_w
        };
        let dock_h = if wide {
            self.height.clamp(120., (content_h - 190.).max(120.))
        } else {
            self.height.clamp(100., (content_h - 240.).max(100.))
        };
        let (fit_w, fit_h) = fit_size(photo_w, dock_h, self.img_aspect);

        let display_w = if self.large || self.floating {
            self.base_w * self.zoom
        } else {
            fit_w * self.zoom
        };
        let target_px = ((display_w * scale_factor).round() as u32).clamp(480, 3840);
        self.ensure_crisp_image(target_px, cx);

        // Corner resize grip builder (shared by docked, floating, and large views; sits in 10px padding margin and reveals on card hover)
        let make_corner_grip = |cx: &mut Context<Self>, dock_w_val: f32, dock_h_val: f32| {
            div()
                .id("fig-resize-grip")
                .absolute()
                .right(px(0.))
                .bottom(px(0.))
                .w(px(18.))
                .h(px(18.))
                .rounded_br_lg()
                .rounded_tl_md()
                .bg(rgba(if dark { 0x1e293bcc } else { 0xeef2ffe0 }))
                .border_t_1()
                .border_l_1()
                .border_color(rgb(pal.accent_border))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.5))
                .text_color(rgb(pal.accent_text))
                .opacity(0.0)
                .group_hover("photo-card", |s| s.opacity(0.9))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .hover(move |s| s.opacity(1.0).bg(rgb(pal.accent)).text_color(white()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let (base_w, start_w) = if this.floating || this.large {
                            (this.base_w, this.base_w * this.zoom)
                        } else {
                            let (fw, _) = fit_size(dock_w_val, dock_h_val, this.img_aspect);
                            (fw, fw * this.zoom)
                        };
                        this.drag = Some(FigDrag::ResizePhoto {
                            start_mouse: e.position,
                            start_w,
                            base_w,
                            dock_w: dock_w_val,
                            dock_h: dock_h_val,
                        });
                        cx.notify();
                    }),
                )
                .child("↘")
        };

        let docked_photo: AnyElement = if self.floating && !self.large {
            div()
                .id("photo-dock-placeholder")
                .flex_none()
                .h(px(dock_h))
                .w_full()
                .rounded_xl()
                .border_2()
                .border_dashed()
                .border_color(rgb(pal.accent_border))
                .bg(rgb(pal.subtle))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_3()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(pal.muted))
                        .child("图片已自由浮出 · 可任意拖动位置与滚轮缩放"),
                )
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Soft,
                    "归位到左侧画框",
                    move |this, _, _, cx| {
                        this.reset_photo(content_w, content_h);
                        cx.notify();
                    },
                ))
                .into_any_element()
        } else {
            let mut box_el = div()
                .id("photo-docked")
                .group("photo-card")
                .relative()
                .flex_none()
                .h(px(dock_h))
                .w_full()
                .p(px(10.))
                .rounded_xl()
                .border_1()
                .border_color(rgb(pal.border))
                .bg(white())
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        if e.click_count == 2 {
                            this.large = true;
                            this.reset_photo(content_w, content_h);
                            cx.notify();
                        } else {
                            this.drag = Some(FigDrag::PendingPhoto {
                                start: e.position,
                                dock_w: photo_w,
                                dock_h,
                            });
                        }
                    }),
                )
                .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                    let dy = f32::from(event.delta.pixel_delta(px(30.)).y);
                    if dy != 0. {
                        let factor = if dy > 0. { 1.15 } else { 1. / 1.15 };
                        let local = point(
                            px(f32::from(event.position.x) - content_x),
                            px(f32::from(event.position.y) - content_y),
                        );
                        this.zoom_at(
                            this.zoom * factor,
                            local,
                            photo_w,
                            dock_h,
                            content_w,
                            content_h,
                        );
                        cx.stop_propagation();
                        cx.notify();
                    }
                }));
            if let Some(image) = &self.image {
                box_el = box_el
                    .child(
                        img(image.clone())
                            .flex_none()
                            .w(px(fit_w * self.zoom))
                            .h(px(fit_h * self.zoom))
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(make_corner_grip(cx, photo_w, dock_h));
            }
            box_el.into_any_element()
        };

        let gid_base = (self.paper as u64).wrapping_mul(100_003);
        let focus = self.focus.clone();
        let ro_sel = self.ro_selection.clone();
        let font_size = self.font_size;

        let mut chat = div()
            .id("conversation")
            .min_w_0()
            .w_full()
            .overflow_y_scroll()
            .p_3()
            .pr(px(14.));
        if !self.fig.caption.is_empty() {
            let cap_el = markdown::selectable_message_sized(
                "fw-caption-msg",
                gid_base.wrapping_add(1),
                &self.fig.caption,
                dark,
                scale_factor,
                font_size,
                ro_sel.clone(),
                focus.clone(),
                None,
                &mut *cx,
            );
            chat = chat.child(
                div()
                    .mb_2()
                    .text_size(px(font_size))
                    .text_color(rgb(pal.text_sec))
                    .child(cap_el),
            );
        }
        if !self.fig.caption_zh.is_empty() {
            let cap_zh_el = markdown::selectable_message_sized(
                "fw-caption-zh-msg",
                gid_base.wrapping_add(2),
                &self.fig.caption_zh,
                dark,
                scale_factor,
                font_size,
                ro_sel.clone(),
                focus.clone(),
                None,
                &mut *cx,
            );
            chat = chat.child(
                div()
                    .p_2()
                    .mb_2()
                    .rounded_lg()
                    .bg(rgb(pal.accent_soft))
                    .text_size(px(font_size))
                    .text_color(rgb(pal.text))
                    .child(cap_zh_el),
            );
        }
        if self.fig.ai_chat.is_empty()
            && self.fig.ai_analysis.trim().is_empty()
            && self.text.is_empty()
            && !self.busy
        {
            chat = chat.child(
                div()
                    .rounded_lg()
                    .p_3()
                    .mt_2()
                    .bg(rgb(pal.accent_soft))
                    .text_color(rgb(pal.accent_text))
                    .text_size(px(font_size))
                    .child("点「解读」获取整张图的分析，或直接输入想问的细节。"),
            );
        }
        let mut latest_latex: Option<String> = None;
        if self.fig.ai_chat.is_empty() && !self.fig.ai_analysis.is_empty() {
            if markdown::has_latex(&self.fig.ai_analysis) {
                latest_latex = Some(markdown::extract_latex(&self.fig.ai_analysis));
            }
            let raw_copy = self.fig.ai_analysis.clone();
            let body_el = markdown::selectable_message_sized(
                "fw-legacy-msg",
                gid_base.wrapping_add(3),
                &self.fig.ai_analysis,
                dark,
                scale_factor,
                font_size,
                ro_sel.clone(),
                focus.clone(),
                None,
                &mut *cx,
            );
            chat = chat.child(
                div()
                    .p_2p5()
                    .mb_2()
                    .rounded_lg()
                    .bg(rgb(pal.subtle))
                    .border_1()
                    .border_color(rgb(pal.border))
                    .text_size(px(font_size))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .mb_1()
                            .child(
                                div()
                                    .text_size(px((font_size - 1.0).clamp(10.5, 16.)))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.muted))
                                    .child("AI 解读"),
                            )
                            .child(
                                fbtn_id(
                                    cx,
                                    dark,
                                    "fw-copy-legacy",
                                    theme::Btn::Outline,
                                    "复制",
                                    move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            raw_copy.clone(),
                                        ));
                                        this.status = "已复制回答".into();
                                        cx.notify();
                                    },
                                )
                                .px_2()
                                .py(px(2.))
                                .text_size(px(10.5)),
                            ),
                    )
                    .child(body_el),
            );
        }
        for (tix, turn) in self.fig.ai_chat.iter().enumerate() {
            if let Some(s) = turn["content"].as_str() {
                let is_user = turn["role"] == "user";
                let is_stopped = !is_user && turn["stopped"].as_bool() == Some(true);
                if !is_user && markdown::has_latex(s) {
                    latest_latex = Some(markdown::extract_latex(s));
                }
                let body_el = markdown::selectable_message_sized(
                    ("fw-turn-msg", tix),
                    gid_base.wrapping_add(100 + tix as u64),
                    s,
                    dark,
                    scale_factor,
                    font_size,
                    ro_sel.clone(),
                    focus.clone(),
                    None,
                    &mut *cx,
                );
                let header_label = if is_user {
                    "追问"
                } else if is_stopped {
                    "AI 解读 · 已停止"
                } else {
                    "AI 解读"
                };
                let header_color = if is_user {
                    pal.accent_text
                } else if is_stopped {
                    if dark { 0xfbbf24 } else { 0xd97706 }
                } else {
                    pal.muted
                };
                let mut header = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_1()
                    .child(
                        div()
                            .text_size(px((font_size - 1.0).clamp(10.5, 16.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(header_color))
                            .child(header_label),
                    );
                if !is_user {
                    let raw_copy = s.to_owned();
                    header = header.child(
                        fbtn_id(
                            cx,
                            dark,
                            ("fw-copy-turn", tix),
                            theme::Btn::Outline,
                            "复制",
                            move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(raw_copy.clone()));
                                this.status = "已复制回答".into();
                                cx.notify();
                            },
                        )
                        .px_2()
                        .py(px(2.))
                        .text_size(px(10.5)),
                    );
                }
                chat = chat.child(
                    div()
                        .p_2p5()
                        .mb_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(if is_user {
                            pal.accent_border
                        } else {
                            pal.border
                        }))
                        .bg(rgb(if is_user { pal.accent_soft } else { pal.subtle }))
                        .text_size(px(font_size))
                        .child(header)
                        .child(body_el),
                );
            }
        }
        if self.busy {
            let stream_title = if self.caption_busy {
                "译图注 · 生成中"
            } else {
                "AI 解读 · 生成中"
            };
            let stream_body_text = if self.text.is_empty() {
                "正在读取图表，等待模型首段输出…"
            } else {
                self.text.as_str()
            };
            let stream_el = markdown::selectable_message_sized(
                "fw-stream-msg",
                gid_base.wrapping_add(99_999),
                stream_body_text,
                dark,
                scale_factor,
                font_size,
                ro_sel.clone(),
                focus.clone(),
                None,
                &mut *cx,
            );
            chat = chat.child(
                div()
                    .p_2p5()
                    .mb_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(pal.accent_border))
                    .bg(rgb(pal.subtle))
                    .text_size(px(font_size))
                    .child(
                        div()
                            .text_size(px((font_size - 1.0).clamp(10.5, 16.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.accent_text))
                            .mb_1()
                            .child(stream_title),
                    )
                    .child(stream_el),
            );
        }

        let chat_box = scrollbar::vscroll_box("fw-conv-scroll", &self.scroll, dark, false, chat)
            .flex_1()
            .min_h_0()
            .rounded_xl()
            .border_1()
            .border_color(rgb(pal.border))
            .bg(rgb(pal.surface))
            .overflow_hidden();

        let page_no = self.fig.page;
        let fig_id_for_jump = self.fig.id.clone();
        let zoom_center = move |this: &mut FigureWindow| -> Point<Pixels> {
            if this.floating || this.large {
                point(
                    px(f32::from(this.float_pos.x) + (this.base_w * this.zoom + 20.) * 0.5),
                    px(f32::from(this.float_pos.y) + (this.base_h * this.zoom + 20.) * 0.5),
                )
            } else {
                point(px(photo_w * 0.5), px(dock_h * 0.5))
            }
        };

        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(pal.bg))
            .text_color(rgb(pal.text))
            .text_size(px(13.))
            .p_3()
            .gap_2()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                if (k.modifiers.control || k.modifiers.platform)
                    && k.key == "c"
                    && !this.input.focus_handle(cx).is_focused(window)
                    && let Some(text) = this.ro_selection.selected_text()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    this.status = "已复制选中文本".into();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if k.key == "escape" {
                    if this.recrop.is_some() {
                        this.cancel_recrop(cx);
                        cx.notify();
                    } else if this.large {
                        this.large = false;
                        this.reset_photo(content_w, content_h);
                        cx.notify();
                    } else if this.floating {
                        this.reset_photo(content_w, content_h);
                        cx.notify();
                    } else if this.ro_selection.selected_text().is_some() {
                        this.ro_selection.clear();
                        cx.notify();
                    }
                }
            }))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    if let Some(rc) = &mut this.recrop {
                        rc.drag_start = None;
                    }
                    return;
                }
                if let Some(rc) = &mut this.recrop {
                    if let Some(start) = rc.drag_start {
                        let cur = norm_in_box(e.position, rc.page_box.get());
                        let x0 = start.0.min(cur.0);
                        let y0 = start.1.min(cur.1);
                        let x1 = start.0.max(cur.0);
                        let y1 = start.1.max(cur.1);
                        rc.rect = pdf::Rect {
                            x: x0,
                            y: y0,
                            w: x1 - x0,
                            h: y1 - y0,
                        }
                        .clip();
                        cx.notify();
                    }
                    return;
                }
                match this.drag {
                    Some(FigDrag::PendingPhoto {
                        start,
                        dock_w,
                        dock_h,
                    }) => {
                        if (e.position - start).magnitude() >= 3. {
                            this.ensure_floating(dock_w, dock_h);
                            this.float_pos = this.float_pos + (e.position - start);
                            this.clamp_float_pos(content_w, content_h);
                            this.drag = Some(FigDrag::MovePhoto { last: e.position });
                            cx.notify();
                        }
                    }
                    Some(FigDrag::MovePhoto { last }) => {
                        this.float_pos = this.float_pos + (e.position - last);
                        this.clamp_float_pos(content_w, content_h);
                        this.drag = Some(FigDrag::MovePhoto { last: e.position });
                        cx.notify();
                    }
                    Some(FigDrag::ResizePhoto {
                        start_mouse,
                        start_w,
                        base_w,
                        dock_w,
                        dock_h,
                    }) => {
                        let dx = f32::from(e.position.x - start_mouse.x);
                        let dy = f32::from(e.position.y - start_mouse.y) * this.img_aspect;
                        let delta = if dx.abs() >= dy.abs() { dx } else { dy };
                        let min_z = if this.large { 0.25 } else { 0.35 };
                        let max_z = if this.large { 8.0 } else { 6.0 };
                        let next_zoom = ((start_w + delta) / base_w.max(1.)).clamp(min_z, max_z);
                        if !this.large && !this.floating && next_zoom > 1.0 {
                            this.ensure_floating(dock_w, dock_h);
                        }
                        this.zoom = next_zoom;
                        if this.floating || this.large {
                            this.clamp_float_pos(content_w, content_h);
                        }
                        cx.notify();
                    }
                    Some(FigDrag::Split) => {
                        this.split =
                            ((f32::from(e.position.x) - content_x) / content_w).clamp(0.22, 0.78);
                        cx.notify();
                    }
                    Some(FigDrag::DockHeight) => {
                        this.height =
                            (f32::from(e.position.y) - content_y).clamp(110., content_h - 140.);
                        cx.notify();
                    }
                    None => {}
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.drag = None;
                    if let Some(rc) = &mut this.recrop {
                        rc.drag_start = None;
                    }
                }),
            );

        if let Some(rc) = &self.recrop {
            let cur_page = rc.page;
            let page_count = rc.page_count;
            let page_aspect = rc.page_aspect;
            let sel_rect = rc.rect;
            let page_box_cell = rc.page_box.clone();
            let page_image = rc.page_image.clone();

            let mut toolbar = div()
                .flex()
                .items_center()
                .gap_1p5()
                .flex_none()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(pal.accent_text))
                        .child(format!("手动重框 · {}", self.fig.id)),
                );
            if cur_page > 1 {
                toolbar = toolbar.child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "< 上一页",
                    move |this, _, window, cx| {
                        this.load_recrop_page(cur_page - 1, window.scale_factor(), cx);
                        cx.notify();
                    },
                ));
            }
            toolbar = toolbar.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(pal.surface))
                    .border_1()
                    .border_color(rgb(pal.border))
                    .text_size(px(12.))
                    .text_color(rgb(pal.text_sec))
                    .child(format!("P.{cur_page}")),
            );
            if cur_page < page_count {
                toolbar = toolbar.child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "下一页 >",
                    move |this, _, window, cx| {
                        this.load_recrop_page(cur_page + 1, window.scale_factor(), cx);
                        cx.notify();
                    },
                ));
            }
            toolbar = toolbar
                .child(div().flex_1())
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Primary,
                    "保存重框",
                    |this, _, _, cx| {
                        this.save_recrop(cx);
                    },
                ))
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "取消",
                    |this, _, _, cx| {
                        this.cancel_recrop(cx);
                        cx.notify();
                    },
                ));

            let (pw, ph) = fit_page_box(content_w - 24., content_h - 32., page_aspect);
            let mut canvas = div()
                .id("recrop-page-canvas")
                .relative()
                .flex_none()
                .w(px(pw))
                .h(px(ph))
                .bg(white())
                .shadow_lg()
                .border_1()
                .border_color(rgb(pal.border_strong))
                .cursor(CursorStyle::Crosshair)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        cx.stop_propagation();
                        if let Some(rc) = &mut this.recrop {
                            let b = rc.page_box.get();
                            if b.2 > 1. && b.3 > 1. {
                                let pt = norm_in_box(e.position, b);
                                rc.drag_start = Some(pt);
                                rc.rect = pdf::Rect {
                                    x: pt.0,
                                    y: pt.1,
                                    w: 0.,
                                    h: 0.,
                                };
                                cx.notify();
                            }
                        }
                    }),
                );
            if let Some(img_arc) = page_image {
                canvas = canvas.child(
                    img(img_arc)
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                );
            } else {
                canvas = canvas.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.5))
                        .text_color(rgb(0x64748b))
                        .child(format!("正在渲染第 {cur_page} 页…")),
                );
            }
            if sel_rect.w > 0.001 && sel_rect.h > 0.001 {
                canvas = canvas.child(
                    div()
                        .absolute()
                        .left(px(sel_rect.x * pw))
                        .top(px(sel_rect.y * ph))
                        .w(px(sel_rect.w * pw))
                        .h(px(sel_rect.h * ph))
                        .border_2()
                        .border_color(rgb(pal.accent))
                        .bg(rgba(0x4f46e52a)),
                );
            }

            let stage = div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .rounded_xl()
                .border_1()
                .border_color(rgb(pal.border))
                .bg(rgb(if dark { 0x0f172a } else { 0xe2e8f0 }))
                .flex()
                .items_center()
                .justify_center()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(b) = bounds.first() {
                        page_box_cell.set((
                            f32::from(b.origin.x),
                            f32::from(b.origin.y),
                            f32::from(b.size.width).max(1.),
                            f32::from(b.size.height).max(1.),
                        ));
                    }
                })
                .id("recrop-stage")
                .child(canvas)
                .child(
                    div()
                        .absolute()
                        .left_3()
                        .bottom_3()
                        .px_2p5()
                        .py_1()
                        .rounded_lg()
                        .bg(rgba(if dark { 0x0f172ad8 } else { 0xffffffd8 }))
                        .border_1()
                        .border_color(rgb(pal.border))
                        .text_size(px(11.))
                        .text_color(rgb(pal.muted))
                        .child("在页面上按住鼠标左键拖拽框选图表区域，点击「保存重框」生效"),
                );

            root = root.child(toolbar).child(stage);
            if !self.status.is_empty() {
                root = root.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.muted))
                        .truncate()
                        .child(self.status.clone()),
                );
            }
            return root;
        }

        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .flex_none()
                .when(w >= 640., |d| {
                    d.child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.accent_text))
                            .child(format!("图表 {}  ·  解读与追问", self.fig.id)),
                    )
                })
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "−",
                    move |this, _, _, cx| {
                        let c = zoom_center(this);
                        this.zoom_at(
                            this.zoom - 0.25,
                            c,
                            photo_w,
                            dock_h,
                            content_w,
                            content_h,
                        );
                        cx.notify();
                    },
                ))
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    format!("{:.0}%", self.zoom * 100.),
                    move |this, _, _, cx| {
                        this.reset_photo(content_w, content_h);
                        cx.notify();
                    },
                ))
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "+",
                    move |this, _, _, cx| {
                        let c = zoom_center(this);
                        this.zoom_at(
                            this.zoom + 0.25,
                            c,
                            photo_w,
                            dock_h,
                            content_w,
                            content_h,
                        );
                        cx.notify();
                    },
                ))
                .when(self.floating || (self.zoom - 1.0).abs() > 0.01, |d| {
                    d.child(fbtn(
                        cx,
                        dark,
                        theme::Btn::Soft,
                        "复位",
                        move |this, _, _, cx| {
                            this.reset_photo(content_w, content_h);
                            cx.notify();
                        },
                    ))
                })
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Soft,
                    if self.large { "返回图解" } else { "大图" },
                    move |this, _, _, cx| {
                        this.large = !this.large;
                        this.reset_photo(content_w, content_h);
                        cx.notify();
                    },
                ))
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "手动重框",
                    |this, _, window, cx| {
                        this.start_recrop(window, cx);
                    },
                ))
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    format!("定位 P.{page_no}"),
                    move |this, _, _, cx| {
                        if let Some(desktop) = this.desktop.upgrade() {
                            let fid = fig_id_for_jump.clone();
                            desktop.update(cx, |d, cx| {
                                if d.reader.as_ref().is_some_and(|r| r.item.id == this.paper) {
                                    d.map.expanded = false;
                                    d.locate_figure(&fid, Some(page_no as usize), cx);
                                }
                            });
                        }
                    },
                ))
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.muted))
                                .child("字号"),
                        )
                        .child(fbtn_id(
                            cx,
                            dark,
                            "fw-fs-dec",
                            theme::Btn::Outline,
                            "−",
                            |this, _, _, cx| {
                                if let Some(d) = this.desktop.upgrade() {
                                    let next = this.font_size - 1.;
                                    d.update(cx, |d, cx| d.set_assistant_font_size(next, cx));
                                }
                            },
                        ))
                        .child(fbtn_id(
                            cx,
                            dark,
                            "fw-fs-val",
                            theme::Btn::Outline,
                            format!("{font_size:.0}"),
                            |this, _, _, cx| {
                                if let Some(d) = this.desktop.upgrade() {
                                    d.update(cx, |d, cx| {
                                        d.set_assistant_font_size(DEFAULT_ASSISTANT_FONT_SIZE, cx)
                                    });
                                }
                            },
                        ))
                        .child(fbtn_id(
                            cx,
                            dark,
                            "fw-fs-inc",
                            theme::Btn::Outline,
                            "+",
                            |this, _, _, cx| {
                                if let Some(d) = this.desktop.upgrade() {
                                    let next = this.font_size + 1.;
                                    d.update(cx, |d, cx| d.set_assistant_font_size(next, cx));
                                }
                            },
                        )),
                )
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "最大化",
                    |_, _, window, _| window.zoom_window(),
                )),
        );

        // Full-window free drag & zoom stage ("大图" mode)
        if self.large {
            let fw = self.base_w * self.zoom;
            let fh = self.base_h * self.zoom;
            let mut stage = div()
                .id("photo-large-stage")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .rounded_xl()
                .border_1()
                .border_color(rgb(pal.border))
                .bg(rgb(if dark { 0x0f172a } else { 0xe2e8f0 }))
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        if e.click_count == 2 {
                            this.reset_photo(content_w, content_h);
                            cx.notify();
                        } else {
                            this.drag = Some(FigDrag::MovePhoto { last: e.position });
                        }
                    }),
                )
                .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                    let dy = f32::from(event.delta.pixel_delta(px(30.)).y);
                    if dy != 0. {
                        let factor = if dy > 0. { 1.15 } else { 1. / 1.15 };
                        let local = point(
                            px(f32::from(event.position.x) - content_x),
                            px(f32::from(event.position.y) - content_y),
                        );
                        this.zoom_at(
                            this.zoom * factor,
                            local,
                            content_w,
                            content_h,
                            content_w,
                            content_h,
                        );
                        cx.stop_propagation();
                        cx.notify();
                    }
                }));
            if let Some(image) = &self.image {
                stage = stage.child(
                    div()
                        .id("photo-large-card")
                        .group("photo-card")
                        .absolute()
                        .left(self.float_pos.x)
                        .top(self.float_pos.y)
                        .w(px(fw + 20.))
                        .h(px(fh + 20.))
                        .p(px(10.))
                        .rounded_xl()
                        .bg(white())
                        .shadow_xl()
                        .border_1()
                        .border_color(rgb(pal.border_strong))
                        .overflow_hidden()
                        .child(
                            img(image.clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(make_corner_grip(cx, content_w, content_h)),
                );
            }
            stage = stage.child(
                div()
                    .absolute()
                    .left_3()
                    .bottom_3()
                    .px_2p5()
                    .py_1()
                    .rounded_lg()
                    .bg(rgba(if dark { 0x0f172ad8 } else { 0xffffffd8 }))
                    .border_1()
                    .border_color(rgb(pal.border))
                    .text_size(px(11.))
                    .text_color(rgb(pal.muted))
                    .child("滚轮自由缩放 · 任意位置按住拖动 · 拖右下角缩放 · 双击复位"),
            );
            return root.child(stage);
        }

        let mut actions = div().flex().flex_wrap().items_center().gap_1p5();
        let dock_resize_bar = div()
            .id("dock-h-resize")
            .flex_none()
            .h(px(7.))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::ResizeUpDown)
            .hover(move |s| s.bg(rgb(pal.accent_soft)))
            .rounded_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        this.height = 300.;
                        cx.notify();
                    } else {
                        this.drag = Some(FigDrag::DockHeight);
                    }
                }),
            )
            .child(
                div()
                    .w(px(36.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(rgb(pal.border_strong)),
            );

        let mut left = div()
            .flex_none()
            .flex()
            .flex_col()
            .w(px(photo_w))
            .gap_1p5()
            .child(docked_photo)
            .when(wide, |d| d.child(dock_resize_bar));

        let divider = div()
            .id("fig-split-divider")
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(pal.border))
            .hover(move |s| s.bg(rgb(pal.accent_border)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        this.split = 0.42;
                        this.height = 300.;
                        cx.notify();
                    } else {
                        this.drag = Some(if wide {
                            FigDrag::Split
                        } else {
                            FigDrag::DockHeight
                        });
                    }
                }),
            );
        if wide {
            left = left
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(pal.muted))
                        .child("滚轮自由放大 · 按住图片自由拖动 · 拖右下角缩放 · 双击复位"),
                )
                .child(
                    div()
                        .mt_1()
                        .text_size(px(12.))
                        .text_color(rgb(pal.text_sec))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("快捷追问"),
                );
        }
        for (brief, q) in [
            ("坐标轴含义", "坐标轴、图例和颜色分别代表什么？"),
            ("对比各子图", "各子图对比得出了什么结论？"),
            ("主要结论", "这张图如何支持论文的主要结论？"),
            ("汇报讲稿", "用两句话概括这张图，适合在组会上讲解。"),
        ] {
            if !wide && brief == "汇报讲稿" {
                continue;
            }
            let btn = fbtn(
                cx,
                dark,
                theme::Btn::Outline,
                if wide { q } else { brief },
                move |this, _, _, cx| {
                    if this.busy {
                        this.input.update(cx, |v, cx| v.set(q.to_owned(), cx));
                    } else {
                        this.send(q, cx);
                    }
                },
            );
            if wide {
                left = left.child(btn.w_full().justify_start());
            } else {
                actions = actions.child(btn);
            }
        }
        let mut right = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(chat_box);
        if !self.busy {
            actions = actions.child(fbtn(
                cx,
                dark,
                theme::Btn::Outline,
                "译图注",
                |this, _, _, cx| {
                    if let Some(desktop) = this.desktop.upgrade() {
                        desktop.update(cx, |d, cx| {
                            if d.reader.as_ref().is_some_and(|r| r.item.id == this.paper) {
                                d.analyze(this.fig.clone(), true, cx);
                                this.sync(d);
                            } else {
                                this.status = "请先在主窗口打开对应文献".into();
                            }
                        });
                        cx.notify();
                    }
                },
            ));
            if !self.fig.ai_analysis.is_empty() || !self.fig.ai_chat.is_empty() {
                actions = actions
                    .child(fbtn(
                        cx,
                        dark,
                        theme::Btn::Outline,
                        "重新解读",
                        |this, _, _, cx| {
                            if let Some(desktop) = this.desktop.upgrade() {
                                let mut restarted = false;
                                desktop.update(cx, |d, cx| {
                                    if d.reader.as_ref().is_some_and(|r| r.item.id == this.paper) {
                                        if let Err(e) = d.db.update_figure(
                                            this.paper,
                                            &this.fig.id,
                                            Some("[]"),
                                            None,
                                        ) {
                                            this.status = e;
                                            return;
                                        }
                                        if let Some(r) =
                                            d.reader.as_mut().filter(|r| r.item.id == this.paper)
                                            && let Some(f) =
                                                r.figures.iter_mut().find(|f| f.id == this.fig.id)
                                        {
                                            f.ai_chat.clear();
                                            f.ai_analysis.clear();
                                        }
                                        this.fig.ai_chat.clear();
                                        this.fig.ai_analysis.clear();
                                        let mut original = this.fig.clone();
                                        original.ai_chat.clear();
                                        original.ai_analysis.clear();
                                        this.sync(d);
                                        d.analyze(original, false, cx);
                                        restarted = true;
                                    } else {
                                        this.status = "请先在主窗口打开对应文献".into();
                                    }
                                });
                                if restarted {
                                    this.sync(desktop.read(cx));
                                    this.scroll.scroll_to_bottom();
                                }
                                cx.notify();
                            }
                        },
                    ))
                    .child(fbtn(
                        cx,
                        dark,
                        theme::Btn::Danger,
                        "清空",
                        |this, _, _, cx| this.clear_chat(cx),
                    ));
            }
        }
        if !self.ro_selection.is_dragging()
            && let Some(sel) = self.ro_selection.selected_text()
            && !sel.trim().is_empty()
        {
            let fig_ctx = format!(
                "【{} 图解】\n图注：{}\n{}",
                self.fig.id,
                self.fig.caption,
                self.fig.ai_analysis
            );
            let quote = sel.trim().to_owned();
            actions = actions.child(fbtn_id(
                cx,
                dark,
                "fw-sel-btw",
                theme::Btn::Primary,
                "💬 BTW 追问选中",
                move |this, _, _, cx| {
                    this.ro_selection.clear();
                    if let Some(desktop) = this.desktop.upgrade() {
                        let q = quote.clone();
                        let ctx_str = fig_ctx.clone();
                        desktop.update(cx, |d, cx| {
                            if d.reader.as_ref().is_some_and(|r| r.item.id == this.paper) {
                                d.start_btw_from_chat(q, None, ctx_str, true, None, cx);
                            }
                        });
                    }
                    cx.notify();
                },
            ));
        }
        if let Some(latex) = latest_latex {
            actions = actions.child(fbtn(
                cx,
                dark,
                theme::Btn::Soft,
                "复制 LaTeX",
                move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(latex.clone()));
                    this.status = "已复制原始 LaTeX 公式".into();
                    cx.notify();
                },
            ));
        }
        let input_wrap = div()
            .flex_1()
            .min_w_0()
            .rounded_lg()
            .border_1()
            .border_color(rgb(pal.border_strong))
            .bg(rgb(if dark { 0x162032 } else { 0xffffff }))
            .overflow_hidden()
            .child(self.input.clone());
        right = right.child(actions).child(
            div()
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.key == "enter" && !this.input.read(cx).composing() && !this.busy
                    {
                        let prompt = this.input.read(cx).content.to_string();
                        this.send(&prompt, cx);
                        cx.stop_propagation();
                    }
                }))
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .child(input_wrap)
                .child(fbtn(
                    cx,
                    dark,
                    if self.busy {
                        theme::Btn::Danger
                    } else {
                        theme::Btn::Primary
                    },
                    if self.busy {
                        "停止"
                    } else if self.fig.ai_analysis.is_empty() {
                        "✨ 解读"
                    } else {
                        "追问"
                    },
                    |this, _, _, cx| {
                        let text = this.input.read(cx).content.to_string();
                        this.send(&text, cx);
                    },
                ))
                .child(fbtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "摘录笔记",
                    |this, _, _, cx| {
                        if let Some(parent) = this.desktop.upgrade() {
                            let snippet = if !this.fig.ai_analysis.is_empty() {
                                this.fig.ai_analysis.clone()
                            } else if !this.fig.caption_zh.is_empty() {
                                this.fig.caption_zh.clone()
                            } else {
                                this.fig.caption.clone()
                            };
                            if snippet.is_empty() {
                                return;
                            }
                            parent.update(cx, |d, cx| {
                                if d.flush_edit(cx)
                                    && let Some(r) = &d.reader
                                    && r.item.id == this.paper
                                {
                                    let md = format!(
                                        "{}\n\n## [P.{} {}](pl://jump?page={}&fig={})\n{}",
                                        r.note.trim_end(),
                                        this.fig.page,
                                        this.fig.id,
                                        this.fig.page,
                                        this.fig.id,
                                        snippet
                                    );
                                    d.write_note(md.trim(), cx);
                                    d.toast("已摘录图解到笔记", cx);
                                }
                            });
                        }
                    },
                )),
        );
        if !self.status.is_empty() {
            right = right.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(pal.muted))
                    .truncate()
                    .child(self.status.clone()),
            );
        }
        let divider = if wide {
            divider
                .w(px(8.))
                .cursor(CursorStyle::ResizeLeftRight)
                .child(div().w(px(2.)).h(px(40.)).rounded_full().bg(rgb(pal.muted)))
        } else {
            divider
                .h(px(8.))
                .cursor(CursorStyle::ResizeUpDown)
                .child(div().h(px(2.)).w(px(40.)).rounded_full().bg(rgb(pal.muted)))
        };
        let mut body = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .gap_1p5()
            .when(!wide, |d| d.flex_col())
            .child(left)
            .child(divider)
            .child(right);

        // Non-blocking free-floating figure card (grows freely beyond the docked canvas,
        // draggable anywhere across the window, while right-side AI panel remains interactive)
        if self.floating
            && let Some(image) = &self.image
        {
            let fw = self.base_w * self.zoom;
            let fh = self.base_h * self.zoom;
            let float_card = div()
                .id("photo-floating-card")
                .group("photo-card")
                .absolute()
                .left(self.float_pos.x)
                .top(self.float_pos.y)
                .w(px(fw + 20.))
                .h(px(fh + 20.))
                .p(px(10.))
                .rounded_xl()
                .bg(white())
                .border_2()
                .border_color(rgb(pal.accent))
                .shadow_xl()
                .overflow_hidden()
                .occlude()
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        if e.click_count == 2 {
                            this.reset_photo(content_w, content_h);
                            cx.notify();
                        } else {
                            this.drag = Some(FigDrag::MovePhoto { last: e.position });
                        }
                    }),
                )
                .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                    let dy = f32::from(event.delta.pixel_delta(px(30.)).y);
                    if dy != 0. {
                        let factor = if dy > 0. { 1.15 } else { 1. / 1.15 };
                        let local = point(
                            px(f32::from(event.position.x) - content_x),
                            px(f32::from(event.position.y) - content_y),
                        );
                        this.zoom_at(
                            this.zoom * factor,
                            local,
                            photo_w,
                            dock_h,
                            content_w,
                            content_h,
                        );
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .child(make_corner_grip(cx, photo_w, dock_h));
            body = body.child(float_card);
        }

        root.child(body)
    }
}

#[cfg(test)]
mod tests {
    fn write_sample_pdf(path: &std::path::Path) {
        use lopdf::{Document, Object, Stream, dictionary};
        let mut doc = Document::with_version("1.5");
        let pages = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding"
        });
        let image = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 2,
                "Height" => 2,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8
            },
            vec![80, 145, 200, 230, 235, 240, 80, 145, 200, 230, 235, 240],
        ));
        let resources = doc.add_object(dictionary! {
            "Font" => dictionary! { "F" => font },
            "XObject" => dictionary! { "Chart" => image }
        });
        let content = doc.add_object(Stream::new(
            dictionary! {},
            b"q 230 0 0 140 120 490 cm /Chart Do Q BT /F 10 Tf 120 474 Td (Figure 1. Popout display and recrop test.) Tj ET"
                .to_vec(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "Resources" => resources,
            "Contents" => content
        });
        doc.objects.insert(
            pages,
            dictionary! {
                "Type" => "Pages",
                "Count" => 1,
                "Kids" => vec![Object::Reference(page)],
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 800.into()]
            }
            .into(),
        );
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", root);
        doc.save(path).unwrap();
    }

    fn read_http_req(socket: &std::net::TcpStream) {
        use std::io::{BufRead, BufReader, Read};
        let mut reader = BufReader::new(socket);
        let mut len = 0usize;
        for line in reader.by_ref().lines() {
            let line = line.unwrap().to_ascii_lowercase();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).unwrap();
    }

    #[test]
    fn fit_size_centered_sub100_zoom_and_ensure_floating_behave_cleanly() {
        use super::*;
        use gpui::TestAppContext;
        // 22px inset (10px * 2 white padding + 2px border)
        let (w1, h1) = fit_size(422., 222., 2.0);
        assert!((w1 - 400.).abs() < 0.01 && (h1 - 200.).abs() < 0.01);
        let (w2, h2) = fit_size(422., 322., 2.0);
        assert!((w2 - 400.).abs() < 0.01 && (h2 - 200.).abs() < 0.01);

        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let pdf_dir = dir.join("papers").join("fw_zoom_hash");
        std::fs::create_dir_all(&pdf_dir).unwrap();
        let pdf_path = pdf_dir.join("original.pdf");
        write_sample_pdf(&pdf_path);
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let (item, _) = db
            .create_or_get_paper_by_hash("fw_zoom_hash", "FW Zoom", None)
            .unwrap();
        let parsed = pdf::parser::parse(&pdf_path, false).unwrap();
        parsed.ingest(&db, item.id).unwrap();
        let reader = Reader::load(item.clone(), db.clone(), pdf_dir, false).unwrap();
        let fig = reader.figures[0].clone();
        let renderer = reader.original.clone();

        let mut cx = TestAppContext::single();
        let desktop = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.reader = Some(reader);
            d
        });
        let d_ent = desktop.entity(&cx).unwrap();
        let fw_win = cx.add_window(|_, cx| {
            let input = cx.new(|cx| TextInput::new("q", false, cx));
            FigureWindow {
                desktop: d_ent.downgrade(),
                renderer,
                dark: false,
                font_size: DEFAULT_ASSISTANT_FONT_SIZE,
                paper: item.id,
                fig,
                focus: cx.focus_handle(),
                input,
                scroll: ScrollHandle::new(),
                ro_selection: selectable_text::SelectionController::new(),
                image: None,
                img_aspect: 2.0,
                rendered_width: 0,
                pending_render: None,
                render_gen: 0,
                height: 300.,
                zoom: 1.,
                floating: false,
                float_pos: point(px(0.), px(0.)),
                base_w: 400.,
                base_h: 200.,
                drag: None,
                split: 0.42,
                large: false,
                recrop: None,
                busy: false,
                caption_busy: false,
                was_busy: false,
                last_chat_len: 0,
                text: String::new(),
                status: String::new(),
            }
        });

        fw_win
            .update(&mut cx, |fw, _, _| {
                // Zoom < 1.0 in docked mode stays docked (centered inside frame)
                fw.zoom_at(0.75, point(px(200.), px(110.)), 422., 222., 900., 600.);
                assert!(!fw.floating);
                assert!((fw.zoom - 0.75).abs() < 0.001);

                // Dragging out while zoom == 0.75 centers float_pos using zoomed visual size (300+20, 150+20)
                fw.ensure_floating(422., 222.);
                assert!(fw.floating);
                assert!((f32::from(fw.float_pos.x) - 51.).abs() < 0.5);
                assert!((f32::from(fw.float_pos.y) - 26.).abs() < 0.5);

                // Reset returns to docked zoom = 1.0
                fw.reset_photo(900., 600.);
                assert!(!fw.floating);
                assert!((fw.zoom - 1.0).abs() < 0.001);

                // Zoom > 1.0 transitions to floating
                fw.zoom_at(1.5, point(px(200.), px(110.)), 422., 222., 900., 600.);
                assert!(fw.floating);
                assert!((fw.zoom - 1.5).abs() < 0.001);
            })
            .unwrap();
    }

    #[test]
    fn figure_window_send_sync_and_save_recrop_preserve_chat_and_caption_zh() {
        run_figure_window_r2_r4_test();
    }

    fn run_figure_window_r2_r4_test() {
        use super::*;
        use gpui::TestAppContext;
        use paperloom_core::db::UpsertProviderInput;
        use std::{
            io::Write,
            net::TcpListener,
            sync::mpsc,
            time::{Duration, Instant},
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let pdf_dir = dir.join("papers").join("fw_r2_hash");
        std::fs::create_dir_all(&pdf_dir).unwrap();
        let pdf_path = pdf_dir.join("original.pdf");
        write_sample_pdf(&pdf_path);
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let (item, _) = db
            .create_or_get_paper_by_hash("fw_r2_hash", "FW R2", None)
            .unwrap();
        let parsed = pdf::parser::parse(&pdf_path, false).unwrap();
        parsed.ingest(&db, item.id).unwrap();

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let server_thread = std::thread::spawn(move || {
            let mut s1 = server.accept().unwrap().0;
            read_http_req(&s1);
            let chunk = r#"{"choices":[{"delta":{"content":"Peak at 42"}}]}"#;
            write!(
                s1,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {chunk}\r\n\r\n"
            )
            .unwrap();
            s1.flush().unwrap();
            let _ = gate_rx.recv_timeout(Duration::from_secs(5));
        });

        db.save_provider_and_routes(
            UpsertProviderInput {
                id: None,
                name: "MockSSE".into(),
                format: "openai".into(),
                base_url: format!("http://{addr}/v1"),
                api_key: "fixture".into(),
                enabled_models: r#"[{"id":"gpt-4o","vision":true,"disable_temp":true}]"#.into(),
            },
            None,
            [
                None,
                Some((None, "gpt-4o".into())),
                Some((None, "gpt-4o".into())),
                Some((None, "gpt-4o".into())),
            ],
        )
        .unwrap();

        db.update_figure(item.id, "fig_1", None, Some("图 1. 测试中文图注"))
            .unwrap();
        let reader = Reader::load(item.clone(), db.clone(), pdf_dir, false).unwrap();
        let fig = reader.figures[0].clone();
        let renderer = reader.original.clone();
        let key = (item.id, fig.id.clone());

        let mut cx = TestAppContext::single();
        let desktop = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.reader = Some(reader);
            d
        });
        let d_ent = desktop.entity(&cx).unwrap();
        let fw_win = cx.add_window(|_, cx| {
            let input = cx.new(|cx| TextInput::new("q", false, cx));
            let mut fw = FigureWindow {
                desktop: d_ent.downgrade(),
                renderer,
                dark: false,
                font_size: DEFAULT_ASSISTANT_FONT_SIZE,
                paper: item.id,
                fig,
                focus: cx.focus_handle(),
                input,
                scroll: ScrollHandle::new(),
                ro_selection: selectable_text::SelectionController::new(),
                image: None,
                img_aspect: 1.5,
                rendered_width: 0,
                pending_render: None,
                render_gen: 0,
                height: 300.,
                zoom: 1.,
                floating: false,
                float_pos: point(px(0.), px(0.)),
                base_w: 360.,
                base_h: 240.,
                drag: None,
                split: 0.42,
                large: false,
                recrop: None,
                busy: false,
                caption_busy: false,
                was_busy: false,
                last_chat_len: 0,
                text: String::new(),
                status: String::new(),
            };
            fw.sync(d_ent.read(cx));
            fw
        });

        // 1. Immediate send syncs busy + user turn in FigureWindow
        fw_win
            .update(&mut cx, |fw, _, cx| {
                fw.send("Explain peak", cx);
                assert!(fw.busy);
                assert!(!fw.caption_busy);
                assert_eq!(fw.fig.ai_chat.len(), 1);
                assert_eq!(fw.fig.ai_chat[0]["role"], "user");
                assert_eq!(fw.fig.ai_chat[0]["content"], "Explain peak");
            })
            .unwrap();

        // Wait for SSE chunk to arrive in Desktop, then sync & stop via FigureWindow::send
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            cx.run_until_parked();
            let got = desktop
                .read_with(&cx, |d, _| {
                    d.assistant
                        .figure_streams
                        .get(&key)
                        .is_some_and(|s| s == "Peak at 42")
                })
                .unwrap();
            if got {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        fw_win
            .update(&mut cx, |fw, _, cx| {
                fw.send("", cx);
                assert!(!fw.busy);
                assert_eq!(fw.fig.ai_chat.len(), 2);
                assert_eq!(fw.fig.ai_chat[1]["content"], "Peak at 42");
                assert_eq!(fw.fig.ai_chat[1]["stopped"], true);
            })
            .unwrap();
        let _ = gate_tx.send(());
        server_thread.join().unwrap();

        // 2. Manual recrop saves manual_bbox & new rect while preserving ai_chat and caption_zh
        fw_win
            .update(&mut cx, |fw, _, cx| {
                fw.recrop = Some(RecropState {
                    page: 1,
                    page_count: 1,
                    page_image: None,
                    page_aspect: 0.75,
                    rect: pdf::Rect {
                        x: 0.1,
                        y: 0.2,
                        w: 0.5,
                        h: 0.4,
                    },
                    drag_start: None,
                    page_box: Rc::new(Cell::new((0., 0., 500., 500.))),
                });
                fw.save_recrop(cx);
                assert!(fw.recrop.is_none());
                assert!(fw.fig.manual_bbox);
                assert!((fw.fig.bbox.x - 0.1).abs() < 0.001);
                assert!((fw.fig.bbox.w - 0.5).abs() < 0.001);
            })
            .unwrap();

        let meta = db.metadata(item.id).unwrap().unwrap();
        let saved = pdf::Figure::from_metadata(&meta.figures_json);
        assert!(saved[0].manual_bbox);
        assert!((saved[0].bbox.x - 0.1).abs() < 0.001);
        assert_eq!(saved[0].caption_zh, "图 1. 测试中文图注");
        assert_eq!(saved[0].ai_chat.len(), 2);
        assert_eq!(saved[0].ai_chat[1]["content"], "Peak at 42");
    }
}
