//! Anchored BTW ("by the way") side conversations for both AI chat selections
//! and PDF reader selections. Desktop owns all streaming tasks and DB writes so
//! closing, popping out, or reopening a BTW thread never loses in-flight replies.
use super::*;
use paperloom_core::db::{BtwThread, BtwTurn, CreateBtwThreadInput};
use std::rc::Rc;

const BTW_QUICK_PROMPTS: [(&str, &str); 4] = [
    ("通俗解释", "请结合上下文，用更通俗直观的方式解释这段内容。"),
    ("结合上下文", "这段内容在整篇论文上下文中起什么作用？与前后逻辑如何衔接？"),
    ("推导细节", "请展开说明这段内容背后的原理、假设或公式推导细节。"),
    ("举个例子", "请举一个具体直观的例子帮助理解这段内容。"),
];

pub(crate) fn preview_quote(s: &str, max_chars: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flat.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn btw_group_id(thread_id: i64, kind: &str, sub: u64) -> u64 {
    let key = format!("btw:{thread_id}:{kind}:{sub}");
    xxhash_rust::xxh64::xxh64(key.as_bytes(), 0x9e37_79b9_7f4a_7c15)
}

fn trim_context(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

impl Desktop {
    pub(super) fn resolve_ro_selection_source(&self, group_id: u64) -> Option<(Option<i64>, String)> {
        let r = self.reader.as_ref()?;
        let pid = r.item.id;
        for m in &r.chat {
            if assistant::assist_group_id("chat_msg", pid, m.id as u64) == group_id {
                return Some((Some(m.id), trim_context(&m.content, 2400)));
            }
        }
        if let Some(cards) = &r.summary {
            for (si, (key, title)) in [
                ("background", "研究背景"),
                ("problem", "核心问题"),
                ("method", "研究方法"),
                ("findings", "主要发现"),
                ("limitations", "局限与展望"),
            ]
            .into_iter()
            .enumerate()
            {
                if assistant::assist_group_id("summary_sec", pid, si as u64) == group_id {
                    let body = cards[key].as_str().unwrap_or_default();
                    return Some((None, format!("【AI 速读 · {title}】\n{}", trim_context(body, 2000))));
                }
            }
        }
        if let Some((lpid, page, src, zh)) = &self.assistant.translated
            && *lpid == pid
            && assistant::assist_group_id("lookup_trans", pid, *page as u64) == group_id
        {
            return Some((
                None,
                format!(
                    "【P.{page} 选段对照】\n原文：{}\n译文：{}",
                    trim_context(src, 800),
                    trim_context(zh, 1600)
                ),
            ));
        }
        for fig in &r.figures {
            if assistant::fig_group_id(pid, &fig.id, "legacy", 0) == group_id {
                return Some((
                    None,
                    format!("【{} 图解】\n{}", fig.id, trim_context(&fig.ai_analysis, 2000)),
                ));
            }
            if assistant::fig_group_id(pid, &fig.id, "cap", 0) == group_id {
                return Some((None, format!("【{} 图注】\n{}", fig.id, trim_context(&fig.caption, 1200))));
            }
            if assistant::fig_group_id(pid, &fig.id, "capzh", 0) == group_id {
                return Some((
                    None,
                    format!("【{} 中文图注】\n{}", fig.id, trim_context(&fig.caption_zh, 1200)),
                ));
            }
            for (ti, turn) in fig.ai_chat.iter().enumerate() {
                if assistant::fig_group_id(pid, &fig.id, "turn", ti as u64) == group_id {
                    let txt = turn["content"].as_str().unwrap_or_default();
                    return Some((
                        None,
                        format!("【{} 图解对话】\n{}", fig.id, trim_context(txt, 2000)),
                    ));
                }
            }
        }
        None
    }

    pub(super) fn start_btw_from_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else {
            return;
        };
        let Some(sel) = r.selection.take() else {
            return;
        };
        let quote = sel.content.text.trim().to_owned();
        if quote.is_empty() {
            return;
        }
        let paper_id = r.item.id;
        let page = sel.page as i64;
        let side = if sel.translated {
            "translated"
        } else {
            "original"
        };
        // Reuse existing PDF BTW thread if the exact same passage on this page/side already exists.
        if let Some(existing) = r.btw_threads.iter().find(|t| {
            t.source == "pdf"
                && t.page == Some(page)
                && t.side == side
                && t.quote.trim() == quote
        }) {
            let tid = existing.id;
            self.open_btw_window(tid, cx);
            cx.notify();
            return;
        }
        let context = r
            .doc
            .pages
            .get(sel.page.saturating_sub(1))
            .map(|p| trim_context(&p.text(), 2200))
            .unwrap_or_default();
        let rects_json = serde_json::to_string(&sel.content.rects).unwrap_or_else(|_| "[]".into());
        match self.db.create_btw_thread(CreateBtwThreadInput {
            paper_id,
            source: "pdf".into(),
            side: side.into(),
            page: Some(page),
            rects: rects_json,
            chat_msg_id: None,
            quote,
            context,
        }) {
            Ok(thread) => {
                let tid = thread.id;
                r.btw_threads.push(thread);
                self.status = format!("已创建 P.{page} BTW 侧边对话（页边徽章可随时点开继续查看）");
                self.open_btw_window(tid, cx);
            }
            Err(e) => self.toast(e, cx),
        }
        cx.notify();
    }

    pub(super) fn start_btw_from_chat(
        &mut self,
        quote: String,
        chat_msg_id: Option<i64>,
        context: String,
        popout: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let quote = quote.trim().to_owned();
        if quote.is_empty() {
            return;
        }
        let Some(r) = &mut self.reader else {
            return;
        };
        let paper_id = r.item.id;
        self.ro_selection.clear();
        let tid = if let Some(existing) = r.btw_threads.iter().find(|t| {
            t.source == "chat" && t.chat_msg_id == chat_msg_id && t.quote.trim() == quote
        }) {
            existing.id
        } else {
            match self.db.create_btw_thread(CreateBtwThreadInput {
                paper_id,
                source: "chat".into(),
                side: "chat".into(),
                page: None,
                rects: "[]".into(),
                chat_msg_id,
                quote,
                context: trim_context(&context, 2400),
            }) {
                Ok(thread) => {
                    let tid = thread.id;
                    r.btw_threads.push(thread);
                    tid
                }
                Err(e) => {
                    self.toast(e, cx);
                    return;
                }
            }
        };
        if popout {
            self.open_btw_window(tid, cx);
        } else {
            self.assistant.active_btw = Some(tid);
            self.forms
                .btw_input
                .update(cx, |f, cx| f.set(String::new(), cx));
            if let Some(w) = window {
                w.focus(&self.forms.btw_input.focus_handle(cx), cx);
            }
            self.assistant.btw_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    pub(super) fn submit_btw(&mut self, thread_id: i64, question: String, cx: &mut Context<Self>) {
        let question = question.trim().to_owned();
        if question.is_empty() || self.assistant.btw_tasks.contains_key(&thread_id) {
            return;
        }
        let thread = self
            .reader
            .as_ref()
            .and_then(|r| r.btw_threads.iter().find(|t| t.id == thread_id).cloned())
            .or_else(|| self.db.get_btw_thread(thread_id).ok().flatten());
        let Some(thread) = thread else {
            self.toast("未找到该 BTW 侧边对话", cx);
            return;
        };
        let db = self.db.clone();
        let cfg = match Config::route(&db, "route_ai_chat") {
            Ok(c) => c,
            Err(e) => {
                self.toast(e, cx);
                self.open_providers_modal(cx);
                return;
            }
        };
        let mut turns = thread.turns();
        let history_text = turns
            .iter()
            .map(|t| format!("{}: {}", t.role, t.content))
            .collect::<Vec<_>>()
            .join("\n");
        turns.push(BtwTurn {
            role: "user".into(),
            content: question.clone(),
            stopped: false,
        });
        let updated_json = serde_json::to_string(&turns).unwrap_or_else(|_| "[]".into());
        if let Err(e) = db.update_btw_messages(thread_id, &updated_json) {
            self.toast(e, cx);
            return;
        }
        if let Some(r) = self.reader.as_mut().filter(|r| r.item.id == thread.paper_id)
            && let Some(t) = r.btw_threads.iter_mut().find(|t| t.id == thread_id)
        {
            t.messages = updated_json;
        }
        self.assistant
            .btw_streams
            .insert(thread_id, String::new());
        if self.assistant.active_btw == Some(thread_id) {
            self.assistant.btw_scroll.scroll_to_bottom();
        }
        self.status = "BTW 正在回答…".into();
        cx.notify();

        let paper_id = thread.paper_id;
        let quote = thread.quote.clone();
        let context = thread.context.clone();
        let page = thread.page;
        let (tx, rx) = async_channel::unbounded::<String>();
        let task = cx.background_executor().spawn(async move {
            let related = db
                .build_full_paper_context(paper_id, page)
                .unwrap_or_default();
            let mut prompt = String::new();
            if let Some(pg) = page {
                prompt.push_str(&format!("【划选出处】论文第 {pg} 页\n"));
            } else {
                prompt.push_str("【划选出处】AI 助手对话片段\n");
            }
            prompt.push_str(&format!("【划选片段】\n{quote}\n"));
            if !context.trim().is_empty() {
                prompt.push_str(&format!("\n【出处上下文】\n{context}\n"));
            }
            if !related.is_empty() {
                prompt.push_str(&format!("\n【论文上下文参考】\n{related}\n"));
            }
            if !history_text.is_empty() {
                prompt.push_str(&format!("\n【本次 BTW 历史对话】\n{history_text}\n"));
            }
            prompt.push_str(&format!("\n【当前追问】\n{question}"));
            cfg.stream(
                "你正在协助用户进行学术论文精读的「BTW 侧边追问」。请紧扣用户划选的片段与上下文，用简体中文清晰、准确、简洁地作答；数学公式使用标准 LaTeX（行内 $...$ 或块级 $$...$$），引用论文页码时用 [Page N]。",
                &prompt,
                |part| {
                    let _ = tx.try_send(part.to_owned());
                },
            )
            .await
        });
        let handle = cx.spawn(async move |view, cx| {
            while let Ok(part) = rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    if let Some(buf) = this.assistant.btw_streams.get_mut(&thread_id) {
                        buf.push_str(&part);
                        if this.assistant.active_btw == Some(thread_id) {
                            let scroll = &this.assistant.btw_scroll;
                            let max_y = f32::from(scroll.max_offset().y);
                            let off_y = f32::from(scroll.offset().y);
                            if max_y <= 0.5 || max_y + off_y < 48. {
                                scroll.scroll_to_bottom();
                            }
                        }
                    }
                    cx.notify();
                });
            }
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if this.assistant.btw_tasks.remove(&thread_id).is_none() {
                    return;
                }
                this.assistant.btw_streams.remove(&thread_id);
                match result {
                    Ok(answer) => {
                        let assistant_turn = BtwTurn {
                            role: "assistant".into(),
                            content: answer,
                            stopped: false,
                        };
                        let mut turns = this
                            .reader
                            .as_ref()
                            .filter(|r| r.item.id == paper_id)
                            .and_then(|r| r.btw_threads.iter().find(|t| t.id == thread_id))
                            .map(BtwThread::turns)
                            .or_else(|| {
                                this.db
                                    .get_btw_thread(thread_id)
                                    .ok()
                                    .flatten()
                                    .map(|t| t.turns())
                            })
                            .unwrap_or_default();
                        turns.push(assistant_turn);
                        let json = serde_json::to_string(&turns).unwrap_or_else(|_| "[]".into());
                        if let Err(e) = this.db.update_btw_messages(thread_id, &json) {
                            this.toast(e, cx);
                        } else {
                            if let Some(r) =
                                this.reader.as_mut().filter(|r| r.item.id == paper_id)
                                && let Some(t) =
                                    r.btw_threads.iter_mut().find(|t| t.id == thread_id)
                            {
                                t.messages = json;
                            }
                            this.status = "BTW 回答已保存".into();
                        }
                    }
                    Err(e) => this.toast(e, cx),
                }
                cx.notify();
            });
        });
        self.assistant.btw_tasks.insert(thread_id, handle);
    }

    pub(super) fn stop_btw(&mut self, thread_id: i64) {
        let task = self.assistant.btw_tasks.remove(&thread_id);
        let partial = self
            .assistant
            .btw_streams
            .remove(&thread_id)
            .unwrap_or_default();
        if task.is_some() && !partial.trim().is_empty() {
            let mut turns = self
                .reader
                .as_ref()
                .and_then(|r| r.btw_threads.iter().find(|t| t.id == thread_id))
                .map(BtwThread::turns)
                .or_else(|| {
                    self.db
                        .get_btw_thread(thread_id)
                        .ok()
                        .flatten()
                        .map(|t| t.turns())
                })
                .unwrap_or_default();
            turns.push(BtwTurn {
                role: "assistant".into(),
                content: partial,
                stopped: true,
            });
            let json = serde_json::to_string(&turns).unwrap_or_else(|_| "[]".into());
            if let Ok(()) = self.db.update_btw_messages(thread_id, &json)
                && let Some(r) = &mut self.reader
                && let Some(t) = r.btw_threads.iter_mut().find(|t| t.id == thread_id)
            {
                t.messages = json;
            }
        }
        self.status = "已停止 BTW 生成".into();
    }

    pub(super) fn clear_btw_messages(
        &mut self,
        thread_id: i64,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.assistant.btw_tasks.contains_key(&thread_id) {
            return Err("请先停止当前 BTW 生成".into());
        }
        self.db.update_btw_messages(thread_id, "[]")?;
        if let Some(r) = &mut self.reader
            && let Some(t) = r.btw_threads.iter_mut().find(|t| t.id == thread_id)
        {
            t.messages = "[]".into();
        }
        self.status = "已清空 BTW 对话记录".into();
        cx.notify();
        Ok(())
    }

    pub(super) fn delete_btw_thread(
        &mut self,
        thread_id: i64,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.assistant.btw_tasks.remove(&thread_id);
        self.assistant.btw_streams.remove(&thread_id);
        self.db.delete_btw_thread(thread_id)?;
        if let Some(r) = &mut self.reader {
            r.btw_threads.retain(|t| t.id != thread_id);
        }
        if self.assistant.active_btw == Some(thread_id) {
            self.assistant.active_btw = None;
        }
        self.status = "已删除 BTW 对话".into();
        cx.notify();
        Ok(())
    }

    pub(super) fn locate_btw(&mut self, thread_id: i64, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else {
            return;
        };
        let Some(thread) = r.btw_threads.iter().find(|t| t.id == thread_id) else {
            return;
        };
        let Some(page) = thread.page else {
            return;
        };
        let translated = thread.side == "translated";
        let target = thread.parsed_rects().first().copied();
        if self.mode != 1 {
            self.mode = if translated { 2 } else { 0 };
        }
        r.push_jump_history();
        r.jump(page as usize);
        r.target = target;
        self.gesture.pulse_btw = Some(thread_id);
        cx.notify();
        self.gesture.pulse_timer = Some(cx.spawn(async move |view, cx| {
            for next in [None, Some(thread_id), None] {
                cx.background_executor()
                    .timer(Duration::from_millis(240))
                    .await;
                if view
                    .update(cx, |this, cx| {
                        this.gesture.pulse_btw = next;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn open_btw_window(&mut self, thread_id: i64, cx: &mut Context<Self>) {
        let thread = self
            .reader
            .as_ref()
            .and_then(|r| r.btw_threads.iter().find(|t| t.id == thread_id).cloned())
            .or_else(|| self.db.get_btw_thread(thread_id).ok().flatten());
        let Some(thread) = thread else {
            self.toast("未找到该 BTW 侧边对话", cx);
            return;
        };
        let dark = self.dark;
        let font_size = self.assistant_font_size;
        let desktop = cx.entity();
        let bounds = Bounds::centered(None, size(px(540.), px(620.)), cx);
        let title = if let Some(pg) = thread.page {
            format!("PaperLoom · BTW · P.{pg} · {}", preview_quote(&thread.quote, 18))
        } else {
            format!("PaperLoom · BTW 侧边对话 · {}", preview_quote(&thread.quote, 18))
        };
        let options = WindowOptions {
            show: true,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(380.), px(360.))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opening = cx.open_window(options, move |window, cx| {
            cx.new(|cx: &mut Context<BtwWindow>| {
                let input = cx.new(|cx| TextInput::new("输入 BTW 追问，Enter 发送…", dark, cx));
                window.focus(&input.focus_handle(cx), cx);
                let focus = cx.focus_handle();
                let mut view = BtwWindow {
                    desktop: desktop.downgrade(),
                    dark,
                    font_size,
                    thread_id,
                    paper: thread.paper_id,
                    thread: Some(thread),
                    focus,
                    input,
                    scroll: ScrollHandle::new(),
                    ro_selection: selectable_text::SelectionController::new(),
                    busy: false,
                    was_busy: false,
                    last_turns: 0,
                    stream: String::new(),
                    status: String::new(),
                };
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
                view
            })
        });
        opening.detach_and_log_err(cx);
    }

    /// Floating quick-action pill shown near selected text inside AI Assistant messages.
    pub(super) fn ro_selection_action_bar(
        &self,
        win_w: f32,
        win_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.ro_selection.is_dragging() || self.modal.is_some() || self.map.expanded {
            return None;
        }
        let (gid, bounds) = self.ro_selection.selection_bounds()?;
        let selected = self.ro_selection.selected_text()?;
        let trimmed = selected.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (chat_msg_id, context) = self.resolve_ro_selection_source(gid)?;
        let dark = self.dark;
        let pal = Palette::of(dark);
        let pill_w = 216.0f32;
        let pill_h = 34.0f32;
        let cx_pos = (f32::from(bounds.left()) + f32::from(bounds.right())) * 0.5;
        let left = (cx_pos - pill_w * 0.5).clamp(12., (win_w - pill_w - 12.).max(12.));
        let above = f32::from(bounds.top()) - pill_h - 6.;
        let below = f32::from(bounds.bottom()) + 6.;
        let top = if above >= 52. {
            above
        } else if below + pill_h <= win_h - 32. {
            below
        } else {
            (win_h - pill_h - 36.).max(52.)
        };
        let quote_for_btw = trimmed.to_owned();
        let quote_for_copy = selected;
        let el = div()
            .id("ro-sel-btw-pill")
            .absolute()
            .left(px(left))
            .top(px(top))
            .px_1p5()
            .py_1()
            .rounded_xl()
            .bg(rgb(pal.surface))
            .border_1()
            .border_color(rgb(pal.accent_border))
            .shadow_xl()
            .flex()
            .items_center()
            .gap_1()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                ubtn_id(
                    cx,
                    dark,
                    "ro-sel-btw-go",
                    Btn::Primary,
                    "💬 BTW 侧边追问",
                    move |this, _, window, cx| {
                        this.start_btw_from_chat(
                            quote_for_btw.clone(),
                            chat_msg_id,
                            context.clone(),
                            false,
                            Some(window),
                            cx,
                        );
                    },
                )
                .h(px(24.))
                .px_2()
                .py_0()
                .text_size(px(11.5)),
            )
            .child(
                ubtn_id(
                    cx,
                    dark,
                    "ro-sel-copy",
                    Btn::Outline,
                    "复制",
                    move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(quote_for_copy.clone()));
                        this.ro_selection.clear();
                        this.toast("已复制选中文本", cx);
                        cx.notify();
                    },
                )
                .h(px(24.))
                .px_2()
                .py_0()
                .text_size(px(11.5)),
            )
            .child(
                ubtn_id(
                    cx,
                    dark,
                    "ro-sel-close",
                    Btn::Ghost,
                    "✕",
                    |this, _, _, cx| {
                        this.ro_selection.clear();
                        cx.notify();
                    },
                )
                .h(px(24.))
                .px_1p5()
                .py_0()
                .text_size(px(11.)),
            );
        Some(el.into_any_element())
    }

    /// Docked BTW side-conversation drawer floating flush beside the right AI panel.
    pub(super) fn btw_side_drawer(
        &self,
        right_offset: f32,
        win_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tid = self.assistant.active_btw?;
        let r = self.reader.as_ref()?;
        let thread = r.btw_threads.iter().find(|t| t.id == tid)?;
        let dark = self.dark;
        let pal = Palette::of(dark);
        let font_size = self.assistant_font_size;
        let scale_factor = self.scale_factor;
        let ro_sel = &self.ro_selection;
        let host_focus = &self.focus;
        let busy = self.assistant.btw_tasks.contains_key(&tid);
        let stream = self.assistant.btw_streams.get(&tid).map(String::as_str);
        let turns = thread.turns();
        let drawer_w = ((win_w - right_offset - 48.).max(290.)).clamp(290., 390.);

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgb(pal.border))
            .bg(rgb(pal.subtle))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .text_color(rgb(if dark { 0x5eead4 } else { 0x0f766e }))
                            .child("💬 BTW 侧边对话"),
                    )
                    .when_some(thread.page, |d, pg| {
                        d.child(
                            ubtn_id(
                                cx,
                                dark,
                                "btw-drawer-loc",
                                Btn::Soft,
                                format!("P.{pg}"),
                                move |this, _, _, cx| this.locate_btw(tid, cx),
                            )
                            .h(px(20.))
                            .px_1p5()
                            .py_0()
                            .text_size(px(10.5)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(self.assistant_font_controls("btw-drw-fs", cx))
                    .child(
                        ubtn_id(
                            cx,
                            dark,
                            "btw-drawer-popout",
                            Btn::Soft,
                            "独立窗",
                            move |this, _, _, cx| {
                                this.assistant.active_btw = None;
                                this.open_btw_window(tid, cx);
                                cx.notify();
                            },
                        )
                        .h(px(22.))
                        .px_2()
                        .py_0()
                        .text_size(px(11.)),
                    )
                    .child(
                        ubtn_id(
                            cx,
                            dark,
                            "btw-drawer-close",
                            Btn::Ghost,
                            "✕",
                            |this, _, _, cx| {
                                this.assistant.active_btw = None;
                                cx.notify();
                            },
                        )
                        .h(px(22.))
                        .px_1p5()
                        .py_0()
                        .text_size(px(11.)),
                    ),
            );

        let switcher: Option<AnyElement> = (r.btw_threads.len() > 1).then(|| {
            let mut row = div()
                .id("btw-drawer-switcher")
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .px_3()
                .pt_2()
                .overflow_x_scroll();
            for item in &r.btw_threads {
                let item_id = item.id;
                let active = item_id == tid;
                let item_busy = self.assistant.btw_tasks.contains_key(&item_id);
                let item_turns = item.turns().len();
                let prefix = match (item.source.as_str(), item.page) {
                    ("pdf", Some(pg)) => format!("P.{pg} "),
                    _ => String::new(),
                };
                let label = if item_busy {
                    format!("⏳ {prefix}{}", preview_quote(&item.quote, 10))
                } else if item_turns > 0 {
                    format!("{prefix}{}({item_turns})", preview_quote(&item.quote, 10))
                } else {
                    format!("{prefix}{}", preview_quote(&item.quote, 10))
                };
                row = row.child(
                    ubtn_id(
                        cx,
                        dark,
                        ("btw-sw", item_id as usize),
                        if active { Btn::Primary } else { Btn::Outline },
                        label,
                        move |this, _, window, cx| {
                            this.assistant.active_btw = Some(item_id);
                            this.assistant.btw_scroll.scroll_to_bottom();
                            window.focus(&this.forms.btw_input.focus_handle(cx), cx);
                            cx.notify();
                        },
                    )
                    .h(px(22.))
                    .px_2()
                    .py_0()
                    .text_size(px(10.5)),
                );
            }
            row.into_any_element()
        });

        let quote_box = div()
            .id("btw-drawer-quote")
            .flex_none()
            .mx_3()
            .mt_2()
            .p_2()
            .rounded_lg()
            .border_l_2()
            .border_color(rgb(0x0d9488))
            .bg(rgb(pal.subtle))
            .max_h(px(96.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.muted))
                    .mb_0p5()
                    .child("划选片段"),
            )
            .child(
                div()
                    .text_size(px((font_size - 0.5).max(10.5)))
                    .text_color(rgb(pal.text_sec))
                    .child(thread.quote.clone()),
            );

        let clear_pdf: Option<Rc<dyn Fn(&mut Window, &mut App)>> = {
            let weak = cx.entity().downgrade();
            Some(Rc::new(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(r) = &mut this.reader
                        && r.selection.take().is_some()
                    {
                        cx.notify();
                    }
                });
            }))
        };

        let mut list = div()
            .id("btw-drawer-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_2();

        if turns.is_empty() && !busy {
            list = list.child(
                div()
                    .p_2p5()
                    .rounded_lg()
                    .bg(rgb(pal.accent_soft))
                    .text_size(px(font_size))
                    .text_color(rgb(pal.accent_text))
                    .child("在不打断主对话的前提下，围绕这段划选内容自由追问。"),
            );
        }

        for (ti, turn) in turns.iter().enumerate() {
            let is_user = turn.role == "user";
            let has_math = !is_user && markdown::has_latex(&turn.content);
            let mut card = div()
                .p_2p5()
                .rounded_xl()
                .border_1()
                .border_color(rgb(if is_user {
                    pal.accent_border
                } else {
                    pal.border
                }))
                .bg(rgb(if is_user { pal.accent_soft } else { pal.subtle }))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px((font_size - 1.0).clamp(10.5, 16.)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if is_user {
                            pal.accent_text
                        } else if turn.stopped {
                            if dark { 0xfbbf24 } else { 0xd97706 }
                        } else {
                            pal.muted
                        }))
                        .child(if is_user {
                            "追问"
                        } else if turn.stopped {
                            "BTW 回答 · 已停止"
                        } else {
                            "BTW 回答"
                        }),
                )
                .child(
                    div()
                        .text_size(px(font_size))
                        .child(markdown::selectable_message_sized(
                            ("btw-dturn", (tid as usize) * 256 + ti),
                            btw_group_id(tid, "dturn", ti as u64),
                            &turn.content,
                            dark,
                            scale_factor,
                            font_size,
                            ro_sel.clone(),
                            host_focus.clone(),
                            clear_pdf.clone(),
                            cx,
                        )),
                );
            if !is_user {
                let raw_copy = turn.content.clone();
                let excerpt_q = thread.quote.clone();
                let excerpt_a = turn.content.clone();
                let excerpt_pg = thread.page.unwrap_or((r.page + 1) as i64);
                let mut acts = div().flex().flex_wrap().gap_1().pt_0p5();
                if has_math {
                    let latex = markdown::extract_latex(&turn.content);
                    acts = acts.child(ubtn_id(
                        cx,
                        dark,
                        ("btw-dltx", (tid as usize) * 256 + ti),
                        Btn::Soft,
                        "复制 LaTeX",
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(latex.clone()));
                            this.toast("已复制原始 LaTeX 公式", cx);
                        },
                    ));
                }
                acts = acts
                    .child(ubtn_id(
                        cx,
                        dark,
                        ("btw-dcp", (tid as usize) * 256 + ti),
                        Btn::Outline,
                        "复制",
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(raw_copy.clone()));
                            this.toast("已复制 BTW 回答", cx);
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        ("btw-dnt", (tid as usize) * 256 + ti),
                        Btn::Outline,
                        "摘录笔记",
                        move |this, _, _, cx| {
                            if this.flush_edit(cx)
                                && let Some(r) = &this.reader
                            {
                                let md = format!(
                                    "{}\n\n## [P.{excerpt_pg} BTW 追问](pl://jump?page={excerpt_pg})\n> {}\n\n{}",
                                    r.note.trim_end(),
                                    preview_quote(&excerpt_q, 160),
                                    excerpt_a
                                );
                                this.write_note(md.trim(), cx);
                                this.toast("已摘录 BTW 到笔记", cx);
                            }
                        },
                    ));
                card = card.child(acts);
            }
            list = list.child(card);
        }

        if busy || stream.is_some() {
            let live = stream.unwrap_or("");
            list = list.child(
                div()
                    .p_2p5()
                    .rounded_xl()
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
                            .child("BTW 回答 · 生成中"),
                    )
                    .child(if live.is_empty() {
                        div()
                            .text_color(rgb(pal.muted))
                            .child("正在结合上下文思考…")
                            .into_any_element()
                    } else {
                        markdown::selectable_message_sized(
                            ("btw-dstream", tid as usize),
                            btw_group_id(tid, "dstream", 0),
                            live,
                            dark,
                            scale_factor,
                            font_size,
                            ro_sel.clone(),
                            host_focus.clone(),
                            clear_pdf.clone(),
                            cx,
                        )
                    }),
            );
        }

        let scroll_area = scrollbar::vscroll_box(
            "btw-drawer-scroll",
            &self.assistant.btw_scroll,
            dark,
            false,
            list,
        )
        .flex_1()
        .min_h_0();

        let mut quick = div().flex().flex_wrap().gap_1().px_3();
        for (qi, (label, prompt)) in BTW_QUICK_PROMPTS.into_iter().enumerate() {
            quick = quick.child(
                ubtn_id(
                    cx,
                    dark,
                    ("btw-dq", qi),
                    Btn::Outline,
                    label,
                    move |this, _, _, cx| {
                        if !this.assistant.btw_tasks.contains_key(&tid) {
                            this.submit_btw(tid, prompt.into(), cx);
                        }
                    },
                )
                .h(px(23.))
                .px_2()
                .py_0()
                .text_size(px(11.)),
            );
        }

        let footer = div()
            .flex_none()
            .p_2p5()
            .border_t_1()
            .border_color(rgb(pal.border))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input_box(dark, &self.forms.btw_input)),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "btw-drawer-send",
                        if busy { Btn::Danger } else { Btn::Primary },
                        if busy { "停止" } else { "发送" },
                        move |this, _, _, cx| {
                            if this.assistant.btw_tasks.contains_key(&tid) {
                                this.stop_btw(tid);
                                cx.notify();
                                return;
                            }
                            let q = this.forms.btw_input.read(cx).content.trim().to_owned();
                            if !q.is_empty() {
                                this.forms
                                    .btw_input
                                    .update(cx, |f, cx| f.set(String::new(), cx));
                                this.submit_btw(tid, q, cx);
                            }
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .when(!turns.is_empty() && !busy, |d| {
                        d.child(
                            ubtn_id(
                                cx,
                                dark,
                                "btw-drawer-clear",
                                Btn::Ghost,
                                "清空记录",
                                move |this, _, _, cx| {
                                    if let Err(e) = this.clear_btw_messages(tid, cx) {
                                        this.toast(e, cx);
                                    }
                                },
                            )
                            .text_size(px(11.)),
                        )
                    })
                    .child(
                        ubtn_id(
                            cx,
                            dark,
                            "btw-drawer-del",
                            Btn::Danger,
                            "删除 BTW",
                            move |this, _, _, cx| {
                                if let Err(e) = this.delete_btw_thread(tid, cx) {
                                    this.toast(e, cx);
                                }
                            },
                        )
                        .h(px(22.))
                        .px_2()
                        .py_0()
                        .text_size(px(11.)),
                    ),
            );

        let drawer = div()
            .id("btw-side-drawer")
            .absolute()
            .top(px(48.))
            .bottom(px(26.))
            .right(px(right_offset))
            .w(px(drawer_w))
            .bg(rgb(pal.surface))
            .border_l_2()
            .border_color(rgb(0x0d9488))
            .border_r_1()
            .shadow_2xl()
            .flex()
            .flex_col()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .when_some(switcher, |d, s| d.child(s))
            .child(quote_box)
            .child(scroll_area)
            .when(!busy, |d| d.child(quick))
            .child(footer);

        Some(drawer.into_any_element())
    }
}

