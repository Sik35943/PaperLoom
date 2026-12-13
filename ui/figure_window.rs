use super::*;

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
    },
}

fn fit_size(box_w: f32, box_h: f32, aspect: f32) -> (f32, f32) {
    let aspect = aspect.clamp(0.15, 8.0);
    let bw = (box_w - 2.).max(40.);
    let bh = (box_h - 2.).max(40.);
    if bw / bh > aspect {
        (bh * aspect, bh)
    } else {
        (bw, bw / aspect)
    }
}

// Only the main view owns analysis tasks. A popout can be closed, reopened, or
// resized without cancelling a request or starting a second one for the same figure.
struct FigureWindow {
    desktop: WeakEntity<Desktop>,
    dark: bool,
    paper: i64,
    fig: pdf::Figure,
    focus: FocusHandle,
    input: Entity<TextInput>,
    image: Option<Arc<RenderImage>>,
    img_aspect: f32,
    height: f32,
    zoom: f32,
    floating: bool,
    float_pos: Point<Pixels>,
    base_w: f32,
    base_h: f32,
    drag: Option<FigDrag>,
    split: f32,
    large: bool,
    busy: bool,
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
                    dark,
                    paper,
                    fig,
                    focus,
                    input,
                    image: None,
                    img_aspect: init_aspect,
                    height: 300.,
                    zoom: 1.,
                    floating: false,
                    float_pos: point(px(0.), px(0.)),
                    base_w: 360.,
                    base_h: 260.,
                    drag: None,
                    split: 0.42,
                    large: false,
                    busy: false,
                    text: String::new(),
                    status: String::new(),
                };
                view.dark = desktop.read(cx).dark;
                view.input
                    .update(cx, |field, cx| field.set_dark(view.dark, cx));
                view.sync(desktop.read(cx));
                cx.observe(&desktop, |this, desktop, cx| {
                    let dark = desktop.read(cx).dark;
                    this.dark = dark;
                    this.input.update(cx, |field, cx| field.set_dark(dark, cx));
                    this.sync(desktop.read(cx));
                    cx.notify();
                })
                .detach();
                cx.observe_release(&desktop, |this, _, cx| {
                    this.status = "主窗口已关闭".into();
                    cx.notify();
                })
                .detach();
                let page = view.fig.page;
                let rect = view.fig.bbox;
                let task = cx
                    .background_executor()
                    .spawn(async move { renderer.tile(page, rect, 1920) });
                cx.spawn(async move |entity, cx| {
                    let result = task.await;
                    let _ = entity.update(cx, |this, cx| {
                        match result {
                            Ok(data) => {
                                let w = data.width().max(1) as f32;
                                let h = data.height().max(1) as f32;
                                this.img_aspect = (w / h).clamp(0.15, 8.0);
                                this.image =
                                    Some(Arc::new(RenderImage::new(vec![image::Frame::new(data)])));
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.on_release(|this, cx| {
                    if let Some(image) = this.image.take() {
                        cx.drop_image(image, None);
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
        let was_busy = self.busy;
        self.busy = parent.assistant.figures.contains_key(&key);
        self.text = parent
            .assistant
            .figure_streams
            .get(&key)
            .cloned()
            .unwrap_or_default();
        if was_busy && !self.busy {
            self.status = parent.status.clone();
        }
        if let Some(r) = parent.reader.as_ref().filter(|r| r.item.id == self.paper)
            && let Some(fig) = r.figures.iter().find(|f| f.id == self.fig.id)
        {
            self.fig = fig.clone();
        } else if was_busy
            && !self.busy
            && let Ok(Some(meta)) = parent.db.metadata(self.paper)
            && let Some(f) = pdf::Figure::from_metadata(&meta.figures_json)
                .into_iter()
                .find(|f| f.id == self.fig.id)
        {
            self.fig = f;
        }
    }
    fn reset_photo(&mut self, content_w: f32, content_h: f32) {
        self.zoom = 1.;
        self.drag = None;
        if self.large {
            let (fw, fh) = fit_size(content_w - 24., content_h - 24., self.img_aspect);
            self.base_w = fw;
            self.base_h = fh;
            self.float_pos = point(px((content_w - fw) * 0.5), px((content_h - fh) * 0.5));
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
            self.float_pos = point(px((dock_w - fw) * 0.5), px((dock_h - fh) * 0.5));
            self.floating = true;
        }
    }
    fn clamp_float_pos(&mut self, content_w: f32, content_h: f32) {
        let fw = self.base_w * self.zoom;
        let fh = self.base_h * self.zoom;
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
        self.ensure_floating(dock_w, dock_h);
        let old_zoom = self.zoom.max(0.01);
        let min_z = if self.large { 0.25 } else { 0.35 };
        let max_z = if self.large { 8.0 } else { 6.0 };
        let new_zoom = next_zoom.clamp(min_z, max_z);
        let scale = new_zoom / old_zoom;
        let ax = f32::from(anchor_local.x);
        let ay = f32::from(anchor_local.y);
        let mut nx = ax - (ax - f32::from(self.float_pos.x)) * scale;
        let mut ny = ay - (ay - f32::from(self.float_pos.y)) * scale;
        let fw = self.base_w * new_zoom;
        let fh = self.base_h * new_zoom;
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
        self.status = parent.update(cx, |desktop, cx| {
            if desktop.reader.as_ref().is_none_or(|r| r.item.id != paper) {
                return "请在主窗口切回该文献后追问".into();
            }
            if desktop.assistant.figures.contains_key(&key) {
                desktop.stop_figure_task(&key);
                cx.notify();
                return "已停止".into();
            }
            desktop.submit_figure(fig, false, prompt.to_owned(), cx);
            if desktop.assistant.figures.contains_key(&key) {
                self.input.update(cx, |f, cx| f.set(String::new(), cx));
                "正在解读…".into()
            } else {
                desktop.right = true;
                desktop.status.clone()
            }
        });
        cx.notify();
    }
}
#[inline(never)]
fn fbtn_box(
    cx: &mut Context<FigureWindow>,
    dark: bool,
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
        .id(label.clone())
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
    fbtn_box(cx, dark, kind, label.into(), Box::new(click))
}
impl Render for FigureWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = self.dark;
        let pal = theme::Palette::of(dark);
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

        // Corner resize grip builder (shared by docked & floating views)
        let make_corner_grip = |cx: &mut Context<Self>, dock_w_val: f32, dock_h_val: f32| {
            div()
                .id("fig-resize-grip")
                .absolute()
                .right(px(2.))
                .bottom(px(2.))
                .w(px(20.))
                .h(px(20.))
                .rounded_br_lg()
                .rounded_tl_md()
                .bg(rgba(if dark { 0x1e293bcc } else { 0xeef2ffe0 }))
                .border_t_1()
                .border_l_1()
                .border_color(rgb(pal.accent_border))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .text_color(rgb(pal.accent_text))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .hover(move |s| s.bg(rgb(pal.accent)).text_color(white()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.ensure_floating(dock_w_val, dock_h_val);
                        this.drag = Some(FigDrag::ResizePhoto {
                            start_mouse: e.position,
                            start_w: this.base_w * this.zoom,
                            base_w: this.base_w,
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
                .relative()
                .flex_none()
                .h(px(dock_h))
                .w_full()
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
                            .w(px(fit_w))
                            .h(px(fit_h))
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(make_corner_grip(cx, photo_w, dock_h));
            }
            box_el.into_any_element()
        };

        let mut chat = div()
            .id("conversation")
            .min_w_0()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .rounded_xl()
            .border_1()
            .border_color(rgb(pal.border))
            .bg(rgb(pal.surface))
            .child(
                div()
                    .mb_2()
                    .text_size(px(12.5))
                    .text_color(rgb(pal.text_sec))
                    .child(self.fig.caption.clone()),
            )
            .when(!self.fig.caption_zh.is_empty(), |d| {
                d.child(
                    div()
                        .p_2()
                        .rounded_lg()
                        .bg(rgb(pal.accent_soft))
                        .text_size(px(12.))
                        .text_color(rgb(pal.text))
                        .child(self.fig.caption_zh.clone()),
                )
            });
        if self.fig.ai_chat.is_empty()
            && self.fig.ai_analysis.trim().is_empty()
            && self.text.is_empty()
        {
            chat = chat.child(
                div()
                    .rounded_lg()
                    .p_3()
                    .mt_2()
                    .bg(rgb(pal.accent_soft))
                    .text_color(rgb(pal.accent_text))
                    .text_size(px(12.5))
                    .child(if self.busy {
                        "正在解读图表…"
                    } else {
                        "点「解读」获取整张图的分析，或直接输入想问的细节。"
                    }),
            );
        }
        let mut latest_latex: Option<String> = None;
        if self.fig.ai_chat.is_empty() && !self.fig.ai_analysis.is_empty() {
            if markdown::has_latex(&self.fig.ai_analysis) {
                latest_latex = Some(markdown::extract_latex(&self.fig.ai_analysis));
            }
            chat = chat.child(
                div()
                    .p_2p5()
                    .mb_2()
                    .rounded_lg()
                    .bg(rgb(pal.subtle))
                    .border_1()
                    .border_color(rgb(pal.border))
                    .text_size(px(12.5))
                    .child(markdown::message(&self.fig.ai_analysis, dark)),
            );
        }
        for turn in &self.fig.ai_chat {
            if let Some(s) = turn["content"].as_str() {
                let is_user = turn["role"] == "user";
                if !is_user && markdown::has_latex(s) {
                    latest_latex = Some(markdown::extract_latex(s));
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
                        .text_size(px(12.5))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if is_user { pal.accent_text } else { pal.muted }))
                                .mb_1()
                                .child(if is_user { "追问" } else { "AI 解读" }),
                        )
                        .child(markdown::message(s, dark)),
                );
            }
        }
        if !self.text.is_empty() {
            chat = chat.child(
                div()
                    .p_2p5()
                    .mb_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(pal.accent_border))
                    .bg(rgb(pal.subtle))
                    .text_size(px(12.5))
                    .child(markdown::message(&self.text, dark)),
            );
        }

        let page_no = self.fig.page;
        let fig_id_for_jump = self.fig.id.clone();
        let zoom_center = move |this: &mut FigureWindow| -> Point<Pixels> {
            if this.floating || this.large {
                point(
                    px(f32::from(this.float_pos.x) + this.base_w * this.zoom * 0.5),
                    px(f32::from(this.float_pos.y) + this.base_h * this.zoom * 0.5),
                )
            } else {
                point(px(photo_w * 0.5), px(dock_h * 0.5))
            }
        };

        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(pal.bg))
            .text_color(rgb(pal.text))
            .text_size(px(13.))
            .p_3()
            .gap_2()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    if this.large {
                        this.large = false;
                        this.reset_photo(content_w, content_h);
                        cx.notify();
                    } else if this.floating {
                        this.reset_photo(content_w, content_h);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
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
                    }) => {
                        let dx = f32::from(e.position.x - start_mouse.x);
                        let dy = f32::from(e.position.y - start_mouse.y) * this.img_aspect;
                        let delta = if dx.abs() >= dy.abs() { dx } else { dy };
                        let min_z = if this.large { 0.25 } else { 0.35 };
                        let max_z = if this.large { 8.0 } else { 6.0 };
                        this.zoom = ((start_w + delta) / base_w.max(1.)).clamp(min_z, max_z);
                        this.clamp_float_pos(content_w, content_h);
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
                }),
            )
            .child(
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
                    .when(self.floating && !self.large, |d| {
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
                        .absolute()
                        .left(self.float_pos.x)
                        .top(self.float_pos.y)
                        .w(px(fw))
                        .h(px(fh))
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
            .child(chat);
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
                                desktop.update(cx, |d, cx| {
                                    if d.reader.as_ref().is_some_and(|r| r.item.id == this.paper) {
                                        let mut original = this.fig.clone();
                                        original.ai_chat.clear();
                                        original.ai_analysis.clear();
                                        d.analyze(original, false, cx);
                                    } else {
                                        this.status = "请先在主窗口打开对应文献".into();
                                    }
                                });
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
                .absolute()
                .left(self.float_pos.x)
                .top(self.float_pos.y)
                .w(px(fw))
                .h(px(fh))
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
                .child(
                    div()
                        .id("fig-float-reset")
                        .absolute()
                        .top(px(6.))
                        .right(px(6.))
                        .px_2()
                        .py(px(2.))
                        .rounded_md()
                        .bg(rgba(0x0f172acc))
                        .text_color(white())
                        .text_size(px(10.5))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ACCENT)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reset_photo(content_w, content_h);
                            cx.notify();
                        }))
                        .child(format!("{:.0}% · 复位", self.zoom * 100.)),
                )
                .child(make_corner_grip(cx, photo_w, dock_h));
            body = body.child(float_card);
        }

        root.child(body)
    }
}
