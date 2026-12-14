use super::*;
use paperloom_core::db::{AddCorpusInput, CorpusEntry};

pub(super) struct CorpusView {
    query: String,
    kind: Option<String>,
    total: usize,
    start: usize,
    rows: Vec<CorpusEntry>,
    detail: Option<CorpusEntry>,
    detail_scroll: ScrollHandle,
    rows_scroll: UniformListScrollHandle,
}

impl Default for CorpusView {
    fn default() -> Self {
        Self {
            query: String::new(),
            kind: None,
            total: 0,
            start: 0,
            rows: Vec::new(),
            detail: None,
            detail_scroll: ScrollHandle::new(),
            rows_scroll: UniformListScrollHandle::new(),
        }
    }
}

impl Desktop {
    fn add_entry(&mut self, cx: &mut Context<Self>) {
        let source = self.forms.term.read(cx).content.trim().to_owned();
        let translation = self.forms.translation.read(cx).content.trim().to_owned();
        if source.is_empty() || translation.is_empty() {
            return;
        }
        let input = AddCorpusInput {
            kind: self.forms.corpus_kind.clone().unwrap_or_else(|| {
                if source.contains(' ') {
                    "sentence"
                } else {
                    "word"
                }
                .into()
            }),
            source_text: source,
            phonetic: String::new(),
            translation,
            context_sentence: String::new(),
            paper_id: self.reader.as_ref().map(|r| r.item.id),
            page: self.reader.as_ref().map(|r| r.page as i64 + 1),
        };
        match self.db.add_corpus_entry(input) {
            Ok(_) => {
                self.corpus = None;
                self.forms.term.update(cx, |v, cx| v.set(String::new(), cx));
                self.forms
                    .translation
                    .update(cx, |v, cx| v.set(String::new(), cx));
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }

    fn corpus_card(dark: bool, item: CorpusEntry, detail: bool, cx: &mut Context<Self>) -> Div {
        use theme::{Btn, Palette, ubtn_id};
        let pal = Palette::of(dark);
        let id = item.id;
        let mut actions = div().flex().gap_1().items_center();
        if let Some(pid) = item.paper_id {
            let page = item.page.unwrap_or(1) as usize;
            actions = actions.child(ubtn_id(
                cx,
                dark,
                ("cp-jump", id as usize),
                Btn::Soft,
                format!("P.{page}"),
                move |this, _, _, cx| {
                    if let Ok(p) = this.db.paper_item(pid) {
                        this.open_at(p, Some(page), cx);
                    }
                },
            ));
        }
        let source = item.source_text.clone();
        let detail_item = item.clone();
        actions = actions
            .child(ubtn_id(
                cx,
                dark,
                ("cp-say", id as usize),
                Btn::Outline,
                "朗读",
                move |this, _, _, cx| {
                    let text = source.clone();
                    this.background(
                        "朗读",
                        move || pdf::renderer::speak(&text).map(|_| "朗读中".into()),
                        cx,
                    );
                },
            ))
            .child(ubtn_id(
                cx,
                dark,
                ("cp-det", id as usize),
                Btn::Outline,
                if detail { "返回" } else { "展开" },
                move |this, _, _, cx| {
                    if let Some(list) = &mut this.corpus {
                        if !detail {
                            list.detail_scroll.set_offset(point(px(0.), px(0.)));
                        }
                        list.detail = (!detail).then(|| detail_item.clone());
                        cx.notify();
                    }
                },
            ))
            .child(ubtn_id(
                cx,
                dark,
                ("cp-del", id as usize),
                Btn::Danger,
                "删",
                move |this, _, _, cx| {
                    match this.db.delete_corpus_entry(id) {
                        Ok(()) => this.corpus = None,
                        Err(e) => this.status = e,
                    }
                    cx.notify();
                },
            ));
        let mut body = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap_0p5()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text))
                    .when(!detail, |d| d.truncate())
                    .child(item.source_text.clone()),
            )
            .child(
                div()
                    .when(!detail, |d| d.truncate())
                    .text_size(px(12.))
                    .text_color(rgb(pal.accent_text))
                    .child(item.translation.clone()),
            );
        if detail {
            body = body
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.muted))
                        .child(item.phonetic.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .child(item.context_sentence.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(pal.muted))
                        .child(item.paper_title.clone().unwrap_or_default()),
                );
        }
        let card = div()
            .id(("corpus", id as usize))
            .flex()
            .flex_col()
            .gap_1p5()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(rgb(pal.border))
            .bg(rgb(pal.subtle))
            .child(body)
            .child(actions);
        div()
            .when(!detail, |d| d.h(px(96.)).pb_1p5().overflow_hidden())
            .child(card)
    }

    pub(super) fn corpus_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        use theme::{Btn, Palette, input_box, seg_tab, ubtn};
        let dark = self.dark;
        let pal = Palette::of(dark);
        let kind = self.forms.corpus_kind.clone();
        let query = self.forms.filter.read(cx).content.trim().to_owned();
        let mut tabs = div()
            .flex()
            .gap_1()
            .items_center()
            .p(px(2.))
            .rounded_lg()
            .bg(rgb(pal.hover))
            .border_1()
            .border_color(rgb(pal.border));
        for (label, filter) in [
            ("全部", None),
            ("生词", Some("word")),
            ("好句", Some("sentence")),
        ] {
            tabs = tabs.child(seg_tab(
                cx,
                dark,
                kind.as_deref() == filter,
                label,
                move |this, _, _, cx| {
                    this.forms.corpus_kind = filter.map(String::from);
                    cx.notify();
                },
            ));
        }
        if self
            .corpus
            .as_ref()
            .is_none_or(|list| list.query != query || list.kind != kind)
        {
            let total = self
                .db
                .count_corpus(kind.as_deref(), &query)
                .unwrap_or_else(|e| {
                    self.status = e;
                    0
                });
            self.corpus = Some(CorpusView {
                kind: kind.clone(),
                query: query.clone(),
                total,
                ..Default::default()
            });
        }
        let list = self.corpus.as_ref().unwrap();
        let count_str = format!("共 {} 条", list.total);
        let mut pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(tabs))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.muted))
                            .child(count_str),
                    ),
            )
            .child(input_box(dark, &self.forms.filter))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(pal.border))
                    .bg(rgb(pal.subtle))
                    .child(input_box(dark, &self.forms.term))
                    .child(input_box(dark, &self.forms.translation))
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(
                                ubtn(
                                    cx,
                                    dark,
                                    Btn::Primary,
                                    "+ 手动添加",
                                    |this, _, _, cx| this.add_entry(cx),
                                )
                                .flex_1(),
                            )
                            .child(ubtn(
                                cx,
                                dark,
                                Btn::Outline,
                                "导出 MD",
                                move |this, _, _, cx| {
                                    if let Some(dest) = rfd::FileDialog::new()
                                        .set_file_name("语料库.md")
                                        .save_file()
                                    {
                                        let (db, kind, query) =
                                            (this.db.clone(), kind.clone(), query.clone());
                                        this.background(
                                            "正在导出语料库…",
                                            move || {
                                                db.export_corpus(kind.as_deref(), &query, &dest)
                                                    .map(|_| "已导出语料库".into())
                                            },
                                            cx,
                                        );
                                    }
                                },
                            )),
                    ),
            );
        if let Some(entry) = &list.detail {
            let detail_view = div()
                .id("corpus-detail")
                .flex_1()
                .min_h_0()
                .pr(px(10.))
                .overflow_y_scroll()
                .child(Self::corpus_card(dark, entry.clone(), true, cx));
            pane = pane.child(
                scrollbar::vscroll_box(
                    "corpus-detail-scroll",
                    &list.detail_scroll,
                    dark,
                    false,
                    detail_view,
                )
                .flex_1()
                .min_h_0(),
            );
        } else if list.total == 0 {
            pane = pane.child(
                div()
                    .p_4()
                    .text_center()
                    .text_size(px(12.))
                    .text_color(rgb(pal.muted))
                    .child("暂无匹配的语料条目"),
            );
        } else {
            let rows_list = uniform_list(
                "corpus-rows",
                list.total,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let dark = this.dark;
                    let Some(list) = &mut this.corpus else {
                        return Vec::new();
                    };
                    if range.start < list.start || range.end > list.start + list.rows.len() {
                        list.start = range.start.saturating_sub(8);
                        list.rows = this
                            .db
                            .corpus_page(
                                list.kind.as_deref(),
                                &list.query,
                                list.start,
                                48.max(range.len() + 8),
                            )
                            .unwrap_or_else(|e| {
                                this.status = e;
                                Vec::new()
                            });
                    }
                    range
                        .filter_map(|i| list.rows.get(i - list.start).cloned())
                        .map(|item| Self::corpus_card(dark, item, false, cx))
                        .collect()
                }),
            )
            .flex_1()
            .min_h_0();
            pane = pane.child(
                scrollbar::uniform_scroll_box(
                    "corpus-rows-scroll",
                    &list.rows_scroll,
                    dark,
                    false,
                    rows_list,
                )
                .flex_1()
                .min_h_0(),
            );
        }
        pane.into_any_element()
    }
}
