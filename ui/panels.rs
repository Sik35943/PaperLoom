use super::*;
use paperloom_core::db::CreateAnnotationInput;
use theme::{Palette, seg_tab};

impl Desktop {
    pub(super) fn append(&mut self, selection: bool, cx: &mut Context<Self>) {
        if selection && !self.flush_edit(cx) {
            cx.notify();
            return;
        }
        let (paper_id, page, text, anno_id, trans_snippet) = {
            let Some(r) = &mut self.reader else { return };
            if selection {
                let Some(selected) = &r.selection else { return };
                let page = selected.page;
                let text = selected.content.text.clone();
                let trans = self
                    .assistant
                    .translated
                    .as_ref()
                    .filter(|v| v.0 == r.item.id && v.1 == page && v.2 == text)
                    .map(|v| v.3.clone());
                let mut created_id = None;
                if !selected.content.rects.is_empty() {
                    let input = CreateAnnotationInput {
                        paper_id: r.item.id,
                        page: page as i64,
                        kind: if self.highlight_underline {
                            "underline"
                        } else {
                            "highlight"
                        }
                        .into(),
                        side: if selected.translated {
                            "translated"
                        } else {
                            "original"
                        }
                        .into(),
                        rects: serde_json::json!(selected.content.rects).to_string(),
                        color: format!("#{:06X}", self.highlight_color),
                        quote: text.clone(),
                        comment: trans
                            .as_deref()
                            .map(|z| format!("译文：{z}"))
                            .unwrap_or_default(),
                        img_path: String::new(),
                    };
                    if let Ok(a) = self.db.create_annotation(input) {
                        created_id = Some(a.id);
                        r.annotations.insert(a);
                    }
                }
                (r.item.id, page, text, created_id, trans)
            } else {
                (
                    r.item.id,
                    r.page + 1,
                    self.entry.read(cx).content.to_string(),
                    None,
                    None,
                )
            }
        };
        if text.trim().is_empty()
            || (!selection
                && matches!(
                    text.trim(),
                    "**" | "****" | "``" | "##" | "-" | "- [ ]" | ">"
                ))
        {
            self.toast("请先输入笔记内容", cx);
            return;
        }
        let existing_note = self
            .reader
            .as_ref()
            .map(|r| r.note.clone())
            .unwrap_or_default();
        let content = if let Some(line) = self.forms.editing.filter(|_| !selection) {
            existing_note
                .lines()
                .enumerate()
                .map(|(i, old)| if i == line { text.as_str() } else { old })
                .collect::<Vec<_>>()
                .join("\n")
        } else if !selection && text.starts_with(['#', '-', '>', '*']) {
            format!("{}\n{}", existing_note.trim_end(), text.trim_end())
        } else {
            let link = match anno_id {
                Some(aid) => format!("pl://jump?page={page}&anno={aid}"),
                None => format!("pl://jump?page={page}"),
            };
            let suffix = trans_snippet
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|z| format!("\n  > 译：{}", z.trim()))
                .unwrap_or_default();
            format!(
                "{}\n\n- [P.{page} 引文]({link}) {}{suffix}",
                existing_note.trim_end(),
                text.trim()
            )
        };
        match self.db.save_note(paper_id, content.trim()) {
            Ok(note) => {
                if let Some(r) = self.reader.as_mut().filter(|r| r.item.id == paper_id) {
                    r.note = note.content;
                    if selection {
                        r.selection = None;
                    }
                }
                self.panel = Panel::Notes;
                self.right = true;
                if !selection && self.forms.editing.is_some() {
                    self.leave_edit(false, cx);
                } else if !selection {
                    self.entry
                        .update(cx, |entry, cx| entry.set(String::new(), cx));
                }
                self.toast("笔记已保存", cx);
            }
            Err(e) => self.toast(e, cx),
        }
        cx.notify();
    }

    pub(super) fn highlight(&mut self, underline: bool, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some(selected) = r.selection.as_ref().filter(|s| !s.content.rects.is_empty()) else {
            return;
        };
        let comment = self
            .assistant
            .translated
            .as_ref()
            .filter(|v| v.0 == r.item.id && v.2 == selected.content.text && !v.3.trim().is_empty())
            .map(|v| format!("译文：{}", v.3.trim()))
            .unwrap_or_default();
        let input = CreateAnnotationInput {
            paper_id: r.item.id,
            page: selected.page as i64,
            kind: if underline { "underline" } else { "highlight" }.into(),
            side: if selected.translated {
                "translated"
            } else {
                "original"
            }
            .into(),
            rects: serde_json::json!(selected.content.rects).to_string(),
            color: format!("#{:06X}", self.highlight_color),
            quote: selected.content.text.clone(),
            comment,
            img_path: String::new(),
        };
        let page = selected.page;
        match self.db.create_annotation(input) {
            Ok(a) => {
                r.annotations.insert(a);
                r.selection = None;
                self.toast(format!("已添加到第 {page} 页批注"), cx);
            }
            Err(e) => self.toast(e, cx),
        }
        cx.notify();
    }

    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        if !r.translated() {
            self.toast("请先翻译文献再导出译文 PDF", cx);
            return;
        }
        let hash = r.item.file_hash.clone();
        let title = r.item.title.clone();
        self.export_paper(hash, title, cx);
    }

    pub(super) fn export_paper(&mut self, hash: String, title: String, cx: &mut Context<Self>) {
        let safe: String = title
            .chars()
            .map(|c| match c {
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                _ => c,
            })
            .take(50)
            .collect();
        let fname = if safe.trim().is_empty() {
            "译文.pdf".to_owned()
        } else {
            format!("{}_中文译文.pdf", safe.trim())
        };
        let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&fname)
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        let dir = self.dir.clone();
        self.background(
            "正在导出译文 PDF…",
            move || {
                fs_manager::export_translated_pdf(&dir, &hash, &dest.to_string_lossy())
                    .map(|_| "译文 PDF 已导出".into())
            },
            cx,
        );
    }

    pub(super) fn delete_paper_prompt(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.jobs.contains_key(&id) {
            self.toast("请先停止本篇翻译", cx);
            cx.notify();
            return;
        }
        let answer = rfd::MessageDialog::new()
            .set_title("删除文献")
            .set_description("将删除库内的 PDF 副本、笔记、批注和对话。确定删除这篇文献？")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if answer != rfd::MessageDialogResult::Yes {
            return;
        }
        self.paper_menu = None;
        if self.modal == Some(Modal::Metadata(id)) {
            self.modal = None;
            self.forms.record = None;
        }
        self.close(id, cx);
        match self.db.delete_paper(id) {
            Ok(Some(hash)) => {
                if let Err(e) = fs_manager::remove_paper_files(&self.dir, &hash) {
                    self.toast(e, cx);
                } else {
                    self.toast("已从文献库删除", cx);
                }
            }
            Ok(None) => (),
            Err(e) => self.toast(e, cx),
        }
        self.refresh(cx);
    }

    pub(super) fn background(
        &mut self,
        msg: &str,
        job: impl FnOnce() -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.background_box(msg, Box::new(job), cx);
    }

    #[inline(never)]
    fn background_box(
        &mut self,
        msg: &str,
        job: Box<dyn FnOnce() -> Result<String, String> + Send>,
        cx: &mut Context<Self>,
    ) {
        self.status = msg.into();
        cx.notify();
        let task = cx.background_executor().spawn(async move { job() });
        cx.spawn(async move |view, cx| {
            let status = task.await.unwrap_or_else(|e| e);
            let _ = view.update(cx, |this, cx| {
                this.toast(status, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn translate(&mut self, engine: TransEngine, cx: &mut Context<Self>) {
        let ai = engine.ai();
        let precise = engine.precise();
        let engine_label = engine.short_name();
        let Some(r) = &self.reader else { return };
        let id = r.item.id;
        let db = self.db.clone();
        let dir = r.dir.clone();
        let doc = r.doc.clone();
        if self.jobs.contains_key(&id) {
            self.toast("当前文献已有翻译任务正在进行", cx);
            return;
        }
        let spec = self.forms.pages.read(cx).content.trim().to_owned();
        if !spec.is_empty()
            && let Err(e) = translate::selected(Some(&spec), &doc, false)
        {
            self.show_trans_menu = true;
            self.toast(e, cx);
            cx.notify();
            return;
        }
        self.show_trans_menu = false;
        self.pending_engine = None;
        let config = if ai {
            match Config::route(&db, "route_full_trans") {
                Ok(c) => c,
                Err(e) => {
                    self.dismiss_translation_menu(cx);
                    self.toast(format!("AI 精翻需先配置「全文」模型路由：{e}"), cx);
                    self.open_providers_modal(cx);
                    return;
                }
            }
        } else {
            Config::free()
        };
        let options = translate::Options {
            config,
            concurrency: self
                .settings
                .get("trans_concurrency")
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
            pages: Some(spec),
            skip_references: self
                .settings
                .get("skip_references")
                .is_none_or(|s| s != "false"),
            ignore_cache: self.forms.ignore,
            precise,
        };
        let control = translate::Control::new(r.page as u32 + 1);
        self.set_trans_engine(engine);
        // A partial range or forced refresh applies only to this submission.
        self.forms.ignore = false;
        self.forms
            .pages
            .update(cx, |f, cx| f.set(String::new(), cx));
        self.jobs.insert(id, control.clone());
        self.trans_pct.insert(id, 0);
        self.trans_job_engine.insert(id, engine);
        self.status = format!("{engine_label}中…");
        self.mode = 1;
        cx.notify();
        let (tx, rx) = async_channel::unbounded();
        let task = cx.background_executor().spawn(async move {
            db.update_paper_translation_state(id, "running", 0, "")?;
            let result = translate::run(&db, &dir, &doc, options, control, |pct, batch| {
                let _ = tx.try_send((pct, batch.to_vec()));
            })
            .await;
            let status = match &result {
                Ok(true) => "cancelled",
                Ok(false) => "done",
                Err(_) => "error",
            };
            db.update_paper_translation_state(
                id,
                status,
                if status == "done" { 100 } else { 0 },
                result.as_ref().err().map(String::as_str).unwrap_or(""),
            )?;
            result
        });
        cx.spawn(async move |view, cx| {
            let mut changed = std::collections::HashSet::new();
            while let Ok((pct, batch)) = rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    this.trans_pct.insert(id, pct.min(100) as u8);
                    this.status = format!("{engine_label} {pct}%");
                    if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id)
                        && !batch.is_empty()
                    {
                        let no = batch[0].page;
                        r.preview(batch, changed.insert(no));
                    }
                    cx.notify();
                });
            }
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.jobs.remove(&id);
                this.trans_pct.remove(&id);
                this.trans_job_engine.remove(&id);
                match result {
                    Ok(true) => this.toast("翻译已取消", cx),
                    Ok(false) => this.toast(format!("{engine_label}完成"), cx),
                    Err(e) => this.toast(format!("{engine_label}失败：{e}"), cx),
                }
                if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id) {
                    match delta::read(&r.dir) {
                        Ok(items) => {
                            r.set_delta(items, r.dir.join("trans_delta.zst").exists());
                        }
                        Err(e) => this.status = e,
                    }
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Four tabs share the right sidebar.
    /// `AI 速读` · `图表` · `笔记导图` · `语料库`.
    pub(super) fn panel(&mut self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let tab_bar = div()
            .h(px(38.))
            .flex_none()
            .px_2()
            .border_b_1()
            .border_color(rgb(pal.border))
            .flex()
            .items_center()
            .gap_1()
            .child(seg_tab(
                cx,
                dark,
                self.panel == Panel::Chat,
                "AI 速读",
                |this, _, _, cx| {
                    if this.flush_edit(cx) {
                        this.panel = Panel::Chat;
                    }
                    cx.notify();
                },
            ))
            .child(seg_tab(
                cx,
                dark,
                self.panel == Panel::Figures,
                "图表",
                |this, _, _, cx| {
                    if this.flush_edit(cx) {
                        this.panel = Panel::Figures;
                    }
                    cx.notify();
                },
            ))
            .child(seg_tab(
                cx,
                dark,
                matches!(self.panel, Panel::Notes | Panel::Map),
                "笔记导图",
                |this, _, _, cx| {
                    if this.flush_edit(cx) {
                        this.panel = Panel::Notes;
                    }
                    cx.notify();
                },
            ))
            .child(seg_tab(
                cx,
                dark,
                self.panel == Panel::Corpus,
                "语料库",
                |this, _, _, cx| {
                    if this.flush_edit(cx) {
                        this.panel = Panel::Corpus;
                    }
                    cx.notify();
                },
            ));

        let pane = div()
            .flex_none()
            .w(px(width))
            .h_full()
            .bg(rgb(pal.surface))
            .flex()
            .flex_col()
            .child(
                div().relative().flex_none().child(tab_bar).child(
                    div()
                        .id("right-tab-edge-grab")
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(7.))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if e.click_count == 2 {
                                    this.panel_width = 340.;
                                    this.resize = None;
                                } else {
                                    this.resize = Some(true);
                                }
                                cx.notify();
                            }),
                        ),
                ),
            );

        let body: AnyElement = match self.panel {
            Panel::Corpus => self.corpus_panel(cx),
            _ if self.reader.is_none() => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(pal.muted))
                .text_size(px(12.))
                .child("打开左侧文献后即可使用阅读助手")
                .into_any_element(),
            Panel::Figures => self.figure_panel(cx),
            Panel::Notes | Panel::Map => self.notes_panel(cx),
            Panel::Chat => self.chat_panel(cx),
        };

        pane.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .p_3()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(body)
                .child(
                    div()
                        .id("right-body-edge-grab")
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(12.))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if e.click_count == 2 {
                                    this.panel_width = 340.;
                                    this.resize = None;
                                } else {
                                    this.resize = Some(true);
                                }
                                cx.notify();
                            }),
                        ),
                ),
        )
        .into_any_element()
    }

    pub(super) fn edit_annotation(
        &mut self,
        id: i64,
        color: Option<String>,
        comment: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = &mut self.reader {
            match self
                .db
                .update_annotation(id, color.clone(), comment.clone())
            {
                Ok(()) => r.annotations.edit(id, color, comment),
                Err(e) => self.status = e,
            }
            cx.notify();
        }
    }

    pub(super) fn workers(&mut self, n: i64, cx: &mut Context<Self>) {
        let value = n.clamp(1, 8).to_string();
        match self.db.set_setting("trans_concurrency", &value) {
            Ok(()) => {
                self.settings.insert("trans_concurrency".into(), value);
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }

    pub(super) fn move_library(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os("PAPERLOOM_DATA_DIR").is_some() {
            self.status = "当前启动器指定了固定的数据目录，请直接打开程序后再迁移".into();
            cx.notify();
            return;
        }
        if self.importing > 0
            || self.busy
            || self.has_active_ai()
            || !self.jobs.is_empty()
            || Arc::strong_count(&self.db) > 1
        {
            self.status = "后台任务进行中，完成后可迁移文献库".into();
            cx.notify();
            return;
        }
        let Some(target) = rfd::FileDialog::new()
            .set_title("选择新的本地文献数据目录")
            .pick_folder()
        else {
            return;
        };
        if !self.flush_edit(cx) {
            cx.notify();
            return;
        }
        let db = self.db.clone();
        let old = self.dir.clone();
        let config = self.config.clone();
        self.migrating = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            fs_manager::migrate_data_dir(&db, &config, &old, &target)?;
            match Database::open(&target.join("library.db")) {
                Ok(db) => Ok((Arc::new(db), target)),
                Err(e) => {
                    fs_manager::save_bootstrap_data_dir(&config, &old)?;
                    Err(e)
                }
            }
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.migrating = false;
                match result {
                    Ok((db, dir)) => {
                        let current = this.reader.as_ref().map(|r| r.item.clone());
                        this.db = db;
                        this.dir = dir;
                        this.paper_menu = None;
                        this.forms.reset_after_migration();
                        this.settings = this.db.get_all_settings().unwrap_or_default();
                        this.refresh(cx);
                        if let Some(p) = current {
                            this.open(p, cx);
                        }
                        this.toast("已切换至新数据目录", cx);
                    }
                    Err(e) => this.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
}
