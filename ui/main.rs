#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod annotations;
mod assistant;
mod btw_window;
mod corpus;
mod figure_window;
mod graph;
mod input;
mod markdown;
mod math_render;
mod notes;
mod panels;
mod reader;
mod scrollbar;
mod selectable_text;
mod selection;
mod settings;
mod theme;
mod translated_selection;
mod viewport;
use gpui::{Context, prelude::*, *};
use input::TextInput;
use paperloom_core::{
    db::{Database, PaperFilter, PaperListItem},
    fs_manager,
    pdf::{self, Paper, Rect},
    translate::{
        self,
        client::Config,
        delta::{self, Delta},
    },
};
use reader::Reader;
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use theme::{Btn, Palette, chip, input_box, seg_tab, ubtn, ubtn_id};
const ACCENT: u32 = 0x4f46e5;
const LEFT_HANDLE_W: f32 = 8.;
const RIGHT_HANDLE_W: f32 = 10.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TransEngine {
    FastFree,
    AiBatch,
    FastPrecise,
    AiPrecise,
}
impl TransEngine {
    fn from_setting(s: Option<&str>) -> Self {
        match s {
            Some("ai_batch") => Self::AiBatch,
            Some("fast_precise") => Self::FastPrecise,
            Some("ai_precise") => Self::AiPrecise,
            _ => Self::FastFree,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::FastFree => "fast_free",
            Self::AiBatch => "ai_batch",
            Self::FastPrecise => "fast_precise",
            Self::AiPrecise => "ai_precise",
        }
    }
    fn ai(self) -> bool {
        matches!(self, Self::AiBatch | Self::AiPrecise)
    }
    fn precise(self) -> bool {
        matches!(self, Self::FastPrecise | Self::AiPrecise)
    }
    fn short_name(self) -> &'static str {
        match self {
            Self::FastFree => "极速免费翻译",
            Self::AiBatch => "AI 批量精翻",
            Self::FastPrecise => "公式保护翻译",
            Self::AiPrecise => "AI 公式精翻",
        }
    }
    fn button_label(self, wide: bool, compact: bool) -> &'static str {
        match (self, wide, compact) {
            (Self::FastFree, true, _) => "⚡ 极速全文翻译",
            (Self::FastFree, false, true) => "⚡ 翻译",
            (Self::FastFree, false, false) => "⚡ 全文翻译",
            (Self::AiBatch, true, _) => "✨ AI 批量精翻",
            (Self::AiBatch, false, true) => "✨ AI译",
            (Self::AiBatch, false, false) => "✨ AI 精翻",
            (Self::FastPrecise, true, _) => "🎯 公式保护翻译",
            (Self::FastPrecise, false, true) => "🎯 公式译",
            (Self::FastPrecise, false, false) => "🎯 公式翻译",
            (Self::AiPrecise, true, _) => "🧪 AI 公式精翻",
            (Self::AiPrecise, false, true) => "🧪 AI式",
            (Self::AiPrecise, false, false) => "🧪 AI公式译",
        }
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
#[inline(never)]
fn dclick_box(
    el: Stateful<Div>,
    cx: &mut Context<Desktop>,
    click: Box<dyn Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static>,
) -> Stateful<Div> {
    el.on_click(cx.listener(move |this, e: &ClickEvent, w, cx| click(this, e, w, cx)))
}
#[inline(always)]
fn dclick(
    el: Stateful<Div>,
    cx: &mut Context<Desktop>,
    click: impl Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    dclick_box(el, cx, Box::new(click))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Modal {
    JumpPage,
    Providers,
    Glossary,
    General,
    Metadata(i64),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Chat,
    Figures,
    Notes,
    Map,
    Corpus,
}
struct Desktop {
    db: Arc<Database>,
    dir: PathBuf,
    config: PathBuf,
    migrating: bool,
    importing: usize,
    papers: Vec<PaperListItem>,
    total: usize,
    library_total: usize,
    uncategorized_total: usize,
    folder_counts: HashMap<i64, usize>,
    start: usize,
    tag: Option<i64>,
    tags: Vec<paperloom_core::db::Tag>,
    selected_tags: Vec<i64>,
    folded_folders: std::collections::HashSet<i64>,
    left_tab: u8,
    read_status: Option<String>,
    tabs: Vec<PaperListItem>,
    reader: Option<Reader>,
    focus: FocusHandle,
    search: Entity<TextInput>,
    entry: Entity<TextInput>,
    query: String,
    generation: u64,
    left: bool,
    sidebar_width: f32,
    panel_width: f32,
    resize: Option<bool>,
    right: bool,
    dark: bool,
    pinned: bool,
    highlight_color: u32,
    highlight_lock: bool,
    highlight_underline: bool,
    logs: std::collections::VecDeque<String>,
    show_logs: bool,
    toasts: Vec<(u64, String)>,
    toast_seq: u64,
    modal: Option<Modal>,
    show_trans_menu: bool,
    pending_engine: Option<TransEngine>,
    trans_menu_anchor: Option<Point<Pixels>>,
    trans_engine: TransEngine,
    trans_job_engine: HashMap<i64, TransEngine>,
    show_templates: bool,
    paper_menu: Option<(i64, Point<Pixels>)>,
    dual_vertical: bool,
    split: [f32; 2],
    spread: bool,
    reader_drag: Option<viewport::Drag>,
    dual_sync: bool,
    trans_pct: HashMap<i64, u8>,
    creating_folder: Option<Option<i64>>,
    adding_tag: bool,
    panel: Panel,
    mode: usize,
    status: String,
    zoom: f32,
    gesture: selection::Gestures,
    zoom_timer: Option<Task<()>>,
    assistant: assistant::Assistant,
    corpus: Option<corpus::CorpusView>,
    jobs: HashMap<i64, translate::Control>,
    busy: bool,
    search_timer: Option<Task<()>>,
    map: graph::View,
    collapsed: std::collections::HashSet<usize>,
    note_timer: Option<Task<()>>,
    edit_original: Option<String>,
    drafts: HashMap<i64, String>,
    forms: settings::Forms,
    settings: HashMap<String, String>,
    folder: Option<i64>,
    folders: Vec<paperloom_core::db::Folder>,
    pub(crate) scale_factor: f32,
    pub(crate) notes_scroll: ScrollHandle,
    pub(crate) toc_scroll: ScrollHandle,
    pub(crate) annos_scroll: ScrollHandle,
    pub(crate) lib_filters_scroll: ScrollHandle,
    pub(crate) papers_scroll: UniformListScrollHandle,
    pub(crate) sel_live_scroll: ScrollHandle,
    pub(crate) sel_trans_scroll: ScrollHandle,
    pub(crate) append_dock_scroll: ScrollHandle,
    pub(crate) ro_selection: selectable_text::SelectionController,
    pub(crate) hover_link: Option<String>,
    pub(crate) assistant_font_size: f32,
}
pub(crate) const DEFAULT_ASSISTANT_FONT_SIZE: f32 = 12.0;
pub(crate) const MIN_ASSISTANT_FONT_SIZE: f32 = 10.0;
pub(crate) const MAX_ASSISTANT_FONT_SIZE: f32 = 22.0;
impl Desktop {
    fn new(
        db: Arc<Database>,
        dir: PathBuf,
        config: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let settings = db.get_all_settings().unwrap_or_default();
        let dark = settings.get("theme").is_some_and(|s| s == "dark");
        let trans_engine =
            TransEngine::from_setting(settings.get("trans_engine").map(String::as_str));
        let assistant_font_size = settings
            .get("assistant_font_size")
            .and_then(|s| s.parse::<f32>().ok())
            .map(|v| {
                v.round()
                    .clamp(MIN_ASSISTANT_FONT_SIZE, MAX_ASSISTANT_FONT_SIZE)
            })
            .unwrap_or(DEFAULT_ASSISTANT_FONT_SIZE);
        let search = cx.new(|cx| TextInput::new("搜索文献、正文、笔记", dark, cx));
        let entry = cx.new(|cx| TextInput::new("输入笔记", dark, cx));
        cx.observe(&entry, |this, field, cx| {
            if this.forms.editing.is_none() || field.read(cx).composing() {
                return;
            }
            this.note_timer = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    this.flush_edit(cx);
                    cx.notify();
                });
            }));
        })
        .detach();
        cx.observe(&search, |this, input, cx| {
            let value = input.read(cx).content.to_string();
            if value == this.query {
                return;
            }
            this.query = value;
            this.search_timer = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let _ = view.update(cx, |this, cx| this.refresh(cx));
            }));
        })
        .detach();
        let mut this = Self {
            gesture: Default::default(),
            zoom_timer: None,
            assistant: Default::default(),
            corpus: None,
            map: Default::default(),
            collapsed: Default::default(),
            note_timer: None,
            edit_original: None,
            drafts: Default::default(),
            forms: settings::Forms::new(cx, dark),
            db,
            dir,
            config,
            migrating: false,
            importing: 0,
            papers: vec![],
            total: 0,
            library_total: 0,
            uncategorized_total: 0,
            folder_counts: HashMap::new(),
            start: 0,
            tag: None,
            tags: vec![],
            selected_tags: vec![],
            folded_folders: Default::default(),
            left_tab: 0,
            read_status: None,
            tabs: vec![],
            reader: None,
            focus,
            search,
            entry,
            query: String::new(),
            generation: 0,
            left: true,
            sidebar_width: 244.,
            panel_width: 320.,
            resize: None,
            right: false,
            dark,
            pinned: false,
            highlight_color: 0xffe066,
            highlight_lock: false,
            highlight_underline: false,
            logs: std::collections::VecDeque::with_capacity(64),
            show_logs: false,
            toasts: vec![],
            toast_seq: 0,
            modal: None,
            show_trans_menu: false,
            pending_engine: None,
            trans_menu_anchor: None,
            trans_engine,
            trans_job_engine: HashMap::new(),
            show_templates: false,
            paper_menu: None,
            dual_vertical: false,
            split: [0.5; 2],
            spread: false,
            reader_drag: None,
            dual_sync: true,
            trans_pct: HashMap::new(),
            creating_folder: None,
            adding_tag: false,
            panel: Panel::Chat,
            mode: 0,
            status: "就绪".into(),
            zoom: 1.,
            jobs: HashMap::new(),
            busy: false,
            settings,
            search_timer: None,
            folder: None,
            folders: vec![],
            scale_factor: window.scale_factor(),
            notes_scroll: ScrollHandle::new(),
            toc_scroll: ScrollHandle::new(),
            annos_scroll: ScrollHandle::new(),
            lib_filters_scroll: ScrollHandle::new(),
            papers_scroll: UniformListScrollHandle::new(),
            sel_live_scroll: ScrollHandle::new(),
            sel_trans_scroll: ScrollHandle::new(),
            append_dock_scroll: ScrollHandle::new(),
            ro_selection: selectable_text::SelectionController::new(),
            hover_link: None,
            assistant_font_size,
        };
        this.select_model("");
        cx.observe(&this.forms.model_search, |this, _, cx| {
            this.forms.model_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        })
        .detach();
        this.observe_provider_inputs(cx);
        cx.observe(&this.forms.pages, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&this.forms.jump_page, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&this.forms.filter, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&this.forms.glossary_filter, |_, _, cx| cx.notify())
            .detach();
        this.refresh(cx);

        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                if this.modal == Some(Modal::Providers) && !this.discard_provider_changes(cx) {
                    return false;
                }
                let saved = this.flush_edit(cx);
                if !saved {
                    cx.notify();
                }
                saved
            })
            .unwrap_or(true)
        });
        cx.on_release(|this, cx| {
            for job in this.jobs.values() {
                job.stop();
            }
            this.flush_edit(cx);
            this.release(cx);
        })
        .detach();
        this
    }
    fn bg(&self) -> Hsla {
        rgb(Palette::of(self.dark).bg).into()
    }
    fn dismiss_translation_menu(&mut self, cx: &mut Context<Self>) {
        self.show_trans_menu = false;
        self.pending_engine = None;
        self.forms.ignore = false;
        self.forms
            .pages
            .update(cx, |f, cx| f.set(String::new(), cx));
        cx.notify();
    }
    fn set_trans_engine(&mut self, engine: TransEngine) {
        self.trans_engine = engine;
        let val = engine.as_str().to_owned();
        self.settings.insert("trans_engine".into(), val.clone());
        let _ = self.db.set_setting("trans_engine", &val);
    }
    pub(crate) fn set_assistant_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        let clamped = size
            .round()
            .clamp(MIN_ASSISTANT_FONT_SIZE, MAX_ASSISTANT_FONT_SIZE);
        if (clamped - self.assistant_font_size).abs() < 0.01 {
            return;
        }
        self.assistant_font_size = clamped;
        let val = format!("{clamped:.0}");
        self.settings
            .insert("assistant_font_size".into(), val.clone());
        let _ = self.db.set_setting("assistant_font_size", &val);
        cx.notify();
    }
    fn sync_input_theme(&mut self, cx: &mut Context<Self>) {
        let dark = self.dark;
        self.search.update(cx, |field, cx| field.set_dark(dark, cx));
        self.entry.update(cx, |field, cx| field.set_dark(dark, cx));
        self.forms.set_dark(dark, cx);
    }
    fn push_log(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.logs.len() >= 64 {
            self.logs.pop_front();
        }
        self.logs.push_back(msg);
    }
    fn toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let msg = msg.into();
        self.status = msg.clone();
        self.push_log(msg.clone());
        self.toast_seq += 1;
        let id = self.toast_seq;
        if self.toasts.len() >= 3 {
            self.toasts.remove(0);
        }
        self.toasts.push((id, msg));
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3200))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.toasts.retain(|(tid, _)| *tid != id);
                cx.notify();
            });
        })
        .detach();
    }
    fn filter(&self, start: usize) -> PaperFilter {
        PaperFilter {
            query: Some(self.query.clone()),
            pinned_only: Some(self.pinned),
            folder_id: self.folder,
            tag_id: self.tag,
            tag_ids: self.selected_tags.clone(),
            read_status: self.read_status.clone(),
            limit: Some(64),
            offset: Some(start as u32),
        }
    }
    fn fetch_rows(&mut self, start: usize) {
        match self.db.list_papers(self.filter(start)) {
            Ok(items) => {
                self.papers = items;
                self.start = start;
            }
            Err(e) => self.status = e,
        }
    }
    fn reset_filters(&mut self, cx: &mut Context<Self>) {
        self.folder = None;
        self.tag = None;
        self.selected_tags.clear();
        self.read_status = None;
        self.pinned = false;
        if !self.query.is_empty() {
            self.query.clear();
            self.search.update(cx, |s, cx| s.set(String::new(), cx));
        }
        self.refresh(cx);
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.corpus = None;
        self.folders = self.db.list_folders().unwrap_or_default();
        self.tags = self.db.list_tags().unwrap_or_default();
        if let Some(fid) = self.folder
            && fid > 0
            && !self.folders.iter().any(|f| f.id == fid)
        {
            self.folder = None;
        }
        if let Ok((all_n, uncat_n, direct)) = self.db.folder_counts() {
            self.library_total = all_n;
            self.uncategorized_total = uncat_n;
            let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
            for f in &self.folders {
                if let Some(pid) = f.parent_id {
                    children.entry(pid).or_default().push(f.id);
                }
            }
            let mut recursive = HashMap::new();
            fn count_sub(
                id: i64,
                direct: &HashMap<i64, usize>,
                children: &HashMap<i64, Vec<i64>>,
                memo: &mut HashMap<i64, usize>,
                depth: usize,
            ) -> usize {
                if let Some(&v) = memo.get(&id) {
                    return v;
                }
                if depth > 64 {
                    return 0;
                }
                let mut sum = direct.get(&id).copied().unwrap_or(0);
                if let Some(kids) = children.get(&id) {
                    for &k in kids {
                        sum += count_sub(k, direct, children, memo, depth + 1);
                    }
                }
                memo.insert(id, sum);
                sum
            }
            for f in &self.folders {
                count_sub(f.id, &direct, &children, &mut recursive, 0);
            }
            self.folder_counts = recursive;
        }
        match self.db.count_papers(&self.filter(0)) {
            Ok(n) => {
                self.total = n;
                self.fetch_rows(0);
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }
    fn release(&mut self, cx: &mut App) {
        self.cancel_lookup();
        self.release_previews(cx);
        if let Some(mut r) = self.reader.take() {
            for (_, image) in r.tiles.drain() {
                cx.drop_image(image, None);
            }
        }
    }
    fn import(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.importing += 1;
        let root = self.dir.clone();
        let db = self.db.clone();
        let folder = self.folder.filter(|&id| id > 0);
        let ocr = self
            .settings
            .get("ocr_scanned")
            .is_none_or(|s| s != "false");
        self.status = "正在导入文献…".into();
        cx.notify();
        let (enriched, updates) = async_channel::unbounded();
        let bg = cx.background_executor().clone();
        let bg_inner = bg.clone();
        let task = bg.spawn(async move {
            let paths = paths
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            let mut first = None;
            let mut added = 0usize;
            let mut existed = 0usize;
            let mut failed = vec![];
            let imports = fs_manager::import_pdf_paths(&db, &root, &paths, folder)?;
            for item in imports {
                if !item.already_existed || item.paper.page_count == 0 {
                    match pdf::parser::parse(std::path::Path::new(&item.original_path), ocr)
                        .and_then(|doc| {
                            doc.ingest(&db, item.paper.id)?;
                            let _ = doc.save_layout(&db, item.paper.id);
                            Ok(())
                        }) {
                        Ok(()) => {
                            added += 1;
                            let db = db.clone();
                            let id = item.paper.id;
                            let signal = enriched.clone();
                            bg_inner
                                .spawn(async move {
                                    if let Ok(Some(before)) = db.metadata(id)
                                        && matches!(
                                            paperloom_core::metadata::enrich(&db, &before).await,
                                            Ok(true)
                                        )
                                    {
                                        let _ = signal.send(id).await;
                                    }
                                })
                                .detach();
                        }
                        Err(e) => {
                            failed.push(e);
                            continue;
                        }
                    }
                } else {
                    existed += 1;
                }
                first.get_or_insert(item.paper.id);
            }
            Ok::<_, String>((first, added, existed, failed))
        });
        cx.spawn(async move |view, cx| {
            while let Ok(id) = updates.recv().await {
                let _ = view.update(cx, |this, cx| this.change_item(id, Ok(()), cx));
            }
        })
        .detach();
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.importing = this.importing.saturating_sub(1);
                this.refresh(cx);
                match result {
                    Ok((first, n, existed, failed)) => {
                        let opened = first.and_then(|id| this.db.paper_item(id).ok());
                        let outside_folder = opened.as_ref().is_some_and(|p| {
                            this.folder
                                .is_some_and(|fid| fid > 0 && p.folder_id != Some(fid))
                        });
                        if let Some(p) = opened {
                            this.open(p, cx);
                        }
                        let msg = if !failed.is_empty() {
                            format!("导入 {n} 篇，{} 篇失败 · {}", failed.len(), failed[0])
                        } else if n > 0 && existed > 0 {
                            format!("已导入 {n} 篇新文献，{existed} 篇已在库中")
                        } else if n > 0 {
                            format!("已导入 {n} 篇新文献")
                        } else if existed > 0 {
                            if outside_folder {
                                "该文献已在库中（不在当前文件夹），已为您打开".into()
                            } else {
                                "该文献已在库中，已为您打开".into()
                            }
                        } else {
                            "未找到可导入的 PDF 文件".into()
                        };
                        this.toast(msg, cx);
                    }
                    Err(e) => this.toast(format!("导入失败：{e}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn open(&mut self, p: PaperListItem, cx: &mut Context<Self>) {
        self.open_at(p, None, cx);
    }
    fn open_at(&mut self, mut p: PaperListItem, page: Option<usize>, cx: &mut Context<Self>) {
        if self.reader.as_ref().is_some_and(|r| r.item.id == p.id) {
            if let Some(pg) = page
                && let Some(r) = &mut self.reader
            {
                r.jump(pg);
            }
            cx.notify();
            return;
        }
        if !self.flush_edit(cx) {
            cx.notify();
            return;
        }
        if p.read_status == "unread"
            && self
                .db
                .update_paper_reading_state(p.id, None, Some("reading".into()), None, None)
                .is_ok()
        {
            p.read_status = "reading".into();
            for item in &mut self.papers {
                if item.id == p.id {
                    item.read_status = "reading".into();
                }
            }
        }
        if let Some(r) = &self.reader
            && self.forms.editing.is_none()
        {
            self.drafts
                .insert(r.item.id, self.entry.read(cx).content.to_string());
        }
        let draft = self.drafts.remove(&p.id).unwrap_or_default();
        self.entry.update(cx, |f, cx| f.set(draft, cx));
        self.edit_original = None;
        self.collapsed.clear();
        self.map = Default::default();
        self.gesture = Default::default();
        self.reader_drag = None;
        self.hover_link = None;
        self.assistant.active_btw = None;
        self.forms.editing = None;
        self.paper_menu = None;
        for field in [
            &self.forms.question,
            &self.forms.follow_up,
            &self.forms.comment,
            &self.forms.btw_input,
        ] {
            field.update(cx, |f, cx| f.set(String::new(), cx));
        }
        self.pending_engine = None;
        self.forms.ignore = false;
        self.forms
            .pages
            .update(cx, |f, cx| f.set(String::new(), cx));
        self.generation += 1;
        let revision = self.generation;
        self.release(cx);
        self.busy = true;
        self.status = "正在打开…".into();
        if !self.tabs.iter().any(|t| t.id == p.id) {
            self.tabs.push(p.clone());
        }
        let db = self.db.clone();
        let dir = self.dir.join("papers").join(&p.file_hash);
        let ocr = self
            .settings
            .get("ocr_scanned")
            .is_none_or(|v| v != "false");
        let task = cx
            .background_executor()
            .spawn(async move { Reader::load(p, db, dir, ocr) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if revision != this.generation {
                    return;
                }
                this.busy = false;
                match result {
                    Ok(mut reader) => {
                        reader.vertical = this.dual_vertical;
                        reader.independent = if this.dual_sync {
                            None
                        } else {
                            Some((reader.page, reader.scroll, reader.x))
                        };
                        if let Some(page) = page {
                            reader.jump(page);
                        }
                        if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == reader.item.id) {
                            *tab = reader.item.clone();
                        }
                        this.status = reader.item.title.clone();
                        this.mode = if reader.translated() { 1 } else { 0 };
                        this.reader = Some(reader);
                    }
                    Err(e) => this.toast(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn close(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.reader.as_ref().is_some_and(|r| r.item.id == id) && !self.flush_edit(cx) {
            cx.notify();
            return;
        }
        self.drafts.remove(&id);
        if self
            .assistant
            .translated
            .as_ref()
            .is_some_and(|v| v.0 == id)
        {
            self.assistant.translated = None;
        }
        if self
            .assistant
            .align_hint
            .as_ref()
            .is_some_and(|v| v.0 == id)
        {
            self.assistant.align_hint = None;
        }
        self.tabs.retain(|p| p.id != id);
        if self.reader.as_ref().is_some_and(|r| r.item.id == id) || self.busy {
            self.generation += 1;
            self.busy = false;
            self.forms.editing = None;
            self.map.expanded = false;
            self.release(cx);
            if let Some(p) = self.tabs.last().cloned() {
                self.open(p, cx);
            } else {
                self.status = "就绪".into();
                // Allow GPUI to reap dropped D3D11 textures on the next draw before trimming OS heap
                let db = self.db.clone();
                cx.spawn(async move |view, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                    let empty = view
                        .update(cx, |this, _| this.reader.is_none() && this.tabs.is_empty())
                        .unwrap_or(false);
                    if empty {
                        db.shrink_memory();
                        pdf::renderer::trim_process_memory();
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }
    fn set_zoom(&mut self, z: f32, cx: &mut Context<Self>) {
        self.zoom = z.clamp(0.15, 3.);
        self.zoom_timer = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.zoom_timer = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn folder_tree(
        &self,
        parent: Option<i64>,
        depth: usize,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let dark = self.dark;
        let pal = Palette::of(dark);
        for f in self.folders.iter().filter(|f| f.parent_id == parent) {
            let id = f.id;
            let has_kids = self.folders.iter().any(|c| c.parent_id == Some(id));
            let folded = self.folded_folders.contains(&id);
            let active = Some(id) == self.folder;
            let mut row = div()
                .id(("folder", id as usize))
                .flex()
                .items_center()
                .gap_1()
                .pl(px((6 + depth * 12).min(64) as f32))
                .pr_1()
                .py(px(3.))
                .rounded_md();
            row = if active {
                row.bg(rgb(pal.accent_soft))
                    .text_color(rgb(pal.accent_text))
            } else {
                theme::hover_bg(row, pal.hover)
            };
            if has_kids {
                row = row.child(ubtn_id(
                    cx,
                    dark,
                    ("ffold", id as usize),
                    Btn::Ghost,
                    if folded { "▶" } else { "▼" },
                    move |this, _, _, cx| {
                        if !this.folded_folders.remove(&id) {
                            this.folded_folders.insert(id);
                        }
                        cx.notify();
                    },
                ));
            }
            let count = self.folder_counts.get(&id).copied().unwrap_or(0);
            row = row
                .child(dclick(
                    div()
                        .id(("fbtn", id as usize))
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .truncate()
                                .child(format!("📁 {}", f.name)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(10.5))
                                .text_color(rgb(if active { pal.accent_text } else { pal.muted }))
                                .child(count.to_string()),
                        ),
                    cx,
                    move |this, _, _, cx| {
                        this.folder = (this.folder != Some(id)).then_some(id);
                        this.refresh(cx);
                    },
                ))
                .child(ubtn_id(
                    cx,
                    dark,
                    ("fadd", id as usize),
                    Btn::Ghost,
                    "+",
                    move |this, _, window, cx| {
                        this.creating_folder = Some(Some(id));
                        this.forms
                            .folder
                            .update(cx, |v, cx| v.set(String::new(), cx));
                        window.focus(&this.forms.folder.focus_handle(cx), cx);
                        cx.notify();
                    },
                ))
                .child(ubtn_id(
                    cx,
                    dark,
                    ("fdel", id as usize),
                    Btn::Ghost,
                    "×",
                    move |this, _, _, cx| {
                        if let Err(e) = this.db.delete_folder(id) {
                            this.status = e;
                        } else if this.folder == Some(id) {
                            this.folder = None;
                        }
                        this.refresh(cx);
                    },
                ));
            out.push(row.into_any_element());
            if has_kids && !folded {
                self.folder_tree(Some(id), depth + 1, out, cx);
            }
        }
    }

    fn library(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let selected = self.reader.as_ref().map(|r| r.item.id);
        let anno_count = self
            .reader
            .as_ref()
            .map_or(0, |r| r.annotations.iter().count());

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
                self.left_tab == 0,
                "文献库",
                |this, _, _, cx| {
                    this.left_tab = 0;
                    cx.notify();
                },
            ))
            .child(seg_tab(
                cx,
                dark,
                self.left_tab == 1,
                "目录",
                |this, _, _, cx| {
                    this.left_tab = 1;
                    cx.notify();
                },
            ))
            .child(seg_tab(
                cx,
                dark,
                self.left_tab == 2,
                if anno_count > 0 {
                    format!("批注({anno_count})")
                } else {
                    "批注".into()
                },
                |this, _, _, cx| {
                    this.left_tab = 2;
                    cx.notify();
                },
            ));

        let panel = div()
            .flex()
            .flex_col()
            .bg(rgb(pal.surface))
            .border_r_1()
            .border_color(rgb(pal.border))
            .w(px(width))
            .flex_none()
            .child(tab_bar);

        if self.left_tab == 1 {
            let mut toc_list = div()
                .id("left-toc")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_2()
                .flex()
                .flex_col()
                .gap_0p5();
            if let Some(r) = &self.reader {
                if r.doc.toc.is_empty() {
                    toc_list = toc_list.child(
                        div()
                            .p_4()
                            .text_center()
                            .text_size(px(12.))
                            .text_color(rgb(pal.muted))
                            .child("该文献未包含内嵌书签目录"),
                    );
                } else {
                    for (i, t) in r.doc.toc.iter().enumerate() {
                        let page = t.page;
                        toc_list = toc_list.child(dclick(
                            div()
                                .id(("ltoc", i))
                                .pl(px((8 + t.level * 12).min(64) as f32))
                                .pr_2()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_size(px(12.))
                                .text_color(rgb(pal.text_sec))
                                .hover(move |s| {
                                    s.bg(rgb(pal.accent_soft)).text_color(rgb(pal.accent_text))
                                })
                                .child(div().flex_1().min_w_0().truncate().child(t.title.clone()))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(pal.muted))
                                        .child(format!("P.{page}")),
                                ),
                            cx,
                            move |this, _, _, cx| {
                                if let Some(r) = &mut this.reader {
                                    r.push_jump_history();
                                    r.jump(page);
                                }
                                cx.notify();
                            },
                        ));
                    }
                }
            } else {
                toc_list = toc_list.child(
                    div()
                        .p_4()
                        .text_center()
                        .text_size(px(12.))
                        .text_color(rgb(pal.muted))
                        .child("打开文献后查看目录"),
                );
            }
            return panel.child(
                scrollbar::vscroll_box("left-toc-scroll", &self.toc_scroll, dark, false, toc_list)
                    .flex_1()
                    .min_h_0(),
            );
        }

        if self.left_tab == 2 {
            let mut alist = div()
                .id("left-annos")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_2()
                .flex()
                .flex_col()
                .gap_2();
            if let Some(r) = &self.reader {
                if anno_count == 0 {
                    alist = alist.child(
                        div()
                            .p_4()
                            .text_center()
                            .text_size(px(12.))
                            .text_color(rgb(pal.muted))
                            .child("暂无批注，在正文中划选或框选即可创建"),
                    );
                } else {
                    for (i, a) in r.annotations.iter().enumerate() {
                        let id = a.id;
                        let col = u32::from_str_radix(a.color.trim_start_matches('#'), 16)
                            .unwrap_or(0xffe066);
                        let mut dots = div().flex().items_center().gap_1();
                        for c in [0xffe066u32, 0x86efac, 0x93c5fd, 0xfca5a5, 0xddd6fe] {
                            let mut dot = div()
                                .id(("ac", (i << 4) | (c as usize & 0xf)))
                                .size(px(13.))
                                .rounded_full()
                                .cursor_pointer()
                                .bg(rgb(c));
                            if c == col {
                                dot = dot.border_1().border_color(rgb(pal.text));
                            }
                            dots = dots.child(dclick(dot, cx, move |this, _, _, cx| {
                                this.edit_annotation(id, Some(format!("#{c:06x}")), None, cx);
                            }));
                        }
                        let kind_label = match a.kind.as_str() {
                            "area" => "区域",
                            "underline" => "下划线",
                            _ => "高亮",
                        };
                        let apage = a.page as usize;
                        let aquote = a.quote.clone();
                        let acomment = a.comment.clone();
                        let mut card = div()
                            .id(("lanno-card", i))
                            .p_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(pal.border))
                            .border_l_4()
                            .bg(rgb(pal.subtle))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(dclick(
                                div()
                                    .id(("lanno", i))
                                    .cursor_pointer()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .hover(move |d| d.text_color(rgb(pal.accent_text)))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(chip(
                                                format!("P.{apage}"),
                                                pal.accent_soft,
                                                pal.accent_text,
                                            ))
                                            .child(chip(kind_label, pal.surface, pal.muted))
                                            .child(
                                                div()
                                                    .w(px(10.))
                                                    .h(px(10.))
                                                    .rounded_full()
                                                    .bg(rgb(col)),
                                            ),
                                    )
                                    .child(div().text_size(px(12.)).child(a.quote.clone())),
                                cx,
                                move |this, _, _, cx| {
                                    this.locate_annotation(id, Some(apage), cx);
                                },
                            ))
                            .when(!a.comment.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.muted))
                                        .child(a.comment.clone()),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(dots)
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1()
                                            .child(ubtn_id(cx, dark, ("anote", i), Btn::Outline, "摘", move |this, _, _, cx| {
                                                if this.flush_edit(cx)
                                                    && let Some(r) = &this.reader
                                                {
                                                    let cmt = if acomment.trim().is_empty() {
                                                        String::new()
                                                    } else {
                                                        format!("\n  > {}", acomment.trim())
                                                    };
                                                    let md = format!(
                                                        "{}\n\n- [P.{apage} 批注](pl://jump?page={apage}&anno={id}) {}{cmt}",
                                                        r.note.trim_end(),
                                                        aquote.trim()
                                                    );
                                                    this.write_note(md.trim(), cx);
                                                    this.panel = Panel::Notes;
                                                    this.right = true;
                                                    this.toast("已将批注摘录到笔记", cx);
                                                }
                                            }))
                                            .child(ubtn_id(cx, dark, ("acmt", i), Btn::Outline, "评注", move |this, _, window, cx| {
                                                if let Some(r) = &this.reader
                                                    && let Some(a) = r.annotations.iter().find(|a| a.id == id)
                                                {
                                                    this.gesture.edit_comment = Some(id);
                                                    this.forms.comment.update(cx, |entry, cx| {
                                                        entry.set(a.comment.clone(), cx)
                                                    });
                                                    window.focus(&this.forms.comment.focus_handle(cx), cx);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(ubtn_id(cx, dark, ("adel", i), Btn::Danger, "删", move |this, _, _, cx| {
                                                if this.db.delete_annotation(id).is_ok()
                                                    && let Some(r) = &mut this.reader
                                                {
                                                    r.annotations.remove(id);
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            );
                        if self.gesture.edit_comment == Some(id) {
                            card = card.child(input_box(dark, &self.forms.comment)).child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(ubtn_id(
                                        cx,
                                        dark,
                                        ("asave", i),
                                        Btn::Primary,
                                        "保存评注",
                                        move |this, _, _, cx| {
                                            this.edit_annotation(
                                                id,
                                                None,
                                                Some(
                                                    this.forms.comment.read(cx).content.to_string(),
                                                ),
                                                cx,
                                            );
                                            this.gesture.edit_comment = None;
                                            this.forms
                                                .comment
                                                .update(cx, |f, cx| f.set(String::new(), cx));
                                        },
                                    ))
                                    .child(ubtn_id(
                                        cx,
                                        dark,
                                        ("acancel", i),
                                        Btn::Outline,
                                        "取消",
                                        |this, _, _, cx| {
                                            this.gesture.edit_comment = None;
                                            this.forms
                                                .comment
                                                .update(cx, |f, cx| f.set(String::new(), cx));
                                            cx.notify();
                                        },
                                    )),
                            );
                        }
                        alist = alist.child(card);
                    }
                }
            } else {
                alist = alist.child(
                    div()
                        .p_4()
                        .text_center()
                        .text_size(px(12.))
                        .text_color(rgb(pal.muted))
                        .child("打开文献后查看批注"),
                );
            }
            return panel.child(
                scrollbar::vscroll_box("left-annos-scroll", &self.annos_scroll, dark, false, alist)
                    .flex_1()
                    .min_h_0(),
            );
        }

        // TAB 0: Library (Import bar + Filter section + Virtualized bordered Paper Cards)
        let import_bar = div()
            .p_2()
            .border_b_1()
            .border_color(rgb(pal.border))
            .flex()
            .gap_1p5()
            .child(
                div().flex_1().child(
                    ubtn(cx, dark, Btn::Primary, "+ 导入 PDF", |this, _, _, cx| {
                        if let Some(files) = rfd::FileDialog::new()
                            .add_filter("PDF", &["pdf"])
                            .pick_files()
                        {
                            this.import(files, cx);
                        }
                    })
                    .w_full(),
                ),
            )
            .child(ubtn(
                cx,
                dark,
                Btn::Outline,
                "文件夹",
                |this, _, _, cx| {
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        this.import(vec![path], cx);
                    }
                },
            ));

        let all_active = !self.pinned
            && self.folder.is_none()
            && self.selected_tags.is_empty()
            && self.read_status.is_none()
            && self.query.trim().is_empty();
        let mut filters = div()
            .id("lib-filters")
            .max_h(px(230.))
            .overflow_y_scroll()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(rgb(pal.border))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        ubtn_id(
                            cx,
                            dark,
                            "lib-filter-all",
                            if all_active { Btn::Soft } else { Btn::Outline },
                            format!("全部文献 · {}", self.library_total),
                            |this, _, _, cx| {
                                this.reset_filters(cx);
                            },
                        )
                        .flex_1(),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "lib-filter-pin",
                        if self.pinned {
                            Btn::Amber
                        } else {
                            Btn::Outline
                        },
                        "★ 置顶",
                        |this, _, _, cx| {
                            this.pinned = !this.pinned;
                            this.refresh(cx);
                        },
                    )),
            );

        // Read status pills
        let mut states = div().flex().gap_1();
        for (idx, (name, key)) in [
            ("不限", None),
            ("未读", Some("unread")),
            ("在读", Some("reading")),
            ("已读", Some("done")),
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.read_status.as_deref() == key;
            states = states.child(
                ubtn_id(
                    cx,
                    dark,
                    ("lib-status", idx),
                    if active { Btn::Soft } else { Btn::Ghost },
                    name,
                    move |this, _, _, cx| {
                        this.read_status = key.map(str::to_owned);
                        this.refresh(cx);
                    },
                )
                .flex_1()
                .h(px(23.))
                .py_0()
                .rounded_md()
                .text_size(px(11.5))
                .bg(rgb(if active {
                    if dark { pal.accent } else { 0x1e293b }
                } else {
                    pal.hover
                }))
                .text_color(rgb(if active { 0xffffff } else { pal.text_sec })),
            );
        }
        filters = filters.child(states);

        // Folders header + inline creator + tree
        filters = filters.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px_1()
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(pal.muted))
                        .child("文件夹"),
                )
                .child(ubtn_id(
                    cx,
                    dark,
                    "folder-new-btn",
                    Btn::Ghost,
                    "+ 新建",
                    |this, _, window, cx| {
                        this.creating_folder = Some(None);
                        this.forms
                            .folder
                            .update(cx, |v, cx| v.set(String::new(), cx));
                        window.focus(&this.forms.folder.focus_handle(cx), cx);
                        cx.notify();
                    },
                )),
        );
        if let Some(parent_id) = self.creating_folder {
            filters = filters.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input_box(dark, &self.forms.folder)),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "folder-ok",
                        Btn::Primary,
                        "确定",
                        move |this, _, _, cx| {
                            let name = this.forms.folder.read(cx).content.trim().to_owned();
                            this.creating_folder = None;
                            if !name.is_empty() {
                                if let Err(e) = this.db.create_folder(&name, parent_id) {
                                    this.toast(e, cx);
                                } else {
                                    this.refresh(cx);
                                }
                            }
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "folder-cancel",
                        Btn::Ghost,
                        "✕",
                        |this, _, _, cx| {
                            this.creating_folder = None;
                            cx.notify();
                        },
                    )),
            );
        }
        if !self.folders.is_empty() || self.folder.is_some() {
            let mut rows = Vec::new();
            let all_folders_active = self.folder.is_none();
            let mut all_f_row = div()
                .id("folder-all-row")
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .px(px(6.))
                .py(px(3.))
                .rounded_md()
                .cursor_pointer();
            all_f_row = if all_folders_active {
                all_f_row
                    .bg(rgb(pal.accent_soft))
                    .text_color(rgb(pal.accent_text))
            } else {
                theme::hover_bg(all_f_row, pal.hover)
            };
            rows.push(
                dclick(
                    all_f_row
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .truncate()
                                .child("📂 全部文件夹"),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(10.5))
                                .text_color(rgb(if all_folders_active {
                                    pal.accent_text
                                } else {
                                    pal.muted
                                }))
                                .child(self.library_total.to_string()),
                        ),
                    cx,
                    |this, _, _, cx| {
                        this.folder = None;
                        this.refresh(cx);
                    },
                )
                .into_any_element(),
            );
            if self.uncategorized_total > 0 || self.folder == Some(-1) {
                let uncat_active = self.folder == Some(-1);
                let mut uncat_row = div()
                    .id("folder-uncat-row")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded_md()
                    .cursor_pointer();
                uncat_row = if uncat_active {
                    uncat_row
                        .bg(rgb(pal.accent_soft))
                        .text_color(rgb(pal.accent_text))
                } else {
                    theme::hover_bg(uncat_row, pal.hover)
                };
                rows.push(
                    dclick(
                        uncat_row
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .truncate()
                                    .child("📄 未归类"),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(10.5))
                                    .text_color(rgb(if uncat_active {
                                        pal.accent_text
                                    } else {
                                        pal.muted
                                    }))
                                    .child(self.uncategorized_total.to_string()),
                            ),
                        cx,
                        |this, _, _, cx| {
                            this.folder = (this.folder != Some(-1)).then_some(-1);
                            this.refresh(cx);
                        },
                    )
                    .into_any_element(),
                );
            }
            self.folder_tree(None, 0, &mut rows, cx);
            filters = filters.child(div().flex().flex_col().gap_0p5().children(rows));
        }

        // Tags header + inline creator + pills
        filters = filters.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px_1()
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(pal.muted))
                        .child("标签"),
                )
                .child(ubtn_id(
                    cx,
                    dark,
                    "tag-new-btn",
                    Btn::Ghost,
                    "+ 新建",
                    |this, _, window, cx| {
                        this.adding_tag = !this.adding_tag;
                        this.forms
                            .label
                            .update(cx, |v, cx| v.set(String::new(), cx));
                        if this.adding_tag {
                            window.focus(&this.forms.label.focus_handle(cx), cx);
                        }
                        cx.notify();
                    },
                )),
        );
        if self.adding_tag {
            filters = filters.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input_box(dark, &self.forms.label)),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "tag-ok",
                        Btn::Primary,
                        "添加",
                        |this, _, _, cx| {
                            let name = this.forms.label.read(cx).content.trim().to_owned();
                            this.adding_tag = false;
                            if !name.is_empty() {
                                if let Err(e) = this.db.create_tag(&name) {
                                    this.toast(e, cx);
                                } else {
                                    this.refresh(cx);
                                }
                            }
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "tag-cancel",
                        Btn::Ghost,
                        "✕",
                        |this, _, _, cx| {
                            this.adding_tag = false;
                            cx.notify();
                        },
                    )),
            );
        }
        if !self.tags.is_empty() {
            let mut tags = div().flex().flex_wrap().gap_1();
            for t in &self.tags {
                let id = t.id;
                let active = self.selected_tags.contains(&id);
                tags = tags.child(ubtn_id(
                    cx,
                    dark,
                    ("lib-tag", id as usize),
                    if active { Btn::Primary } else { Btn::Outline },
                    format!("#{}", t.name),
                    move |this, _, _, cx| {
                        if let Some(pos) = this.selected_tags.iter().position(|&v| v == id) {
                            this.selected_tags.remove(pos);
                        } else {
                            this.selected_tags.push(id);
                        }
                        this.refresh(cx);
                    },
                ));
            }
            filters = filters.child(tags);
        }

        let list_area: AnyElement = if self.total == 0 {
            let empty_card = if self.library_total > 0 {
                let heading = match self.folder {
                    Some(-1) => "「未归类」下暂无符合条件的文献".to_owned(),
                    Some(fid) => self
                        .folders
                        .iter()
                        .find(|f| f.id == fid)
                        .map(|f| format!("文件夹「{}」下暂无文献", f.name))
                        .unwrap_or_else(|| "当前文件夹下暂无文献".into()),
                    None => "当前筛选条件下暂无文献".to_owned(),
                };
                let hint = if self.folder.is_some_and(|id| id > 0) {
                    "可直接拖入 PDF 到此文件夹，或查看全部文献"
                } else {
                    "试试清除筛选条件，或直接拖入新 PDF"
                };
                div()
                    .w_full()
                    .py_5()
                    .px_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(pal.border_strong))
                    .bg(rgb(pal.subtle))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .text_center()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_sec))
                            .child(heading),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.muted))
                            .child(hint),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "empty-show-all",
                        Btn::Soft,
                        format!("查看全部文献 ({})", self.library_total),
                        |this, _, _, cx| this.reset_filters(cx),
                    ))
            } else {
                div()
                    .w_full()
                    .py_6()
                    .px_3()
                    .rounded_xl()
                    .border_2()
                    .border_dashed()
                    .border_color(rgb(pal.border_strong))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .text_center()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.text_sec))
                            .child("将英文 PDF 直接拖入窗口"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.muted))
                            .child("自动去重、提取元数据与图表"),
                    )
            };
            div()
                .flex_1()
                .min_h_0()
                .p_3()
                .flex()
                .items_start()
                .justify_center()
                .child(empty_card)
                .into_any_element()
        } else {
            let papers_list = uniform_list(
                "papers",
                self.total,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let dark = this.dark;
                    let pal = Palette::of(dark);
                    if range.start < this.start || range.end > this.start + this.papers.len() {
                        this.fetch_rows(range.start.saturating_sub(12));
                    }
                    range
                        .filter_map(|i| {
                            this.papers.get(i.saturating_sub(this.start)).cloned().map(|p| {
                                let id = p.id;
                                let is_active = Some(id) == selected;
                                let authors = serde_json::from_str::<Vec<String>>(&p.authors)
                                    .unwrap_or_default();
                                let author_line = {
                                    let head = authors
                                        .iter()
                                        .take(2)
                                        .cloned()
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    let mut parts = Vec::new();
                                    if !head.is_empty() {
                                        parts.push(if authors.len() > 2 {
                                            format!("{head} et al.")
                                        } else {
                                            head
                                        });
                                    }
                                    if let Some(y) = p.year {
                                        parts.push(y.to_string());
                                    }
                                    if !p.journal.is_empty() {
                                        parts.push(p.journal.clone());
                                    }
                                    parts.join(" · ")
                                };
                                let status_tag = match p.read_status.as_str() {
                                    "done" => "已读",
                                    "reading" => "在读",
                                    _ => "未读",
                                };
                                let mut badges =
                                    div().flex().items_center().gap_1().overflow_hidden();
                                if p.is_pinned {
                                    badges = badges.child(chip(
                                        "★",
                                        if dark { 0x451a03 } else { 0xfef3c7 },
                                        if dark { 0xfcd34d } else { 0xb45309 },
                                    ));
                                }
                                if let Some(&pct) = this.trans_pct.get(&id) {
                                    badges = badges.child(chip(
                                        format!("翻译 {pct}%"),
                                        pal.accent_soft,
                                        pal.accent_text,
                                    ));
                                } else if p.trans_status == "done" {
                                    badges = badges.child(chip(
                                        "已译",
                                        pal.accent_soft,
                                        pal.accent_text,
                                    ));
                                }
                                badges = badges
                                    .child(chip(status_tag, pal.subtle, pal.muted))
                                    .when(p.page_count > 0, |d| {
                                        d.child(chip(
                                            format!("{}/{}页", p.last_page.max(1), p.page_count),
                                            pal.subtle,
                                            pal.muted,
                                        ))
                                    });
                                for &tid in p.tag_ids.iter().take(2) {
                                    if let Some(tag) = this.tags.iter().find(|t| t.id == tid) {
                                        badges = badges.child(chip(
                                            format!("#{}", tag.name),
                                            pal.subtle,
                                            pal.muted,
                                        ));
                                    }
                                }

                                let pcard = div()
                                    .id(("paper", id as usize))
                                    .size_full()
                                    .rounded_lg()
                                    .p_2()
                                    .border_1()
                                    .border_color(rgb(if is_active {
                                        pal.accent
                                    } else {
                                        pal.border
                                    }))
                                    .bg(rgb(if is_active {
                                        pal.accent_soft
                                    } else {
                                        pal.surface
                                    }))
                                    .cursor_pointer()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .justify_between()
                                    .hover(move |d| d.border_color(rgb(pal.accent)))
                                    .child(
                                        div()
                                            .flex()
                                            .items_start()
                                            .justify_between()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(34.))
                                                    .overflow_hidden()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .line_height(px(17.))
                                                    .text_color(rgb(pal.text))
                                                    .child(p.title.clone()),
                                            )
                                            .child(ubtn_id(
                                                cx,
                                                dark,
                                                ("pmore", id as usize),
                                                Btn::Ghost,
                                                "⋯",
                                                move |this, e, _, cx| {
                                                    cx.stop_propagation();
                                                    this.show_trans_menu = false;
                                                    this.paper_menu = if this
                                                        .paper_menu
                                                        .is_some_and(|(cur, _)| cur == id)
                                                    {
                                                        None
                                                    } else {
                                                        Some((id, e.position()))
                                                    };
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .when(!author_line.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgb(pal.muted))
                                                .truncate()
                                                .child(author_line),
                                        )
                                    })
                                    .child(badges);
                                let pcard = theme::dmousedown(
                                    pcard,
                                    MouseButton::Right,
                                    cx,
                                    move |this, e, _, cx| {
                                        this.show_trans_menu = false;
                                        this.paper_menu = Some((id, e.position));
                                        cx.notify();
                                    },
                                );
                                let pcard = dclick(pcard, cx, move |this, _, _, cx| {
                                    this.paper_menu = None;
                                    this.open(p.clone(), cx)
                                });
                                div()
                                    .id(("paper-wrap", id as usize))
                                    .h(px(102.))
                                    .pb_1p5()
                                    .child(pcard)
                            })
                        })
                        .collect::<Vec<_>>()
                }),
            );
            div()
                .flex_1()
                .min_h_0()
                .p_2()
                .flex()
                .flex_col()
                .child(
                    scrollbar::uniform_scroll_box(
                        "papers-scroll",
                        &self.papers_scroll,
                        dark,
                        false,
                        papers_list,
                    )
                    .flex_1()
                    .min_h_0(),
                )
                .into_any_element()
        };

        panel
            .child(import_bar)
            .child(scrollbar::vscroll_box(
                "lib-filters-scroll",
                &self.lib_filters_scroll,
                dark,
                true,
                filters,
            ))
            .child(list_area)
    }
}
impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale_factor = window.scale_factor();
        if self.migrating {
            return div()
                .size_full()
                .bg(self.bg())
                .flex()
                .justify_center()
                .items_center()
                .text_color(rgb(ACCENT))
                .child("正在迁移文献与批注…");
        }
        let dark = self.dark;
        let pal = Palette::of(dark);
        let win_w = f32::from(window.viewport_size().width);
        let win_h = f32::from(window.viewport_size().height);
        let wide = win_w >= 1220.;
        let compact = win_w < 1060.;
        let active_id = self.reader.as_ref().map(|r| r.item.id);
        let running_pct = active_id.and_then(|id| self.trans_pct.get(&id).copied());

        // Clamp rendered sidebar widths on narrow windows so the reader always keeps >= 340 px
        let mut left_w = self.sidebar_width;
        let mut right_w = self.panel_width;
        if self.left && self.right {
            let max_sides = (win_w - 350.).max(380.);
            if left_w + right_w > max_sides {
                let scale = max_sides / (left_w + right_w);
                left_w = (left_w * scale).max(190.);
                right_w = (right_w * scale).max(230.);
            }
        } else if self.left {
            left_w = left_w.min((win_w - 360.).max(195.));
        } else if self.right {
            right_w = right_w.min((win_w - 360.).max(240.));
        }

        // View mode segmented capsule (仅原文 | 双屏对照 | 仅译文)
        let mode_labels = if wide {
            ["仅原文", "双屏对照", "仅译文"]
        } else {
            ["原文", "双屏", "译文"]
        };
        let mut view_seg = div()
            .flex()
            .items_center()
            .flex_none()
            .p(px(2.))
            .rounded_lg()
            .bg(rgb(pal.hover))
            .border_1()
            .border_color(rgb(pal.border))
            .gap(px(2.));
        for (i, name) in mode_labels.into_iter().enumerate() {
            let active = self.mode == i;
            view_seg = view_seg.child(ubtn_id(
                cx,
                dark,
                ("vmode", i),
                if active { Btn::Soft } else { Btn::Ghost },
                name,
                move |this, _, _, cx| {
                    if this.mode != i {
                        if let Some(r) = &mut this.reader {
                            r.selection = None;
                        }
                        this.gesture.cancel_drag();
                        this.gesture.crop = false;
                        this.gesture.captured = None;
                        this.mode = i;
                    }
                    cx.notify();
                },
            ));
        }

        // Full-text translation control (progress bar + stop OR indigo split button)
        let trans_ctl: AnyElement = if let (Some(id), Some(pct)) = (active_id, running_pct) {
            let bar_w = if compact { 36. } else { 52. };
            let job_eng = self
                .trans_job_engine
                .get(&id)
                .copied()
                .unwrap_or(self.trans_engine);
            let prog_prefix = match job_eng {
                TransEngine::FastFree => "极速",
                TransEngine::AiBatch => "AI精翻",
                TransEngine::FastPrecise => "公式译",
                TransEngine::AiPrecise => "AI公式",
            };
            div()
                .h(px(30.))
                .px_2()
                .flex_none()
                .rounded_lg()
                .bg(rgb(pal.accent_soft))
                .border_1()
                .border_color(rgb(pal.accent_border))
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .w(px(bar_w))
                        .h(px(6.))
                        .rounded_full()
                        .bg(rgb(pal.border))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(px((bar_w * (pct.max(4) as f32) / 100.).min(bar_w)))
                                .bg(rgb(pal.accent)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(pal.accent_text))
                        .child(format!("{prog_prefix} {pct}%")),
                )
                .child(ubtn_id(
                    cx,
                    dark,
                    "trans-stop",
                    Btn::Danger,
                    "停止",
                    move |this, _, _, _| {
                        if let Some(job) = this.jobs.get(&id) {
                            job.stop();
                        }
                    },
                ))
                .into_any_element()
        } else {
            let trans_label = self.trans_engine.button_label(wide, compact);
            div()
                .flex()
                .items_center()
                .flex_none()
                .gap(px(2.))
                .child(
                    ubtn_id(
                        cx,
                        dark,
                        "trans-go",
                        Btn::Primary,
                        trans_label,
                        |this, _, _, cx| {
                            if this.reader.is_some() {
                                this.translate(this.trans_engine, cx);
                            } else {
                                this.toast("请先打开一篇 PDF 文献", cx);
                            }
                        },
                    )
                    .h(px(28.)),
                )
                .child(
                    ubtn_id(
                        cx,
                        dark,
                        "trans-menu-btn",
                        if self.show_trans_menu {
                            Btn::Soft
                        } else {
                            Btn::Primary
                        },
                        "▼",
                        |this, e, _, cx| {
                            this.paper_menu = None;
                            this.show_trans_menu = !this.show_trans_menu;
                            if this.show_trans_menu {
                                this.trans_menu_anchor = Some(e.position());
                                this.pending_engine = None;
                            }
                            cx.notify();
                        },
                    )
                    .h(px(28.))
                    .px_2()
                    .text_size(px(10.)),
                )
                .into_any_element()
        };

        let center_tools = div()
            .flex()
            .items_center()
            .flex_none()
            .gap_1p5()
            .child(view_seg)
            .child(ubtn_id(
                cx,
                dark,
                "top-append",
                if self.gesture.append {
                    Btn::Amber
                } else {
                    Btn::Outline
                },
                if self.gesture.fragments.is_empty() {
                    "连翻".into()
                } else {
                    format!("连翻({})", self.gesture.fragments.len())
                },
                |this, _, _, cx| {
                    this.gesture.append = !this.gesture.append;
                    cx.notify();
                },
            ))
            .child(ubtn_id(
                cx,
                dark,
                "top-crop",
                if self.gesture.crop {
                    Btn::Primary
                } else {
                    Btn::Outline
                },
                if compact { "识图" } else { "截图识图" },
                |this, _, window, cx| {
                    if this.reader.is_none() {
                        this.toast("请先打开一篇 PDF 文献", cx);
                        return;
                    }
                    this.toggle_crop();
                    window.focus(&this.focus, cx);
                    cx.notify();
                },
            ))
            .child(trans_ctl);

        let ocr_ok = pdf::renderer::ocr_available();
        let search_w = if wide {
            196.
        } else if compact {
            128.
        } else {
            160.
        };
        let bar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2p5()
            .h(px(48.))
            .flex_none()
            .bg(rgb(pal.surface))
            .border_b_1()
            .border_color(rgb(pal.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap_1p5()
                    .child(ubtn_id(
                        cx,
                        dark,
                        "top-left-toggle",
                        if self.left { Btn::Soft } else { Btn::Ghost },
                        "☰",
                        |this, _, _, cx| {
                            this.left = !this.left;
                            cx.notify();
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_none()
                            .gap_1p5()
                            .child(
                                div()
                                    .size(px(24.))
                                    .rounded_md()
                                    .bg(rgb(pal.accent))
                                    .text_color(white())
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::BOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child("PL"),
                            )
                            .when(wide, |d| {
                                d.child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(14.))
                                        .text_color(rgb(pal.text))
                                        .child("PaperLoom"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w(px(search_w))
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(input_box(dark, &self.search)),
                            )
                            .when(!self.query.is_empty(), |d| {
                                d.child(ubtn_id(
                                    cx,
                                    dark,
                                    "search-clear",
                                    Btn::Ghost,
                                    "×",
                                    |this, _, _, cx| {
                                        this.search.update(cx, |s, cx| s.set(String::new(), cx));
                                        this.query.clear();
                                        this.refresh(cx);
                                    },
                                ))
                            }),
                    ),
            )
            .child(center_tools)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap_1()
                    .child(
                        ubtn_id(
                            cx,
                            dark,
                            "top-engine",
                            Btn::Ghost,
                            if win_w >= 1220. {
                                if ocr_ok {
                                    "● 引擎就绪"
                                } else {
                                    "● 无OCR"
                                }
                            } else {
                                "●"
                            },
                            |this, _, _, cx| {
                                this.modal = Some(Modal::General);
                                cx.notify();
                            },
                        )
                        .text_color(rgb(if ocr_ok { 0x059a87 } else { pal.muted }))
                        .text_size(px(11.)),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "top-glossary",
                        Btn::Ghost,
                        if compact { "术语" } else { "术语表" },
                        |this, _, _, cx| {
                            this.modal = Some(Modal::Glossary);
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "top-providers",
                        Btn::Ghost,
                        if compact { "AI" } else { "AI 接口" },
                        |this, _, window, cx| {
                            this.open_providers_modal(cx);
                            if this.forms.url.read(cx).content.is_empty() {
                                window.focus(&this.forms.url.focus_handle(cx), cx);
                            }
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "top-general",
                        Btn::Ghost,
                        if wide { "设置" } else { "⚙" },
                        |this, _, _, cx| {
                            this.modal = Some(Modal::General);
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "top-theme",
                        Btn::Ghost,
                        if dark { "☀" } else { "🌙" },
                        |this, _, _, cx| {
                            this.dark = !this.dark;
                            let _ = this
                                .db
                                .set_setting("theme", if this.dark { "dark" } else { "light" });
                            this.sync_input_theme(cx);
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "top-right-toggle",
                        if self.right { Btn::Soft } else { Btn::Outline },
                        "助手",
                        |this, _, _, cx| {
                            this.right = !this.right;
                            cx.notify();
                        },
                    )),
            );

        let mut tabs = div()
            .id("tabs")
            .flex()
            .items_center()
            .overflow_x_scroll()
            .h(px(36.))
            .flex_none()
            .bg(rgb(pal.subtle))
            .border_b_1()
            .border_color(rgb(pal.border))
            .gap_1()
            .px_2();
        for tab in &self.tabs {
            let p = tab.clone();
            let id = tab.id;
            let active = self.reader.as_ref().is_some_and(|r| r.item.id == id);
            let title = tab.title.chars().take(24).collect::<String>();
            tabs = tabs.child(
                div()
                    .id(("tab", id as usize))
                    .h(px(26.))
                    .px_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if active {
                        pal.accent_border
                    } else {
                        pal.border
                    }))
                    .bg(rgb(if active { pal.surface } else { pal.subtle }))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(dclick(
                        div()
                            .id(("tab-open", id as usize))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(if active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(rgb(if active {
                                pal.accent_text
                            } else {
                                pal.text_sec
                            }))
                            .child(title),
                        cx,
                        move |this, _, _, cx| this.open(p.clone(), cx),
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        ("tab-x", id as usize),
                        Btn::Ghost,
                        "×",
                        move |this, _, _, cx| this.close(id, cx),
                    )),
            );
        }
        let mut center = div().flex().flex_col().flex_1().min_w_0().overflow_hidden();
        let graph_open = self.map.expanded && self.reader.is_some();
        if !graph_open && !self.tabs.is_empty() {
            center = center.child(tabs);
        }
        if self.panel != Panel::Corpus || !self.right {
            self.corpus = None;
        }
        if graph_open {
            center = center.child(self.map_canvas(window, cx));
        } else {
            center = center.child(self.document(left_w, right_w, window, cx));
        }
        let handle = |right: bool| {
            let active = self.resize == Some(right);
            let hw = if right { RIGHT_HANDLE_W } else { LEFT_HANDLE_W };
            div()
                .id(if right { "resize-right" } else { "resize-left" })
                .flex_none()
                .w(px(hw))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(if active { pal.accent_soft } else { pal.subtle }))
                .border_x_1()
                .border_color(rgb(if active {
                    pal.accent_border
                } else {
                    pal.border
                }))
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(move |d| {
                    d.bg(rgb(pal.accent_soft))
                        .border_color(rgb(pal.accent_border))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if e.click_count == 2 {
                            if right {
                                this.panel_width = 340.;
                            } else {
                                this.sidebar_width = 244.;
                            }
                            this.resize = None;
                        } else {
                            this.resize = Some(right);
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(2.5))
                        .h(px(44.))
                        .rounded_full()
                        .bg(rgb(if active { pal.accent } else { pal.muted })),
                )
        };
        let handles = (handle(false), handle(true));
        let mut content = div().flex().flex_1().min_h_0();
        if self.left && !graph_open {
            content = content.child(self.library(left_w, cx)).child(handles.0);
        }
        content = content.child(center);
        if self.right && !graph_open {
            content = content.child(handles.1).child(self.panel(right_w, cx));
        }
        let dragging_files = cx.has_active_drag();
        let paper_menu_el: Option<AnyElement> = self.paper_menu.and_then(|(pid, pos)| {
            let item = self.db.paper_item(pid).ok()?;
            let is_pinned = item.is_pinned;
            let is_done = item.read_status == "done";
            let can_export = item.trans_status == "done"
                || self
                    .dir
                    .join("papers")
                    .join(&item.file_hash)
                    .join("trans_delta.zst")
                    .exists()
                || self
                    .dir
                    .join("papers")
                    .join(&item.file_hash)
                    .join("translated.pdf")
                    .exists();
            let export_hash = item.file_hash.clone();
            let export_title = item.title.clone();
            let mx = f32::from(pos.x).clamp(8., (win_w - 196.).max(8.));
            let my = f32::from(pos.y).clamp(52., (win_h - 220.).max(52.));
            let mut card = div()
                .id("paper-ctx-menu")
                .absolute()
                .left(px(mx))
                .top(px(my))
                .w(px(184.))
                .p_1p5()
                .rounded_xl()
                .bg(rgb(pal.surface))
                .border_1()
                .border_color(rgb(pal.border_strong))
                .shadow_xl()
                .flex()
                .flex_col()
                .gap_1()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    ubtn_id(
                        cx,
                        dark,
                        "pm-meta",
                        Btn::Ghost,
                        "编辑元数据 / 标签",
                        move |this, _, _, cx| {
                            this.paper_menu = None;
                            this.open_metadata_modal(pid, cx);
                        },
                    )
                    .w_full(),
                )
                .child(
                    ubtn_id(
                        cx,
                        dark,
                        "pm-pin",
                        Btn::Ghost,
                        if is_pinned {
                            "☆ 取消置顶"
                        } else {
                            "★ 置顶文献"
                        },
                        move |this, _, _, cx| {
                            this.paper_menu = None;
                            this.change_item(
                                pid,
                                this.db.update_paper_reading_state(
                                    pid,
                                    None,
                                    None,
                                    Some(!is_pinned),
                                    None,
                                ),
                                cx,
                            );
                        },
                    )
                    .w_full(),
                )
                .child(
                    ubtn_id(
                        cx,
                        dark,
                        "pm-read",
                        Btn::Ghost,
                        if is_done {
                            "标为在读"
                        } else {
                            "✓ 标为已读"
                        },
                        move |this, _, _, cx| {
                            this.paper_menu = None;
                            let next = if is_done { "reading" } else { "done" };
                            this.change_item(
                                pid,
                                this.db.update_paper_reading_state(
                                    pid,
                                    None,
                                    Some(next.into()),
                                    None,
                                    None,
                                ),
                                cx,
                            );
                        },
                    )
                    .w_full(),
                );
            if can_export {
                card = card.child(
                    ubtn_id(
                        cx,
                        dark,
                        "pm-export",
                        Btn::Soft,
                        "导出译文 PDF",
                        move |this, _, _, cx| {
                            this.paper_menu = None;
                            this.export_paper(export_hash.clone(), export_title.clone(), cx);
                        },
                    )
                    .w_full(),
                );
            }
            card = card.child(div().h(px(1.)).bg(rgb(pal.border))).child(
                ubtn_id(
                    cx,
                    dark,
                    "pm-del",
                    Btn::Danger,
                    "删除文献",
                    move |this, _, _, cx| {
                        this.delete_paper_prompt(pid, cx);
                    },
                )
                .w_full(),
            );
            Some(
                theme::dmousedown(
                    div()
                        .id("paper-ctx-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation()),
                    MouseButton::Left,
                    cx,
                    |this, _, _, cx| {
                        this.paper_menu = None;
                        cx.notify();
                    },
                )
                .child(card)
                .into_any_element(),
            )
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.bg())
            .text_color(rgb(pal.text))
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| {
                    this.resize = None;
                    if this.reader_drag.is_some() {
                        this.drag_reader(e.position, cx);
                        this.reader_drag = None;
                        cx.notify();
                        return;
                    }
                    if this.gesture.drag.is_some() {
                        this.finish_crop(e.position, cx);
                        return;
                    }
                    this.gesture.pan = None;
                    if this.gesture.translation.is_some() {
                        this.finish_translation(e, cx);
                        return;
                    }
                    let had_press = this.gesture.press_pos.take().is_some();
                    let dragged = std::mem::take(&mut this.gesture.dragged);
                    this.gesture.last_word = None;
                    if this.gesture.start_word.take().is_some() && dragged {
                        this.refresh_selection_links(true, cx);
                        if this.gesture.append
                            && let Some(selected) =
                                this.reader.as_ref().and_then(|r| r.selection.as_ref())
                        {
                            this.gesture
                                .fragments
                                .push((selected.page, selected.content.text.clone()));
                        } else if this.highlight_lock {
                            this.highlight(this.highlight_underline, cx);
                        }
                        cx.notify();
                    } else if had_press {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    this.reader_drag = None;
                } else if this.reader_drag.is_some() {
                    this.drag_reader(e.position, cx);
                    return;
                } else if this.gesture.drag.is_some() {
                    this.drag_crop(e.position, cx);
                    return;
                } else if this.gesture.translation.is_some() {
                    this.move_translation(e.position, cx);
                    return;
                }
                if let Some(right) = this.resize {
                    if e.pressed_button != Some(MouseButton::Left) {
                        this.resize = None;
                        return;
                    }
                    let w = f32::from(window.viewport_size().width);
                    let x = f32::from(e.position.x);
                    if right {
                        let left_used = if this.left {
                            this.sidebar_width + LEFT_HANDLE_W
                        } else {
                            0.
                        };
                        this.panel_width =
                            (w - x).clamp(260., (w - left_used - 330.).max(260.));
                    } else {
                        let right_used = if this.right {
                            this.panel_width + RIGHT_HANDLE_W
                        } else {
                            0.
                        };
                        this.sidebar_width =
                            x.clamp(200., (w - right_used - 330.).max(200.));
                    }
                    cx.notify();
                }
            }))
            .on_drag_move::<ExternalPaths>(cx.listener(|_, _, _, cx| cx.notify()))
            .on_file_drop_exit(cx.listener(|_, _, _, cx| cx.notify()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import(paths.paths().to_vec(), cx)
            }))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, _| {
                if e.keystroke.key == "space" {
                    this.gesture.hand = false;
                    this.gesture.pan = None;
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                if (k.modifiers.control || k.modifiers.platform)
                    && k.key == "c"
                    && (this.focus.is_focused(window) || window.focused(cx).is_none())
                    && let Some(text) = this.ro_selection.selected_text()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    this.toast("已复制选中文本", cx);
                    cx.stop_propagation();
                    return;
                }
                if this.modal == Some(Modal::Providers) {
                    this.provider_key(k, window, cx);
                    if this.modal.is_none() { window.focus(&this.focus, cx); }
                    return;
                }
                if this.modal.is_some() {
                    if this.modal == Some(Modal::JumpPage) && k.key == "enter" && !this.forms.jump_page.read(cx).composing() {
                        this.submit_page_jump(window, cx);
                    } else if k.key == "escape" {
                        this.close_settings(cx);
                        window.focus(&this.focus, cx);
                    }
                    return;
                }
                if (k.modifiers.control || k.modifiers.platform) && !this.map.expanded {
                    if k.key == "g" && this.reader.is_some() {
                        this.open_page_jump(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if k.key == "f" {
                        this.left = true;
                        this.left_tab = 0;
                        window.focus(&this.search.focus_handle(cx), cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
                if this.search.focus_handle(cx).is_focused(window) && !this.search.read(cx).composing() && k.key == "escape" {
                    if this.query.is_empty() { window.focus(&this.focus, cx); }
                    else { this.search.update(cx, |input, cx| input.set(String::new(), cx)); }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.show_trans_menu && k.key == "enter" && this.forms.pages.focus_handle(cx).is_focused(window)
                    && !this.forms.pages.read(cx).composing() && this.reader.is_some() {
                    this.translate(this.pending_engine.unwrap_or(this.trans_engine), cx);
                    if !this.show_trans_menu { window.focus(&this.focus, cx); }
                    cx.stop_propagation();
                    return;
                }
                if let Some(tid) = this.assistant.active_btw
                    && k.key == "enter"
                    && this.forms.btw_input.focus_handle(cx).is_focused(window)
                    && !this.forms.btw_input.read(cx).composing()
                {
                    let q = this.forms.btw_input.read(cx).content.trim().to_owned();
                    if !q.is_empty() && !this.assistant.btw_tasks.contains_key(&tid) {
                        this.forms
                            .btw_input
                            .update(cx, |f, cx| f.set(String::new(), cx));
                        this.submit_btw(tid, q, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                if this.right && this.panel == Panel::Chat && k.key == "enter"
                    && this.forms.question.focus_handle(cx).is_focused(window) && !this.forms.question.read(cx).composing() {
                    this.ask(this.forms.question.read(cx).content.trim().to_owned(), cx);
                    cx.stop_propagation();
                    return;
                }
                if this.right && !this.map.expanded && matches!(this.panel, Panel::Notes | Panel::Map)
                    && this.entry.focus_handle(cx).is_focused(window) && !this.entry.read(cx).composing()
                {
                    if k.key == "enter" {
                        this.append(false, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if k.modifiers.control || k.modifiers.platform {
                        let marker = match k.key.as_str() { "b" => Some("**"), "i" => Some("*"), _ => None };
                        if let Some(marker) = marker {
                            this.format_entry(marker, true, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                    }
                }
                if this.map.expanded
                    && let Some(action) = graph::shortcut(k.key.as_str())
                {
                    this.map_action(action, cx);
                    return;
                }
                if k.key == "escape" {
                    if this.modal.is_some()
                        || this.show_trans_menu
                        || this.paper_menu.is_some()
                        || this.creating_folder.is_some()
                        || this.adding_tag
                    {
                        this.modal = None;
                        this.forms.record = None;
                        if this.show_trans_menu {
                            this.dismiss_translation_menu(cx);
                            window.focus(&this.focus, cx);
                        }
                        this.paper_menu = None;
                        this.creating_folder = None;
                        this.adding_tag = false;
                    } else if this.assistant.active_btw.take().is_some() {
                        window.focus(&this.focus, cx);
                    } else if this.gesture.crop || this.gesture.captured.is_some() {
                        this.cancel_lookup();
                        this.gesture.cancel_drag();
                        this.gesture.captured = None;
                        this.gesture.crop = false;
                    } else {
                        this.gesture.cancel_drag();
                        this.gesture.append = false;
                        this.cancel_lookup();
                        this.gesture.hand = false;
                        this.ro_selection.clear();
                        if let Some(r) = &mut this.reader { r.selection = None; }
                    }
                    this.reader_drag = None;
                    cx.notify();
                    return;
                }
                if k.modifiers.alt && k.key == "s" {
                    if this.reader.is_some() {
                        this.toggle_crop();
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }
                    return;
                }
                if k.modifiers.alt && k.key == "c" {
                    this.gesture.append = !this.gesture.append;
                    cx.notify();
                    return;
                }
                if k.modifiers.alt && k.key == "left" {
                    this.jump_back(cx);
                    return;
                }
                if !this.focus.is_focused(window) {
                    return;
                }
                if k.key == "space" {
                    if !this.gesture.crop && this.gesture.drag.is_none() {
                        this.gesture.hand = true;
                        cx.notify();
                    }
                    return;
                }
                if k.modifiers.control || k.modifiers.platform {
                    match k.key.as_str() {
                        "=" | "+" => this.set_zoom(this.zoom + 0.1, cx),
                        "-" => this.set_zoom(this.zoom - 0.1, cx),
                        "0" => this.set_zoom(1., cx),
                        "c" => {
                            if let Some(s) = this.reader.as_ref().and_then(|r| r.selection.as_ref()) {
                                cx.write_to_clipboard(ClipboardItem::new_string(s.content.text.clone()));
                                this.toast("已复制选中文本", cx);
                            }
                        }
                        _ => {}
                    }
                } else if let Some(r) = &mut this.reader {
                    match k.key.as_str() {
                        "home" => r.jump(1),
                        "end" => r.jump(r.doc.pages.len()),
                        "pageup" | "left" => r.turn(-1),
                        "pagedown" | "right" => r.turn(1),
                        _ => return,
                    }
                    cx.notify();
                }
            }))
            .relative()
            .when(!graph_open, |root| root.child(bar))
            .child(content)
            .child(
                div()
                    .px_3()
                    .h(px(26.))
                    .flex_none()
                    .bg(rgb(pal.surface))
                    .border_t_1()
                    .border_color(rgb(pal.border))
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .text_color(rgb(pal.muted))
                    .truncate()
                    .child(if graph_open {
                        "滚轮缩放   ·   拖动画布   ·   双击编辑节点   ·   点图片查看图解   ·   点页码定位   ·   Esc 返回".to_owned()
                    } else if let Some(hint) = &self.hover_link {
                        hint.clone()
                    } else {
                        self.status.clone()
                    }),
            )
            .when(self.show_trans_menu, |root| {
                let menu_w = 328.;
                let menu_left = self
                    .trans_menu_anchor
                    .map(|p| f32::from(p.x) - 148.)
                    .unwrap_or_else(|| (win_w - menu_w) * 0.5)
                    .clamp(12., (win_w - menu_w - 12.).max(12.));
                let cur_eng = self.pending_engine.unwrap_or(self.trans_engine);
                let mut menu = div()
                    .id("trans-dropdown")
                    .absolute()
                    .top(px(50.))
                    .left(px(menu_left))
                    .w(px(menu_w))
                    .rounded_xl()
                    .bg(rgb(pal.surface))
                    .border_1()
                    .border_color(rgb(pal.border_strong))
                    .shadow_xl()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(12.))
                                            .child("选择原位排版翻译引擎"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(pal.muted))
                                            .child(if self.reader.is_some() { "选好范围后开始翻译，自动记住本次引擎" } else { "选择默认引擎，打开文献后即可翻译" }),
                                    ),
                            )
                            .child(ubtn_id(
                                cx,
                                dark,
                                "tm-close",
                                Btn::Ghost,
                                "✕",
                                |this, _, w, cx| {
                                    this.dismiss_translation_menu(cx);
                                    w.focus(&this.focus, cx);
                                },
                            )),
                    );
                for (id, eng, desc) in [
                    (
                        "tm-fast",
                        TransEngine::FastFree,
                        "⚡ 极速免费原位翻译（保公式图表、零 Token）",
                    ),
                    (
                        "tm-ai",
                        TransEngine::AiBatch,
                        "✨ AI 批量原位精翻（挂载自定义术语表）",
                    ),
                    (
                        "tm-prec",
                        TransEngine::FastPrecise,
                        "🎯 免费公式保护翻译（适合满页行内公式）",
                    ),
                    (
                        "tm-ai-prec",
                        TransEngine::AiPrecise,
                        "🧪 AI 公式保护精翻（行内公式镂空保留）",
                    ),
                ] {
                    let active = cur_eng == eng;
                    let label = if active {
                        format!("✓ {desc}")
                    } else {
                        desc.to_owned()
                    };
                    menu = menu.child(
                        ubtn_id(
                            cx,
                            dark,
                            id,
                            if active { Btn::Soft } else { Btn::Outline },
                            label,
                            move |this, _, _, cx| {
                                if this.reader.is_some() {
                                    this.pending_engine = Some(eng);
                                    cx.notify();
                                } else {
                                    this.set_trans_engine(eng);
                                    this.show_trans_menu = false;
                                    this.toast(
                                        format!("已切换默认引擎：{}", eng.short_name()),
                                        cx,
                                    );
                                    cx.notify();
                                }
                            },
                        )
                        .w_full()
                        .justify_start(),
                    );
                }
                if let Some(reader) = self.reader.as_ref() {
                    let spec = self.forms.pages.read(cx).content.trim().to_owned();
                    let selected = translate::selected(Some(&spec), &reader.doc,
                        self.settings.get("skip_references").is_none_or(|v| v != "false"));
                    let valid = selected.as_ref().is_ok_and(|p| !p.is_empty());
                    let action = if valid {
                        format!("开始翻译 · {} · {} 页", cur_eng.short_name(), selected.as_ref().unwrap().len())
                    } else { "请先修正页码范围".to_owned() };
                    menu = menu
                    .child(
                        div()
                            .pt_1()
                            .border_t_1()
                            .border_color(rgb(pal.border))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.muted))
                                    .child("可选：仅翻译指定页码（如 1-5 或 2,6）"),
                            )
                            .child(input_box(dark, &self.forms.pages))
                            .when_some(self.reader.as_ref(), |d, r| {
                                let page = r.page + 1;
                                let total = r.doc.pages.len();
                                let mut row = div().flex().gap_1().items_center();
                                for (i, (label, new_spec)) in [("全文", String::new()),
                                    ("当前页", page.to_string()), ("从本页起", format!("{page}-{total}"))].into_iter().enumerate() {
                                    row = row.child(ubtn_id(cx, dark, ("range", i),
                                        if spec == new_spec { Btn::Soft } else { Btn::Ghost }, label,
                                        move |this, _, _, cx| {
                                            this.forms.pages.update(cx, |input, cx| input.set(new_spec.clone(), cx));
                                            cx.notify();
                                        }));
                                }
                                let (message, color) = match selected {
                                    Ok(pages) => (format!("共 {} / {total} 页 · 页码范围仅本次有效", pages.len()), pal.muted),
                                    Err(e) => (e, if dark { 0xfca5a5 } else { 0xb91c1c }),
                                };
                                d.child(row).child(div().text_size(px(11.)).text_color(rgb(color)).child(message))
                            }),
                    )
                    .child(
                        ubtn_id(
                            cx,
                            dark,
                            "tm-ignore",
                            if self.forms.ignore {
                                Btn::Amber
                            } else {
                                Btn::Ghost
                            },
                            if self.forms.ignore {
                                "✓ 已启用：忽略本地缓存重译"
                            } else {
                                "○ 忽略本地缓存，重新翻译"
                            },
                            |this, _, _, cx| {
                                this.forms.ignore = !this.forms.ignore;
                                cx.notify();
                            },
                        )
                        .w_full(),
                    )
                    .child(ubtn_id(cx, dark, "tm-start", if valid { Btn::Primary } else { Btn::Outline },
                        action, move |this, _, window, cx| {
                            if valid {
                                this.translate(cur_eng, cx);
                                window.focus(&this.focus, cx);
                            } else {
                                window.focus(&this.forms.pages.focus_handle(cx), cx);
                            }
                        }).w_full());
                }
                root.child(
                    theme::dmousedown(
                        div()
                            .id("trans-backdrop")
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_scroll(|_, _, cx| cx.stop_propagation()),
                        MouseButton::Left,
                        cx,
                        |this, _, w, cx| {
                            this.dismiss_translation_menu(cx);
                            w.focus(&this.focus, cx);
                        },
                    )
                    .child(menu),
                )
            })
            .when(!graph_open, |root| {
                let right_offset = if self.right {
                    right_w + RIGHT_HANDLE_W
                } else {
                    0.
                };
                root.when_some(self.btw_side_drawer(right_offset, win_w, cx), |r, d| {
                    r.child(d)
                })
            })
            .when_some(self.ro_selection_action_bar(win_w, win_h, cx), |root, bar| {
                root.child(bar)
            })
            .when_some(paper_menu_el, |root, menu| root.child(menu))
            .when_some(self.render_modal(window, cx), |root, modal| root.child(modal))
            .when(dragging_files, |root| {
                let target_hint = self
                    .folder
                    .filter(|&id| id > 0)
                    .and_then(|id| self.folders.iter().find(|f| f.id == id))
                    .map(|f| format!("松开鼠标导入 PDF 到文件夹「{}」", f.name))
                    .unwrap_or_else(|| "松开鼠标导入 PDF 文献或文件夹".into());
                root.child(
                    div()
                        .id("drop-overlay")
                        .absolute()
                        .inset_0()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                            this.paper_menu = None;
                            this.show_trans_menu = false;
                            this.import(paths.paths().to_vec(), cx);
                        }))
                        .bg(rgba(0x1e1b4b88))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_8()
                                .py_6()
                                .rounded_2xl()
                                .bg(rgb(pal.surface))
                                .border_2()
                                .border_dashed()
                                .border_color(rgb(pal.accent))
                                .shadow_xl()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(pal.accent_text))
                                        .child(target_hint),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(pal.muted))
                                        .child("纯本地 SHA-256 自动去重，并提取元数据与图表"),
                                ),
                        ),
                )
            })
            .when(!self.toasts.is_empty() && self.modal != Some(Modal::Providers), |root| {
                let mut stack = div()
                    .absolute()
                    .right_4()
                    .max_w(px(420.))
                    .bottom(px(if self.modal.is_some() { 88. } else { 32. }))
                    .flex()
                    .flex_col()
                    .gap_1();
                for (_, msg) in &self.toasts {
                    stack = stack.child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(0x1e293b))
                            .border_1()
                            .border_color(rgb(0x334155))
                            .shadow_lg()
                            .text_color(white())
                            .text_xs()
                            .child(msg.clone()),
                    );
                }
                root.child(stack)
            })
    }
}

fn main() {
    #[cfg(windows)]
    let base = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
    #[cfg(target_os = "macos")]
    let base = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Library/Application Support");
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        });
    let config = base.join("com.paperloom.desktop");
    let dir = fs_manager::resolve_data_dir(&config, &config);
    let db = match Database::open(&dir.join("library.db")) {
        Ok(db) => Arc::new(db),
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("PaperLoom")
                .set_description(format!("无法打开文献库。{e}"))
                .show();
            return;
        }
    };
    if db
        .get_all_settings()
        .is_ok_and(|v| !v.contains_key("legacy_assets_checked"))
    {
        let db = db.clone();
        let dir = dir.clone();
        std::thread::spawn(move || {
            if paperloom_core::legacy::upgrade(&db, &dir).is_ok() {
                let _ = db.set_setting("legacy_assets_checked", "true");
            }
        });
    }
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1320.), px(860.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("PaperLoom · 双语文献阅读".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(920.), px(600.))),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Desktop::new(db, dir, config, window, cx)),
        );
        opening.detach_and_log_err(cx);
        cx.activate(true);
    });
}
