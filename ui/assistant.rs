use super::*;
use paperloom_core::db::AddCorpusInput;
use serde_json::json;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::LazyLock;
#[derive(Clone, Copy)]
enum Lookup {
    Fast,
    Quick,
    Ai,
    Explain,
}
struct VisionLimit {
    tx: async_channel::Sender<()>,
    rx: async_channel::Receiver<()>,
}
struct VisionPermit(&'static VisionLimit);
impl Drop for VisionPermit {
    fn drop(&mut self) {
        let _ = self.0.tx.try_send(());
    }
}
static VISION: LazyLock<VisionLimit> = LazyLock::new(|| {
    let (tx, rx) = async_channel::bounded(3);
    for _ in 0..3 {
        let _ = tx.try_send(());
    }
    VisionLimit { tx, rx }
});
async fn acquire_vision() -> Result<VisionPermit, String> {
    VISION.rx.recv().await.map_err(err)?;
    Ok(VisionPermit(&VISION))
}
struct ReadingTask {
    map: bool,
    received: usize,
    _task: Task<()>,
}

pub(crate) struct FigureTask {
    pub(crate) caption: bool,
    pub(crate) _task: Task<()>,
}

pub(crate) fn assist_group_id(kind: &str, paper_id: i64, sub_id: u64) -> u64 {
    let key = format!("assistant:{kind}:{paper_id}:{sub_id}");
    xxhash_rust::xxh64::xxh64(key.as_bytes(), 0x517c_c1b7_2722_0a95)
}

pub(crate) fn fig_group_id(paper_id: i64, fig_id: &str, kind: &str, sub_id: u64) -> u64 {
    let key = format!("assistant:fig:{paper_id}:{fig_id}:{kind}:{sub_id}");
    xxhash_rust::xxh64::xxh64(key.as_bytes(), 0x517c_c1b7_2722_0a95)
}

fn clear_pdf_selection(cx: &Context<Desktop>) -> Option<Rc<dyn Fn(&mut Window, &mut App)>> {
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
}

#[derive(Default)]
pub(super) struct Assistant {
    streaming: HashMap<i64, String>,
    chat_scroll: ScrollHandle,
    pub(crate) figure_scroll: ScrollHandle,
    pub(crate) figure_thumbs_scroll: UniformListScrollHandle,
    pub(super) lookup_stream: Option<(i64, usize, String, String)>,
    pub(super) figure_streams: HashMap<(i64, String), String>,
    pub(crate) btw_tasks: HashMap<i64, Task<()>>,
    pub(crate) btw_streams: HashMap<i64, String>,
    pub(crate) active_btw: Option<i64>,
    pub(crate) btw_scroll: ScrollHandle,
    summarizing: HashMap<i64, ReadingTask>,
    summary_hidden: bool,
    cancel: HashMap<i64, Task<()>>,
    pub(super) translated: Option<(i64, usize, String, String)>,
    pub(super) align_hint: Option<(i64, usize, bool, String, String)>,
    pub(super) align_task: Option<Task<()>>,
    pub(crate) figures: HashMap<(i64, String), FigureTask>,
    pub(super) lookup: Option<Task<()>>,
    pending: HashSet<usize>,
    pub(crate) thumbs: HashMap<usize, Arc<RenderImage>>,
    pub(crate) failed: HashSet<usize>,
    pub(super) active: Option<usize>,
}
impl Desktop {
    pub(super) fn has_active_ai(&self) -> bool {
        self.assistant.lookup.is_some()
            || !self.assistant.summarizing.is_empty()
            || !self.assistant.figures.is_empty()
            || !self.assistant.cancel.is_empty()
            || !self.assistant.btw_tasks.is_empty()
    }
    pub(super) fn cancel_lookup(&mut self) {
        self.assistant.lookup = None;
        self.assistant.lookup_stream = None;
        self.assistant.align_task = None;
    }
    pub(super) fn refresh_selection_links(&mut self, fetch_remote: bool, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else {
            return;
        };
        let paper_id = r.item.id;
        let Some(selected) = r.selection.as_mut() else {
            self.assistant.align_task = None;
            return;
        };
        let page_no = selected.page as u32;
        let Some(page) = r.doc.pages.get(page_no.saturating_sub(1) as usize) else {
            selected.linked_rects.clear();
            return;
        };
        let placed = r.overlays.page(page_no);
        if placed.is_empty() {
            selected.linked_rects.clear();
            return;
        }
        let sel_text = selected.content.text.clone();
        let sel_translated = selected.translated;
        let sel_page = selected.page;
        let hint: Option<String> = self
            .assistant
            .translated
            .as_ref()
            .filter(|v| v.0 == paper_id && v.1 == sel_page && v.2 == sel_text)
            .map(|v| v.3.clone())
            .or_else(|| {
                self.assistant
                    .align_hint
                    .as_ref()
                    .filter(|v| {
                        v.0 == paper_id
                            && v.1 == sel_page
                            && v.2 == sel_translated
                            && v.3 == sel_text
                    })
                    .map(|v| v.4.clone())
            })
            .or_else(|| translate::client::cached_align_hint(&self.db, &sel_text, sel_translated));
        let glossary = self.db.glossary().ok();
        let block_refs: Vec<(&Delta, &paperloom_core::translate::layout::Layout)> =
            placed.iter().map(|b| (&b.source, &b.layout)).collect();
        let res = translate::align::linked_selection_rects(
            page,
            &block_refs,
            sel_translated,
            &selected.content.rects,
            &sel_text,
            glossary.as_deref(),
            hint.as_deref(),
        );
        selected.linked_rects = res.rects;

        let should_fetch = fetch_remote
            && !res.refined
            && hint.is_none()
            && !cfg!(test)
            && !sel_text.trim().is_empty()
            && !sel_text.contains('\n')
            && sel_text.chars().count() <= 80;
        if should_fetch {
            let db = self.db.clone();
            let text_q = sel_text.clone();
            let bg = cx.background_executor().spawn(async move {
                translate::client::align_hint(&db, &text_q, sel_translated).await
            });
            let task = cx.spawn(async move |view, cx| {
                if let Ok(found) = bg.await
                    && !found.trim().is_empty()
                {
                    let _ = view.update(cx, |this, cx| {
                        this.assistant.align_task = None;
                        let still_same = this.reader.as_ref().is_some_and(|r| {
                            r.item.id == paper_id
                                && r.selection.as_ref().is_some_and(|s| {
                                    s.page == sel_page
                                        && s.translated == sel_translated
                                        && s.content.text == sel_text
                                })
                        });
                        if still_same {
                            this.assistant.align_hint =
                                Some((paper_id, sel_page, sel_translated, sel_text, found));
                            this.refresh_selection_links(false, cx);
                            cx.notify();
                        }
                    });
                }
            });
            self.assistant.align_task = Some(task);
        }
    }
    pub(super) fn stop_figure_task(&mut self, key: &(i64, String)) {
        let task = self.assistant.figures.remove(key);
        let partial = self.assistant.figure_streams.remove(key).unwrap_or_default();
        if task.as_ref().is_some_and(|t| t.caption) {
            self.status = "已停止译图注".into();
            return;
        }
        if task.is_some() && !partial.trim().is_empty() {
            let stopped_turn = json!({
                "role": "assistant",
                "content": partial,
                "stopped": true
            });
            let mut updated_chat = None;
            if let Some(r) = self.reader.as_mut().filter(|r| r.item.id == key.0)
                && let Some(fig) = r.figures.iter_mut().find(|f| f.id == key.1)
            {
                fig.ai_chat.push(stopped_turn.clone());
                fig.ai_analysis = partial.clone();
                updated_chat = Some(fig.ai_chat.clone());
            } else if let Ok(Some(meta)) = self.db.metadata(key.0)
                && let Some(mut fig) = pdf::Figure::from_metadata(&meta.figures_json)
                    .into_iter()
                    .find(|f| f.id == key.1)
            {
                fig.ai_chat.push(stopped_turn);
                updated_chat = Some(fig.ai_chat);
            }
            if let Some(turns) = updated_chat
                && let Err(e) =
                    self.db
                        .update_figure(key.0, &key.1, Some(&json!(turns).to_string()), None)
            {
                self.status = e;
                return;
            }
        }
        self.status = "图表任务已停止".into();
    }
    pub(super) fn translate_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.reader.as_ref().and_then(|r| r.selection.as_ref()) {
            self.start_lookup(s.content.text.clone(), s.page, Lookup::Fast, false, cx);
        }
    }
    pub(super) fn start_append_lookup(
        &mut self,
        text: String,
        page: usize,
        ai: bool,
        cx: &mut Context<Self>,
    ) {
        self.start_lookup(
            text,
            page,
            if ai { Lookup::Ai } else { Lookup::Fast },
            self.gesture.append,
            cx,
        );
    }
    fn start_lookup(
        &mut self,
        text: String,
        page: usize,
        mode: Lookup,
        open_chat: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.reader.as_ref().map(|r| r.item.id) else {
            return;
        };
        self.cancel_lookup();
        let db = self.db.clone();
        if open_chat {
            self.panel = Panel::Chat;
            self.right = true;
        }
        let live_stream = matches!(mode, Lookup::Ai | Lookup::Explain);
        if live_stream {
            self.assistant.lookup_stream = Some((id, page, text.clone(), String::new()));
        }
        self.status = "正在翻译选段…".into();
        let start = std::time::Instant::now();
        let (stream_tx, stream_rx) = async_channel::unbounded::<String>();
        let task = cx.background_executor().spawn(async move {
            let result = match mode {
                Lookup::Fast if text.is_ascii() && text.split_whitespace().count() == 1 => {
                    let v = translate::client::lookup(&db, &text).await?;
                    ["phonetic", "academicMeaning", "generalMeaning"]
                        .iter()
                        .filter_map(|k| v[*k].as_str().filter(|s| !s.is_empty()))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
                Lookup::Fast | Lookup::Quick => translate::client::selection(&db, &text).await?.0,
                Lookup::Ai | Lookup::Explain => match Config::route(&db, "route_selection_trans") {
                    Ok(config) => {
                        let mut prompt = if matches!(mode, Lookup::Explain) {
                            "请用中文解释以下学术术语的定义、学科语境和例句。".to_owned()
                        } else if translate::client::is_mostly_cjk(&text) {
                            "请将下面的中文学术表达翻译为地道英文学术语句，只输出译文。".to_owned()
                        } else {
                            "请将下面的学术段落翻译成中文，只输出译文。".to_owned()
                        };
                        prompt.push_str(&db.glossary()?.hints(&text));
                        let tx = stream_tx.clone();
                        config
                            .stream(&prompt, &text, move |part| {
                                let _ = tx.try_send(part.to_owned());
                            })
                            .await?
                    }
                    Err(e) => return Err(e),
                },
            };
            Ok((id, page, text, result))
        });
        let handle = cx.spawn(async move |view, cx| {
            while let Ok(part) = stream_rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    if let Some((sid, spage, _, partial)) = &mut this.assistant.lookup_stream
                        && *sid == id
                        && *spage == page
                    {
                        partial.push_str(&part);
                    }
                    cx.notify();
                });
            }
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.assistant.lookup = None;
                this.assistant.lookup_stream = None;
                match result {
                    Ok(v) => {
                        this.assistant.translated = Some(v);
                        this.refresh_selection_links(false, cx);
                        this.status = format!("选段翻译完成 · {} ms", start.elapsed().as_millis());
                    }
                    Err(e) => this.toast(e, cx),
                }
                cx.notify();
            });
        });
        self.assistant.lookup = Some(handle);
        cx.notify();
    }
    pub(super) fn ask(&mut self, question: String, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let id = r.item.id;
        if question.trim().is_empty() || self.assistant.streaming.contains_key(&id) {
            return;
        }
        let db = self.db.clone();
        let config = match Config::route(&db, "route_ai_chat") {
            Ok(c) => c,
            Err(e) => {
                self.toast(e, cx);
                self.open_providers_modal(cx);
                return;
            }
        };
        let cur_page = (r.page + 1) as i64;
        let context = r
            .chat
            .iter()
            .map(|m| format!("{}: {}", m.role, m.content))
            .collect::<Vec<_>>()
            .join("\n");
        match db.add_chat_message(id, "user", &question) {
            Ok(m) => r.chat.push(m),
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        }
        self.forms
            .question
            .update(cx, |entry, cx| entry.set(String::new(), cx));
        self.status = "正在回答…".into();
        self.assistant.streaming.insert(id, String::new());
        self.assistant.chat_scroll.scroll_to_bottom();
        cx.notify();
        let (tx, rx) = async_channel::unbounded();
        let task = cx.background_executor().spawn(async move {
            let text = db.build_full_paper_context(id, Some(cur_page))?;
            let prompt = format!("{text}\n对话记录：{context}\n问题：{question}");
            let answer = config
                .stream(
                    "请用中文依据论文回答，使用 [Page N] 标注引文。",
                    &prompt,
                    |s| {
                        let _ = tx.try_send(s.to_string());
                    },
                )
                .await?;
            db.add_chat_message(id, "assistant", &answer)
        });
        let handle = cx.spawn(async move |view, cx| {
            while let Ok(part) = rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    if let Some(t) = this.assistant.streaming.get_mut(&id) {
                        t.push_str(&part);
                        let scroll = &this.assistant.chat_scroll;
                        if f32::from(scroll.max_offset().y + scroll.offset().y) < 48. {
                            scroll.scroll_to_bottom();
                        }
                    }
                    cx.notify();
                });
            }
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.assistant.cancel.remove(&id);
                this.assistant.streaming.remove(&id);
                match result {
                    Ok(m) => {
                        this.status = "回答已保存".into();
                        if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id) {
                            r.chat.push(m);
                        }
                    }
                    Err(e) => this.toast(e, cx),
                }
                cx.notify();
            });
        });
        self.assistant.cancel.insert(id, handle);
    }
    pub(super) fn assistant_font_controls(
        &self,
        id_prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let dark = self.dark;
        let pal = theme::Palette::of(dark);
        let sz = self.assistant_font_size;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(pal.muted))
                    .child("字号"),
            )
            .child(
                theme::ubtn_id(
                    cx,
                    dark,
                    (id_prefix, 1usize),
                    theme::Btn::Outline,
                    "−",
                    |this, _, _, cx| {
                        this.set_assistant_font_size(this.assistant_font_size - 1., cx);
                    },
                )
                .h(px(22.))
                .px(px(6.))
                .py_0()
                .text_size(px(12.)),
            )
            .child(
                theme::ubtn_id(
                    cx,
                    dark,
                    (id_prefix, 2usize),
                    theme::Btn::Ghost,
                    format!("{sz:.0}"),
                    |this, _, _, cx| {
                        this.set_assistant_font_size(DEFAULT_ASSISTANT_FONT_SIZE, cx);
                    },
                )
                .h(px(22.))
                .px(px(5.))
                .py_0()
                .text_size(px(11.)),
            )
            .child(
                theme::ubtn_id(
                    cx,
                    dark,
                    (id_prefix, 3usize),
                    theme::Btn::Outline,
                    "+",
                    |this, _, _, cx| {
                        this.set_assistant_font_size(this.assistant_font_size + 1., cx);
                    },
                )
                .h(px(22.))
                .px(px(6.))
                .py_0()
                .text_size(px(12.)),
            )
    }

    pub(super) fn chat_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        use theme::{Btn, Palette, input_box, section_card, ubtn, ubtn_id};
        let dark = self.dark;
        let pal = Palette::of(dark);
        let scale_factor = self.scale_factor;
        let font_size = self.assistant_font_size;
        let ro_sel = &self.ro_selection;
        let host_focus = &self.focus;
        let clear_pdf = clear_pdf_selection(cx);
        let r = self.reader.as_ref().unwrap();
        let id = r.item.id;
        let cur_page = r.page + 1;
        let mut list = div()
            .id("chat")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        list = list.child(self.summary_panel(cx));
        if let Some((_, page, source, partial)) = self
            .assistant
            .lookup_stream
            .as_ref()
            .filter(|(paper_id, _, _, _)| *paper_id == id)
        {
            list = list.child(
                section_card(dark)
                    .mb_2()
                    .border_color(rgb(pal.accent_border))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.accent_text))
                            .truncate()
                            .child(format!("P.{page} · 正在生成 · {source}")),
                    )
                    .child(if partial.is_empty() {
                        div()
                            .text_size(px(font_size))
                            .text_color(rgb(pal.muted))
                            .child("等待模型首段输出…")
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(font_size))
                            .child(markdown::selectable_message_sized(
                                ("lookup-stream-sel", id as usize),
                                assist_group_id("lookup_stream", id, *page as u64),
                                partial,
                                dark,
                                scale_factor,
                                font_size,
                                ro_sel.clone(),
                                host_focus.clone(),
                                clear_pdf.clone(),
                                cx,
                            ))
                            .into_any_element()
                    }),
            );
        }
        if self.assistant.lookup.is_some() {
            list = list.child(div().mb_2().child(ubtn(
                cx,
                dark,
                Btn::Danger,
                "停止生成选段结果",
                |this, _, _, cx| {
                    this.cancel_lookup();
                    this.status = "选段翻译已停止".into();
                    cx.notify();
                },
            )));
        } else if let Some((_, page, text, zh)) =
            self.assistant.translated.clone().filter(|v| v.0 == id)
        {
            let mut actions = div().flex().flex_wrap().gap_1();
            let is_ocr = matches!(text.as_str(), "公式识别" | "图表解读" | "图文翻译");
            let has_math = is_ocr || markdown::has_latex(&zh);
            if has_math {
                let latex = markdown::extract_latex(&zh);
                actions = actions.child(ubtn_id(
                    cx,
                    dark,
                    "lookup-copy-latex",
                    Btn::Soft,
                    "复制 LaTeX",
                    move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(latex.clone()));
                        this.toast("已复制原始 LaTeX 公式", cx);
                    },
                ));
            }
            if !is_ocr {
                for (mi, (label, mode)) in [
                    ("极速", Lookup::Quick),
                    ("AI 精翻", Lookup::Ai),
                    ("学科精讲", Lookup::Explain),
                ]
                .into_iter()
                .enumerate()
                {
                    let original = text.clone();
                    actions = actions.child(ubtn_id(
                        cx,
                        dark,
                        ("lmode", mi),
                        Btn::Outline,
                        label,
                        move |this, _, _, cx| {
                            this.start_lookup(original.clone(), page, mode, true, cx);
                        },
                    ));
                }
                let edit_src = text.clone();
                actions = actions
                    .child(ubtn_id(
                        cx,
                        dark,
                        "lookup-edit",
                        Btn::Outline,
                        "改原文",
                        move |this, _, window, cx| {
                            this.forms
                                .question
                                .update(cx, |f, cx| f.set(edit_src.clone(), cx));
                            window.focus(&this.forms.question.focus_handle(cx), cx);
                            this.toast("在下方输入框修改后点「重译」", cx);
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "lookup-rerun",
                        Btn::Outline,
                        "重译",
                        move |this, _, _, cx| {
                            let edited = this.forms.question.read(cx).content.trim().to_owned();
                            if !edited.is_empty() {
                                this.start_lookup(edited, page, Lookup::Quick, true, cx);
                            }
                        },
                    ));
                let spoken = text.clone();
                actions = actions.child(ubtn_id(
                    cx,
                    dark,
                    "lookup-say",
                    Btn::Outline,
                    "朗读",
                    move |this, _, _, cx| {
                        let source = spoken.clone();
                        this.background(
                            "朗读",
                            move || pdf::renderer::speak(&source).map(|_| "朗读中".into()),
                            cx,
                        );
                    },
                ));
            }
            let copied = zh.clone();
            let note = format!("- [P.{page}](pl://jump?page={page}) {text}\n  - {zh}");
            let corpus_src = text.clone();
            let corpus_zh = zh.clone();
            actions = actions
                .child(ubtn_id(
                    cx,
                    dark,
                    "lookup-copy",
                    Btn::Outline,
                    "复制",
                    move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        this.toast("已复制结果", cx);
                    },
                ))
                .child(ubtn_id(
                    cx,
                    dark,
                    "lookup-note",
                    Btn::Outline,
                    "摘录",
                    move |this, _, _, cx| {
                        if this.flush_edit(cx)
                            && let Some(r) = &this.reader
                        {
                            match this.db.append_note(r.item.id, &note) {
                                Ok(saved) => {
                                    this.reader.as_mut().unwrap().note = saved.content;
                                    this.toast("已摘录到笔记", cx);
                                }
                                Err(e) => this.toast(e, cx),
                            }
                            cx.notify();
                        }
                    },
                ))
                .child(ubtn_id(
                    cx,
                    dark,
                    "lookup-corpus",
                    Btn::Outline,
                    "收藏语料",
                    move |this, _, _, cx| {
                        let input = AddCorpusInput {
                            kind: if corpus_src.split_whitespace().count() == 1 {
                                "word"
                            } else {
                                "sentence"
                            }
                            .into(),
                            source_text: corpus_src.clone(),
                            translation: corpus_zh.clone(),
                            context_sentence: String::new(),
                            phonetic: String::new(),
                            paper_id: Some(id),
                            page: Some(page as i64),
                        };
                        match this.db.add_corpus_entry(input) {
                            Ok(_) => this.toast("已收藏到语料库", cx),
                            Err(e) => this.toast(e, cx),
                        }
                        cx.notify();
                    },
                ));
            let hints = self
                .db
                .glossary()
                .map(|g| g.hints(&text))
                .unwrap_or_default();
            list = list.child(
                section_card(dark)
                    .mb_2()
                    .border_color(rgb(pal.accent_border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(11.5))
                                    .text_color(rgb(pal.accent_text))
                                    .truncate()
                                    .child(format!("P.{page} · {text}")),
                            )
                            .child(ubtn_id(
                                cx,
                                dark,
                                "lookup-clear",
                                Btn::Ghost,
                                "✕",
                                |this, _, _, cx| {
                                    this.assistant.translated = None;
                                    cx.notify();
                                },
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(font_size))
                            .child(markdown::selectable_message_sized(
                                ("lookup-trans-sel", id as usize),
                                assist_group_id("lookup_trans", id, page as u64),
                                &zh,
                                dark,
                                scale_factor,
                                font_size,
                                ro_sel.clone(),
                                host_focus.clone(),
                                clear_pdf.clone(),
                                cx,
                            )),
                    )
                    .when(has_math, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(pal.muted))
                                .child("块级公式已高精度排版 · 点「复制 LaTeX」获取完整源码"),
                        )
                    })
                    .when(!hints.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.accent_text))
                                .child(format!("命中术语{hints}")),
                        )
                    })
                    .child(actions),
            );
        }
        if !r.chat.is_empty() && !self.assistant.streaming.contains_key(&id) {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.muted))
                            .child(format!("全文问答（{} 条记录）", r.chat.len())),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "chat-clear",
                        Btn::Ghost,
                        "清空对话",
                        move |this, _, _, cx| {
                            if rfd::MessageDialog::new()
                                .set_title("清空对话")
                                .set_description(
                                    "确定清空这篇文献的所有问答记录？已摘录的笔记会保留。",
                                )
                                .set_buttons(rfd::MessageButtons::YesNo)
                                .show()
                                != rfd::MessageDialogResult::Yes
                            {
                                return;
                            }
                            if let Err(e) = this.db.clear_chat_messages(id) {
                                this.toast(e, cx);
                                return;
                            }
                            if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id) {
                                r.chat.clear();
                            }
                            this.toast("已清空本文问答记录", cx);
                            cx.notify();
                        },
                    )),
            );
        }
        for m in &r.chat {
            let is_user = m.role == "user";
            let has_math = !is_user && markdown::has_latex(&m.content);
            let mut card = div()
                .id(("chat-msg", m.id as usize))
                .my_1p5()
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
                        .text_color(rgb(if is_user { pal.accent_text } else { pal.muted }))
                        .child(if is_user { "你" } else { "AI 助手" }),
                )
                .child(
                    div()
                        .text_size(px(font_size))
                        .child(markdown::selectable_message_sized(
                            ("chat-msg-sel", m.id as usize),
                            assist_group_id("chat_msg", id, m.id as u64),
                            &m.content,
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
                let pages = extract_cited_pages(&m.content);
                let first_page = pages.iter().next().copied().unwrap_or(cur_page);
                let mut footer = div().flex().flex_wrap().items_center().gap_1().pt_1();
                for no in pages {
                    footer = footer.child(ubtn_id(
                        cx,
                        dark,
                        ("cjump", (m.id as usize) * 1000 + no),
                        Btn::Soft,
                        format!("P.{no}"),
                        move |this, _, _, cx| {
                            if let Some(r) = &mut this.reader {
                                r.jump(no);
                            }
                            cx.notify();
                        },
                    ));
                }
                if has_math {
                    let latex = markdown::extract_latex(&m.content);
                    footer = footer.child(ubtn_id(
                        cx,
                        dark,
                        ("clatex", m.id as usize),
                        Btn::Soft,
                        "复制 LaTeX",
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(latex.clone()));
                            this.toast("已复制原始 LaTeX 公式", cx);
                        },
                    ));
                }
                let answer = m.content.clone();
                footer = footer.child(ubtn_id(
                    cx,
                    dark,
                    ("copy-answer", m.id as usize),
                    Btn::Outline,
                    "复制回答",
                    move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(answer.clone()));
                        this.toast("已复制回答", cx);
                        cx.notify();
                    },
                ));
                let quote = m.content.clone();
                footer = footer.child(ubtn_id(
                    cx,
                    dark,
                    ("cnote", m.id as usize),
                    Btn::Outline,
                    "摘录笔记",
                    move |this, _, _, cx| {
                        if this.flush_edit(cx)
                            && let Some(r) = &this.reader
                        {
                            let md = format!(
                                "{}\n\n## [P.{first_page} 问答摘录](pl://jump?page={first_page})\n{}",
                                r.note.trim_end(),
                                quote
                            );
                            this.write_note(md.trim(), cx);
                            this.toast("已摘录问答到笔记", cx);
                        }
                    },
                ));
                card = card.child(footer);
            }
            let msg_btws: Vec<_> = r
                .btw_threads
                .iter()
                .filter(|t| t.source == "chat" && t.chat_msg_id == Some(m.id))
                .collect();
            if !msg_btws.is_empty() {
                let mut btw_row = div().flex().flex_wrap().items_center().gap_1().pt_0p5();
                for bt in msg_btws {
                    let btid = bt.id;
                    let brunning = self.assistant.btw_tasks.contains_key(&btid);
                    let bturns = bt.turns().len();
                    let active = self.assistant.active_btw == Some(btid);
                    let preview = btw_window::preview_quote(&bt.quote, 12);
                    let lbl = if brunning {
                        format!("⏳ BTW · {preview}")
                    } else if bturns > 0 {
                        format!("💬 BTW({bturns}) · {preview}")
                    } else {
                        format!("💬 BTW · {preview}")
                    };
                    btw_row = btw_row.child(
                        ubtn_id(
                            cx,
                            dark,
                            ("chat-btw", btid as usize),
                            if active { Btn::Primary } else { Btn::Soft },
                            lbl,
                            move |this, _, window, cx| {
                                this.assistant.active_btw = Some(btid);
                                this.assistant.btw_scroll.scroll_to_bottom();
                                window.focus(&this.forms.btw_input.focus_handle(cx), cx);
                                cx.notify();
                            },
                        )
                        .h(px(21.))
                        .px_1p5()
                        .py_0()
                        .text_size(px(10.5)),
                    );
                }
                card = card.child(btw_row);
            }
            list = list.child(card);
        }
        let btw_total = r.btw_threads.len();
        let last_btw_id = r.btw_threads.last().map(|t| t.id);
        let top_bar = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_1()
            .pb_1()
            .border_b_1()
            .border_color(rgb(pal.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.muted))
                            .truncate()
                            .child("AI 速读与问答"),
                    )
                    .when(btw_total > 0, |d| {
                        let open = self.assistant.active_btw.is_some();
                        d.child(
                            ubtn_id(
                                cx,
                                dark,
                                "chat-btw-toggle",
                                if open { Btn::Primary } else { Btn::Soft },
                                format!("💬 BTW({btw_total})"),
                                move |this, _, window, cx| {
                                    if this.assistant.active_btw.is_some() {
                                        this.assistant.active_btw = None;
                                    } else if let Some(tid) = last_btw_id {
                                        this.assistant.active_btw = Some(tid);
                                        this.assistant.btw_scroll.scroll_to_bottom();
                                        window.focus(&this.forms.btw_input.focus_handle(cx), cx);
                                    }
                                    cx.notify();
                                },
                            )
                            .h(px(20.))
                            .px_1p5()
                            .py_0()
                            .text_size(px(10.5)),
                        )
                    }),
            )
            .child(self.assistant_font_controls("chat-fs", cx));
        let mut pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(top_bar);
        if let Some(s) = self.assistant.streaming.get(&id) {
            list = list.child(
                div()
                    .p_2p5()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(pal.accent_border))
                    .bg(rgb(pal.subtle))
                    .text_size(px(font_size))
                    .child(if s.is_empty() {
                        div()
                            .text_color(rgb(pal.muted))
                            .child("正在阅读相关段落，等待模型回复…")
                            .into_any_element()
                    } else {
                        markdown::selectable_message_sized(
                            ("chat-stream-sel", id as usize),
                            assist_group_id("chat_stream", id, 0),
                            s,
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
            let chat_box = scrollbar::vscroll_box(
                "chat-scroll",
                &self.assistant.chat_scroll,
                dark,
                false,
                list,
            )
            .flex_1()
            .min_h_0();
            pane = pane.child(chat_box).child(ubtn(
                cx,
                dark,
                Btn::Danger,
                "停止生成",
                move |this, _, _, cx| {
                    this.assistant.cancel.remove(&id);
                    this.assistant.streaming.remove(&id);
                    this.status = "已停止问答".into();
                    cx.notify();
                },
            ));
        } else {
            let chat_box = scrollbar::vscroll_box(
                "chat-scroll",
                &self.assistant.chat_scroll,
                dark,
                false,
                list,
            )
            .flex_1()
            .min_h_0();
            let mut quick = div().flex().flex_wrap().gap_1();
            for (qi, (label, q)) in [
                ("对比差异", "与其他工作相比，本文的主要差异是什么？"),
                ("核心方法", "如何理解论文的核心方法？"),
                ("主要创新", "主要创新是什么？"),
                ("实验结果", "主要实验结果如何？"),
                ("局限展望", "有哪些局限？"),
                ("复现要点", "如何复现？"),
            ]
            .into_iter()
            .enumerate()
            {
                quick = quick.child(ubtn_id(
                    cx,
                    dark,
                    ("qask", qi),
                    Btn::Outline,
                    label,
                    move |this, _, _, cx| this.ask(q.into(), cx),
                ));
            }
            pane = pane.child(chat_box).child(quick).child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input_box(dark, &self.forms.question)),
                    )
                    .child(ubtn(cx, dark, Btn::Primary, "发送", |this, _, _, cx| {
                        this.ask(this.forms.question.read(cx).content.to_string(), cx)
                    })),
            );
        }
        pane.into_any_element()
    }
    pub(super) fn analyze(&mut self, fig: pdf::Figure, caption: bool, cx: &mut Context<Self>) {
        self.submit_figure(fig, caption, String::new(), cx);
    }
    pub(super) fn submit_figure(
        &mut self,
        fig: pdf::Figure,
        caption: bool,
        question: String,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &self.reader else { return };
        let id = r.item.id;
        let dir = r.dir.clone();
        let db = self.db.clone();
        let key = (id, fig.id.clone());
        if self.assistant.figures.contains_key(&key) {
            return;
        }
        let route = if caption {
            "route_selection_trans"
        } else {
            "route_vision_ocr"
        };
        if caption && fig.caption.trim().is_empty() {
            self.toast("该图表未检测到英文图注", cx);
            return;
        }
        let cfg = match Config::route(&db, route).or_else(|_| Config::route(&db, "route_ai_chat")) {
            Ok(c) => c,
            Err(e) => {
                self.toast(e, cx);
                self.open_providers_modal(cx);
                return;
            }
        };

        let effective_question = if question.trim().is_empty() {
            "解释图表的物理量、关键发现与结论。".to_string()
        } else {
            question
        };
        let history = fig.ai_chat.clone();
        if !caption {
            let mut updated_chat = fig.ai_chat.clone();
            if updated_chat.is_empty() && !fig.ai_analysis.trim().is_empty() {
                updated_chat.push(json!({"role": "assistant", "content": fig.ai_analysis}));
            }
            updated_chat.push(json!({"role": "user", "content": effective_question}));
            if let Err(e) = db.update_figure(id, &fig.id, Some(&json!(updated_chat).to_string()), None) {
                self.toast(e, cx);
                return;
            }
            if let Some(r) = self.reader.as_mut().filter(|r| r.item.id == id)
                && let Some(rf) = r.figures.iter_mut().find(|f| f.id == fig.id)
            {
                rf.ai_chat = updated_chat;
                if fig.ai_chat.is_empty() && fig.ai_analysis.trim().is_empty() {
                    rf.ai_analysis.clear();
                }
            }
            self.assistant.figure_scroll.scroll_to_bottom();
        }
        self.assistant.figure_streams.insert(key.clone(), String::new());
        cx.notify();
        let (send, receive) = async_channel::unbounded();
        let fig_for_bg = fig.clone();
        let q_for_bg = effective_question.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = acquire_vision().await?;
            if caption {
                let zh = cfg
                    .stream(
                        "翻译学术图注为简体中文。",
                        &fig_for_bg.caption,
                        |part| {
                            let _ = send.try_send(part.to_owned());
                        },
                    )
                    .await?;
                db.update_figure(id, &fig_for_bg.id, None, Some(&zh))?;
                Ok::<_, String>((Some(zh), None))
            } else {
                let crop = pdf::vision_image(&dir, fig_for_bg.page, fig_for_bg.bbox)?;
                let prompt = format!(
                    "图注 {}\n对话 {}\n追问 {q_for_bg}",
                    fig_for_bg.caption,
                    json!(history)
                );
                let answer = cfg
                    .stream_media(
                        "请依据科研图表用中文作答。",
                        &prompt,
                        Some(&crop),
                        |part| {
                            let _ = send.try_send(part.to_owned());
                        },
                    )
                    .await?;
                Ok((None, Some(answer)))
            }
        });
        let key_cb = key.clone();
        let handle = cx.spawn(async move |view, cx| {
            while let Ok(part) = receive.recv().await {
                let _ = view.update(cx, |this, cx| {
                    if let Some(stream) = this.assistant.figure_streams.get_mut(&key_cb) {
                        stream.push_str(&part);
                        if !caption {
                            let scroll = &this.assistant.figure_scroll;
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
                if this.assistant.figures.remove(&key_cb).is_none() {
                    return;
                }
                this.assistant.figure_streams.remove(&key_cb);
                match result {
                    Ok((caption_zh, answer_opt)) => {
                        if let Some(zh) = caption_zh
                            && let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id)
                            && let Some(rf) = r.figures.iter_mut().find(|f| f.id == key_cb.1)
                        {
                            rf.caption_zh = zh;
                        }
                        if let Some(answer) = answer_opt {
                            let assistant_turn = json!({"role": "assistant", "content": answer});
                            let mut latest_turns = if let Some(r) =
                                this.reader.as_mut().filter(|r| r.item.id == id)
                                && let Some(rf) = r.figures.iter_mut().find(|f| f.id == key_cb.1)
                            {
                                rf.ai_chat.push(assistant_turn.clone());
                                rf.ai_analysis = answer.clone();
                                Some(rf.ai_chat.clone())
                            } else if let Ok(Some(meta)) = this.db.metadata(id)
                                && let Some(mut df) =
                                    pdf::Figure::from_metadata(&meta.figures_json)
                                        .into_iter()
                                        .find(|f| f.id == key_cb.1)
                            {
                                df.ai_chat.push(assistant_turn);
                                Some(df.ai_chat)
                            } else {
                                None
                            };
                            if let Some(turns) = latest_turns.take()
                                && let Err(e) = this.db.update_figure(
                                    id,
                                    &key_cb.1,
                                    Some(&json!(turns).to_string()),
                                    None,
                                )
                            {
                                this.status = e;
                                cx.notify();
                                return;
                            }
                        }
                        this.status = "图表结果已保存".into();
                    }
                    Err(e) => this.status = e,
                }
                cx.notify();
            });
        });
        self.assistant.figures.insert(
            key,
            FigureTask {
                caption,
                _task: handle,
            },
        );
    }
    pub(super) fn release_previews(&mut self, cx: &mut App) {
        self.assistant.active = None;
        self.assistant.pending.clear();
        self.assistant.failed.clear();
        for (_, image) in self.assistant.thumbs.drain() {
            cx.drop_image(image, None);
        }
    }
    pub(super) fn figure_index(&self, fid: &str) -> Option<usize> {
        self.reader
            .as_ref()?
            .figures
            .iter()
            .position(|f| f.id == fid)
    }
    pub(super) fn figure_preview(
        &mut self,
        ix: usize,
        key: usize,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pal = Palette::of(self.dark);
        let preview = div()
            .id(("note-figure", key))
            .w_full()
            .h(px(height))
            .relative()
            .flex_none()
            .rounded_md()
            .overflow_hidden()
            .bg(white())
            .cursor_pointer()
            .border_1()
            .border_color(rgb(pal.border))
            .hover(move |s| s.border_color(rgb(pal.accent)))
            .child(self.thumbnail(ix, cx));
        dclick(theme::stop_down(preview), cx, move |d, _, _, cx| {
            cx.stop_propagation();
            d.open_figure(ix, cx);
        })
    }
    fn thumbnail(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        if let Some(image) = self.assistant.thumbs.get(&ix) {
            return img(image.clone())
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element();
        }
        if let Some(reader) = &self.reader
            && let Some(fig) = reader.figures.get(ix)
            && !self.assistant.failed.contains(&ix)
            && self.assistant.pending.insert(ix)
        {
            let generation = self.generation;
            let renderer = reader.original.clone();
            let page = fig.page;
            let bbox = fig.bbox;
            let task = cx.background_executor().spawn(async move {
                let width = (270. * bbox.w / bbox.h.max(0.001)).clamp(1., 420.) as u32;
                let data = renderer.tile(page, bbox, width)?;
                Ok::<_, String>(Arc::new(RenderImage::new(vec![image::Frame::new(data)])))
            });
            cx.spawn(async move |view, cx| {
                let result = task.await;
                let _ = view.update(cx, |this, cx| {
                    if this.generation != generation {
                        return;
                    }
                    let assistant = &mut this.assistant;
                    assistant.pending.remove(&ix);
                    match result {
                        Ok(image) => {
                            if this.panel == Panel::Figures
                                && !this.map.expanded
                                && assistant.thumbs.len() >= 16
                                && let Some(old) = assistant
                                    .thumbs
                                    .keys()
                                    .max_by_key(|&&k| k.abs_diff(ix))
                                    .copied()
                                && let Some(image) = assistant.thumbs.remove(&old)
                            {
                                cx.drop_image(image, None);
                            }
                            assistant.thumbs.insert(ix, image);
                        }
                        Err(e) => {
                            assistant.failed.insert(ix);
                            this.status = e;
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        div().size_full().bg(rgb(0xf1f5f9)).into_any_element()
    }
    pub(super) fn figure_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let preview = self
            .assistant
            .active
            .map(|ix| self.figure_preview(ix, ix, 148., cx));
        let dark = self.dark;
        let pal = theme::Palette::of(dark);
        let r = self.reader.as_ref().unwrap();
        let id = r.item.id;
        let count = r.figures.len();
        let mut panel = div().flex().flex_col().gap_2().min_h_0().flex_1();
        if count == 0 {
            return panel
                .child(
                    div()
                        .p_4()
                        .text_center()
                        .text_size(px(12.))
                        .text_color(rgb(pal.muted))
                        .child("未检测到带图注的图表"),
                )
                .into_any_element();
        }
        let running = self.assistant.figures.keys().filter(|k| k.0 == id).count();
        let unanalyzed = r
            .figures
            .iter()
            .filter(|f| f.ai_chat.is_empty() && f.ai_analysis.trim().is_empty())
            .count();
        let actions = div()
            .flex()
            .gap_1p5()
            .child(
                theme::ubtn_id(
                    cx,
                    dark,
                    "fig-batch-all",
                    if running > 0 {
                        theme::Btn::Danger
                    } else {
                        theme::Btn::Primary
                    },
                    if running > 0 {
                        format!("停止 ({running})")
                    } else if unanalyzed > 0 {
                        format!("✨ 全部解读 ({unanalyzed})")
                    } else {
                        format!("已全部解读 ({count})")
                    },
                    move |this, _, _, cx| {
                        if running > 0 {
                            let keys: Vec<(i64, String)> = this
                                .assistant
                                .figures
                                .keys()
                                .filter(|k| k.0 == id)
                                .cloned()
                                .collect();
                            for key in keys {
                                this.stop_figure_task(&key);
                            }
                            cx.notify();
                        } else if let Some(r) = &this.reader {
                            let figs = r.figures.clone();
                            for f in figs
                                .into_iter()
                                .filter(|f| f.ai_chat.is_empty() && f.ai_analysis.trim().is_empty())
                            {
                                this.analyze(f, false, cx);
                            }
                        }
                    },
                )
                .flex_1(),
            )
            .child(theme::ubtn_id(
                cx,
                dark,
                "fig-batch-cap",
                theme::Btn::Outline,
                "批量译图注",
                |this, _, _, cx| {
                    if let Some(r) = &this.reader {
                        let figs = r.figures.clone();
                        for f in figs
                            .into_iter()
                            .filter(|f| !f.caption.is_empty() && f.caption_zh.is_empty())
                        {
                            this.analyze(f, true, cx);
                        }
                    }
                },
            ));
        panel = panel.child(actions);
        if let Some(ix) = self.assistant.active
            && let Some(f) = r.figures.get(ix)
        {
            let scale_factor = self.scale_factor;
            let font_size = self.assistant_font_size;
            let ro_sel = &self.ro_selection;
            let host_focus = &self.focus;
            let clear_pdf = clear_pdf_selection(cx);
            let mut content = div()
                .id("figure-conversation")
                .children(preview)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(font_size + 0.5))
                        .text_color(rgb(pal.text))
                        .child(format!("{} · P.{}", f.id, f.page)),
                )
                .when(!f.caption.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px((font_size - 0.5).max(10.)))
                            .text_color(rgb(pal.text_sec))
                            .child(markdown::selectable_message_sized(
                                ("fig-cap-sel", ix),
                                fig_group_id(id, &f.id, "cap", 0),
                                &f.caption,
                                dark,
                                scale_factor,
                                (font_size - 0.5).max(10.),
                                ro_sel.clone(),
                                host_focus.clone(),
                                clear_pdf.clone(),
                                cx,
                            )),
                    )
                })
                .when(!f.caption_zh.is_empty(), |d| {
                    d.child(
                        div()
                            .p_2()
                            .rounded_lg()
                            .bg(rgb(pal.accent_soft))
                            .text_size(px(font_size))
                            .child(markdown::selectable_message_sized(
                                ("fig-capzh-sel", ix),
                                fig_group_id(id, &f.id, "capzh", 0),
                                &f.caption_zh,
                                dark,
                                scale_factor,
                                font_size,
                                ro_sel.clone(),
                                host_focus.clone(),
                                clear_pdf.clone(),
                                cx,
                            )),
                    )
                });
            let mut latest_latex: Option<String> = None;
            if f.ai_chat.is_empty() && !f.ai_analysis.is_empty() {
                if markdown::has_latex(&f.ai_analysis) {
                    latest_latex = Some(markdown::extract_latex(&f.ai_analysis));
                }
                content = content.child(
                    theme::section_card(dark)
                        .text_size(px(font_size))
                        .child(markdown::selectable_message_sized(
                            ("fig-legacy-sel", ix),
                            fig_group_id(id, &f.id, "legacy", 0),
                            &f.ai_analysis,
                            dark,
                            scale_factor,
                            font_size,
                            ro_sel.clone(),
                            host_focus.clone(),
                            clear_pdf.clone(),
                            cx,
                        )),
                );
            }
            for (ti, turn) in f.ai_chat.iter().enumerate() {
                if let Some(text) = turn["content"].as_str() {
                    let is_user = turn["role"] == "user";
                    let stopped = !is_user && turn["stopped"].as_bool().unwrap_or(false);
                    if !is_user && markdown::has_latex(text) {
                        latest_latex = Some(markdown::extract_latex(text));
                    }
                    content = content.child(
                        div()
                            .p_2()
                            .rounded_lg()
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
                                    } else if stopped {
                                        if dark { 0xfbbf24 } else { 0xd97706 }
                                    } else {
                                        pal.muted
                                    }))
                                    .child(if is_user {
                                        "追问"
                                    } else if stopped {
                                        "AI 解读 · 已停止"
                                    } else {
                                        "AI 解读"
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(font_size))
                                    .child(markdown::selectable_message_sized(
                                        ("fig-turn-sel", (ix << 12) ^ ti),
                                        fig_group_id(id, &f.id, "turn", ti as u64),
                                        text,
                                        dark,
                                        scale_factor,
                                        font_size,
                                        ro_sel.clone(),
                                        host_focus.clone(),
                                        clear_pdf.clone(),
                                        cx,
                                    )),
                            ),
                    );
                }
            }
            let fig = f.clone();
            let fig_id = f.id.clone();
            let fig_id_note = f.id.clone();
            let analysis = if !f.ai_analysis.is_empty() {
                f.ai_analysis.clone()
            } else if !f.caption_zh.is_empty() {
                f.caption_zh.clone()
            } else {
                f.caption.clone()
            };
            let page = f.page;
            let key = (id, fig_id.clone());
            let busy = self.assistant.figures.contains_key(&key);
            let caption_busy = self
                .assistant
                .figures
                .get(&key)
                .is_some_and(|t| t.caption);
            let stream = self.assistant.figure_streams.get(&key);
            if busy || stream.is_some() {
                let stream_text = stream.map(String::as_str).unwrap_or("");
                let header = div()
                    .text_size(px((font_size - 1.0).clamp(10.5, 16.)))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.accent_text))
                    .child(if caption_busy {
                        "译图注 · 生成中"
                    } else {
                        "AI 解读 · 生成中"
                    });
                let body: AnyElement = if stream_text.trim().is_empty() {
                    div()
                        .text_size(px(font_size))
                        .text_color(rgb(pal.muted))
                        .child(if caption_busy {
                            "正在翻译图注，等待模型首段输出…"
                        } else {
                            "正在读取图表，等待模型首段输出…"
                        })
                        .into_any_element()
                } else {
                    div()
                        .text_size(px(font_size))
                        .child(markdown::selectable_message_sized(
                            ("fig-stream-sel", ix),
                            fig_group_id(id, &f.id, "stream", 0),
                            stream_text,
                            dark,
                            scale_factor,
                            font_size,
                            ro_sel.clone(),
                            host_focus.clone(),
                            clear_pdf.clone(),
                            cx,
                        ))
                        .into_any_element()
                };
                content = content.child(
                    theme::section_card(dark)
                        .border_color(rgb(pal.accent_border))
                        .child(header)
                        .child(body),
                );
            }
            let content_box = scrollbar::vscroll_box(
                "figure-conversation-scroll",
                &self.assistant.figure_scroll,
                dark,
                false,
                content,
            )
            .flex_1()
            .min_h_0();
            let detail_bar = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(theme::ubtn_id(
                            cx,
                            dark,
                            "fig-back",
                            theme::Btn::Outline,
                            "← 返回列表",
                            |this, _, _, cx| {
                                this.assistant.active = None;
                                cx.notify();
                            },
                        ))
                        .child(theme::ubtn_id(
                            cx,
                            dark,
                            "fig-popout",
                            theme::Btn::Soft,
                            "独立图解窗",
                            move |this, _, _, cx| this.open_figure(ix, cx),
                        ))
                        .when_some(latest_latex, |d, latex| {
                            d.child(theme::ubtn_id(
                                cx,
                                dark,
                                "fig-copy-latex",
                                theme::Btn::Outline,
                                "复制 LaTeX",
                                move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(latex.clone()));
                                    this.toast("已复制原始 LaTeX 公式", cx);
                                },
                            ))
                        }),
                )
                .child(self.assistant_font_controls("fig-fs", cx));
            return panel
                .child(detail_bar)
                .child(content_box)
                .child(theme::input_box(dark, &self.forms.follow_up))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(theme::ubtn_id(
                            cx,
                            dark,
                            "fig-send",
                            if busy { theme::Btn::Danger } else { theme::Btn::Primary },
                            if busy { "停止" } else { "解读 / 追问" },
                            move |this, _, _, cx| {
                                let key = (id, fig.id.clone());
                                if this.assistant.figures.contains_key(&key) {
                                    this.stop_figure_task(&key);
                                    cx.notify();
                                    return;
                                }
                                let prompt = this.forms.follow_up.read(cx).content.to_string();
                                this.submit_figure(fig.clone(), false, prompt, cx);
                                if this.assistant.figures.contains_key(&key) {
                                    this.forms
                                        .follow_up
                                        .update(cx, |f, cx| f.set(String::new(), cx));
                                }
                            },
                        ))
                        .child(theme::ubtn_id(cx, dark, "fig-excerpt", theme::Btn::Outline, "摘录笔记", move |this, _, _, cx| {
                            if this.flush_edit(cx)
                                && let Some(r) = &this.reader
                                && !analysis.is_empty()
                            {
                                let note = format!(
                                    "{}\n\n## [P.{page} {fig_id_note}](pl://jump?page={page}&fig={fig_id_note})\n{}",
                                    r.note.trim_end(),
                                    analysis
                                );
                                this.write_note(note.trim(), cx);
                                this.toast("已摘录图解到笔记", cx);
                            }
                        }))
                        .child(theme::ubtn_id(cx, dark, "fig-clear", theme::Btn::Danger, "清空", move |this, _, _, cx| {
                            if !this.assistant.figures.contains_key(&(id, fig_id.clone()))
                                && let Some(r) = &mut this.reader
                                && let Some(f) = r.figures.get_mut(ix)
                            {
                                match this.db.update_figure(id, &fig_id, Some("[]"), None) {
                                    Ok(()) => {
                                        f.ai_chat.clear();
                                        f.ai_analysis.clear();
                                        this.toast("已清空图解记录", cx);
                                    }
                                    Err(e) => this.toast(e, cx),
                                }
                                cx.notify();
                            }
                        })),
                )
                .into_any_element();
        }
        let thumbs_list = uniform_list(
            "figure-thumbs",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|ix| {
                                let f = this.reader.as_ref()?.figures.get(ix)?.clone();
                                let page = f.page as usize;
                                let caption = f.clone();
                                let kind = if f.kind == "table" {
                                    "表格"
                                } else {
                                    "插图"
                                };
                                let title = if f.caption.is_empty() {
                                    format!("{kind} {}", ix + 1)
                                } else {
                                    f.caption.clone()
                                };
                                let running = self_or_running(this, &f.id);
                                let chat_cnt = f
                                    .ai_chat
                                    .len()
                                    .max(usize::from(!f.ai_analysis.trim().is_empty()));
                                let fig_note_id = f.id.clone();
                                let fig_note_txt = if !f.ai_analysis.trim().is_empty() {
                                    f.ai_analysis.clone()
                                } else if !f.caption_zh.trim().is_empty() {
                                    f.caption_zh.clone()
                                } else {
                                    title.clone()
                                };
                                let dark = this.dark;
                                let pal = theme::Palette::of(dark);
                                let card = div()
                                    .id(("fcard", ix))
                                    .h(px(262.))
                                    .pb_2()
                                    .child(
                                        div()
                                            .size_full()
                                            .p_2()
                                            .rounded_xl()
                                            .border_1()
                                            .border_color(rgb(pal.border))
                                            .bg(rgb(pal.subtle))
                                            .flex()
                                            .flex_col()
                                            .justify_between()
                                            .gap_1p5()
                                            .child(dclick(
                                                div()
                                                    .id(("fjump", ix))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .h(px(136.))
                                                            .w_full()
                                                            .rounded_lg()
                                                            .border_1()
                                                            .border_color(rgb(pal.border))
                                                            .overflow_hidden()
                                                            .bg(white())
                                                            .child(this.thumbnail(ix, cx)),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(36.))
                                                            .overflow_hidden()
                                                            .text_size(px(11.5))
                                                            .line_height(px(18.))
                                                            .text_color(rgb(pal.text_sec))
                                                            .child(if !f.caption_zh.trim().is_empty() {
                                                                format!("P.{page} · {}", f.caption_zh)
                                                            } else {
                                                                format!("P.{page} · {title}")
                                                            }),
                                                    ),
                                                cx,
                                                move |this, _, _, cx| {
                                                    if let Some(r) = &mut this.reader {
                                                        r.jump(page);
                                                    }
                                                    cx.notify();
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_1()
                                                    .child(theme::ubtn_id(
                                                        cx,
                                                        dark,
                                                        ("fcap", ix),
                                                        theme::Btn::Outline,
                                                        "译图注",
                                                        move |this, _, _, cx| {
                                                            this.analyze(caption.clone(), true, cx)
                                                        },
                                                    ))
                                                    .child(
                                                        theme::ubtn_id(
                                                            cx,
                                                            dark,
                                                            ("fana", ix),
                                                            theme::Btn::Primary,
                                                            if running {
                                                                "解读中…".into()
                                                            } else if chat_cnt == 0 {
                                                                "✨ 解读".into()
                                                            } else {
                                                                format!("图解({chat_cnt})")
                                                            },
                                                            move |this, _, _, cx| {
                                                                if let Some(r) = &mut this.reader {
                                                                    r.jump(page);
                                                                }
                                                                this.forms.follow_up.update(
                                                                    cx,
                                                                    |f, cx| {
                                                                        f.set(String::new(), cx)
                                                                    },
                                                                );
                                                                this.assistant.active = Some(ix);
                                                                if chat_cnt == 0 {
                                                                    this.analyze(
                                                                        f.clone(),
                                                                        false,
                                                                        cx,
                                                                    );
                                                                }
                                                                cx.notify();
                                                            },
                                                        )
                                                        .flex_1(),
                                                    )
                                                    .child(theme::ubtn_id(
                                                        cx,
                                                        dark,
                                                        ("fnote", ix),
                                                        theme::Btn::Outline,
                                                        "摘录",
                                                        move |this, _, _, cx| {
                                                            if this.flush_edit(cx)
                                                                && let Some(r) = &this.reader
                                                            {
                                                                let md = format!(
                                                                    "{}\n\n- [P.{page} {fig_note_id}](pl://jump?page={page}&fig={fig_note_id}) {}",
                                                                    r.note.trim_end(),
                                                                    fig_note_txt
                                                                );
                                                                this.write_note(md.trim(), cx);
                                                                this.toast("已摘录图表到笔记", cx);
                                                            }
                                                        },
                                                    ))
                                                    .child(theme::ubtn_id(
                                                        cx,
                                                        dark,
                                                        ("fpop", ix),
                                                        theme::Btn::Outline,
                                                        "弹出",
                                                        move |this, _, _, cx| {
                                                            this.open_figure(ix, cx)
                                                        },
                                                    )),
                                            ),
                                    );
                                Some(card)
                            })
                            .collect::<Vec<_>>()
                    }),
                );
        panel
            .child(
                scrollbar::uniform_scroll_box(
                    "figure-thumbs-scroll",
                    &self.assistant.figure_thumbs_scroll,
                    dark,
                    false,
                    thumbs_list,
                )
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }
}

