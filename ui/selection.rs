use super::*;
use paperloom_core::db::{Annotation, CreateAnnotationInput};

enum Capture {
    Text(String),
    Mark(Annotation),
}

pub(super) struct SelectedText {
    pub page: usize,
    pub translated: bool,
    pub content: pdf::Selection,
    pub linked_rects: Vec<Rect>,
}
impl SelectedText {
    pub fn single(page: u32, translated: bool, rect: Rect, text: String) -> Self {
        Self {
            page: page as usize,
            translated,
            content: pdf::Selection::single(rect, text),
            linked_rects: Vec::new(),
        }
    }
}
#[derive(Default)]
pub(super) struct Gestures {
    pub hand: bool,
    pub pulse: Option<i64>,
    pub pulse_btw: Option<i64>,
    pub pulse_timer: Option<Task<()>>,
    pub press_pos: Option<Point<Pixels>>,
    pub start_word: Option<(u32, usize)>,
    pub dragged: bool,
    pub edit_comment: Option<i64>,
    pub pan: Option<Point<Pixels>>,
    pub crop: bool,
    pub append: bool,
    pub fragments: Vec<(usize, String)>,
    pub drag: Option<CropDrag>,
    pub translation: Option<translated_selection::TextDrag>,
    pub last_word: Option<usize>,
    pub captured: Option<(u32, Rect)>,
    pub append_result: Option<String>,
}
#[derive(Clone, Copy)]
pub(super) struct PageBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub no: u32,
}
impl PageBox {
    pub fn normalized(self, point: Point<Pixels>) -> (f32, f32) {
        (
            ((f32::from(point.x) - self.x) / self.w).clamp(0., 1.),
            ((f32::from(point.y) - self.y) / self.h).clamp(0., 1.),
        )
    }
}
pub(super) struct CropDrag {
    page: PageBox,
    start: (f32, f32),
    rect: Rect,
}
impl CropDrag {
    fn update(&mut self, pos: Point<Pixels>) {
        let (x, y) = self.start;
        let (u, v) = self.page.normalized(pos);
        self.rect = Rect {
            x: x.min(u),
            y: y.min(v),
            w: (u - x).abs(),
            h: (v - y).abs(),
        };
    }
}
impl Gestures {
    pub fn cancel_drag(&mut self) {
        self.drag = None;
        self.translation = None;
        self.press_pos = None;
        self.pan = None;
        self.start_word = None;
        self.last_word = None;
        self.dragged = false;
    }
}
impl Desktop {
    pub(super) fn toggle_crop(&mut self) {
        self.gesture.cancel_drag();
        self.gesture.crop = !self.gesture.crop;
        self.gesture.hand = false;
        self.gesture.captured = None;
        if let Some(r) = &mut self.reader {
            r.selection = None;
        }
        if self.mode == 2 {
            self.mode = 0;
        }
    }
    // Keep the page's screen rectangle fixed for the entire drag. The root
    // receives moves/releases even after crossing a page edge or a divider.
    pub(super) fn mask(
        g: &Gestures,
        b: std::rc::Rc<std::cell::Cell<PageBox>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pb = b.get();
        let mut layer = theme::dmousedown(
            div()
                .id("mask")
                .absolute()
                .left_0()
                .top_0()
                .w(px(pb.w))
                .h(px(pb.h))
                .cursor(CursorStyle::Crosshair),
            MouseButton::Left,
            cx,
            move |this, e, window, cx| {
                cx.stop_propagation();
                let page = b.get();
                this.gesture.drag = Some(CropDrag {
                    page,
                    start: page.normalized(e.position),
                    rect: Rect::default(),
                });
                window.focus(&this.focus, cx);
                cx.notify();
            },
        );
        if let Some(drag) = &g.drag
            && drag.page.no == pb.no
        {
            let r = drag.rect;
            layer = layer.child(
                super::reader::region(r, pb.w, pb.h)
                    .border_2()
                    .border_color(rgb(ACCENT))
                    .bg(rgba(0x4f46e52a)),
            );
        }
        layer.into_any_element()
    }
    pub(super) fn drag_crop(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(drag) = &mut self.gesture.drag {
            drag.update(pos);
            cx.notify();
        }
    }
    pub(super) fn finish_crop(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(mut drag) = self.gesture.drag.take() else {
            return;
        };
        drag.update(pos);
        let r = drag.rect;
        if r.w * drag.page.w >= 6. && r.h * drag.page.h >= 6. {
            self.gesture.captured = Some((drag.page.no, r));
            self.gesture.crop = false;
            self.status = "已框选区域，请选择识图方式".into();
        } else {
            self.status = "选区太小，请沿对角线重新拖动".into();
        }
        cx.notify();
    }
    pub(super) fn run_append_translate(&mut self, ai: bool, cx: &mut Context<Self>) {
        if self.gesture.fragments.is_empty() {
            return;
        }
        let merged = merge_fragments(&self.gesture.fragments);
        let page = self
            .gesture
            .fragments
            .first()
            .map(|(p, _)| *p)
            .or_else(|| self.reader.as_ref().map(|r| r.page + 1))
            .unwrap_or(1);
        self.gesture.append_result = None;
        if let Some(r) = &mut self.reader {
            r.selection = Some(SelectedText {
                page,
                translated: false,
                content: pdf::Selection {
                    rects: vec![],
                    text: merged.clone(),
                },
                linked_rects: Vec::new(),
            });
            self.start_append_lookup(merged, page, ai, cx);
        }
    }
    fn capture(&mut self, mode: u8, cx: &mut Context<Self>) {
        let Some((no, rect)) = self.gesture.captured else {
            return;
        };
        let Some(r) = &self.reader else { return };
        let db = self.db.clone();
        let root = self.dir.clone();
        let dir = r.dir.clone();
        let hash = r.item.file_hash.clone();
        let id = r.item.id;
        let hl_color = format!("#{:06X}", self.highlight_color);
        let ocr = mode > 0;
        let label = match mode {
            1 => "公式识别",
            2 => "图表解读",
            3 => "图文翻译",
            _ => "区域截图",
        };
        if ocr {
            self.cancel_lookup();
            self.panel = Panel::Chat;
            self.right = true;
            self.assistant.lookup_stream = Some((id, no as usize, label.into(), String::new()));
        }
        self.status = if ocr {
            format!("正在执行{label}…")
        } else {
            "正在保存截图…".into()
        };
        cx.notify();
        let (tx, rx) = async_channel::unbounded::<String>();
        let task = cx.background_executor().spawn(async move {
            if ocr {
                let cfg = Config::route(&db, "route_vision_ocr")
                    .or_else(|_| Config::route(&db, "route_ai_chat"))?;
                let data = pdf::vision_image(&dir, no, rect)?;
                let (sys, usr) = match mode {
                    2 => (
                        "请深度解读这张科研图表：1) 核心定位；2) 坐标轴/图例/子图细节；3) 主要结论。公式用 LaTeX 输出。",
                        "请解读此图表。",
                    ),
                    3 => (
                        "请识别截图中的所有英文文字（含表格/图注/扫描件），保留结构翻译为学术简体中文，公式用 LaTeX 还原。",
                        "请识别并翻译此区域。",
                    ),
                    _ => (
                        "识别截图中的数学公式和文字：先用 $$...$$ 输出完整 LaTeX，再逐项解释各变量含义。",
                        "请转写并解释此公式。",
                    ),
                };
                let answer = cfg.stream_media(sys, usr, Some(&data), |delta| {
                    let _ = tx.try_send(delta.to_owned());
                }).await?;
                Ok::<_, String>(Capture::Text(answer))
            } else {
                let renderer = pdf::renderer::Renderer::open(&dir.join("original.pdf"))?;
                let w = (rect.w * 1800.).max(320.) as u32;
                #[cfg(windows)]
                let bytes = renderer.jpeg(no, rect, w)?;
                #[cfg(not(windows))]
                let bytes = renderer.png(no, rect, w)?;
                let relative = fs_manager::save_clip_bytes(&root, &hash, &bytes)?;
                let mark = db.create_annotation(CreateAnnotationInput {
                    paper_id: id,
                    page: no.into(),
                    side: "original".into(),
                    kind: "area".into(),
                    quote: format!("区域截图 P.{no}"),
                    rects: serde_json::json!([rect]).to_string(),
                    comment: String::new(),
                    color: hl_color,
                    img_path: relative,
                })?;
                Ok(Capture::Mark(mark))
            }
        });
        let handle = cx.spawn(async move |view, cx| {
            while let Ok(delta) = rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    if let Some((_, _, _, text)) = &mut this.assistant.lookup_stream {
                        text.push_str(&delta);
                        cx.notify();
                    }
                });
            }
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if ocr {
                    this.assistant.lookup_stream = None;
                    this.assistant.lookup = None;
                }
                if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id) {
                    match result {
                        Ok(Capture::Text(answer)) => {
                            r.selection = None;
                            this.gesture.captured = None;
                            this.assistant.translated =
                                Some((id, no as usize, label.into(), answer));
                            this.panel = Panel::Chat;
                            this.right = true;
                            this.toast(
                                format!("{label}完成，已在右侧面板显示（可复制 LaTeX）"),
                                cx,
                            );
                        }
                        Ok(Capture::Mark(mark)) => {
                            r.annotations.insert(mark);
                            this.gesture.captured = None;
                            this.toast("已保存区域截图批注", cx);
                        }
                        Err(e) => {
                            if e.contains("路由") || e.contains("渠道") {
                                this.open_providers_modal(cx);
                            }
                            this.toast(e, cx);
                        }
                    }
                    cx.notify();
                }
            });
        });
        if ocr {
            self.assistant.lookup = Some(handle);
        } else {
            handle.detach();
        }
    }
    pub(super) fn gesture_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        use theme::{Btn, ubtn};
        let dark = self.dark;
        let g = &self.gesture;
        let mut bar = div()
            .id("crop-tools")
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .flex_none();
        if g.captured.is_some() && self.assistant.lookup_stream.is_some() {
            return bar
                .child(ubtn(
                    cx,
                    dark,
                    Btn::Danger,
                    "停止识别",
                    |this, _, _, cx| {
                        this.cancel_lookup();
                        this.status = "已停止识别".into();
                        cx.notify();
                    },
                ))
                .into_any_element();
        }
        if g.captured.is_some() {
            bar = bar
                .child(ubtn(
                    cx,
                    dark,
                    Btn::Primary,
                    "存区域批注",
                    |this, _, _, cx| this.capture(0, cx),
                ))
                .child(ubtn(cx, dark, Btn::Soft, "识公式", |this, _, _, cx| {
                    this.capture(1, cx)
                }))
                .child(ubtn(cx, dark, Btn::Soft, "解图表", |this, _, _, cx| {
                    this.capture(2, cx)
                }))
                .child(ubtn(cx, dark, Btn::Soft, "译图文", |this, _, _, cx| {
                    this.capture(3, cx)
                }))
                .child(ubtn(cx, dark, Btn::Outline, "重选", |this, _, _, cx| {
                    this.toggle_crop();
                    cx.notify();
                }))
                .child(ubtn(cx, dark, Btn::Ghost, "取消", |this, _, _, cx| {
                    this.gesture.captured = None;
                    if let Some(r) = &this.reader {
                        this.status = r.item.title.clone();
                    }
                    cx.notify();
                }));
        }
        bar.into_any_element()
    }
}

pub(super) fn merge_fragments(fragments: &[(usize, String)]) -> String {
    let mut out = String::new();
    for (_, part) in fragments {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        if out.ends_with('-')
            && out.len() >= 2
            && out[..out.len() - 1]
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        {
            out.pop();
            out.push_str(t);
        } else {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(t);
        }
    }
    out
}
