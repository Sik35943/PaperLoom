use super::*;
use paperloom_core::mindmap::{self, CARD_WIDTH};
#[derive(Default)]
pub(super) struct View {
    pub expanded: bool,
    pub fit: bool,
    pub theme: usize,
    zoom: f32,
    x: f32,
    y: f32,
    drag: Option<Point<Pixels>>,
    selected: Option<usize>,
}
impl View {
    fn zoom_at(&mut self, x: f32, y: f32, scale: f32) {
        let next = (self.zoom * scale).clamp(0.15, 2.5);
        let ratio = next / self.zoom;
        self.x = x - (x - self.x) * ratio;
        self.y = y - (y - self.y) * ratio;
        self.zoom = next;
    }
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Exit,
    Insert,
    Delete,
    Commit,
}
pub(super) fn shortcut(key: &str) -> Option<Action> {
    match key {
        "escape" => Some(Action::Exit),
        "tab" => Some(Action::Insert),
        "delete" => Some(Action::Delete),
        "enter" => Some(Action::Commit),
        _ => None,
    }
}
impl Desktop {
    pub(super) fn save_map(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let note = r.note.clone();
        let renderer = r.original.clone();
        let figures = r
            .figures
            .iter()
            .map(|f| (f.id.clone(), (f.page, f.bbox)))
            .collect::<HashMap<_, _>>();
        let theme = self.map.theme;
        self.background(
            "正在导出思维导图…",
            move || {
                let mut images = HashMap::new();
                for node in mindmap::tree(&note) {
                    if let Some(id) = node.fig_id
                        && let Some(&(page, bbox)) = figures.get(&id)
                        && !images.contains_key(&id)
                    {
                        let width = (270. * bbox.w / bbox.h.max(0.001)).clamp(1., 480.) as u32;
                        let png = renderer.png(page, bbox, width)?;
                        images.insert(id, paperloom_core::util::base64_encode(&png));
                    }
                }
                let svg = mindmap::svg_with_previews(&note, theme, &images);
                std::fs::write(path, svg).map_err(err)?;
                Ok("思维导图 SVG 已导出".into())
            },
            cx,
        );
    }
    pub(super) fn map_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(reader) = self.reader.as_ref() else {
            return;
        };
        if self.forms.editing.is_some() {
            match action {
                Action::Exit => {
                    self.leave_edit(true, cx);
                }
                Action::Commit => {
                    self.append(false, cx);
                    self.panel = Panel::Map;
                }
                _ => return,
            }
            cx.notify();
            return;
        }
        if matches!(action, Action::Exit) {
            self.map.expanded = false;
            cx.notify();
            return;
        }
        let Some(line) = self.map.selected else {
            return;
        };
        let nodes = mindmap::tree(&reader.note);
        let Some(ix) = nodes.iter().position(|n| n.line == line) else {
            return;
        };
        let node = &nodes[ix];
        let mut source = reader.note.lines().map(str::to_owned).collect::<Vec<_>>();
        let end = nodes[ix + 1..]
            .iter()
            .find(|n| n.depth <= node.depth)
            .map_or(source.len(), |n| n.line);
        match action {
            Action::Insert => {
                let raw = &source[line];
                let level = raw.chars().take_while(|c| *c == '#').count();
                let label = if level > 0 && level < 6 {
                    format!("{} 新节点", "#".repeat(level + 1))
                } else {
                    let spaces = if level > 0 {
                        0
                    } else {
                        raw.len() - raw.trim_start().len() + 2
                    };
                    format!("{}- 新节点", " ".repeat(spaces))
                };
                source.insert(end, label);
                self.map.selected = Some(end);
            }
            Action::Delete => {
                source.drain(line..end);
                self.map.selected = None;
            }
            _ => return,
        }
        self.write_note(&source.join("\n"), cx);
    }
    pub(super) fn map_canvas(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let reader = self.reader.as_ref().unwrap();
        let graph = mindmap::layout_with_previews(&reader.note, &self.collapsed, |id| {
            self.figure_index(id).is_some()
        });
        let w = f32::from(window.viewport_size().width);
        let h = (f32::from(window.viewport_size().height) - 70.).max(100.);
        if self.map.fit || self.map.zoom <= 0. {
            self.map.zoom = ((w - 40.) / graph.width as f32)
                .min((h - 40.) / graph.height as f32)
                .clamp(0.18, 1.3);
            self.map.x = ((w - self.map.zoom * graph.width as f32) / 2.).max(0.);
            self.map.y = ((h - self.map.zoom * graph.height as f32) / 2.).max(0.);
            self.map.fit = false;
        }
        let dark = self.dark;
        let pal = theme::Palette::of(dark);
        let z = self.map.zoom;
        let dx = self.map.x;
        let dy = self.map.y;
        let theme = self.map.theme;
        let mut bar = div()
            .id("map-bar")
            .overflow_x_scroll()
            .flex()
            .items_center()
            .flex_none()
            .h(px(44.))
            .px_3()
            .gap_1p5()
            .bg(rgb(pal.surface))
            .border_b_1()
            .border_color(rgb(pal.border))
            .child(theme::ubtn(
                cx,
                dark,
                theme::Btn::Outline,
                "返回阅读",
                |this, _, _, cx| {
                    this.map.expanded = false;
                    cx.notify();
                },
            ))
            .child(theme::ubtn(
                cx,
                dark,
                theme::Btn::Outline,
                "适配",
                |this, _, _, cx| {
                    this.map.fit = true;
                    cx.notify();
                },
            ))
            .child(theme::ubtn(
                cx,
                dark,
                theme::Btn::Outline,
                "全部展开",
                |this, _, _, cx| {
                    this.collapsed.clear();
                    this.map.fit = true;
                    cx.notify();
                },
            ))
            .child(theme::ubtn(
                cx,
                dark,
                theme::Btn::Outline,
                "收至一级",
                |this, _, _, cx| {
                    if let Some(r) = &this.reader {
                        this.collapsed = mindmap::tree(&r.note)
                            .iter()
                            .filter(|n| n.depth == 1)
                            .map(|n| n.line)
                            .collect();
                        this.map.fit = true;
                        cx.notify();
                    }
                },
            ))
            .child(theme::ubtn(
                cx,
                dark,
                theme::Btn::Soft,
                ["靛蓝", "海洋", "简约"][theme],
                |this, _, _, cx| {
                    this.map.theme = (this.map.theme + 1) % 3;
                    cx.notify();
                },
            ))
            .child(theme::ubtn(
                cx,
                dark,
                theme::Btn::Ghost,
                "−",
                move |this, _, _, cx| {
                    this.map.zoom_at(w * 0.5, h * 0.5, 1. / 1.15);
                    cx.notify();
                },
            ))
            .child(
                div()
                    .px_1()
                    .text_size(px(12.))
                    .text_color(rgb(pal.muted))
                    .child(format!("{:.0}%", 100. * z)),
            )
            .child(theme::ubtn(
                cx,
                dark,
                theme::Btn::Ghost,
                "+",
                move |this, _, _, cx| {
                    this.map.zoom_at(w * 0.5, h * 0.5, 1.15);
                    cx.notify();
                },
            ))
            .child(div().flex_1());
        if self.forms.editing.is_some() {
            bar = bar
                .child(div().w(px(280.)).child(theme::input_box(dark, &self.entry)))
                .child(theme::ubtn(
                    cx,
                    dark,
                    theme::Btn::Primary,
                    "保存",
                    |this, _, _, cx| this.map_action(Action::Commit, cx),
                ));
        } else {
            bar = bar
                .child(self.generation_button(true, "✨ AI 导图", theme::Btn::Primary, cx))
                .child(theme::ubtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "新增子节点",
                    |this, _, _, cx| this.map_action(Action::Insert, cx),
                ))
                .child(theme::ubtn(
                    cx,
                    dark,
                    theme::Btn::Danger,
                    "删除分支",
                    |this, _, _, cx| this.map_action(Action::Delete, cx),
                ))
                .child(theme::ubtn(
                    cx,
                    dark,
                    theme::Btn::Outline,
                    "导出 SVG",
                    |this, _, _, cx| {
                        if !this.flush_edit(cx) {
                            cx.notify();
                            return;
                        }
                        if let Some(file) = rfd::FileDialog::new()
                            .set_file_name("思维导图.svg")
                            .save_file()
                        {
                            this.save_map(file, cx);
                        }
                    },
                ));
        }
        let mut area = div()
            .id("map-area")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .bg(rgb(pal.subtle))
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                let delta = f32::from(e.delta.pixel_delta(px(30.)).y);
                if delta == 0. {
                    return;
                }
                this.map.zoom_at(
                    f32::from(e.position.x),
                    f32::from(e.position.y) - 44.,
                    1. + delta.signum() * 0.12,
                );
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| this.map.drag = Some(e.position)),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    this.map.drag = None;
                    return;
                }
                if let Some(last) = this.map.drag.replace(e.position) {
                    let d = e.position - last;
                    this.map.x += f32::from(d.x);
                    this.map.y += f32::from(d.y);
                    cx.notify();
                }
            }));
        let edges = graph
            .cards
            .iter()
            .filter_map(|card| {
                let parent = graph.cards.get(card.parent?)?;
                Some((
                    dx + z * (parent.x + CARD_WIDTH) as f32,
                    dy + z * (parent.y + parent.height / 2) as f32,
                    dx + z * card.x as f32,
                    dy + z * (card.y + card.height / 2) as f32,
                    mindmap::color(theme, card.depth),
                ))
            })
            .collect::<Vec<_>>();
        area = area.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let grid = if dark { 0x334155 } else { 0xd8e1ef };
                    let pitch = 24.;
                    let mut y = dy.rem_euclid(pitch);
                    while y < f32::from(bounds.size.height) {
                        let mut x = dx.rem_euclid(pitch);
                        while x < f32::from(bounds.size.width) {
                            let at = bounds.origin + point(px(x.round()), px(y.round()));
                            window.paint_quad(fill(
                                Bounds::new(at, size(px(1.4), px(1.4))),
                                rgb(grid),
                            ));
                            x += pitch;
                        }
                        y += pitch;
                    }
                    for (x0, y0, x1, y1, color) in edges {
                        let loc = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
                        let mid = (x0 + x1) / 2.;
                        let mut path = PathBuilder::stroke(px((z * 1.8).max(1.)));
                        path.move_to(loc(x0, y0));
                        path.cubic_bezier_to(loc(x1, y1), loc(mid, y0), loc(mid, y1));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, rgb(color));
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        );
        for (card_ix, card) in graph.cards.into_iter().enumerate() {
            let x = dx + z * card.x as f32;
            let y = dy + z * card.y as f32;
            let width = z * CARD_WIDTH as f32;
            let height = z * card.height as f32;
            if x > w || x + width < 0. || y > h || y + height < 0. {
                continue;
            }
            let line = card.line;
            let synthetic = card.synthetic;
            let color = mindmap::color(theme, card.depth);
            let selected = !synthetic && self.map.selected == Some(line);
            let root = card.depth == 0;
            let mut node_base = div()
                .id(("node", card_ix))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(width))
                .h(px(height))
                .rounded(px(7. * z))
                .bg(rgb(if root { pal.accent } else { pal.surface }))
                .text_color(rgb(if root { 0xffffff } else { pal.text }))
                .border(px((0.85 * z).max(0.6)))
                .border_l(px((3. * z).max(1.)))
                .border_color(rgb(color))
                .text_size(px(13. * z))
                .line_height(px(20. * z))
                .cursor_pointer();
            if selected {
                node_base = node_base
                    .border_2()
                    .bg(rgb(pal.accent_soft))
                    .text_color(rgb(pal.accent_text));
            }
            let mut inner = div()
                .p(px(10. * z))
                .flex()
                .flex_col()
                .gap(px(6. * z))
                .child(div().whitespace_nowrap().child(card.lines.join("\n")));
            if let Some(fid) = &card.fig_id
                && let Some(fi) = self.figure_index(fid)
            {
                inner = inner.child(self.figure_preview(
                    fi,
                    card_ix,
                    mindmap::PREVIEW_HEIGHT as f32 * z,
                    cx,
                ));
            }
            let mut node = dclick(node_base.child(inner), cx, move |this, e, window, cx| {
                if !this.flush_edit(cx) {
                    return;
                }
                if synthetic {
                    return;
                }
                this.map.selected = Some(line);
                window.focus(&this.focus, cx);
                if e.click_count() >= 2 {
                    this.edit_line(line, window, cx);
                }
                cx.notify();
            });
            if let Some(no) = card.page {
                let anno_id = card.anno_id;
                let fig_id = card.fig_id.clone();
                node = node.child(dclick(
                    div()
                        .id(("src", card_ix))
                        .absolute()
                        .right(px(5. * z))
                        .top(px(-9. * z))
                        .text_size(px(10. * z))
                        .line_height(px(16. * z))
                        .rounded_md()
                        .bg(rgb(color))
                        .text_color(white())
                        .px_1()
                        .child(format!("P.{no}")),
                    cx,
                    move |this, _, _, cx| {
                        this.map.expanded = false;
                        if let Some(aid) = anno_id {
                            this.locate_annotation(aid, Some(no), cx);
                        } else if let Some(fid) = &fig_id {
                            this.locate_figure(fid, Some(no), cx);
                        } else if let Some(r) = &mut this.reader {
                            r.jump(no);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    },
                ));
            }
            if card.descendants > 0 && !synthetic {
                let label = if self.collapsed.contains(&line) {
                    format!("+{}", card.descendants)
                } else {
                    "−".into()
                };
                node = node.child(dclick(
                    div()
                        .id(("fold", card_ix))
                        .absolute()
                        .right(px(-10. * z))
                        .top(px(height / 2. - 9. * z))
                        .text_size(px(11. * z))
                        .line_height(px(18. * z))
                        .rounded_full()
                        .bg(rgb(color))
                        .text_color(white())
                        .px(px(4. * z))
                        .child(label),
                    cx,
                    move |this, _, _, cx| {
                        if !this.collapsed.remove(&line) {
                            this.collapsed.insert(line);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    },
                ));
            }
            area = area.child(node);
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(bar)
            .child(area)
            .into_any_element()
    }
}