fn self_or_running(this: &Desktop, fig_id: &str) -> bool {
    this.reader.as_ref().is_some_and(|r| {
        this.assistant
            .figures
            .contains_key(&(r.item.id, fig_id.to_owned()))
    })
}

fn extract_cited_pages(content: &str) -> std::collections::BTreeSet<usize> {
    let mut out = std::collections::BTreeSet::new();
    let lower = content.to_ascii_lowercase();
    for marker in ["[page ", "[p.", "[p "] {
        let mut rest = lower.as_str();
        while let Some((_, after)) = rest.split_once(marker) {
            let trimmed = after.trim_start();
            let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<usize>()
                && n > 0
            {
                out.insert(n);
            }
            rest = after;
        }
    }
    out
}

const SECTIONS: [(&str, &str); 5] = [
    ("background", "研究背景"),
    ("problem", "核心问题"),
    ("method", "研究方法"),
    ("findings", "主要发现"),
    ("limitations", "局限与展望"),
];
impl Desktop {
    pub(super) fn generation_button(
        &self,
        map: bool,
        label: &'static str,
        style: theme::Btn,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = self.reader.as_ref().unwrap().item.id;
        let job = self.assistant.summarizing.get(&id);
        let label = match job {
            Some(job) if job.map => format!("停止导图 · {} 字", job.received),
            Some(_) => "停止速读".to_owned(),
            None => label.to_owned(),
        };
        let running = job.is_some();
        theme::ubtn_id(
            cx,
            self.dark,
            "generate-reading",
            if running { theme::Btn::Danger } else { style },
            label,
            move |this, _, _, cx| {
                if running {
                    this.assistant.summarizing.remove(&id);
                    this.status = "已停止生成，原有内容已保留".into();
                    cx.notify();
                } else {
                    this.generate(map, cx);
                }
            },
        )
    }

