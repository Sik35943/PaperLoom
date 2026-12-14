use super::*;
use paperloom_core::mindmap;
impl Desktop {
    pub(super) fn format_entry(
        &mut self,
        marker: &str,
        inline: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.entry.read(cx).composing() {
            return;
        }
        self.entry
            .update(cx, |f, cx| f.format(marker, inline, window, cx));
        if self.forms.editing.is_some() {
            self.flush_edit(cx);
        }
        cx.notify();
    }
    pub(super) fn edit_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_edit(cx) {
            return;
        }
        let Some(r) = &self.reader else { return };
        if self.forms.editing != Some(line) {
            if self.forms.editing.is_none() {
                self.drafts
                    .insert(r.item.id, self.entry.read(cx).content.to_string());
            }
            let Some(raw) = r.note.lines().nth(line) else {
                return;
            };
            self.edit_original = Some(raw.to_owned());
            self.forms.editing = Some(line);
            self.entry.update(cx, |v, cx| v.set(raw.to_owned(), cx));
        }
        window.focus(&self.entry.focus_handle(cx), cx);
        cx.notify();
    }
    pub(super) fn leave_edit(&mut self, cancel: bool, cx: &mut Context<Self>) {
        if self.forms.editing.is_none() {
            return;
        }
        if cancel && let Some(original) = self.edit_original.clone() {
            self.entry.update(cx, |v, cx| v.set(original, cx));
            if !self.flush_edit(cx) {
                return;
            }
        }
        self.note_timer = None;
        self.forms.editing = None;
        self.edit_original = None;
        let draft = self
            .reader
            .as_ref()
            .and_then(|r| self.drafts.remove(&r.item.id))
            .unwrap_or_default();
        self.entry.update(cx, |v, cx| v.set(draft, cx));
        cx.notify();
    }
    pub(super) fn flush_edit(&mut self, cx: &App) -> bool {
        self.note_timer = None;
        let (Some(index), Some(r)) = (self.forms.editing, &mut self.reader) else {
            return true;
        };
        let value = self.entry.read(cx).content.as_ref();
        let mut lines = r.note.lines().collect::<Vec<_>>();
        if index >= lines.len() || value == lines[index] || value.trim().is_empty() {
            return true;
        }
        lines[index] = value;
        match self.db.save_note(r.item.id, &lines.join("\n")) {
            Ok(note) => {
                r.note = note.content;
                self.status = "笔记已自动保存".into();
                true
            }
            Err(e) => {
                self.status = e;
                false
            }
        }
    }
    pub(super) fn write_note(&mut self, content: &str, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            match self.db.save_note(r.item.id, content) {
                Ok(note) => {
                    r.note = note.content;
                    self.leave_edit(false, cx);
                    self.collapsed.clear();
                    self.status = "笔记已更新".into();
                }
                Err(e) => self.status = e,
            }
            cx.notify();
        }
    }
    pub(super) fn notes_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        use theme::{Btn, Palette, chip, input_box, section_card, seg_tab, ubtn, ubtn_id};
        let dark = self.dark;
        let pal = Palette::of(dark);
        let r = self.reader.as_ref().unwrap();
        let map = self.panel == Panel::Map;
        // Switch between the note editor, Markdown source and mind map.
        let mode_bar = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p(px(2.))
                    .rounded_lg()
                    .bg(rgb(pal.hover))
                    .border_1()
                    .border_color(rgb(pal.border))
                    .child(seg_tab(
                        cx,
                        dark,
                        !map && !self.forms.source,
                        "笔记",
                        |this, _, _, cx| {
                            this.panel = Panel::Notes;
                            this.forms.source = false;
                            cx.notify();
                        },
                    ))
                    .child(seg_tab(
                        cx,
                        dark,
                        !map && self.forms.source,
                        "源码",
                        |this, _, _, cx| {
                            this.panel = Panel::Notes;
                            this.forms.source = true;
                            cx.notify();
                        },
                    ))
                    .child(seg_tab(cx, dark, map, "思维导图", |this, _, _, cx| {
                        this.panel = Panel::Map;
                        cx.notify();
                    })),
            )
            .child(ubtn_id(
                cx,
                dark,
                "notes-tpl-toggle",
                if self.show_templates {
                    Btn::Soft
                } else {
                    Btn::Outline
                },
                "模板",
                |this, _, _, cx| {
                    this.show_templates = !this.show_templates;
                    cx.notify();
                },
            ));
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(mode_bar);

        if self.show_templates {
            let mut drawer = section_card(dark).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(11.))
                            .text_color(rgb(pal.muted))
                            .child("套用或管理科研笔记模板"),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "notes-tpl-close",
                        Btn::Ghost,
                        "✕",
                        |this, _, _, cx| {
                            this.show_templates = false;
                            cx.notify();
                        },
                    )),
            );
            for tpl in self.db.list_note_templates().unwrap_or_default() {
                let tid = tpl.id;
                let content_tpl = tpl.content.clone();
                let mut row = div()
                    .id(("ntpl", tid as usize))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        ubtn_id(
                            cx,
                            dark,
                            ("ntpl-use", tid as usize),
                            Btn::Outline,
                            tpl.name,
                            move |this, _, _, cx| {
                                if !this.flush_edit(cx) {
                                    cx.notify();
                                    return;
                                }
                                if let Some(r) = &this.reader {
                                    let next = if r.note.trim().is_empty() {
                                        content_tpl.clone()
                                    } else {
                                        format!("{}\n\n{}", r.note.trim_end(), content_tpl)
                                    };
                                    this.write_note(&next, cx);
                                    this.show_templates = false;
                                    this.toast("已套用科研笔记模板", cx);
                                }
                            },
                        )
                        .flex_1(),
                    );
                if tpl.is_builtin {
                    row = row.child(chip("内置", pal.surface, pal.muted));
                } else {
                    row = row.child(ubtn_id(
                        cx,
                        dark,
                        ("ntpl-del", tid as usize),
                        Btn::Danger,
                        "删",
                        move |this, _, _, cx| {
                            let _ = this.db.delete_note_template(tid);
                            this.toast("已删除自定义模板", cx);
                            cx.notify();
                        },
                    ));
                }
                drawer = drawer.child(row);
            }
            if !r.note.trim().is_empty() {
                drawer = drawer.child(
                    div()
                        .pt_1()
                        .border_t_1()
                        .border_color(rgb(pal.border))
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(input_box(dark, &self.forms.template)),
                        )
                        .child(ubtn_id(
                            cx,
                            dark,
                            "notes-tpl-save",
                            Btn::Primary,
                            "存为模板",
                            |this, _, _, cx| {
                                if !this.flush_edit(cx) {
                                    cx.notify();
                                    return;
                                }
                                let name = this.forms.template.read(cx).content.trim().to_owned();
                                if name.is_empty() {
                                    this.toast("请输入模板名称", cx);
                                    return;
                                }
                                if let Some(r) = &this.reader {
                                    match this.db.upsert_note_template(None, &name, &r.note) {
                                        Ok(_) => {
                                            this.toast("模板已保存", cx);
                                            this.forms
                                                .template
                                                .update(cx, |v, cx| v.set(String::new(), cx));
                                        }
                                        Err(e) => this.toast(e, cx),
                                    }
                                    cx.notify();
                                }
                            },
                        )),
                );
            }
            panel = panel.child(drawer);
        }

        let mut content = div()
            .id("note-lines")
            .flex_1()
            .min_h_0()
            .pr(px(10.))
            .overflow_y_scroll();
        if r.note.trim().is_empty() && !self.show_templates {
            content = content.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(pal.muted))
                    .mb_2()
                    .child("选择科研笔记模板快速开始："),
            );
            for t in self.db.list_note_templates().unwrap_or_default() {
                let tid = t.id;
                content = content.child(
                    div().mb_1p5().child(
                        ubtn_id(
                            cx,
                            dark,
                            ("empty-tpl", tid as usize),
                            Btn::Outline,
                            t.name,
                            move |this, _, _, cx| this.write_note(&t.content, cx),
                        )
                        .w_full(),
                    ),
                );
            }
        }
        if map {
            let mut map_bar = div().flex().gap_1p5().child(
                self.generation_button(true, "✨ AI 生成导图", Btn::Soft, cx)
                    .flex_1(),
            );
            if !r.note.trim().is_empty() {
                map_bar = map_bar.child(
                    ubtn(
                        cx,
                        dark,
                        Btn::Primary,
                        "展开全屏交互导图",
                        |this, _, window, cx| {
                            if !this.flush_edit(cx) {
                                cx.notify();
                                return;
                            }
                            this.leave_edit(false, cx);
                            this.map.expanded = true;
                            this.map.fit = true;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        },
                    )
                    .flex_1(),
                );
            }
            panel = panel.child(map_bar);
        }
        if !map {
            let mut tools = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(2.))
                .rounded_md()
                .bg(rgb(pal.subtle))
                .border_1()
                .border_color(rgb(pal.border))
                .p(px(2.));
            for (ti, (label, marker, inline)) in [
                ("H2", "## ", false),
                ("粗体", "**", true),
                ("斜体", "*", true),
                ("列表", "- ", false),
                ("任务", "- [ ] ", false),
                ("引用", "> ", false),
                ("代码", "`", true),
            ]
            .into_iter()
            .enumerate()
            {
                let button = ubtn_id(
                    cx,
                    dark,
                    ("fmt", ti),
                    Btn::Ghost,
                    label,
                    move |this, _, window, cx| this.format_entry(marker, inline, window, cx),
                )
                .px(px(6.))
                .h(px(26.));
                tools = tools.child(match ti {
                    0 | 1 => button.font_weight(FontWeight::BOLD),
                    2 => button.italic(),
                    _ => button,
                });
            }
            panel = panel.child(tools);
        }
        let note = r.note.clone();
        let raw_lines = note.lines().collect::<Vec<_>>();
        let nodes = mindmap::tree(&note);
        let mut hidden = None;
        let mut in_code = false;
        let mut last_raw_line = None;
        for (ix, n) in nodes.iter().enumerate() {
            if hidden.is_some_and(|depth| depth < n.depth) {
                continue;
            }
            let folded = map && self.collapsed.contains(&n.line);
            hidden = if folded { Some(n.depth) } else { None };
            let line = n.line;
            let raw_line = raw_lines.get(line).copied().unwrap_or_default();
            if self.forms.source && !map && last_raw_line == Some(line) {
                continue;
            }
            last_raw_line = Some(line);
            let is_fence = raw_line.trim_start().starts_with("```");
            if is_fence {
                in_code = !in_code;
                if !self.forms.source && !map {
                    continue;
                }
            }
            let code_line = in_code || is_fence;
            let page = n.page;
            let anno_id = n.anno_id;
            let fig_id = n.fig_id.clone();
            let mut row = theme::hover_bg(
                div()
                    .id(("note-row", ix))
                    .py_1()
                    .my_0p5()
                    .px_2()
                    .flex()
                    .items_start()
                    .gap_1()
                    .rounded_md()
                    .cursor_pointer(),
                pal.hover,
            );
            if map {
                row = row
                    .ml(px((n.depth * 14).min(84) as f32))
                    .border_l_2()
                    .border_color(rgb([ACCENT, 0x0891b2, 0x7c3aed, 0x059669][n.depth % 4]))
                    .bg(rgb(pal.subtle));
                if nodes
                    .get(ix + 1)
                    .is_some_and(|next| next.parent == Some(ix))
                {
                    row = row.child(ubtn_id(
                        cx,
                        dark,
                        ("nfold", ix),
                        Btn::Ghost,
                        if folded { "+" } else { "−" },
                        move |this, _, _, cx| {
                            if !this.collapsed.remove(&line) {
                                this.collapsed.insert(line);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        },
                    ));
                }
            }
            if self.forms.editing == Some(line) {
                row = row
                    .bg(rgb(pal.accent_soft))
                    .border_l_2()
                    .border_color(rgb(pal.accent));
            }
            let display = if map || !self.forms.source {
                n.text.clone()
            } else {
                raw_line.to_owned()
            };
            if !map
                && !self.forms.source
                && !code_line
                && (raw_line.contains("[ ] ")
                    || raw_line.contains("[x] ")
                    || raw_line.contains("[X] "))
            {
                let done = raw_line.contains("[x] ") || raw_line.contains("[X] ");
                row = row.child(ubtn_id(
                    cx,
                    dark,
                    ("ntask", ix),
                    Btn::Ghost,
                    if done { "☑" } else { "☐" },
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.flush_edit(cx) {
                            cx.notify();
                            return;
                        }
                        if let Some(r) = &this.reader {
                            let mut lines = r.note.lines().map(str::to_owned).collect::<Vec<_>>();
                            if let Some(raw) = lines.get_mut(line) {
                                *raw = if done {
                                    raw.replacen("[x] ", "[ ] ", 1).replacen("[X] ", "[ ] ", 1)
                                } else {
                                    raw.replacen("[ ] ", "[x] ", 1)
                                };
                                this.write_note(&lines.join("\n"), cx);
                            }
                        }
                    },
                ));
            }
            if !map
                && !self.forms.source
                && !code_line
                && (raw_line.trim_start().starts_with("- ")
                    || raw_line.trim_start().starts_with("* "))
                && !display.starts_with("[ ] ")
                && !display.starts_with("[x] ")
                && !display.starts_with("[X] ")
            {
                row = row.child(div().text_color(rgb(pal.accent)).child("•"));
            }
            let body = div().flex_1().min_w_0();
            let body = if self.forms.source && !map {
                body.text_size(px(12.)).child(display)
            } else if code_line {
                body.px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if dark { 0x0f172a } else { 0xf1f5f9 }))
                    .border_l_2()
                    .border_color(rgb(pal.accent))
                    .text_size(px(11.5))
                    .text_color(rgb(pal.text_sec))
                    .child(raw_line.to_owned())
            } else {
                let shown = display
                    .trim_start_matches("[ ] ")
                    .trim_start_matches("[x] ")
                    .trim_start_matches("[X] ");
                let shown = if !map && let Some(no) = page {
                    shown.strip_prefix(&format!("P.{no} ")).unwrap_or(shown)
                } else {
                    shown
                };
                let heading = raw_line.trim_start().starts_with('#');
                let quote = shown.starts_with("> ");
                let mut body = body;
                if heading {
                    body = body.font_weight(FontWeight::BOLD).text_size(px(14.));
                }
                if quote {
                    body = body.border_l_2().pl_2().border_color(rgb(pal.accent));
                }
                body.child(markdown::inline(shown.trim_start_matches("> "), dark))
            };
            if let Some(no) = page
                && !self.forms.source
                && !map
            {
                let target = fig_id.clone();
                row = row.child(
                    ubtn_id(
                        cx,
                        dark,
                        ("note-location", ix),
                        Btn::Soft,
                        format!("P.{no}"),
                        move |d, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(aid) = anno_id {
                                d.locate_annotation(aid, Some(no), cx);
                            } else if let Some(fid) = &target {
                                d.locate_figure(fid, Some(no), cx);
                            } else if let Some(r) = &mut d.reader {
                                r.jump(no);
                                cx.notify();
                            }
                        },
                    )
                    .px_1()
                    .py_0()
                    .text_size(px(10.5)),
                );
            }
            let mut body = body;
            if (map || !self.forms.source)
                && let Some(fid) = &fig_id
                && let Some(fi) = self.figure_index(fid)
            {
                body = body.child(self.figure_preview(fi, ix, 122., cx));
            }
            content = content.child(dclick(row.child(body), cx, move |this, e, window, cx| {
                if !map || e.click_count() >= 2 {
                    this.edit_line(line, window, cx);
                } else if let Some(aid) = anno_id {
                    this.locate_annotation(aid, page, cx);
                } else if let Some(fid) = &fig_id {
                    this.locate_figure(fid, page, cx);
                } else if let Some(page) = page
                    && let Some(r) = &mut this.reader
                {
                    r.jump(page);
                    cx.notify();
                }
            }));
        }
        let editing = self.forms.editing;
        let actions = div()
            .flex()
            .gap_1p5()
            .flex_wrap()
            .child(ubtn(
                cx,
                dark,
                Btn::Primary,
                if editing.is_some() {
                    "完成编辑"
                } else {
                    "添加笔记"
                },
                |this, _, _, cx| this.append(false, cx),
            ))
            .when_some(editing, |d, line| {
                d.child(ubtn(
                    cx,
                    dark,
                    Btn::Danger,
                    "删除行",
                    move |this, _, _, cx| {
                        if let Some(r) = &this.reader {
                            let md = r
                                .note
                                .lines()
                                .enumerate()
                                .filter_map(|(i, s)| (i != line).then_some(s))
                                .collect::<Vec<_>>()
                                .join("\n");
                            this.write_note(&md, cx);
                        }
                    },
                ))
                .child(ubtn(
                    cx,
                    dark,
                    Btn::Outline,
                    "取消修改",
                    |this, _, _, cx| {
                        this.leave_edit(true, cx);
                    },
                ))
            })
            .child(ubtn(
                cx,
                dark,
                Btn::Outline,
                if map { "导出 SVG" } else { "导出 MD" },
                move |this, _, _, cx| {
                    if !this.flush_edit(cx) {
                        cx.notify();
                        return;
                    }
                    let Some(r) = &this.reader else { return };
                    let note = &r.note;
                    if let Some(file) = rfd::FileDialog::new()
                        .set_file_name(if map { "思维导图.svg" } else { "笔记.md" })
                        .save_file()
                    {
                        if map {
                            this.save_map(file, cx);
                            return;
                        }
                        match std::fs::write(file, note) {
                            Ok(()) => this.toast("已导出", cx),
                            Err(e) => this.toast(err(e), cx),
                        }
                        cx.notify();
                    }
                },
            ));
        let editor = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(input_box(dark, &self.entry))
            .child(actions);
        let content = scrollbar::vscroll_box(
            "note-lines-scroll",
            &self.notes_scroll,
            dark,
            false,
            content,
        )
        .flex_1()
        .min_h_0();
        if map {
            panel.child(content).child(editor).into_any_element()
        } else {
            let hint = if let Some(line) = editing {
                format!("编辑第 {} 行 · 选择文字设置格式，回车完成", line + 1)
            } else {
                "点正文编辑该行，或在上方输入新笔记".to_owned()
            };
            panel
                .child(editor)
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.muted))
                        .child(hint),
                )
                .child(div().flex_none().h(px(1.)).bg(rgb(pal.border)))
                .child(content)
                .into_any_element()
        }
    }
}