struct BtwWindow {
    desktop: WeakEntity<Desktop>,
    dark: bool,
    font_size: f32,
    thread_id: i64,
    paper: i64,
    thread: Option<BtwThread>,
    focus: FocusHandle,
    input: Entity<TextInput>,
    scroll: ScrollHandle,
    ro_selection: selectable_text::SelectionController,
    busy: bool,
    was_busy: bool,
    last_turns: usize,
    stream: String,
    status: String,
}

impl BtwWindow {
    fn sync(&mut self, parent: &Desktop) {
        let prev_busy = self.was_busy;
        let prev_turns = self.last_turns;
        let prev_stream_len = self.stream.len();

        self.busy = parent.assistant.btw_tasks.contains_key(&self.thread_id);
        self.stream = parent
            .assistant
            .btw_streams
            .get(&self.thread_id)
            .cloned()
            .unwrap_or_default();
        if prev_busy && !self.busy {
            self.status = parent.status.clone();
        }
        if let Some(r) = parent.reader.as_ref().filter(|r| r.item.id == self.paper) {
            self.thread = r
                .btw_threads
                .iter()
                .find(|t| t.id == self.thread_id)
                .cloned();
        } else if let Ok(found) = parent.db.get_btw_thread(self.thread_id) {
            self.thread = found;
        }
        let turns_len = self.thread.as_ref().map_or(0, |t| t.turns().len());
        if turns_len > prev_turns || (!prev_busy && self.busy) {
            self.scroll.scroll_to_bottom();
        } else if self.busy && self.stream.len() > prev_stream_len {
            let max_y = f32::from(self.scroll.max_offset().y);
            if max_y <= 0.5
                || f32::from(self.scroll.max_offset().y + self.scroll.offset().y) < 48.
            {
                self.scroll.scroll_to_bottom();
            }
        }
        self.last_turns = turns_len;
        self.was_busy = self.busy;
    }