    fn generate(&mut self, map: bool, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let id = r.item.id;
        if self.assistant.summarizing.contains_key(&id) {
            return;
        }
        let cfg = match Config::route(&self.db, "route_ai_chat") {
            Ok(c) => c,
            Err(e) => {
                self.toast(e, cx);
                self.open_providers_modal(cx);
                return;
            }
        };
        let db = self.db.clone();
        let kind = if map { "导图" } else { "速读卡片" };
        self.status = format!("正在生成{kind}…");
        let (tx, rx) = async_channel::unbounded();
        let task = cx.background_executor().spawn(async move {
            let context = db.build_full_paper_context(id, None)?;
            let prompt = if map {
                "生成中文学术思维导图。仅输出 Markdown，使用 # 标题、## 分支、- 要点，出处用 [P.N](pl://jump?page=N) 链接。"
            } else {
                "用简体中文概括研究背景、问题、方法、发现、局限。仅输出 JSON 对象，五个字符串字段为 background, problem, method, findings, limitations。"
            };
            let mut count = 0usize;
            let raw = cfg.stream(prompt, &context, |part| {
                count += part.chars().count();
                let _ = tx.try_send(count);
            }).await?;
            let clean = raw.trim().trim_start_matches("```json")
                .trim_start_matches("```markdown").trim_matches('`').trim();
            if map {
                if clean.is_empty() { return Err("模型未返回导图".to_owned()); }
                return Ok((Some(clean.to_owned()), None));
            }
            let cards: serde_json::Value = serde_json::from_str(clean)
                .map_err(|_| "速读返回格式有误，已保留原有卡片".to_owned())?;
            if !SECTIONS.iter().all(|(key, _)| cards[*key].is_string()) {
                return Err("速读结果缺少必要字段，已保留原有卡片".to_owned());
            }
            Ok((None, Some(cards)))
        });
        let handle = cx.spawn(async move |view, cx| {
            while let Ok(count) = rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    if let Some(job) = this.assistant.summarizing.get_mut(&id) {
                        job.received = count;
                        if this.reader.as_ref().is_some_and(|r| r.item.id == id) {
                            this.status = format!("正在生成{kind} · 已接收 {count} 字");
                            cx.notify();
                        }
                    }
                });
            }
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if this.assistant.summarizing.remove(&id).is_none() {
                    return;
                }
                let saved = result.and_then(|(note, summary)| {
                    if let Some(md) = note {
                        if this.reader.as_ref().is_some_and(|r| r.item.id == id)
                            && !this.flush_edit(cx)
                        {
                            return Err("保存笔记失败，导图未写入".to_owned());
                        }
                        let saved = this.db.append_note(id, &md)?;
                        if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id) {
                            r.note = saved.content;
                            this.collapsed.clear();
                        }
                    } else if let Some(cards) = summary {
                        this.db.update_paper_ai_summary(id, &cards.to_string())?;
                        if let Some(r) = this.reader.as_mut().filter(|r| r.item.id == id) {
                            r.summary = Some(cards);
                            this.assistant.summary_hidden = false;
                        }
                    }
                    Ok(())
                });
                match saved {
                    Ok(()) => this.status = format!("{kind}已保存到文献库"),
                    Err(e) => this.toast(e, cx),
                }
                cx.notify();
            });
        });
        self.assistant.summarizing.insert(
            id,
            ReadingTask {
                map,
                received: 0,
                _task: handle,
            },
        );
        cx.notify();
    }
    fn summary_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        use theme::{Btn, Palette, section_card, ubtn};
        let dark = self.dark;
        let pal = Palette::of(dark);
        let r = self.reader.as_ref().unwrap();
        let current = self.assistant.summarizing.get(&r.item.id);
        let title = if r.summary.is_some() {
            "重新速读"
        } else {
            "✨ 生成五维速读"
        };
        let mut head = div().flex().items_center().justify_between().gap_1().child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .text_color(rgb(pal.text))
                .child("AI 五维速读"),
        );
        let mut hbtns = div()
            .flex()
            .items_center()
            .gap_1()
            .child(self.generation_button(false, title, Btn::Soft, cx));
        if r.summary.is_some() {
            hbtns = hbtns.child(ubtn(
                cx,
                dark,
                Btn::Outline,
                if self.assistant.summary_hidden {
                    "展开"
                } else {
                    "收起"
                },
                |this, _, _, cx| {
                    this.assistant.summary_hidden = !this.assistant.summary_hidden;
                    cx.notify();
                },
            ));
        }
        head = head.child(hbtns);
        let mut panel = section_card(dark).id("summary").mb_2().child(head);
        if let Some(job) = current {
            let text = if job.received == 0 {
                "正在阅读论文，等待首段回复…".to_owned()
            } else {
                format!(
                    "已接收 {} 字，完成后更新{}",
                    job.received,
                    if job.map { "导图" } else { "卡片" }
                )
            };
            panel = panel.child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(pal.accent_text))
                    .child(text),
            );
        }
        if let Some(cards) = &r.summary
            && !self.assistant.summary_hidden
        {
            let scale_factor = self.scale_factor;
            let font_size = self.assistant_font_size;
            let ro_sel = &self.ro_selection;
            let host_focus = &self.focus;
            let clear_pdf = clear_pdf_selection(cx);
            let mut md = String::new();
            for (si, (key, title)) in SECTIONS.into_iter().enumerate() {
                let text = cards[key].as_str().unwrap_or_default();
                md.push_str(&format!("\n\n## {title}\n{text}"));
                panel = panel
                    .child(
                        div()
                            .mt_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(font_size))
                            .text_color(rgb(pal.accent_text))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(font_size))
                            .child(markdown::selectable_message_sized(
                                ("summary-sec-sel", si),
                                assist_group_id("summary_sec", r.item.id, si as u64),
                                text,
                                dark,
                                scale_factor,
                                font_size,
                                ro_sel.clone(),
                                host_focus.clone(),
                                clear_pdf.clone(),
                                cx,
                            )),
                    );
            }
            panel = panel.child(
                ubtn(
                    cx,
                    dark,
                    Btn::Outline,
                    "导入到笔记与导图",
                    move |this, _, _, cx| {
                        if let Some(r) = &this.reader {
                            let updated = format!("{}{md}", r.note);
                            this.write_note(updated.trim(), cx);
                            this.panel = Panel::Notes;
                        }
                    },
                )
                .w_full(),
            );
        }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn submit_figure_seeds_legacy_shows_user_turn_immediately_and_persists_stopped_partial() {
        run_submit_figure_test();
    }

    fn write_figure_pdf(path: &std::path::Path) {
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
            b"q 230 0 0 140 120 490 cm /Chart Do Q BT /F 10 Tf 120 474 Td (Figure 1. Demo figure caption.) Tj ET"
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

    fn run_submit_figure_test() {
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
        let pdf_dir = dir.join("papers").join("fig_r2_hash");
        std::fs::create_dir_all(&pdf_dir).unwrap();
        let pdf_path = pdf_dir.join("original.pdf");
        write_figure_pdf(&pdf_path);

        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let (item, _) = db
            .create_or_get_paper_by_hash("fig_r2_hash", "Figure R2 Paper", None)
            .unwrap();
        let parsed = pdf::parser::parse(&pdf_path, false).unwrap();
        parsed.ingest(&db, item.id).unwrap();

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let (gate1_tx, gate1_rx) = mpsc::channel::<()>();
        let (gate2_tx, gate2_rx) = mpsc::channel::<()>();
        let server_thread = std::thread::spawn(move || {
            // 1. Follow-up stream: send partial chunk then wait for stop
            let mut s1 = server.accept().unwrap().0;
            read_http_req(&s1);
            let chunk1 = r#"{"choices":[{"delta":{"content":"Partial "}}]}"#;
            write!(
                s1,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {chunk1}\r\n\r\n"
            )
            .unwrap();
            s1.flush().unwrap();
            let _ = gate1_rx.recv_timeout(Duration::from_secs(5));
            drop(s1);

            // 2. Caption translation stream: send partial chunk then wait for stop
            let mut s2 = server.accept().unwrap().0;
            read_http_req(&s2);
            let chunk2 = r#"{"choices":[{"delta":{"content":"图注部分"}}]}"#;
            write!(
                s2,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {chunk2}\r\n\r\n"
            )
            .unwrap();
            s2.flush().unwrap();
            let _ = gate2_rx.recv_timeout(Duration::from_secs(5));
            drop(s2);

            // 3. Normal completion stream
            let mut s3 = server.accept().unwrap().0;
            read_http_req(&s3);
            let c3a = r#"{"choices":[{"delta":{"content":"Full "}}]}"#;
            let c3b = r#"{"choices":[{"delta":{"content":"reply"}}]}"#;
            write!(
                s3,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {c3a}\r\n\r\ndata: {c3b}\r\n\r\ndata: [DONE]\r\n\r\n"
            )
            .unwrap();
            s3.flush().unwrap();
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

        let mut reader = Reader::load(item.clone(), db.clone(), pdf_dir, false).unwrap();
        assert_eq!(reader.figures.len(), 1);
        reader.figures[0].ai_analysis = "Legacy summary".into();
        let fig = reader.figures[0].clone();
        let key = (item.id, fig.id.clone());

        let mut cx = TestAppContext::single();
        let win = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.reader = Some(reader);
            d
        });

        // 1. Submit follow-up: legacy ai_analysis seeded & user turn added immediately
        win.update(&mut cx, |d, _, cx| {
            d.submit_figure(fig.clone(), false, "What does axis X mean?".into(), cx);
            assert!(d.assistant.figures.get(&key).is_some_and(|t| !t.caption));
            assert!(d.assistant.figure_streams.contains_key(&key));
            let chat = &d.reader.as_ref().unwrap().figures[0].ai_chat;
            assert_eq!(chat.len(), 2);
            assert_eq!(chat[0]["role"], "assistant");
            assert_eq!(chat[0]["content"], "Legacy summary");
            assert_eq!(chat[1]["role"], "user");
            assert_eq!(chat[1]["content"], "What does axis X mean?");
        })
        .unwrap();

        let persisted_immediate = db.metadata(item.id).unwrap().unwrap();
        let figs_immediate = pdf::Figure::from_metadata(&persisted_immediate.figures_json);
        assert_eq!(figs_immediate[0].ai_chat.len(), 2);
        assert_eq!(figs_immediate[0].ai_chat[1]["content"], "What does axis X mean?");

        // Wait for partial chunk to arrive
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            cx.run_until_parked();
            let got = win
                .read_with(&cx, |d, _| {
                    d.assistant
                        .figure_streams
                        .get(&key)
                        .is_some_and(|s| s == "Partial ")
                })
                .unwrap();
            if got {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(
            win.read_with(&cx, |d, _| d
                .assistant
                .figure_streams
                .get(&key)
                .is_some_and(|s| s == "Partial "))
                .unwrap()
        );

        // Stop mid-stream -> persists partial turn with stopped: true
        win.update(&mut cx, |d, _, _| {
            d.stop_figure_task(&key);
            assert!(!d.assistant.figures.contains_key(&key));
            assert!(!d.assistant.figure_streams.contains_key(&key));
            let chat = &d.reader.as_ref().unwrap().figures[0].ai_chat;
            assert_eq!(chat.len(), 3);
            assert_eq!(chat[2]["role"], "assistant");
            assert_eq!(chat[2]["content"], "Partial ");
            assert_eq!(chat[2]["stopped"], true);
        })
        .unwrap();
        let _ = gate1_tx.send(());

        let persisted_stopped = db.metadata(item.id).unwrap().unwrap();
        let figs_stopped = pdf::Figure::from_metadata(&persisted_stopped.figures_json);
        assert_eq!(figs_stopped[0].ai_chat.len(), 3);
        assert_eq!(figs_stopped[0].ai_chat[2]["stopped"], true);
        assert_eq!(figs_stopped[0].ai_chat[2]["content"], "Partial ");

        // 2. Caption translation stop guard: must NOT touch ai_chat
        let fig_after_stop = figs_stopped[0].clone();
        win.update(&mut cx, |d, _, cx| {
            d.submit_figure(fig_after_stop.clone(), true, String::new(), cx);
            assert!(d.assistant.figures.get(&key).is_some_and(|t| t.caption));
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            cx.run_until_parked();
            let got = win
                .read_with(&cx, |d, _| {
                    d.assistant
                        .figure_streams
                        .get(&key)
                        .is_some_and(|s| s == "图注部分")
                })
                .unwrap();
            if got {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        win.update(&mut cx, |d, _, _| {
            d.stop_figure_task(&key);
            assert_eq!(d.status, "已停止译图注");
            assert_eq!(d.reader.as_ref().unwrap().figures[0].ai_chat.len(), 3);
        })
        .unwrap();
        let _ = gate2_tx.send(());

        // 3. Empty question uses default prompt and completes cleanly without stopped flag
        win.update(&mut cx, |d, _, cx| {
            let cur_fig = d.reader.as_ref().unwrap().figures[0].clone();
            d.submit_figure(cur_fig, false, "   ".into(), cx);
            let chat = &d.reader.as_ref().unwrap().figures[0].ai_chat;
            assert_eq!(chat.len(), 4);
            assert_eq!(chat[3]["role"], "user");
            assert_eq!(chat[3]["content"], "解释图表的物理量、关键发现与结论。");
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            cx.run_until_parked();
            let done = win
                .read_with(&cx, |d, _| !d.assistant.figures.contains_key(&key))
                .unwrap();
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        win.read_with(&cx, |d, _| {
            assert!(!d.assistant.figures.contains_key(&key));
            let fig = &d.reader.as_ref().unwrap().figures[0];
            assert_eq!(fig.ai_chat.len(), 5);
            assert_eq!(fig.ai_chat[4]["role"], "assistant");
            assert_eq!(fig.ai_chat[4]["content"], "Full reply");
            assert!(fig.ai_chat[4].get("stopped").is_none());
            assert_eq!(fig.ai_analysis, "Full reply");
        })
        .unwrap();

        server_thread.join().unwrap();
    }
}