    fn send(&mut self, prompt: &str, cx: &mut Context<Self>) {
        let Some(parent) = self.desktop.upgrade() else {
            return;
        };
        let tid = self.thread_id;
        let mut clear_input = false;
        let mut should_sync = false;
        self.status = parent.update(cx, |desktop, cx| {
            if desktop.assistant.btw_tasks.contains_key(&tid) {
                desktop.stop_btw(tid);
                should_sync = true;
                cx.notify();
                return "已停止".into();
            }
            let q = prompt.trim();
            if q.is_empty() {
                return desktop.status.clone();
            }
            desktop.submit_btw(tid, q.to_owned(), cx);
            if desktop.assistant.btw_tasks.contains_key(&tid) {
                clear_input = true;
                should_sync = true;
                "BTW 正在回答…".into()
            } else {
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
fn bbtn_box(
    cx: &mut Context<BtwWindow>,
    dark: bool,
    id: ElementId,
    kind: theme::Btn,
    label: SharedString,
    click: Box<dyn Fn(&mut BtwWindow, &ClickEvent, &mut Window, &mut Context<BtwWindow>) + 'static>,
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
        .text_size(px(11.5))
        .font_weight(if kind == theme::Btn::Primary || kind == theme::Btn::Soft {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .cursor_pointer()
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(bd))
        .text_color(rgb(fg))
        .hover(move |s| s.bg(rgb(hbg)).text_color(rgb(hfg)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(listener)
        .child(label)
}

#[inline(always)]
fn bbtn_id(
    cx: &mut Context<BtwWindow>,
    dark: bool,
    id: impl Into<ElementId>,
    kind: theme::Btn,
    label: impl Into<SharedString>,
    click: impl Fn(&mut BtwWindow, &ClickEvent, &mut Window, &mut Context<BtwWindow>) + 'static,
) -> Stateful<Div> {
    bbtn_box(cx, dark, id.into(), kind, label.into(), Box::new(click))
}

impl Render for BtwWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = self.dark;
        let pal = theme::Palette::of(dark);
        let scale_factor = window.scale_factor();
        let font_size = self.font_size;
        let tid = self.thread_id;

        let Some(thread) = self.thread.clone() else {
            return div()
                .size_full()
                .bg(rgb(pal.bg))
                .text_color(rgb(pal.muted))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child("该 BTW 侧边对话已被删除")
                .child(bbtn_id(
                    cx,
                    dark,
                    "btw-deleted-close",
                    theme::Btn::Outline,
                    "关闭窗口",
                    |_, _, window, _| window.remove_window(),
                ));
        };

        let turns = thread.turns();
        let focus = self.focus.clone();
        let ro_sel = self.ro_selection.clone();

        let source_chip = match (thread.source.as_str(), thread.side.as_str(), thread.page) {
            ("pdf", "translated", Some(pg)) => format!("译文 P.{pg}"),
            ("pdf", _, Some(pg)) => format!("原文 P.{pg}"),
            _ => "AI 对话".into(),
        };

        let mut toolbar = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_2()
            .rounded_xl()
            .bg(rgb(pal.surface))
            .border_1()
            .border_color(rgb(pal.border))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.5))
                    .text_color(rgb(if dark { 0x5eead4 } else { 0x0f766e }))
                    .child("💬 BTW 侧边对话"),
            )
            .child(theme::chip(source_chip, pal.accent_soft, pal.accent_text));

        if let Some(pg) = thread.page {
            toolbar = toolbar.child(bbtn_id(
                cx,
                dark,
                "btw-win-loc",
                theme::Btn::Outline,
                format!("定位 P.{pg}"),
                move |this, _, _, cx| {
                    if let Some(d) = this.desktop.upgrade() {
                        d.update(cx, |d, cx| {
                            if d.reader.as_ref().is_some_and(|r| r.item.id == this.paper) {
                                d.map.expanded = false;
                                d.locate_btw(tid, cx);
                            }
                        });
                    }
                },
            ));
        }

        toolbar = toolbar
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
                    .child(bbtn_id(
                        cx,
                        dark,
                        "btw-fs-dec",
                        theme::Btn::Outline,
                        "−",
                        |this, _, _, cx| {
                            if let Some(d) = this.desktop.upgrade() {
                                let next = this.font_size - 1.;
                                d.update(cx, |d, cx| d.set_assistant_font_size(next, cx));
                            }
                        },
                    ))
                    .child(bbtn_id(
                        cx,
                        dark,
                        "btw-fs-val",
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
                    .child(bbtn_id(
                        cx,
                        dark,
                        "btw-fs-inc",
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
            .child(bbtn_id(
                cx,
                dark,
                "btw-win-del",
                theme::Btn::Danger,
                "删除",
                move |this, _, window, cx| {
                    if let Some(d) = this.desktop.upgrade() {
                        let _ = d.update(cx, |d, cx| d.delete_btw_thread(tid, cx));
                    }
                    window.remove_window();
                },
            ));

        let quote_el = markdown::selectable_message_sized(
            "btw-win-quote-md",
            btw_group_id(tid, "quote", 0),
            &thread.quote,
            dark,
            scale_factor,
            (font_size - 0.5).max(10.5),
            ro_sel.clone(),
            focus.clone(),
            None,
            &mut *cx,
        );
        let quote_card = div()
            .id("btw-win-quote")
            .flex_none()
            .p_2p5()
            .rounded_xl()
            .bg(rgb(pal.surface))
            .border_l_4()
            .border_color(rgb(0x0d9488))
            .max_h(px(120.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.muted))
                    .mb_1()
                    .child("划选原文"),
            )
            .child(quote_el);

        let mut chat = div()
            .id("btw-win-chat")
            .min_w_0()
            .w_full()
            .overflow_y_scroll()
            .p_3()
            .pr(px(14.))
            .flex()
            .flex_col()
            .gap_2();

        if turns.is_empty() && !self.busy {
            chat = chat.child(
                div()
                    .rounded_lg()
                    .p_3()
                    .bg(rgb(pal.accent_soft))
                    .text_color(rgb(pal.accent_text))
                    .text_size(px(font_size))
                    .child("输入你想追问的问题，或点下方快捷提问。关闭窗口后，原文页边会保留 BTW 徽章，随时点开继续查看。"),
            );
        }

        let mut latest_latex: Option<String> = None;
        for (ti, turn) in turns.iter().enumerate() {
            let is_user = turn.role == "user";
            if !is_user && markdown::has_latex(&turn.content) {
                latest_latex = Some(markdown::extract_latex(&turn.content));
            }
            let body_el = markdown::selectable_message_sized(
                ("btw-wturn", ti),
                btw_group_id(tid, "wturn", ti as u64),
                &turn.content,
                dark,
                scale_factor,
                font_size,
                ro_sel.clone(),
                focus.clone(),
                None,
                &mut *cx,
            );
            let mut header = div()
                .flex()
                .items_center()
                .justify_between()
                .mb_1()
                .child(
                    div()
                        .text_size(px((font_size - 1.0).clamp(10.5, 16.)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if is_user {
                            pal.accent_text
                        } else if turn.stopped {
                            if dark { 0xfbbf24 } else { 0xd97706 }
                        } else {
                            pal.muted
                        }))
                        .child(if is_user {
                            "追问"
                        } else if turn.stopped {
                            "BTW 回答 · 已停止"
                        } else {
                            "BTW 回答"
                        }),
                );
            if !is_user {
                let raw_copy = turn.content.clone();
                header = header.child(
                    bbtn_id(
                        cx,
                        dark,
                        ("btw-wcp", ti),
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

        if self.busy {
            let live_text = if self.stream.is_empty() {
                "正在结合上下文思考…"
            } else {
                self.stream.as_str()
            };
            let stream_el = markdown::selectable_message_sized(
                "btw-wstream",
                btw_group_id(tid, "wstream", 0),
                live_text,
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
                            .child("BTW 回答 · 生成中"),
                    )
                    .child(stream_el),
            );
        }

        let chat_box = scrollbar::vscroll_box("btw-win-scroll", &self.scroll, dark, false, chat)
            .flex_1()
            .min_h_0()
            .rounded_xl()
            .border_1()
            .border_color(rgb(pal.border))
            .bg(rgb(pal.surface))
            .overflow_hidden();

        let mut quick = div().flex().flex_wrap().items_center().gap_1p5();
        for (qi, (label, prompt)) in BTW_QUICK_PROMPTS.into_iter().enumerate() {
            quick = quick.child(bbtn_id(
                cx,
                dark,
                ("btw-wq", qi),
                theme::Btn::Outline,
                label,
                move |this, _, _, cx| {
                    if this.busy {
                        this.input
                            .update(cx, |v, cx| v.set(prompt.to_owned(), cx));
                    } else {
                        this.send(prompt, cx);
                    }
                },
            ));
        }
        if let Some(latex) = latest_latex {
            quick = quick.child(bbtn_id(
                cx,
                dark,
                "btw-wlatex",
                theme::Btn::Soft,
                "复制 LaTeX",
                move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(latex.clone()));
                    this.status = "已复制原始 LaTeX 公式".into();
                    cx.notify();
                },
            ));
        }
        if !turns.is_empty() && !self.busy {
            let last_ans = turns
                .iter()
                .rev()
                .find(|t| t.role != "user")
                .map(|t| t.content.clone())
                .unwrap_or_default();
            let q_excerpt = thread.quote.clone();
            let pg_excerpt = thread.page;
            if !last_ans.is_empty() {
                quick = quick.child(bbtn_id(
                    cx,
                    dark,
                    "btw-wnote",
                    theme::Btn::Outline,
                    "摘录笔记",
                    move |this, _, _, cx| {
                        if let Some(parent) = this.desktop.upgrade() {
                            let ans = last_ans.clone();
                            let quote = q_excerpt.clone();
                            parent.update(cx, |d, cx| {
                                if d.flush_edit(cx)
                                    && let Some(r) = &d.reader
                                    && r.item.id == this.paper
                                {
                                    let pg = pg_excerpt.unwrap_or((r.page + 1) as i64);
                                    let md = format!(
                                        "{}\n\n## [P.{pg} BTW 追问](pl://jump?page={pg})\n> {}\n\n{}",
                                        r.note.trim_end(),
                                        preview_quote(&quote, 160),
                                        ans
                                    );
                                    d.write_note(md.trim(), cx);
                                    d.toast("已摘录 BTW 到笔记", cx);
                                }
                            });
                            this.status = "已摘录 BTW 到笔记".into();
                            cx.notify();
                        }
                    },
                ));
            }
            quick = quick.child(bbtn_id(
                cx,
                dark,
                "btw-wclr",
                theme::Btn::Outline,
                "清空",
                move |this, _, _, cx| {
                    if let Some(d) = this.desktop.upgrade() {
                        let res = d.update(cx, |d, cx| d.clear_btw_messages(tid, cx));
                        match res {
                            Ok(()) => {
                                this.sync(d.read(cx));
                                this.status = "已清空对话".into();
                            }
                            Err(e) => this.status = e,
                        }
                        cx.notify();
                    }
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

        let input_row = div()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "enter" && !this.input.read(cx).composing() && !this.busy {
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
            .child(bbtn_id(
                cx,
                dark,
                "btw-wsend",
                if self.busy {
                    theme::Btn::Danger
                } else {
                    theme::Btn::Primary
                },
                if self.busy { "停止" } else { "发送" },
                |this, _, _, cx| {
                    let prompt = this.input.read(cx).content.to_string();
                    this.send(&prompt, cx);
                },
            ));

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(pal.bg))
            .text_color(rgb(pal.text))
            .text_size(px(13.))
            .p_3()
            .gap_2()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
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
                if k.key == "escape" && this.ro_selection.selected_text().is_some() {
                    this.ro_selection.clear();
                    cx.notify();
                }
            }))
            .child(toolbar)
            .child(quote_card)
            .child(chat_box)
            .child(quick)
            .child(input_row)
            .when(!self.status.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.muted))
                        .truncate()
                        .child(self.status.clone()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        sync::mpsc,
        time::Instant,
    };

    fn write_two_page_pdf(path: &std::path::Path) {
        use lopdf::{Document, Object, Stream, dictionary};
        let mut doc = Document::with_version("1.5");
        let pages = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding"
        });
        let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F" => font } });
        let c1 = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F 12 Tf 72 700 Td (Page one text for BTW test.) Tj ET".to_vec(),
        ));
        let c2 = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F 12 Tf 72 700 Td (Page two destination.) Tj ET".to_vec(),
        ));
        let p1 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "Resources" => resources,
            "Contents" => c1
        });
        let p2 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "Resources" => resources,
            "Contents" => c2
        });
        doc.objects.insert(
            pages,
            dictionary! {
                "Type" => "Pages",
                "Count" => 2,
                "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
                "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()]
            }
            .into(),
        );
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", root);
        doc.save(path).unwrap();
    }

    fn read_http_req(socket: &TcpStream) {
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
    fn pdf_link_activation_opens_url_and_internal_jump_tracks_history() {
        use super::*;
        use gpui::TestAppContext;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let pdf_dir = dir.join("papers").join("link_ui_hash");
        std::fs::create_dir_all(&pdf_dir).unwrap();
        let pdf_path = pdf_dir.join("original.pdf");
        write_two_page_pdf(&pdf_path);

        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let (item, _) = db
            .create_or_get_paper_by_hash("link_ui_hash", "Link UI Paper", None)
            .unwrap();
        let parsed = pdf::parser::parse(&pdf_path, false).unwrap();
        parsed.ingest(&db, item.id).unwrap();
        let reader = Reader::load(item, db.clone(), pdf_dir, false).unwrap();

        let mut cx = TestAppContext::single();
        let win = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.reader = Some(reader);
            d
        });

        // External URI link calls cx.open_url and clears hover_link.
        win.update(&mut cx, |d, _, cx| {
            d.hover_link = Some("打开链接：https://example.org/ref".into());
            d.activate_pdf_link(
                &pdf::LinkTarget::Uri("https://example.org/ref".into()),
                cx,
            );
            assert!(d.hover_link.is_none());
        })
        .unwrap();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example.org/ref")
        );

        // Internal Page link records history, jumps to page 2, and jump_back returns to page 1.
        win.update(&mut cx, |d, _, cx| {
            assert_eq!(d.reader.as_ref().unwrap().page, 0);
            d.activate_pdf_link(
                &pdf::LinkTarget::Page {
                    page: 2,
                    y: Some(0.35),
                },
                cx,
            );
            let r = d.reader.as_ref().unwrap();
            assert_eq!(r.page, 1);
            assert_eq!(r.jump_history.len(), 1);
            assert!(r.target.is_some());

            d.jump_back(cx);
            let r = d.reader.as_ref().unwrap();
            assert_eq!(r.page, 0);
            assert!(r.jump_history.is_empty());
        })
        .unwrap();
    }

    #[test]
    fn assistant_font_size_clamps_persists_and_restores_across_restart() {
        use super::*;
        use gpui::TestAppContext;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());

        let mut cx = TestAppContext::single();
        let win1 = cx.add_window(|window, cx| {
            Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx)
        });

        win1.update(&mut cx, |d, _, cx| {
            assert_eq!(d.assistant_font_size, DEFAULT_ASSISTANT_FONT_SIZE);
            d.set_assistant_font_size(4.0, cx);
            assert_eq!(d.assistant_font_size, MIN_ASSISTANT_FONT_SIZE);
            d.set_assistant_font_size(40.0, cx);
            assert_eq!(d.assistant_font_size, MAX_ASSISTANT_FONT_SIZE);
            d.set_assistant_font_size(16.0, cx);
            assert_eq!(d.assistant_font_size, 16.0);
        })
        .unwrap();

        let saved = db.get_all_settings().unwrap();
        assert_eq!(
            saved.get("assistant_font_size").map(String::as_str),
            Some("16")
        );

        // Fresh Desktop instance restores the saved font size from SQLite.
        let win2 = cx.add_window(|window, cx| {
            Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx)
        });
        win2.read_with(&cx, |d, _| {
            assert_eq!(d.assistant_font_size, 16.0);
        })
        .unwrap();
    }

    #[test]
    fn btw_threads_from_pdf_and_chat_stream_stop_persist_and_delete() {
        use super::*;
        use gpui::TestAppContext;
        use paperloom_core::db::UpsertProviderInput;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let pdf_dir = dir.join("papers").join("btw_ui_hash");
        std::fs::create_dir_all(&pdf_dir).unwrap();
        let pdf_path = pdf_dir.join("original.pdf");
        write_two_page_pdf(&pdf_path);

        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let (item, _) = db
            .create_or_get_paper_by_hash("btw_ui_hash", "BTW UI Paper", None)
            .unwrap();
        let parsed = pdf::parser::parse(&pdf_path, false).unwrap();
        parsed.ingest(&db, item.id).unwrap();
        let chat_msg = db
            .add_chat_message(item.id, "assistant", "Main assistant response content.")
            .unwrap();

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let server_thread = std::thread::spawn(move || {
            // 1. Streaming reply that completes normally
            let mut s1 = server.accept().unwrap().0;
            read_http_req(&s1);
            let c1 = r#"{"choices":[{"delta":{"content":"BTW "}}]}"#;
            let c2 = r#"{"choices":[{"delta":{"content":"answer"}}]}"#;
            write!(
                s1,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {c1}\r\n\r\ndata: {c2}\r\n\r\ndata: [DONE]\r\n\r\n"
            )
            .unwrap();
            s1.flush().unwrap();

            // 2. Partial stream interrupted by stop_btw
            let mut s2 = server.accept().unwrap().0;
            read_http_req(&s2);
            let p1 = r#"{"choices":[{"delta":{"content":"Halfway"}}]}"#;
            write!(
                s2,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {p1}\r\n\r\n"
            )
            .unwrap();
            s2.flush().unwrap();
            let _ = gate_rx.recv_timeout(Duration::from_secs(5));
            drop(s2);
        });

        db.save_provider_and_routes(
            UpsertProviderInput {
                id: None,
                name: "MockBtwSSE".into(),
                format: "openai".into(),
                base_url: format!("http://{addr}/v1"),
                api_key: "fixture".into(),
                enabled_models: r#"[{"id":"gpt-4o","vision":false,"disable_temp":true}]"#.into(),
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

        let reader = Reader::load(item.clone(), db.clone(), pdf_dir, false).unwrap();
        let mut cx = TestAppContext::single();
        let win = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.reader = Some(reader);
            d
        });

        // 1. Start BTW from PDF selection, verify persisted anchor & deduplication.
        let pdf_tid = win
            .update(&mut cx, |d, _, cx| {
                let r = d.reader.as_mut().unwrap();
                r.selection = Some(selection::SelectedText::single(
                    2,
                    false,
                    Rect {
                        x: 0.1,
                        y: 0.12,
                        w: 0.4,
                        h: 0.03,
                    },
                    "Page two destination.".into(),
                ));
                d.start_btw_from_pdf(cx);
                let r = d.reader.as_ref().unwrap();
                assert_eq!(r.btw_threads.len(), 1);
                let t = &r.btw_threads[0];
                assert_eq!(t.source, "pdf");
                assert_eq!(t.page, Some(2));
                assert_eq!(t.parsed_rects().len(), 1);
                let tid = t.id;

                // Duplicate selection on same page/side/quote reuses existing thread.
                d.reader.as_mut().unwrap().selection = Some(selection::SelectedText::single(
                    2,
                    false,
                    Rect {
                        x: 0.1,
                        y: 0.12,
                        w: 0.4,
                        h: 0.03,
                    },
                    "Page two destination.".into(),
                ));
                d.start_btw_from_pdf(cx);
                assert_eq!(d.reader.as_ref().unwrap().btw_threads.len(), 1);

                // locate_btw jumps to page 2 and pulses highlight.
                d.locate_btw(tid, cx);
                assert_eq!(d.reader.as_ref().unwrap().page, 1);
                assert_eq!(d.gesture.pulse_btw, Some(tid));
                tid
            })
            .unwrap();

        // 2. Start BTW from AI chat selection -> opens side drawer.
        let chat_tid = win
            .update(&mut cx, |d, _, cx| {
                d.start_btw_from_chat(
                    "response content".into(),
                    Some(chat_msg.id),
                    chat_msg.content.clone(),
                    false,
                    None,
                    cx,
                );
                let tid = d.assistant.active_btw.expect("drawer should open");
                assert_ne!(tid, pdf_tid);
                assert_eq!(d.reader.as_ref().unwrap().btw_threads.len(), 2);
                d.submit_btw(tid, "What does this mean?".into(), cx);
                assert!(d.assistant.btw_tasks.contains_key(&tid));
                tid
            })
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            cx.run_until_parked();
            let done = win
                .read_with(&cx, |d, _| !d.assistant.btw_tasks.contains_key(&chat_tid))
                .unwrap();
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        win.read_with(&cx, |d, _| {
            let t = d
                .reader
                .as_ref()
                .unwrap()
                .btw_threads
                .iter()
                .find(|t| t.id == chat_tid)
                .unwrap();
            let turns = t.turns();
            assert_eq!(turns.len(), 2);
            assert_eq!(turns[0].role, "user");
            assert_eq!(turns[1].role, "assistant");
            assert_eq!(turns[1].content, "BTW answer");
            assert!(!turns[1].stopped);
        })
        .unwrap();

        // 3. Mid-stream stop saves partial response with stopped: true.
        win.update(&mut cx, |d, _, cx| {
            d.submit_btw(pdf_tid, "Elaborate?".into(), cx);
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            cx.run_until_parked();
            let got = win
                .read_with(&cx, |d, _| {
                    d.assistant
                        .btw_streams
                        .get(&pdf_tid)
                        .is_some_and(|s| s == "Halfway")
                })
                .unwrap();
            if got {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        win.update(&mut cx, |d, _, cx| {
            d.stop_btw(pdf_tid);
            let t = d
                .reader
                .as_ref()
                .unwrap()
                .btw_threads
                .iter()
                .find(|t| t.id == pdf_tid)
                .unwrap();
            let turns = t.turns();
            assert_eq!(turns.len(), 2);
            assert_eq!(turns[1].content, "Halfway");
            assert!(turns[1].stopped);

            // Clear messages and delete thread.
            d.clear_btw_messages(pdf_tid, cx).unwrap();
            assert!(
                d.db.get_btw_thread(pdf_tid)
                    .unwrap()
                    .unwrap()
                    .turns()
                    .is_empty()
            );
            d.delete_btw_thread(chat_tid, cx).unwrap();
            assert!(d.assistant.active_btw.is_none());
            assert_eq!(d.reader.as_ref().unwrap().btw_threads.len(), 1);
        })
        .unwrap();
        let _ = gate_tx.send(());
        server_thread.join().unwrap();
    }
}
