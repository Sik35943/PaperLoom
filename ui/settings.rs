//! Centered modal dialogs matching PaperLoom's original Settings & Metadata architecture:
//! - ProviderModal (two-column: provider list + protocol/models/4-scene routing)
//! - GlossaryModal (add term, search, CSV/JSON import & export, virtualized list)
//! - GeneralModal (translation prefs, local storage/backup, note templates, engine status & logs)
//! - MetadataModal (status/pin/metadata fields/folder/tags + AI re-extract)
use super::*;
use paperloom_core::db::providers;
use paperloom_core::db::{ApiProvider, UpdatePaperMetadataInput, UpsertProviderInput};
use serde_json::{Value, json};
use std::rc::Rc;
use theme::{Btn, Palette, chip, field_label, input_box, modal_shell, section_card, ubtn, ubtn_id};

const DEEPSEEK_URL: &str = "https://api.deepseek.com/v1";
const LOG_GROUP_ID: u64 = 0x4745_4e5f_4c4f_4753;

fn format_label(format: &str) -> &'static str {
    match format {
        "responses" => "Responses API",
        "anthropic" => "Anthropic Messages",
        "gemini" => "Gemini（旧版）",
        _ => "Chat Completions",
    }
}

const ROUTE_HINTS: [(&str, &str, &str); 4] = [
    (
        "全文原位排版翻译",
        "route_full_trans",
        "建议选择吞吐量高、单价低的文本模型",
    ),
    (
        "划词 / 查词 / 连翻",
        "route_selection_trans",
        "低延迟流式响应模型，兼顾学术术语准确度",
    ),
    (
        "截图公式 / 图表视觉",
        "route_vision_ocr",
        "需选择支持图像输入的多模态视觉模型（标记 👁 视觉）",
    ),
    (
        "AI 速读与全文问答",
        "route_ai_chat",
        "建议选择长上下文、强推理模型",
    ),
];

struct TermRows {
    glossary: Arc<translate::client::Glossary>,
    query: String,
    indices: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RouteTarget {
    Saved(i64, String),
    CurrentDraft(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoutePicker {
    All,
    Scene(usize),
}

struct RouteOption {
    target: RouteTarget,
    provider_name: String,
    model_id: String,
    vision: bool,
    no_temp: bool,
}

pub struct Forms {
    term_rows: Option<TermRows>,
    pub question: Entity<TextInput>,
    pub follow_up: Entity<TextInput>,
    pub btw_input: Entity<TextInput>,
    pub comment: Entity<TextInput>,
    pub template: Entity<TextInput>,
    pub folder: Entity<TextInput>,
    pub label: Entity<TextInput>,
    pub pages: Entity<TextInput>,
    pub jump_page: Entity<TextInput>,
    pub ignore: bool,
    pub editing: Option<usize>,
    pub source: bool,
    name: Entity<TextInput>,
    pub(super) url: Entity<TextInput>,
    pub(super) key: Entity<TextInput>,
    legacy_gemini: bool,
    connection_info: String,
    suggested_url: Option<String>,
    confirmed_url: Option<String>,
    saved_models: Vec<Value>,
    saved_routes: [Option<RouteTarget>; 4],
    pub(super) model: Entity<TextInput>,
    pub(super) model_search: Entity<TextInput>,
    pub(super) enabled: Vec<Value>,
    model_request: Option<u64>,
    model_probe: Option<Task<()>>,
    probe_info: String,
    request_seq: u64,
    pub(super) model_scroll: ScrollHandle,
    pub(super) form_scroll: ScrollHandle,
    route_picker_scroll: ScrollHandle,
    provider_list_scroll: ScrollHandle,
    terms_scroll: UniformListScrollHandle,
    logs_scroll: ScrollHandle,
    general_scroll: ScrollHandle,
    meta_scroll: ScrollHandle,
    protocol: String,
    provider: Option<i64>,
    route_targets: [Option<RouteTarget>; 4],
    route_picker: Option<RoutePicker>,
    models: Vec<String>,
    vision: bool,
    no_temp: bool,
    pub(super) filter: Entity<TextInput>,
    pub(super) corpus_kind: Option<String>,
    pub(super) term: Entity<TextInput>,
    pub(super) translation: Entity<TextInput>,
    pub(super) glossary_filter: Entity<TextInput>,
    pub(super) glossary_term: Entity<TextInput>,
    pub(super) glossary_translation: Entity<TextInput>,
    pub(super) domain: Entity<TextInput>,
    fields: Vec<Entity<TextInput>>,
    pub(super) record: Option<i64>,
    meta_status: String,
    meta_pinned: bool,
    meta_folder: Option<i64>,
    meta_tags: Vec<i64>,
}

fn value(input: &Entity<TextInput>, cx: &App) -> String {
    input.read(cx).content.trim().to_owned()
}
fn set(input: &Entity<TextInput>, s: &str, cx: &mut App) {
    input.update(cx, |v, cx| v.set(s.to_owned(), cx));
}

const LABELS: [&str; 7] = [
    "标题",
    "作者（逗号分隔）",
    "期刊 / 会议",
    "年份",
    "DOI",
    "arXiv ID",
    "摘要",
];

impl Forms {
    pub fn new(cx: &mut App, dark: bool) -> Self {
        let mut input = |hint: &str| cx.new(|cx| TextInput::new(hint, dark, cx));
        let mut form = Self {
            term_rows: None,
            question: input("输入问题，回车发送…"),
            follow_up: input("输入图表追问…"),
            btw_input: input("基于划选内容继续 BTW 追问，回车发送…"),
            comment: input("编辑批注内容…"),
            template: input("自定义模板名称…"),
            folder: input("输入文件夹名称…"),
            label: input("输入新标签名称…"),
            pages: input("留空为全文，如 1-5 或 2,6"),
            jump_page: input("请输入目标页码"),
            ignore: false,
            editing: None,
            source: false,
            name: input("留空使用服务域名"),
            url: input("https://api.example.com/v1 或完整接口地址"),
            key: input("粘贴 API Key"),
            legacy_gemini: false,
            connection_info: String::new(),
            suggested_url: None,
            confirmed_url: None,
            saved_models: Vec::new(),
            saved_routes: [None, None, None, None],
            model: input("输入或点击下方模型 ID"),
            model_search: input("筛选模型…"),
            enabled: Vec::new(),
            model_request: None,
            model_probe: None,
            probe_info: String::new(),
            request_seq: 0,
            model_scroll: ScrollHandle::new(),
            form_scroll: ScrollHandle::new(),
            route_picker_scroll: ScrollHandle::new(),
            provider_list_scroll: ScrollHandle::new(),
            terms_scroll: UniformListScrollHandle::new(),
            logs_scroll: ScrollHandle::new(),
            general_scroll: ScrollHandle::new(),
            meta_scroll: ScrollHandle::new(),
            protocol: "openai".into(),
            provider: None,
            route_targets: [None, None, None, None],
            route_picker: None,
            models: vec![],
            vision: false,
            no_temp: false,
            filter: input("搜索生词 / 好句 / 译文…"),
            corpus_kind: None,
            term: input("英文单词或地道学术句…"),
            translation: input("中文释义 / 翻译…"),
            glossary_filter: input("搜索术语 / 译名 / 学科…"),
            glossary_term: input("英文术语（如 Self-Attention）"),
            glossary_translation: input("固定中文译名"),
            domain: input("学科（可选）"),
            fields: LABELS.iter().map(|s| input(s)).collect(),
            record: None,
            meta_status: "unread".into(),
            meta_pinned: false,
            meta_folder: None,
            meta_tags: Vec::new(),
        };
        form.new_provider(cx);
        form.key.update(cx, |v, _| v.secret = true);
        form
    }
    pub fn set_dark(&self, dark: bool, cx: &mut App) {
        for input in [
            &self.question,
            &self.follow_up,
            &self.btw_input,
            &self.comment,
            &self.template,
            &self.folder,
            &self.label,
            &self.pages,
            &self.jump_page,
            &self.name,
            &self.url,
            &self.key,
            &self.model,
            &self.model_search,
            &self.filter,
            &self.term,
            &self.translation,
            &self.glossary_filter,
            &self.glossary_term,
            &self.glossary_translation,
            &self.domain,
        ]
        .into_iter()
        .chain(self.fields.iter())
        {
            input.update(cx, |field, cx| field.set_dark(dark, cx));
        }
    }
    pub fn reset_after_migration(&mut self) {
        self.provider = None;
        self.term_rows = None;
        self.record = None;
        self.route_targets = [None, None, None, None];
        self.route_picker = None;
    }
    fn new_provider(&mut self, cx: &mut App) {
        self.protocol = "openai".into();
        self.legacy_gemini = false;
        self.saved_models.clear();
        self.connection_info.clear();
        self.suggested_url = None;
        self.form_scroll.set_offset(point(px(0.), px(0.)));
        self.provider = None;
        self.key.update(cx, |v, cx| {
            v.secret = true;
            cx.notify();
        });
        self.models.clear();
        self.enabled.clear();
        self.model_request = None;
        self.reset_probe();
        self.route_picker = None;
        self.model_scroll.set_offset(point(px(0.), px(0.)));
        set(&self.model_search, "", cx);
        self.no_temp = false;
        self.vision = false;
        set(&self.name, "", cx);
        set(&self.url, "", cx);
        set(&self.key, "", cx);
        set(&self.model, "", cx);
    }
    fn use_deepseek(&mut self, cx: &mut App) {
        let previous = value(&self.url, cx);
        if !previous.is_empty() && !previous.starts_with("https://api.deepseek.com/") {
            set(&self.key, "", cx);
        }
        if value(&self.name, cx).is_empty() {
            set(&self.name, "DeepSeek 官方", cx);
        }
        self.protocol = "openai".into();
        set(&self.url, DEEPSEEK_URL, cx);
        self.key.update(cx, |k, cx| {
            k.secret = true;
            cx.notify();
        });
        self.reset_discovery();
    }
    fn reset_probe(&mut self) {
        self.model_probe = None;
        self.probe_info.clear();
    }
    fn reset_discovery(&mut self) {
        self.models = self
            .enabled
            .iter()
            .filter_map(|v| providers::model_id(v).map(str::to_owned))
            .collect();
        self.model_request = None;
        self.reset_probe();
        self.connection_info.clear();
        self.suggested_url = None;
        self.route_picker = None;
    }
    fn stage_model(&mut self, cx: &App) -> bool {
        let id = value(&self.model, cx);
        if id.is_empty() {
            return false;
        }
        if !self.models.contains(&id) {
            self.models.insert(0, id.clone());
        }
        let flags = json!({"id":id,"vision":self.vision,"disable_temp":self.no_temp});
        if let Some(existing) = self
            .enabled
            .iter_mut()
            .find(|v| providers::model_id(v) == Some(id.as_str()))
        {
            if existing.is_object() {
                existing["vision"] = self.vision.into();
                existing["disable_temp"] = self.no_temp.into();
            } else {
                *existing = flags;
            }
        } else {
            self.enabled.push(flags);
        }
        true
    }
    fn unstage_model(&mut self, id: &str, cx: &mut App) {
        self.enabled.retain(|v| providers::model_id(v) != Some(id));
        self.models.retain(|m| m != id);
        for target in &mut self.route_targets {
            let matches = match target {
                Some(RouteTarget::Saved(pid, mid)) => Some(*pid) == self.provider && mid == id,
                Some(RouteTarget::CurrentDraft(mid)) => self.provider.is_none() && mid == id,
                None => false,
            };
            if matches {
                *target = None;
            }
        }
        if value(&self.model, cx) == id {
            set(&self.model, "", cx);
            self.vision = false;
            self.no_temp = false;
        }
    }
    fn config(&self, cx: &App) -> Config {
        Config {
            base_url: value(&self.url, cx),
            format: self.protocol.clone(),
            api_key: value(&self.key, cx),
            model: value(&self.model, cx),
            disable_temp: self.no_temp,
        }
    }
}

impl Desktop {
    fn sync_routes_from_settings(&mut self) {
        self.forms.route_targets = ROUTE_HINTS.map(|(_, key, _)| {
            let raw = self.settings.get(key)?;
            let v: Value = serde_json::from_str(raw).ok()?;
            let pid = v["provider_id"].as_i64()?;
            let mid = v["model_id"].as_str()?.trim();
            (!mid.is_empty()).then(|| RouteTarget::Saved(pid, mid.to_owned()))
        });
        self.forms.saved_routes = self.forms.route_targets.clone();
    }
    fn current_model_target(&self, cx: &App) -> Option<RouteTarget> {
        let mid = value(&self.forms.model, cx);
        if mid.is_empty() {
            return None;
        }
        Some(match self.forms.provider {
            Some(pid) => RouteTarget::Saved(pid, mid),
            None => RouteTarget::CurrentDraft(mid),
        })
    }
    fn set_all_routes(&mut self, target: RouteTarget) {
        self.forms.route_targets = [
            Some(target.clone()),
            Some(target.clone()),
            Some(target.clone()),
            Some(target),
        ];
    }
    pub(super) fn open_providers_modal(&mut self, cx: &mut Context<Self>) {
        if let Ok(settings) = self.db.get_all_settings() {
            self.settings = settings;
        }
        self.sync_routes_from_settings();
        self.forms.route_picker = None;
        let saved = self.db.list_providers().unwrap_or_default();
        let selected = saved
            .iter()
            .find(|p| Some(p.id) == self.forms.provider)
            .or_else(|| saved.first());
        if let Some(p) = selected {
            self.load_provider_into_form(p.clone(), cx);
        } else {
            self.forms.new_provider(cx);
        }
        self.modal = Some(Modal::Providers);
        cx.notify();
    }
    pub(super) fn open_metadata_modal(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Ok(record) = self.db.paper_item(id) {
            let authors = serde_json::from_str::<Vec<String>>(&record.authors)
                .unwrap_or_default()
                .join(", ");
            let values = [
                &record.title,
                &authors,
                &record.journal,
                &record.year.map(|y| y.to_string()).unwrap_or_default(),
                &record.doi,
                &record.arxiv_id,
                &record.abstract_text,
            ];
            for (input, v) in self.forms.fields.iter().zip(values) {
                set(input, v, cx);
            }
            self.forms.record = Some(id);
            self.forms.meta_status = record.read_status;
            self.forms.meta_pinned = record.is_pinned;
            self.forms.meta_folder = record.folder_id;
            self.forms.meta_tags = record.tag_ids;
            self.forms.meta_scroll.set_offset(point(px(0.), px(0.)));
            self.modal = Some(Modal::Metadata(id));
            cx.notify();
        }
    }
    pub(super) fn select_model(&mut self, id: &str) {
        let f = &mut self.forms;
        f.reset_probe();
        (f.vision, f.no_temp) = providers::options(&f.enabled, id);
    }
    fn suggest_routes(&mut self, cx: &App) {
        if self.forms.provider.is_none()
            && self.forms.route_targets.iter().all(Option::is_none)
            && let Some(target) = self.current_model_target(cx)
        {
            self.set_all_routes(target);
            if !self.forms.vision {
                self.forms.route_targets[2] = None;
            }
        }
    }
    fn add_current_model(&mut self, cx: &mut Context<Self>) {
        let mid = value(&self.forms.model, cx);
        if mid.is_empty() {
            self.toast("请先输入模型 ID", cx);
        } else if self
            .forms
            .enabled
            .iter()
            .any(|v| providers::model_id(v) == Some(mid.as_str()))
        {
            self.toast("此模型已在列表中", cx);
        } else {
            self.forms.stage_model(cx);
            self.suggest_routes(cx);
            set(&self.forms.model_search, "", cx);
            self.forms.model_scroll.set_offset(point(px(0.), px(0.)));
            self.toast(format!("已添加 {mid}，保存后生效"), cx);
        }
        cx.notify();
    }
    fn load_provider_into_form(&mut self, p: ApiProvider, cx: &mut Context<Self>) {
        let f = &mut self.forms;
        f.provider = Some(p.id);
        f.protocol = p.format.clone();
        f.legacy_gemini = p.format == "gemini";
        f.connection_info.clear();
        f.suggested_url = None;
        f.form_scroll.set_offset(point(px(0.), px(0.)));
        set(&f.name, &p.name, cx);
        set(&f.url, &p.base_url, cx);
        set(&f.key, &p.api_key, cx);
        f.key.update(cx, |k, _| k.secret = true);
        f.model_request = None;
        f.route_picker = None;
        f.model_scroll.set_offset(point(px(0.), px(0.)));
        f.enabled = serde_json::from_str(&p.enabled_models).unwrap_or_default();
        f.saved_models = f.enabled.clone();
        f.models = f
            .enabled
            .iter()
            .filter_map(|v| providers::model_id(v).map(str::to_owned))
            .collect();
        let first = f.models.first().cloned().unwrap_or_default();
        set(&f.model_search, "", cx);
        set(&f.model, &first, cx);
        self.select_model(&first);
        cx.notify();
    }
    fn save_route(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let f = &self.forms;
        let c = f.config(cx);
        let host = c.validate_connection()?.to_owned();
        let mut name = value(&f.name, cx);
        if name.is_empty() {
            name = host;
        }
        let mut targets = f.route_targets.clone();
        if f.provider.is_none()
            && targets.iter().all(Option::is_none)
            && f.enabled.is_empty()
            && !c.model.is_empty()
        {
            let draft = RouteTarget::CurrentDraft(c.model.clone());
            targets = [
                Some(draft.clone()),
                Some(draft.clone()),
                f.vision.then_some(draft.clone()),
                Some(draft),
            ];
        }
        if f.provider.is_none()
            && c.model.is_empty()
            && f.enabled.is_empty()
            && !targets
                .iter()
                .any(|t| matches!(t, Some(RouteTarget::CurrentDraft(_))))
        {
            return Err("请手动输入模型 ID 或从列表中选择模型".into());
        }
        let input = UpsertProviderInput {
            id: f.provider,
            name,
            format: c.format,
            base_url: c.base_url,
            api_key: c.api_key,
            enabled_models: serde_json::to_string(&f.enabled).map_err(err)?,
        };
        let edited = (!c.model.is_empty()).then_some((c.model.as_str(), f.vision, f.no_temp));
        let assignments = targets.map(|t| match t {
            None => None,
            Some(RouteTarget::Saved(pid, mid)) => Some((Some(pid), mid)),
            Some(RouteTarget::CurrentDraft(mid)) => Some((None, mid)),
        });
        let p = self
            .db
            .save_provider_and_routes(input, edited, assignments)?;
        self.forms.provider = Some(p.id);
        self.forms.legacy_gemini = p.format == "gemini";
        set(&self.forms.name, &p.name, cx);
        self.forms.key.update(cx, |k, cx| {
            k.secret = true;
            cx.notify();
        });
        self.forms.enabled = serde_json::from_str(&p.enabled_models).map_err(err)?;
        self.forms.saved_models = self.forms.enabled.clone();
        for v in &self.forms.enabled {
            if let Some(mid) = providers::model_id(v) {
                let owned = mid.to_owned();
                if !self.forms.models.contains(&owned) {
                    self.forms.models.push(owned);
                }
            }
        }
        self.forms.route_picker = None;
        self.settings = self.db.get_all_settings()?;
        self.sync_routes_from_settings();
        Ok(())
    }

    pub(super) fn render_modal(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.modal?;
        Some(match modal {
            Modal::JumpPage => self.page_jump_modal(window, cx),
            Modal::Providers => self.modal_providers(window, cx),
            Modal::Glossary => self.modal_glossary(window, cx),
            Modal::General => self.modal_general(window, cx),
            Modal::Metadata(id) => self.modal_metadata(id, window, cx),
        })
    }

    pub(super) fn open_page_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reader.is_none() {
            return;
        }
        self.dismiss_translation_menu(cx);
        self.paper_menu = None;
        self.modal = Some(Modal::JumpPage);
        set(&self.forms.jump_page, "", cx);
        window.focus(&self.forms.jump_page.focus_handle(cx), cx);
        cx.notify();
    }
    fn jump_target(&self, cx: &App) -> Option<usize> {
        let n = value(&self.forms.jump_page, cx).parse::<usize>().ok()?;
        (1..=self.reader.as_ref()?.doc.pages.len())
            .contains(&n)
            .then_some(n)
    }
    pub(super) fn submit_page_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(n) = self.jump_target(cx) {
            self.cancel_lookup();
            if let Some(r) = &mut self.reader {
                r.jump(n);
            }
            self.modal = None;
            window.focus(&self.focus, cx);
        } else {
            window.focus(&self.forms.jump_page.focus_handle(cx), cx);
        }
        cx.notify();
    }
    fn page_jump_modal(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let (page, total) = self
            .reader
            .as_ref()
            .map(|r| (r.page + 1, r.doc.pages.len()))
            .unwrap_or_default();
        let invalid =
            !value(&self.forms.jump_page, cx).is_empty() && self.jump_target(cx).is_none();
        let body = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_color(rgb(pal.text_sec))
                    .child(format!("当前第 {page} 页，共 {total} 页")),
            )
            .child(input_box(dark, &self.forms.jump_page))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(if invalid {
                        if dark { 0xfca5a5 } else { 0xb91c1c }
                    } else {
                        pal.muted
                    }))
                    .child(if invalid {
                        format!("请输入 1 到 {total} 之间的整数")
                    } else {
                        "按 Enter 跳转，按 Esc 返回阅读".into()
                    }),
            );
        let mut footer = div().w_full().flex().items_center().gap_2();
        for (i, (name, page)) in [("首页", 1), ("末页", total)].into_iter().enumerate() {
            footer = footer.child(ubtn_id(
                cx,
                dark,
                ("jump-to", i),
                Btn::Outline,
                name,
                move |this, _, w, cx| {
                    set(&this.forms.jump_page, &page.to_string(), cx);
                    this.submit_page_jump(w, cx);
                },
            ));
        }
        footer = footer.child(div().flex_1()).child(ubtn_id(
            cx,
            dark,
            "jump-go",
            Btn::Primary,
            "跳转",
            |this, _, w, cx| this.submit_page_jump(w, cx),
        ));
        modal_shell(
            dark,
            window,
            "跳转到页面  Ctrl+G",
            352.,
            232.,
            None,
            body.into_any_element(),
            Some(footer.into_any_element()),
            cx,
        )
    }

    fn route_target_label(
        &self,
        target: Option<&RouteTarget>,
        providers: &[ApiProvider],
        cx: &App,
    ) -> (String, bool) {
        match target {
            None => ("未分配".into(), false),
            Some(RouteTarget::CurrentDraft(mid)) => {
                let name = value(&self.forms.name, cx);
                let pname = if name.is_empty() {
                    "当前渠道"
                } else {
                    name.as_str()
                };
                (format!("[{pname}] {mid}"), true)
            }
            Some(RouteTarget::Saved(pid, mid)) => {
                let pname = providers
                    .iter()
                    .find(|p| p.id == *pid)
                    .map(|p| p.name.as_str())
                    .unwrap_or("已删除渠道");
                (format!("[{pname}] {mid}"), true)
            }
        }
    }

    fn route_options(&self, providers: &[ApiProvider], cx: &App) -> Vec<RouteOption> {
        let f = &self.forms;
        let mut options = Vec::new();
        let mut push_unique = |opt: RouteOption| {
            if !options
                .iter()
                .any(|existing: &RouteOption| existing.target == opt.target)
            {
                options.push(opt);
            }
        };
        let cur_name = value(&f.name, cx);
        let cur_pname = if cur_name.is_empty() {
            "当前渠道".to_owned()
        } else {
            cur_name
        };
        let cur_model = value(&f.model, cx);
        let mut cur_ids: Vec<String> = Vec::new();
        if !cur_model.is_empty() {
            cur_ids.push(cur_model.clone());
        }
        for m in &f.models {
            if !m.trim().is_empty() && !cur_ids.contains(m) {
                cur_ids.push(m.clone());
            }
        }
        for v in &f.enabled {
            if let Some(m) = providers::model_id(v) {
                let owned = m.to_owned();
                if !cur_ids.contains(&owned) {
                    cur_ids.push(owned);
                }
            }
        }
        for mid in cur_ids {
            let (vision, no_temp) = if mid == cur_model {
                (f.vision, f.no_temp)
            } else {
                providers::options(&f.enabled, &mid)
            };
            let target = match f.provider {
                Some(pid) => RouteTarget::Saved(pid, mid.clone()),
                None => RouteTarget::CurrentDraft(mid.clone()),
            };
            push_unique(RouteOption {
                target,
                provider_name: cur_pname.clone(),
                model_id: mid,
                vision,
                no_temp,
            });
        }
        for p in providers {
            if f.provider == Some(p.id) {
                continue;
            }
            let enabled: Vec<Value> = serde_json::from_str(&p.enabled_models).unwrap_or_default();
            for v in &enabled {
                if let Some(mid) = providers::model_id(v) {
                    let (vision, no_temp) = providers::options(&enabled, mid);
                    push_unique(RouteOption {
                        target: RouteTarget::Saved(p.id, mid.to_owned()),
                        provider_name: p.name.clone(),
                        model_id: mid.to_owned(),
                        vision,
                        no_temp,
                    });
                }
            }
        }
        options
    }

    fn render_route_picker(
        &self,
        picker: RoutePicker,
        options: &[RouteOption],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let active_target = match picker {
            RoutePicker::All => self.forms.route_targets[0].as_ref().filter(|first| {
                self.forms.route_targets[1..]
                    .iter()
                    .all(|t| t.as_ref() == Some(*first))
            }),
            RoutePicker::Scene(i) => self.forms.route_targets[i].as_ref(),
        };
        let mut list = div()
            .id("route-picker-list")
            .max_h(px(156.))
            .pr(px(12.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        if options.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_2()
                    .text_size(px(11.))
                    .text_color(rgb(pal.muted))
                    .child("暂无可选模型，请先在上方填写或自动获取模型列表"),
            );
        } else {
            for (oi, opt) in options.iter().enumerate() {
                let target = opt.target.clone();
                let label_model = opt.model_id.clone();
                let label_prov = opt.provider_name.clone();
                let is_active = active_target == Some(&target);
                let mut row = div()
                    .id(("rp-opt", oi))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(if is_active {
                        pal.accent_soft
                    } else {
                        pal.surface
                    }));
                if !is_active {
                    row = theme::hover_bg(row, pal.hover);
                }
                let mut tags = div().flex().items_center().gap_1().flex_none();
                if opt.vision {
                    tags = tags.child(chip("👁", pal.subtle, pal.muted));
                }
                if opt.no_temp {
                    tags = tags.child(chip("无Temp", pal.subtle, pal.muted));
                }
                if is_active {
                    tags = tags.child(chip("✓ 已选", pal.accent_soft, pal.accent_text));
                }
                let row = dclick(
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(chip(label_prov, pal.subtle, pal.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(if is_active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if is_active {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    }))
                                    .child(label_model),
                            ),
                    )
                    .child(tags),
                    cx,
                    move |this, _, _, cx| {
                        match picker {
                            RoutePicker::All => this.set_all_routes(target.clone()),
                            RoutePicker::Scene(i) => {
                                this.forms.route_targets[i] = Some(target.clone())
                            }
                        }
                        this.forms.route_picker = None;
                        cx.notify();
                    },
                );
                list = list.child(row);
            }
        }
        let title = match picker {
            RoutePicker::All => "选择统一默认模型（应用到全部 4 个阅读场景）",
            RoutePicker::Scene(i) => ROUTE_HINTS[i].0,
        };
        let mut head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .pb_1()
            .border_b_1()
            .border_color(rgb(pal.border))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_sec))
                    .child(title),
            );
        let mut head_right = div().flex().items_center().gap_1();
        if let RoutePicker::Scene(i) = picker {
            head_right = head_right.child(ubtn_id(
                cx,
                dark,
                "rp-clear",
                Btn::Ghost,
                "清空此场景",
                move |this, _, _, cx| {
                    this.forms.route_targets[i] = None;
                    this.forms.route_picker = None;
                    cx.notify();
                },
            ));
        }
        head_right = head_right.child(ubtn_id(
            cx,
            dark,
            "rp-close",
            Btn::Ghost,
            "收起",
            |this, _, _, cx| {
                this.forms.route_picker = None;
                cx.notify();
            },
        ));
        head = head.child(head_right);

        div()
            .id("route-picker-box")
            .rounded_lg()
            .border_1()
            .border_color(rgb(pal.accent_border))
            .bg(rgb(pal.surface))
            .p_2()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(head)
            .child(scrollbar::vscroll_box(
                "route-picker-scroll",
                &self.forms.route_picker_scroll,
                dark,
                true,
                list,
            ))
            .into_any_element()
    }

    pub(super) fn observe_provider_inputs(&self, cx: &mut Context<Self>) {
        let mut last = String::new();
        cx.observe(&self.forms.model, move |this, input, cx| {
            let model = input.read(cx).content.trim();
            if last != model {
                last = model.to_owned();
                this.select_model(model);
                cx.notify();
            }
        })
        .detach();
        cx.observe(&self.forms.name, |_, _, cx| cx.notify())
            .detach();
        for input in [&self.forms.url, &self.forms.key] {
            let mut last = String::new();
            cx.observe(input, move |this, input, cx| {
                let text = input.read(cx).content.trim();
                if last != text {
                    last = text.to_owned();
                    if input == this.forms.url
                        && this.forms.confirmed_url.take().as_deref() == Some(text)
                    {
                        this.forms.reset_probe();
                        this.forms.connection_info = "已补上 /v1，请核对请求地址并保存".into();
                    } else {
                        this.forms.reset_discovery();
                    }
                    cx.notify();
                }
            })
            .detach();
        }
    }
    fn provider_changed(&self, cx: &App) -> bool {
        let f = &self.forms;
        if f.enabled != f.saved_models || f.saved_routes != f.route_targets {
            return true;
        }
        let c = f.config(cx);
        if !c.model.is_empty()
            && !f
                .enabled
                .iter()
                .any(|v| providers::model_id(v) == Some(c.model.as_str()))
        {
            return true;
        }
        match f
            .provider
            .and_then(|id| self.db.get_provider(id).ok().flatten())
        {
            Some(p) => {
                p.name != value(&f.name, cx)
                    || p.base_url != c.base_url
                    || p.format != c.format
                    || p.api_key != c.api_key
            }
            None => {
                !value(&f.name, cx).is_empty() || !c.api_key.is_empty() || !c.base_url.is_empty()
            }
        }
    }
    pub(super) fn discard_provider_changes(&mut self, cx: &mut Context<Self>) -> bool {
        if self.provider_changed(cx)
            && rfd::MessageDialog::new()
                .set_title("尚未保存")
                .set_description("放弃本次渠道、模型和场景分配的修改？")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                != rfd::MessageDialogResult::Yes
        {
            return false;
        }
        self.forms.model_request = None;
        self.forms.reset_probe();
        self.forms.route_targets = self.forms.saved_routes.clone();
        self.forms.key.update(cx, |k, cx| {
            k.secret = true;
            cx.notify();
        });
        true
    }
    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self.modal == Some(Modal::Providers) && !self.discard_provider_changes(cx) {
            return;
        }
        self.modal = None;
        self.forms.record = None;
        cx.notify();
    }
    fn commit_provider(&mut self, cx: &mut Context<Self>) {
        match self.save_route(cx) {
            Ok(()) => self.toast("渠道和场景分配已保存", cx),
            Err(e) => {
                self.forms.form_scroll.set_offset(point(px(0.), px(0.)));
                self.forms.connection_info = e.clone();
                self.toast(e, cx);
            }
        }
        cx.notify();
    }
    pub(super) fn provider_key(
        &mut self,
        k: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = &self.forms;
        let fields = [&f.url, &f.key, &f.name, &f.model, &f.model_search];
        let active = fields
            .iter()
            .position(|entry| entry.focus_handle(cx).is_focused(window));
        if active.is_some_and(|i| fields[i].read(cx).composing()) {
            return;
        }
        match k.key.as_str() {
            "escape" if f.route_picker.is_some() => self.forms.route_picker = None,
            "escape" => self.close_settings(cx),
            "s" if k.modifiers.control || k.modifiers.platform => self.commit_provider(cx),
            "enter" if active == Some(3) => self.add_current_model(cx),
            "enter" if active == Some(4) => {
                let query = value(&f.model_search, cx).to_lowercase();
                if let Some(id) = f
                    .models
                    .iter()
                    .find(|m| m.to_lowercase().contains(&query))
                    .cloned()
                {
                    set(&self.forms.model, &id, cx);
                    self.select_model(&id);
                    self.add_current_model(cx);
                }
            }
            "tab" | "enter" => {
                let n = if f.models.is_empty() { 4 } else { 5 };
                let next = match active {
                    None => 0,
                    Some(i) if k.modifiers.shift => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                };
                window.focus(&fields[next].focus_handle(cx), cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn test_model(&mut self, cx: &mut Context<Self>) {
        let f = &mut self.forms;
        if f.model_probe.take().is_some() {
            f.probe_info = "测试已停止".into();
            cx.notify();
            return;
        }
        let cfg = f.config(cx);
        if let Err(e) = cfg.validate_connection() {
            f.probe_info = e;
            cx.notify();
            return;
        }
        if cfg.model.is_empty() {
            f.probe_info = "请先选择或输入要测试的模型 ID".into();
            cx.notify();
            return;
        }
        f.probe_info = format!("正在测试 {}，等待首段回复…", cfg.model);
        let task = cx.background_executor().spawn(async move {
            let start = std::time::Instant::now();
            let mut first = None;
            let result = cfg
                .stream(
                    "Follow the user's instructions.",
                    "Reply only with OK.",
                    |_| {
                        first.get_or_insert_with(|| start.elapsed().as_millis());
                    },
                )
                .await;
            match result {
                Ok(_) => format!(
                    "{} 可用 · 首段 {} ms · 总计 {} ms",
                    cfg.model,
                    first.unwrap_or_default(),
                    start.elapsed().as_millis()
                ),
                Err(e) => format!("测试失败 · {e}"),
            }
        });
        f.model_probe = Some(cx.spawn(async move |view, cx| {
            let info = task.await;
            let _ = view.update(cx, |this, cx| {
                this.forms.model_probe = None;
                this.forms.probe_info = info;
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn fetch_models(&mut self, cx: &mut Context<Self>) {
        if self.forms.model_request.is_some() {
            return;
        }
        let cfg = self.forms.config(cx);
        if let Err(e) = cfg.validate_connection() {
            self.forms.connection_info = e;
            cx.notify();
            return;
        }
        self.forms.request_seq += 1;
        let request = self.forms.request_seq;
        self.forms.model_request = Some(request);
        self.forms.suggested_url = None;
        self.forms.connection_info = "正在读取模型列表…".into();
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let result = cfg.discover_models().await;
            (cfg, result)
        });
        cx.spawn(async move |view, cx| {
            let (cfg, result) = task.await;
            let _ = view.update(cx, |this, cx| {
                let f = &mut this.forms;
                if f.model_request != Some(request) {
                    return;
                }
                f.model_request = None;
                let current = f.config(cx);
                if current.format != cfg.format
                    || current.base_url != cfg.base_url
                    || current.api_key != cfg.api_key
                {
                    f.connection_info.clear();
                } else {
                    match result {
                        Ok((models, suggested)) if !models.is_empty() => {
                            f.suggested_url = suggested;
                            f.connection_info =
                                format!("获取到 {} 个模型，可筛选后点击选择", models.len());
                            f.models = f
                                .enabled
                                .iter()
                                .filter_map(|v| providers::model_id(v).map(str::to_owned))
                                .collect();
                            let existing = f
                                .models
                                .iter()
                                .cloned()
                                .collect::<std::collections::HashSet<_>>();
                            f.models
                                .extend(models.into_iter().filter(|id| !existing.contains(id)));
                            set(&f.model_search, "", cx);
                            f.model_scroll.set_offset(point(px(0.), px(0.)));
                        }
                        Ok(_) => f.connection_info = "未返回模型，可手动输入模型 ID".into(),
                        Err(e) => {
                            f.connection_info = format!("获取失败 · {e}。也可手动输入模型 ID")
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[inline(never)]
    fn providers_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let f = &self.forms;
        let list_providers = self.db.list_providers().unwrap_or_default();
        let narrow = f32::from(window.viewport_size().width) < 980.;

        // Left column: provider cards
        let mut sidebar = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(pal.subtle))
            .w(px(if narrow { 172. } else { 208. }))
            .flex_none()
            .border_r_1()
            .border_color(rgb(pal.border))
            .child(ubtn_id(
                cx,
                dark,
                "prov-add-new",
                Btn::Primary,
                "+ 新增 API 渠道",
                |this, _, window, cx| {
                    if !this.discard_provider_changes(cx) {
                        return;
                    }
                    this.forms.new_provider(cx);
                    window.focus(&this.forms.url.focus_handle(cx), cx);
                    this.select_model("");
                    cx.notify();
                },
            ));
        let mut plist = div()
            .id("provider-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        if list_providers.is_empty() {
            plist = plist.child(
                div()
                    .p_3()
                    .text_color(rgb(pal.muted))
                    .text_size(px(11.))
                    .child("在右侧填写服务地址和密钥，或选择 DeepSeek 官方。"),
            );
        }
        for p in &list_providers {
            let id = p.id;
            let active = f.provider == Some(id);
            let cnt = serde_json::from_str::<Vec<Value>>(&p.enabled_models).map_or(0, |v| v.len());
            let p_clone = p.clone();
            plist = plist.child(dclick(
                theme::hover_bg(
                    div()
                        .id(("prov-card", id as usize))
                        .p_2()
                        .rounded_lg()
                        .border_1()
                        .cursor_pointer()
                        .border_color(rgb(if active { pal.accent } else { pal.border }))
                        .bg(rgb(if active { pal.surface } else { pal.subtle })),
                    pal.hover,
                )
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(pal.text))
                        .truncate()
                        .child(p.name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .mt_1()
                        .text_size(px(10.))
                        .text_color(rgb(pal.muted))
                        .flex_wrap()
                        .gap_1()
                        .child(format_label(&p.format))
                        .child(format!("已存 {cnt} 模型")),
                ),
                cx,
                move |this, _, _, cx| {
                    if this.forms.provider == Some(p_clone.id) || !this.discard_provider_changes(cx)
                    {
                        return;
                    }
                    this.load_provider_into_form(p_clone.clone(), cx);
                },
            ));
        }
        sidebar = sidebar.child(
            scrollbar::vscroll_box(
                "provider-list-scroll",
                &f.provider_list_scroll,
                dark,
                false,
                plist,
            )
            .flex_1()
            .min_h_0(),
        );

        let mut proto_bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1p5()
            .child(div().text_color(rgb(pal.text_sec)).child("请求格式"));
        for (pi, key) in ["openai", "responses", "anthropic", "gemini"]
            .into_iter()
            .enumerate()
        {
            if key == "gemini" && !f.legacy_gemini {
                continue;
            }
            let active = f.protocol == key;
            proto_bar = proto_bar.child(ubtn_id(
                cx,
                dark,
                ("proto", pi),
                if active { Btn::Primary } else { Btn::Outline },
                format_label(key),
                move |this, _, _, cx| {
                    if this.forms.protocol != key {
                        this.forms.protocol = key.into();
                        this.forms.reset_discovery();
                        cx.notify();
                    }
                },
            ));
        }
        let cfg = f.config(cx);
        let preview = if cfg.base_url.is_empty() {
            "可粘贴完整接口地址，保留服务商指定的 /v1 等路径".to_owned()
        } else if let Err(e) = cfg.validate_connection()
            && !e.contains("Key")
        {
            e
        } else {
            format!("请求地址  {}", cfg.request_url())
        };
        let sec1 = section_card(dark)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text))
                                    .child("1. 连接服务"),
                            )
                            .child(chip("默认流式", pal.accent_soft, pal.accent_text)),
                    )
                    .when(f.provider.is_none(), |d| {
                        d.child(ubtn_id(
                            cx,
                            dark,
                            "preset-deepseek",
                            Btn::Outline,
                            "填入 DeepSeek 官方地址",
                            |this, _, window, cx| {
                                this.forms.use_deepseek(cx);
                                window.focus(&this.forms.key.focus_handle(cx), cx);
                                cx.notify();
                            },
                        ))
                    }),
            )
            .child(field_label(dark, "API 地址（Base URL）", &f.url))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(field_label(
                        dark,
                        "API Key（保存在本地）",
                        &f.key,
                    )))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "prov-toggle-key",
                        Btn::Outline,
                        if f.key.read(cx).secret {
                            "显示密钥"
                        } else {
                            "隐藏密钥"
                        },
                        |this, _, _, cx| {
                            this.forms.key.update(cx, |f, cx| {
                                f.secret = !f.secret;
                                cx.notify();
                            });
                            cx.notify();
                        },
                    ))
                    .child(div().w(px(172.)).min_w_0().child(field_label(
                        dark,
                        "渠道名称（可选）",
                        &f.name,
                    ))),
            )
            .child(proto_bar)
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(pal.muted))
                    .truncate()
                    .child(preview),
            );

        let mut sec2 = section_card(dark)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!("2. 选择模型（已选 {}）", f.enabled.len()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(ubtn_id(
                                cx,
                                dark,
                                "prov-test-model",
                                if f.model_probe.is_some() {
                                    Btn::Danger
                                } else {
                                    Btn::Soft
                                },
                                if f.model_probe.is_some() {
                                    "停止测试"
                                } else {
                                    "测试模型"
                                },
                                |this, _, _, cx| this.test_model(cx),
                            ))
                            .child(ubtn_id(
                                cx,
                                dark,
                                "prov-fetch-models",
                                Btn::Outline,
                                if f.model_request.is_some() {
                                    "获取中…"
                                } else {
                                    "获取模型列表"
                                },
                                |this, _, _, cx| this.fetch_models(cx),
                            )),
                    ),
            )
            .child(div().text_size(px(11.)).text_color(rgb(pal.muted)).child(
                if f.connection_info.is_empty() {
                    "输入模型 ID 后按 Enter 添加，或从列表选择。测试会发送简短请求，可能计费。"
                        .to_owned()
                } else {
                    f.connection_info.clone()
                },
            ))
            .when_some(f.suggested_url.clone(), |d, url| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(11.))
                        .child("模型列表来自 /v1/models，请核对生成地址。")
                        .child(ubtn_id(
                            cx,
                            dark,
                            "prov-use-v1",
                            Btn::Soft,
                            "地址补上 /v1",
                            move |this, _, _, cx| {
                                // Keep the fetched list since this is the exact base that returned it.
                                this.forms.suggested_url = None;
                                this.forms.confirmed_url = Some(url.clone());
                                set(&this.forms.url, &url, cx);
                                cx.notify();
                            },
                        )),
                )
            })
            .when(!f.probe_info.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(pal.accent_text))
                        .child(f.probe_info.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(158.))
                            .child(input_box(dark, &f.model)),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "prov-add-manual",
                        Btn::Outline,
                        "+ 添加",
                        |this, _, _, cx| this.add_current_model(cx),
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "prov-toggle-vision",
                        if f.vision { Btn::Soft } else { Btn::Outline },
                        if f.vision {
                            "👁 支持视觉 ✓"
                        } else {
                            "👁 视觉模型"
                        },
                        |this, _, _, cx| {
                            if value(&this.forms.model, cx).is_empty() {
                                this.toast("请先输入或选择模型", cx);
                                return;
                            }
                            this.forms.vision = !this.forms.vision;
                            this.forms.stage_model(cx);
                            this.suggest_routes(cx);
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "prov-toggle-notemp",
                        if f.no_temp { Btn::Soft } else { Btn::Outline },
                        if f.no_temp {
                            "不传温度 ✓"
                        } else {
                            "不传温度"
                        },
                        |this, _, _, cx| {
                            if value(&this.forms.model, cx).is_empty() {
                                this.toast("请先输入或选择模型", cx);
                                return;
                            }
                            this.forms.reset_probe();
                            this.forms.no_temp = !this.forms.no_temp;
                            this.forms.stage_model(cx);
                            this.suggest_routes(cx);
                            cx.notify();
                        },
                    )),
            );
        if !f.models.is_empty() {
            let query = value(&f.model_search, cx).to_ascii_lowercase();
            let selected = value(&f.model, cx);
            let filtered: Vec<&String> = f
                .models
                .iter()
                .filter(|m| m.to_ascii_lowercase().contains(&query))
                .collect();
            let mut mlist = div()
                .id("modal-models")
                .flex_1()
                .min_w_0()
                .max_h(px(164.))
                .overflow_y_scroll()
                .p_1()
                .pr(px(12.))
                .flex()
                .flex_col()
                .gap_1();
            if filtered.is_empty() {
                mlist = mlist.child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(11.))
                        .text_color(rgb(pal.muted))
                        .child("没有匹配的模型"),
                );
            }
            for (mi, model) in filtered.iter().enumerate() {
                let m = (*model).clone();
                let m_del = (*model).clone();
                let active = selected == m;
                let saved = f.enabled.iter().any(|v| providers::model_id(v) == Some(m.as_str()));
                let (vis, nt) = providers::options(&f.enabled, &m);
                let mut row = div()
                    .id(("mrow", mi))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md();
                if active {
                    row = row.bg(rgb(pal.accent_soft));
                }
                row = row.child(dclick(
                    div()
                        .id(("mpick", mi))
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(rgb(if active { pal.accent_text } else { pal.text }))
                        .truncate()
                        .child(m.clone()),
                    cx,
                    move |this, _, _, cx| {
                        set(&this.forms.model, &m, cx);
                        this.select_model(&m);
                        if !saved {
                            this.forms.stage_model(cx);
                            this.suggest_routes(cx);
                        }
                        cx.notify();
                    },
                ));
                let mut tags = div().flex().items_center().gap_1().flex_none();
                if saved {
                    tags = tags.child(chip("已选", pal.accent_soft, pal.accent_text));
                }
                if vis {
                    tags = tags.child(chip("👁", pal.subtle, pal.muted));
                }
                if nt {
                    tags = tags.child(chip("无Temp", pal.subtle, pal.muted));
                }
                if saved {
                    tags = tags.child(ubtn_id(
                        cx,
                        dark,
                        ("mdel", mi),
                        Btn::Ghost,
                        "移除",
                        move |this, _, _, cx| {
                            this.forms.unstage_model(&m_del, cx);
                            this.toast("已从草稿移除模型及关联分配，保存后生效", cx);
                            cx.notify();
                        },
                    ));
                }
                row = row.child(tags);
                mlist = mlist.child(row);
            }
            let mbox = div()
                .rounded_lg()
                .border_1()
                .border_color(rgb(pal.border))
                .bg(rgb(pal.surface))
                .flex()
                .overflow_hidden()
                .child(
                    scrollbar::vscroll_box(
                        "modal-models-scroll",
                        &f.model_scroll,
                        dark,
                        true,
                        mlist,
                    )
                    .flex_1()
                    .min_w_0(),
                );
            sec2 = sec2.child(input_box(dark, &f.model_search)).child(mbox);
        }

        let route_opts = self.route_options(&list_providers, cx);
        let cur_target = self.current_model_target(cx);
        let unified_target = f.route_targets[0].as_ref().filter(|first| {
            f.route_targets[1..]
                .iter()
                .all(|t| t.as_ref() == Some(*first))
        });
        let unified_badge = if let Some(t) = unified_target {
            let (lbl, _) = self.route_target_label(Some(t), &list_providers, cx);
            chip(format!("统一默认：{lbl}"), pal.accent_soft, pal.accent_text)
        } else if f.route_targets.iter().all(Option::is_none) {
            chip("尚未分配模型", pal.surface, pal.muted)
        } else {
            chip("已按场景独立分配", pal.surface, pal.text_sec)
        };
        let all_picker_open = f.route_picker == Some(RoutePicker::All);
        let mut sec3 = section_card(dark).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text))
                                .child("3. 四大阅读场景模型分配"),
                        )
                        .child(unified_badge),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(ubtn_id(
                            cx,
                            dark,
                            "route-all-current",
                            Btn::Soft,
                            "全部设为当前模型",
                            |this, _, _, cx| {
                                if let Some(target) = this.current_model_target(cx) {
                                    this.set_all_routes(target);
                                    this.forms.route_picker = None;
                                    this.toast(
                                        "已将 4 个场景统一设为当前模型，点击底部保存生效",
                                        cx,
                                    );
                                } else {
                                    this.toast("请先在上方选择或输入一个模型 ID", cx);
                                }
                                cx.notify();
                            },
                        ))
                        .child(ubtn_id(
                            cx,
                            dark,
                            "route-all-pick",
                            if all_picker_open {
                                Btn::Primary
                            } else {
                                Btn::Outline
                            },
                            if all_picker_open {
                                "统一选择默认 ▴"
                            } else {
                                "统一选择默认 ▾"
                            },
                            |this, _, _, cx| {
                                this.forms.route_picker =
                                    if this.forms.route_picker == Some(RoutePicker::All) {
                                        None
                                    } else {
                                        this.forms
                                            .route_picker_scroll
                                            .set_offset(point(px(0.), px(0.)));
                                        Some(RoutePicker::All)
                                    };
                                cx.notify();
                            },
                        )),
                ),
        );
        if all_picker_open {
            sec3 = sec3.child(self.render_route_picker(RoutePicker::All, &route_opts, cx));
        }
        for (i, (title, _key, hint)) in ROUTE_HINTS.iter().enumerate() {
            let assigned = f.route_targets[i].as_ref();
            let (label, has_val) = self.route_target_label(assigned, &list_providers, cx);
            let is_cur = cur_target.is_some() && assigned == cur_target.as_ref();
            let picker_open = f.route_picker == Some(RoutePicker::Scene(i));
            sec3 = sec3.child(
                div()
                    .id(("route-row", i))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(pal.border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_1p5()
                                            .child(
                                                div().font_weight(FontWeight::MEDIUM).child(*title),
                                            )
                                            .child(chip(
                                                format!("当前：{label}"),
                                                if has_val { pal.surface } else { pal.subtle },
                                                if has_val { pal.accent_text } else { pal.muted },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgb(pal.muted))
                                            .child(*hint),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_none()
                                    .child(ubtn_id(
                                        cx,
                                        dark,
                                        ("route-pick", i),
                                        if picker_open {
                                            Btn::Primary
                                        } else {
                                            Btn::Outline
                                        },
                                        if picker_open {
                                            "选择模型 ▴"
                                        } else {
                                            "选择模型 ▾"
                                        },
                                        move |this, _, _, cx| {
                                            this.forms.route_picker = if this.forms.route_picker
                                                == Some(RoutePicker::Scene(i))
                                            {
                                                None
                                            } else {
                                                this.forms
                                                    .route_picker_scroll
                                                    .set_offset(point(px(0.), px(0.)));
                                                if i >= 2 {
                                                    this.forms.form_scroll.scroll_to_bottom();
                                                }
                                                Some(RoutePicker::Scene(i))
                                            };
                                            cx.notify();
                                        },
                                    ))
                                    .child(ubtn_id(
                                        cx,
                                        dark,
                                        ("route-toggle", i),
                                        if is_cur { Btn::Soft } else { Btn::Outline },
                                        if is_cur {
                                            "✓ 当前模型"
                                        } else {
                                            "设为当前"
                                        },
                                        move |this, _, _, cx| {
                                            if let Some(target) = this.current_model_target(cx) {
                                                if this.forms.route_targets[i].as_ref()
                                                    == Some(&target)
                                                {
                                                    this.forms.route_targets[i] = None;
                                                } else {
                                                    this.forms.route_targets[i] = Some(target);
                                                }
                                            } else {
                                                this.toast("请先在上方选择或输入一个模型 ID", cx);
                                            }
                                            cx.notify();
                                        },
                                    )),
                            ),
                    )
                    .when(picker_open, |d| {
                        d.child(self.render_route_picker(RoutePicker::Scene(i), &route_opts, cx))
                    }),
            );
        }

        let right = div()
            .id("providers-form-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(sec1)
            .child(sec2)
            .child(sec3);

        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(sidebar)
            .child(
                scrollbar::vscroll_box(
                    "providers-form-scroll-box",
                    &f.form_scroll,
                    dark,
                    false,
                    right,
                )
                .flex_1()
                .min_w_0()
                .min_h_0(),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn modal_providers(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let provider_id = self.forms.provider;
        let mut left_foot = div().flex().items_center().gap_2();
        if let Some(id) = provider_id {
            left_foot = left_foot.child(ubtn_id(
                cx,
                dark,
                "prov-delete",
                Btn::Danger,
                "删除此渠道",
                move |this, _, _, cx| {
                    let answer = rfd::MessageDialog::new()
                        .set_title("删除渠道")
                        .set_description("将同时移除此渠道的模型和功能分配。确定删除？")
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .show();
                    if answer != rfd::MessageDialogResult::Yes {
                        return;
                    }
                    match this
                        .db
                        .delete_provider(id)
                        .and_then(|_| this.db.get_all_settings())
                    {
                        Ok(settings) => {
                            this.settings = settings;
                            this.sync_routes_from_settings();
                            this.forms.new_provider(cx);
                            this.select_model("");
                            this.toast("已删除 API 渠道", cx);
                        }
                        Err(e) => this.toast(e, cx),
                    }
                    cx.notify();
                },
            ));
        }
        let note = if let Some((_, msg)) = self.toasts.last() {
            msg.as_str()
        } else if self.provider_changed(cx) {
            "有未保存的修改"
        } else {
            "密钥仅用于请求所填服务"
        };
        left_foot = left_foot.flex_1().min_w_0().child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.5))
                .text_color(rgb(if self.toasts.is_empty() {
                    pal.muted
                } else {
                    pal.accent_text
                }))
                .child(note.to_owned()),
        );
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(left_foot)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(ubtn_id(
                        cx,
                        dark,
                        "prov-close",
                        Btn::Outline,
                        "关闭",
                        |this, _, _, cx| {
                            this.close_settings(cx);
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "prov-save",
                        Btn::Primary,
                        "保存配置  Ctrl+S",
                        |this, _, _, cx| this.commit_provider(cx),
                    )),
            )
            .into_any_element();

        modal_shell(
            dark,
            window,
            "AI 渠道与模型分配",
            860.,
            620.,
            None,
            self.providers_body(window, cx),
            Some(footer),
            cx,
        )
    }

    #[inline(never)]
    fn modal_glossary(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let Ok(glossary) = self.db.glossary() else {
            return modal_shell(
                dark,
                window,
                "学科与自定义术语表",
                700.,
                560.,
                None,
                div().p_5().child("术语表加载失败").into_any_element(),
                None,
                cx,
            );
        };
        let total = glossary.entries().len();
        let query = value(&self.forms.glossary_filter, cx).to_lowercase();
        if self
            .forms
            .term_rows
            .as_ref()
            .is_none_or(|r| r.query != query || !Arc::ptr_eq(&r.glossary, &glossary))
        {
            let indices = glossary
                .entries()
                .iter()
                .enumerate()
                .filter_map(|(i, term)| {
                    (query.is_empty()
                        || term.term.to_lowercase().contains(&query)
                        || term.translation.to_lowercase().contains(&query)
                        || term.domain.to_lowercase().contains(&query))
                    .then_some(i)
                })
                .collect();
            self.forms.term_rows = Some(TermRows {
                glossary,
                query,
                indices,
            });
        }
        let count = self.forms.term_rows.as_ref().unwrap().indices.len();
        let list = uniform_list(
            "terms-modal-list",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let pal = Palette::of(this.dark);
                let Some(rows) = &this.forms.term_rows else {
                    return Vec::new();
                };
                range
                    .filter_map(|ix| {
                        let term = rows.glossary.entries().get(*rows.indices.get(ix)?)?;
                        let id = term.id;
                        let source = term.term.clone();
                        let translation = term.translation.clone();
                        let domain = term.domain.clone();
                        Some(
                            theme::hover_bg(
                                div()
                                    .id(("gterm", id as usize))
                                    .h(px(40.))
                                    .px_4()
                                    .border_b_1()
                                    .border_color(rgb(pal.border))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2(),
                                pal.hover,
                            )
                            .child(dclick(
                                div()
                                    .id(("edit-term", id as usize))
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(pal.text))
                                            .child(source.clone()),
                                    )
                                    .child(div().text_color(rgb(pal.muted)).child("→"))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(pal.accent_text))
                                            .truncate()
                                            .child(translation.clone()),
                                    )
                                    .child(chip(domain.clone(), pal.subtle, pal.muted)),
                                cx,
                                move |this, _, _, cx| {
                                    set(&this.forms.glossary_term, &source, cx);
                                    set(&this.forms.glossary_translation, &translation, cx);
                                    set(&this.forms.domain, &domain, cx);
                                },
                            ))
                            .child(ubtn_id(
                                cx,
                                this.dark,
                                ("gdel", id as usize),
                                Btn::Danger,
                                "删除",
                                move |this, _, _, cx| {
                                    if let Err(e) = this.db.delete_glossary_entry(id) {
                                        this.toast(e, cx);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .collect()
            }),
        )
        .flex_1()
        .min_h_0();

        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_4()
                    .border_b_1()
                    .border_color(rgb(pal.border))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().child(input_box(dark, &self.forms.glossary_term)))
                            .child(div().flex_1().child(input_box(dark, &self.forms.glossary_translation)))
                            .child(div().w(px(105.)).child(input_box(dark, &self.forms.domain)))
                            .child(ubtn_id(cx, dark, "gloss-add", Btn::Primary, "+ 保存", |this, _, _, cx| {
                                let t = value(&this.forms.glossary_term, cx);
                                let tr = value(&this.forms.glossary_translation, cx);
                                if t.is_empty() || tr.is_empty() {
                                    this.toast("请填写英文术语和中文译名", cx);
                                    return;
                                }
                                let dom = value(&this.forms.domain, cx);
                                let dom = if dom.is_empty() { "custom" } else { &dom };
                                match this.db.upsert_glossary_entry(&t, &tr, dom) {
                                    Ok(_) => {
                                        set(&this.forms.glossary_term, "", cx);
                                        set(&this.forms.glossary_translation, "", cx);
                                        this.toast("术语已保存（后续翻译自动命中）", cx);
                                    }
                                    Err(e) => this.toast(e, cx),
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1p5()
                            .child(div().flex_1().min_w(px(150.)).child(input_box(dark, &self.forms.glossary_filter)))
                            .child(ubtn_id(cx, dark, "gloss-import", Btn::Outline, "导入 CSV/TSV/JSON", |this, _, _, cx| {
                                if let Some(file) = rfd::FileDialog::new()
                                    .add_filter("术语", &["json", "csv", "tsv", "txt"])
                                    .pick_file()
                                {
                                    match std::fs::read_to_string(file)
                                        .map_err(err)
                                        .and_then(|s| terms(&s))
                                        .and_then(|rows| this.db.import_glossary_batch(rows))
                                    {
                                        Ok(n) => this.toast(format!("已导入 {n} 条术语"), cx),
                                        Err(e) => this.toast(e, cx),
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(ubtn_id(cx, dark, "gloss-paste", Btn::Outline, "剪贴板导入", |this, _, _, cx| {
                                let Some(raw) = cx.read_from_clipboard().and_then(|i| i.text()) else {
                                    this.toast("剪贴板为空（支持 CSV / TSV / JSON 数组）", cx);
                                    return;
                                };
                                match terms(&raw).and_then(|rows| this.db.import_glossary_batch(rows)) {
                                    Ok(n) => this.toast(format!("已从剪贴板导入 {n} 条术语"), cx),
                                    Err(e) => this.toast(e, cx),
                                }
                                cx.notify();
                            }))
                            .child(ubtn_id(cx, dark, "gloss-export", Btn::Outline, "导出 JSON", |this, _, _, cx| {
                                if let Some(file) = rfd::FileDialog::new()
                                    .set_file_name("PaperLoom_术语表.json")
                                    .save_file()
                                {
                                    match this
                                        .db
                                        .list_glossary()
                                        .and_then(|items| serde_json::to_vec_pretty(&items).map_err(err))
                                        .and_then(|data| std::fs::write(file, data).map_err(err))
                                    {
                                        Ok(()) => this.toast("术语表 JSON 已导出", cx),
                                        Err(e) => this.toast(e, cx),
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(if count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .text_size(px(12.))
                    .text_color(rgb(pal.muted))
                    .child(if total == 0 {
                        "暂无术语条目，可在上方手动添加，或点击「导入 CSV/TSV/JSON」「剪贴板导入」批量导入。"
                    } else {
                        "未找到匹配的术语条目"
                    })
                    .into_any_element()
            } else {
                scrollbar::uniform_scroll_box(
                    "terms-modal-list-scroll",
                    &self.forms.terms_scroll,
                    dark,
                    false,
                    list,
                )
                .flex_1()
                .min_h_0()
                .into_any_element()
            })
            .into_any_element();

        modal_shell(
            dark,
            window,
            format!("学科与自定义术语表（共 {total} 条 · 点击条目可编辑）"),
            720.,
            560.,
            None,
            body,
            None,
            cx,
        )
    }

    #[inline(never)]
    fn modal_general(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let workers = self
            .settings
            .get("trans_concurrency")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(3);
        let skip_refs = self
            .settings
            .get("skip_references")
            .is_none_or(|v| v != "false");
        let ocr_on = self
            .settings
            .get("ocr_scanned")
            .is_none_or(|v| v != "false");

        let sec1 = section_card(dark)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text))
                    .child("1. 原位排版翻译偏好"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("全文翻译并发线程数 (1~8)"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.muted))
                                    .child("并发越高越快，遇到 API 429 限流时建议调低至 2~3"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(ubtn(
                                cx,
                                dark,
                                Btn::Outline,
                                "−",
                                move |this, _, _, cx| this.workers((workers - 1).max(1), cx),
                            ))
                            .child(
                                div()
                                    .w(px(34.))
                                    .text_center()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{workers}")),
                            )
                            .child(ubtn(cx, dark, Btn::Outline, "+", move |this, _, _, cx| {
                                this.workers((workers + 1).min(8), cx)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_1()
                    .border_t_1()
                    .border_color(rgb(pal.border))
                    .child(
                        div()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("默认跳过末尾纯参考文献页（References）"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.muted))
                                    .child("保留英文参考文献原样，显著节省 Token 与翻译耗时"),
                            ),
                    )
                    .child(ubtn(
                        cx,
                        dark,
                        if skip_refs { Btn::Soft } else { Btn::Outline },
                        if skip_refs {
                            "✓ 已开启"
                        } else {
                            "已关闭"
                        },
                        move |this, _, _, cx| {
                            let v = (!skip_refs).to_string();
                            if this.db.set_setting("skip_references", &v).is_ok() {
                                this.settings.insert("skip_references".into(), v);
                            }
                            cx.notify();
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_1()
                    .border_t_1()
                    .border_color(rgb(pal.border))
                    .child(
                        div()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("扫描件 PDF 自动启用系统离线 OCR"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.muted))
                                    .child("遇到纯图片扫描页时调用系统原生 OCR 生成文字层"),
                            ),
                    )
                    .child(ubtn(
                        cx,
                        dark,
                        if ocr_on { Btn::Soft } else { Btn::Outline },
                        if ocr_on { "✓ 已开启" } else { "已关闭" },
                        move |this, _, _, cx| {
                            let v = (!ocr_on).to_string();
                            if this.db.set_setting("ocr_scanned", &v).is_ok() {
                                this.settings.insert("ocr_scanned".into(), v);
                            }
                            cx.notify();
                        },
                    )),
            );

        let sec2 = section_card(dark)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text))
                    .child("2. 本地数据目录与全库备份（100% 本地所有权）"),
            )
            .child(
                div()
                    .p_2()
                    .rounded_lg()
                    .bg(rgb(pal.surface))
                    .border_1()
                    .border_color(rgb(pal.border))
                    .text_size(px(11.))
                    .text_color(rgb(pal.text_sec))
                    .truncate()
                    .child(self.dir.to_string_lossy().to_string()),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(ubtn(
                        cx,
                        dark,
                        Btn::Outline,
                        "迁移到其他文件夹",
                        |this, _, _, cx| {
                            this.modal = None;
                            this.move_library(cx);
                        },
                    ))
                    .child(ubtn(
                        cx,
                        dark,
                        Btn::Primary,
                        "一键打包备份整库 (.zip)",
                        |this, _, _, cx| {
                            let Some(dest) = rfd::FileDialog::new()
                                .set_file_name("PaperLoom_Backup.zip")
                                .save_file()
                            else {
                                return;
                            };
                            let db = this.db.clone();
                            let dir = this.dir.clone();
                            this.background(
                                "正在备份整库…",
                                move || {
                                    fs_manager::backup_library_zip(
                                        &db,
                                        &dir,
                                        &dest.to_string_lossy(),
                                    )
                                    .map(|bytes| {
                                        format!(
                                            "全库备份完成（{:.2} MB）",
                                            bytes as f64 / (1024. * 1024.)
                                        )
                                    })
                                },
                                cx,
                            );
                        },
                    )),
            );

        let templates = self.db.list_note_templates().unwrap_or_default();
        let mut sec3 = section_card(dark).child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(pal.text))
                .child(format!("3. 科研笔记模板（共 {} 套）", templates.len())),
        );
        for tpl in templates {
            let tid = tpl.id;
            let mut row = div()
                .id(("gtpl-row", tid as usize))
                .flex()
                .items_center()
                .justify_between()
                .py_1()
                .border_t_1()
                .border_color(rgb(pal.border))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().font_weight(FontWeight::MEDIUM).child(tpl.name))
                        .when(tpl.is_builtin, |d| {
                            d.child(chip("内置", pal.surface, pal.muted))
                        }),
                );
            if !tpl.is_builtin {
                row = row.child(ubtn_id(
                    cx,
                    dark,
                    ("gtpl-del", tid as usize),
                    Btn::Danger,
                    "删除",
                    move |this, _, _, cx| {
                        let _ = this.db.delete_note_template(tid);
                        cx.notify();
                    },
                ));
            }
            sec3 = sec3.child(row);
        }

        let ocr_ok = pdf::renderer::ocr_available();
        let sec4 = section_card(dark)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text))
                            .child("4. 本地原生 PDF 引擎状态与运行日志"),
                    )
                    .child(chip(
                        if ocr_ok { "● 原生引擎 + 系统 OCR 就绪" } else { "● 原生引擎就绪（无 OCR 语言包）" },
                        if ocr_ok {
                            if dark { 0x064e3b } else { 0xdcfce7 }
                        } else if dark {
                            0x451a03
                        } else {
                            0xfef3c7
                        },
                        if ocr_ok {
                            if dark { 0x6ee7b7 } else { 0x15803d }
                        } else if dark {
                            0xfcd34d
                        } else {
                            0x92400e
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.muted))
                                    .child(concat!(
                                        "PaperLoom v",
                                        env!("CARGO_PKG_VERSION"),
                                        " · 纯 Rust 原生引擎 · GNU AGPL-3.0"
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(pal.muted))
                                    .child("数学公式说明：原生界面提供常见 LaTeX→Unicode 轻量预览；复制与导出保留原始 LaTeX 源码"),
                            ),
                    )
                    .child(ubtn_id(
                        cx,
                        dark,
                        "gen-toggle-logs",
                        Btn::Outline,
                        if self.show_logs { "隐藏运行日志" } else { "查看运行日志" },
                        |this, _, _, cx| {
                            this.show_logs = !this.show_logs;
                            cx.notify();
                        },
                    )),
            )
            .when(self.show_logs, |d| {
                let body = if self.logs.is_empty() {
                    "(暂无运行日志)".to_owned()
                } else {
                    self.logs.iter().cloned().collect::<Vec<_>>().join("\n")
                };
                let weak = cx.weak_entity();
                let on_select_start: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if let Some(r) = &mut this.reader {
                            r.selection = None;
                            cx.notify();
                        }
                    });
                });
                let logs_sel = selectable_text::selectable_group(
                    "gen-logs-sel",
                    LOG_GROUP_ID,
                    self.ro_selection.clone(),
                    self.focus.clone(),
                    Some(on_select_start),
                    div()
                        .w_full()
                        .p_2p5()
                        .pr(px(14.))
                        .child(selectable_text::SelectableText::new(
                            LOG_GROUP_ID,
                            0,
                            StyledText::new(body),
                            "",
                            self.ro_selection.clone(),
                            true,
                        ))
                        .into_any_element(),
                );
                let logs_box = div()
                    .id("gen-logs-box")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .bg(rgb(0x0f172a))
                    .text_color(rgb(0xcbd5e1))
                    .text_size(px(11.))
                    .child(logs_sel);
                d.child(
                    scrollbar::vscroll_box(
                        "gen-logs-scroll",
                        &self.forms.logs_scroll,
                        dark,
                        true,
                        logs_box,
                    )
                    .rounded_lg()
                    .overflow_hidden(),
                )
            });

        let body = scrollbar::vscroll_box(
            "general-modal-scroll-box",
            &self.forms.general_scroll,
            dark,
            false,
            div()
                .id("general-modal-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_5()
                .flex()
                .flex_col()
                .gap_4()
                .child(sec1)
                .child(sec2)
                .child(sec3)
                .child(sec4),
        )
        .flex_1()
        .min_h_0()
        .into_any_element();

        modal_shell(
            dark,
            window,
            "通用设置、本地存储与原生引擎状态",
            660.,
            590.,
            None,
            body,
            None,
            cx,
        )
    }

    #[inline(never)]
    fn modal_metadata(&self, id: i64, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let Ok(p) = self.db.paper_item(id) else {
            return modal_shell(
                dark,
                window,
                "文献信息",
                520.,
                240.,
                None,
                div().p_5().child("未找到该文献").into_any_element(),
                None,
                cx,
            );
        };
        let staged_status = self.forms.meta_status.as_str();
        let staged_pinned = self.forms.meta_pinned;
        let staged_folder = self.forms.meta_folder;
        let can_export = p.trans_status == "done"
            || self
                .dir
                .join("papers")
                .join(&p.file_hash)
                .join("trans_delta.zst")
                .exists()
            || self
                .dir
                .join("papers")
                .join(&p.file_hash)
                .join("translated.pdf")
                .exists();
        let export_hash = p.file_hash.clone();
        let export_title = p.title.clone();

        let mut statuses = div().flex().items_center().flex_wrap().gap_1p5();
        for (si, (title, status)) in [("未读", "unread"), ("在读", "reading"), ("已读", "done")]
            .into_iter()
            .enumerate()
        {
            statuses = statuses.child(ubtn_id(
                cx,
                dark,
                ("mstat", si),
                if staged_status == status {
                    Btn::Primary
                } else {
                    Btn::Outline
                },
                title,
                move |this, _, _, cx| {
                    this.forms.meta_status = status.into();
                    cx.notify();
                },
            ));
        }
        statuses = statuses.child(ubtn_id(
            cx,
            dark,
            "mpin",
            if staged_pinned {
                Btn::Amber
            } else {
                Btn::Outline
            },
            if staged_pinned {
                "★ 已置顶"
            } else {
                "☆ 置顶"
            },
            move |this, _, _, cx| {
                this.forms.meta_pinned = !this.forms.meta_pinned;
                cx.notify();
            },
        ));
        if can_export {
            statuses = statuses.child(ubtn_id(
                cx,
                dark,
                "mexport",
                Btn::Soft,
                "导出译文 PDF",
                move |this, _, _, cx| {
                    this.export_paper(export_hash.clone(), export_title.clone(), cx);
                },
            ));
        }

        let mut folders = div().flex().flex_wrap().gap_1();
        for (fi, (id2, name)) in std::iter::once((None, "未分类".to_owned()))
            .chain(self.folders.iter().map(|f| (Some(f.id), f.name.clone())))
            .enumerate()
        {
            folders = folders.child(ubtn_id(
                cx,
                dark,
                ("mfold", fi),
                if staged_folder == id2 {
                    Btn::Soft
                } else {
                    Btn::Outline
                },
                name,
                move |this, _, _, cx| {
                    this.forms.meta_folder = id2;
                    cx.notify();
                },
            ));
        }

        let mut tags = div().flex().flex_wrap().gap_1();
        if self.tags.is_empty() {
            tags = tags.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(pal.muted))
                    .child("暂无标签（可在左侧栏新建）"),
            );
        } else {
            for tag in &self.tags {
                let tid = tag.id;
                let enabled = self.forms.meta_tags.contains(&tid);
                tags = tags.child(ubtn_id(
                    cx,
                    dark,
                    ("mtag", tid as usize),
                    if enabled { Btn::Primary } else { Btn::Outline },
                    format!("#{}", tag.name),
                    move |this, _, _, cx| {
                        if let Some(pos) = this.forms.meta_tags.iter().position(|&v| v == tid) {
                            this.forms.meta_tags.remove(pos);
                        } else {
                            this.forms.meta_tags.push(tid);
                        }
                        cx.notify();
                    },
                ));
            }
        }

        let ai_btn = ubtn_id(cx, dark, "meta-ai-extract", Btn::Soft, "✨ AI 重新提取", move |this, _, _, cx| {
            let cfg = match Config::route(&this.db, "route_ai_chat") {
                Ok(c) => c,
                Err(e) => {
                    this.toast(e, cx);
                    this.open_providers_modal(cx);
                    return;
                }
            };
            let db = this.db.clone();
            this.status = "正在用 AI 提取元数据…".into();
            cx.notify();
            let task = cx.background_executor().spawn(async move {
                let pages = db.get_paper_pages(id)?;
                let first = pages
                    .iter()
                    .take(2)
                    .map(|p| p.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let raw = cfg
                    .ask(
                        "从英文学术论文前两页提取元数据，仅输出 JSON 对象（不要代码块），字段：title, authors(字符串数组), journal, year(数字或null), abstract。",
                        &first.chars().take(6500).collect::<String>(),
                    )
                    .await?;
                let clean = raw
                    .trim()
                    .trim_start_matches("```json")
                    .trim_matches('`')
                    .trim();
                serde_json::from_str::<Value>(clean).map_err(err)
            });
            cx.spawn(async move |view, cx| {
                let res = task.await;
                let _ = view.update(cx, |this, cx| {
                    if this.forms.record != Some(id) {
                        return;
                    }
                    match res {
                        Ok(v) => {
                            if let Some(t) = v["title"].as_str().filter(|s| !s.is_empty()) {
                                set(&this.forms.fields[0], t, cx);
                            }
                            if let Some(arr) = v["authors"].as_array() {
                                let a = arr
                                    .iter()
                                    .filter_map(|x| x.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                if !a.is_empty() {
                                    set(&this.forms.fields[1], &a, cx);
                                }
                            }
                            if let Some(j) = v["journal"].as_str().filter(|s| !s.is_empty()) {
                                set(&this.forms.fields[2], j, cx);
                            }
                            if let Some(y) = v["year"].as_i64() {
                                set(&this.forms.fields[3], &y.to_string(), cx);
                            }
                            if let Some(ab) = v["abstract"].as_str().filter(|s| !s.is_empty()) {
                                set(&this.forms.fields[6], ab, cx);
                            }
                            this.toast("AI 已提取元数据，确认后点击保存", cx);
                        }
                        Err(e) => this.toast(format!("AI 提取失败：{e}"), cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        })
        .into_any_element();

        let body = scrollbar::vscroll_box(
            "meta-modal-scroll-box",
            &self.forms.meta_scroll,
            dark,
            false,
            div()
                .id("meta-modal-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_5()
                .flex()
                .flex_col()
                .gap_3()
                .child(statuses)
                .child(field_label(dark, LABELS[0], &self.forms.fields[0]))
                .child(field_label(dark, LABELS[1], &self.forms.fields[1]))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(div().flex_1().child(field_label(
                            dark,
                            LABELS[2],
                            &self.forms.fields[2],
                        )))
                        .child(div().w(px(110.)).child(field_label(
                            dark,
                            LABELS[3],
                            &self.forms.fields[3],
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(div().flex_1().child(field_label(
                            dark,
                            LABELS[4],
                            &self.forms.fields[4],
                        )))
                        .child(div().flex_1().child(field_label(
                            dark,
                            LABELS[5],
                            &self.forms.fields[5],
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.muted))
                                .child("所属文件夹"),
                        )
                        .child(folders),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.muted))
                                .child("标签"),
                        )
                        .child(tags),
                )
                .child(field_label(dark, LABELS[6], &self.forms.fields[6])),
        )
        .flex_1()
        .min_h_0()
        .into_any_element();

        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(ubtn_id(
                cx,
                dark,
                "meta-del",
                Btn::Danger,
                "从文献库删除",
                move |this, _, _, cx| {
                    this.delete_paper_prompt(id, cx);
                },
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(ubtn_id(
                        cx,
                        dark,
                        "meta-cancel",
                        Btn::Outline,
                        "取消",
                        |this, _, _, cx| {
                            this.forms.record = None;
                            this.modal = None;
                            cx.notify();
                        },
                    ))
                    .child(ubtn_id(
                        cx,
                        dark,
                        "meta-save",
                        Btn::Primary,
                        "保存修改",
                        move |this, _, _, cx| {
                            let v = |i: usize| value(&this.forms.fields[i], cx);
                            let raw_title = v(0);
                            let title = if raw_title.is_empty() {
                                "Untitled".to_owned()
                            } else {
                                raw_title
                            };
                            let authors = v(1)
                                .split([',', '，', ';', '；'])
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .collect::<Vec<_>>();
                            let data = UpdatePaperMetadataInput {
                                id,
                                title,
                                authors: json!(authors).to_string(),
                                journal: v(2),
                                year: v(3).parse().ok(),
                                doi: v(4),
                                arxiv_id: v(5),
                                abstract_text: v(6),
                                folder_id: this.forms.meta_folder,
                            };
                            let tags = this.forms.meta_tags.clone();
                            let status = this.forms.meta_status.clone();
                            let pinned = this.forms.meta_pinned;
                            let res = this
                                .db
                                .update_paper_metadata(data)
                                .and_then(|_| this.db.set_paper_tags(id, tags))
                                .and_then(|_| {
                                    this.db.update_paper_reading_state(
                                        id,
                                        None,
                                        Some(status),
                                        Some(pinned),
                                        None,
                                    )
                                });
                            match res {
                                Ok(()) => {
                                    this.forms.record = None;
                                    this.modal = None;
                                    this.change_item(id, Ok(()), cx);
                                    this.toast("文献元数据已保存", cx);
                                }
                                Err(e) => {
                                    this.toast(format!("保存失败：{e}"), cx);
                                    cx.notify();
                                }
                            }
                        },
                    )),
            )
            .into_any_element();

        modal_shell(
            dark,
            window,
            "编辑文献元数据与分类",
            600.,
            600.,
            Some(ai_btn),
            body,
            Some(footer),
            cx,
        )
    }
}

impl Desktop {
    pub(super) fn change_item(
        &mut self,
        id: i64,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        match result.and_then(|_| self.db.paper_item(id)) {
            Ok(item) => {
                if let Some(r) = self.reader.as_mut().filter(|r| r.item.id == id) {
                    r.item = item.clone();
                }
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    *tab = item;
                }
                self.refresh(cx);
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }
}

fn terms(raw: &str) -> Result<Vec<(String, String, String)>, String> {
    let raw = raw.trim_start_matches('\u{feff}').trim();
    let mut rows = vec![];
    if raw.starts_with('[') {
        for item in serde_json::from_str::<Vec<Value>>(raw).map_err(err)? {
            if let (Some(term), Some(zh)) = (item["term"].as_str(), item["translation"].as_str()) {
                rows.push((
                    term.to_owned(),
                    zh.to_owned(),
                    item["domain"].as_str().unwrap_or("custom").to_owned(),
                ));
            }
        }
    } else {
        for line in raw.lines() {
            let mut columns = vec![];
            let mut quoted = false;
            let mut cell = String::new();
            let mut chars = line.chars().peekable();
            while let Some(ch) = chars.next() {
                match ch {
                    '"' if quoted && chars.peek() == Some(&'"') => {
                        chars.next();
                        cell.push('"');
                    }
                    '"' => quoted = !quoted,
                    ',' | '，' | '\t' if !quoted => {
                        columns.push(cell.trim().to_owned());
                        cell.clear();
                    }
                    _ => cell.push(ch),
                }
            }
            columns.push(cell.trim().to_owned());
            if columns.len() >= 2
                && !columns[0].is_empty()
                && !columns[1].is_empty()
                && !columns[0].eq_ignore_ascii_case("term")
                && !columns[0].eq_ignore_ascii_case("english")
                && columns[0] != "英文"
                && columns[0] != "英文术语"
            {
                rows.push((
                    columns[0].clone(),
                    columns[1].clone(),
                    columns
                        .get(2)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| "custom".into()),
                ));
            }
        }
    }
    if rows.is_empty() {
        return Err("未识别到有效术语行".into());
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::terms;
    #[test]
    fn glossary_parser_handles_csv_tsv_bom_and_json() {
        let csv = "\u{feff}term,translation,domain\n\"Self-Attention, Multi-Head\",多头自注意力,NLP\nAblation\t消融实验\n英文术语，中文译名，学科\nInversion，反演，地球物理";
        let rows = terms(csv).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0],
            (
                "Self-Attention, Multi-Head".into(),
                "多头自注意力".into(),
                "NLP".into()
            )
        );
        assert_eq!(
            rows[1],
            ("Ablation".into(), "消融实验".into(), "custom".into())
        );
        assert_eq!(
            rows[2],
            ("Inversion".into(), "反演".into(), "地球物理".into())
        );
        let js = r#"[{"term":"GRBF","translation":"高斯径向基函数","domain":"geophysics"}]"#;
        assert_eq!(terms(js).unwrap().len(), 1);
    }

    // Produce a small, repeatable document without looking in the user's library.
    fn sample_pdf(path: &std::path::Path) {
        use lopdf::{Document, Object, Stream, dictionary};
        let mut doc = Document::with_version("1.5");
        let pages = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding"
        });
        let content = doc.add_object(Stream::new(dictionary!{}, b"BT /F 12 Tf 50 720 Td (Reviewing remanent magnetization However, the multidimensional parameters of samples.) Tj ET".to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "Resources" => dictionary!{ "Font" => dictionary!{ "F" => font } }
        });
        doc.objects.insert(
            pages,
            dictionary! {
                "Type" => "Pages", "Count" => 1, "Kids" => vec![Object::Reference(page)],
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 800.into()]
            }
            .into(),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        doc.save(path).unwrap();
    }

    fn sample_reader(dir: &std::path::Path, db: &std::sync::Arc<super::Database>) -> super::Reader {
        let pdf_dir = dir.join("papers").join("samplehash");
        std::fs::create_dir_all(&pdf_dir).unwrap();
        sample_pdf(&pdf_dir.join("original.pdf"));
        let (item, _) = db
            .create_or_get_paper_by_hash("samplehash", "Sample", None)
            .unwrap();
        super::Reader::load(item, db.clone(), pdf_dir, false).unwrap()
    }

    #[test]
    fn provider_drafts_save_multiple_models_and_keep_original_routes() {
        use super::*;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let mut cx = TestAppContext::single();
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let win = cx.add_window(|window, cx| {
            Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx)
        });
        win.update(&mut cx, |d, window, cx| {
            d.open_providers_modal(cx);
            assert!(!d.provider_changed(cx));
            assert!(d.forms.key.read(cx).secret);
            assert!(value(&d.forms.url, cx).is_empty());
            assert!(d.save_route(cx).is_err());
            d.forms.use_deepseek(cx);
            assert_eq!(value(&d.forms.url, cx), DEEPSEEK_URL);
            assert!(d.provider_changed(cx));
            d.forms.new_provider(cx);
            set(&d.forms.url, "https://gateway.example/v1/responses/", cx);
            set(&d.forms.key, "fixture", cx);
            d.forms.protocol = "responses".into();
            set(&d.forms.model, "text-only", cx);
            d.select_model("text-only");
            window.focus(&d.forms.model.focus_handle(cx), cx);
            d.provider_key(&Keystroke::parse("enter").unwrap(), window, cx);
            assert_eq!(d.forms.enabled.len(), 1);
            assert!(d.forms.route_targets[2].is_none());
            set(&d.forms.model, "vision-pro", cx);
            d.select_model("vision-pro");
            d.add_current_model(cx);
            d.forms.route_targets[2] = d.current_model_target(cx);
            assert!(db.list_providers().unwrap().is_empty());
            d.provider_key(&Keystroke::parse("ctrl-s").unwrap(), window, cx);
            assert!(!d.provider_changed(cx));
        })
        .unwrap();
        let saved = db.list_providers().unwrap().remove(0);
        assert_eq!(saved.name, "gateway.example");
        assert_eq!(saved.format, "responses");
        let cfg = Config::route(&db, "route_ai_chat").unwrap();
        assert_eq!(cfg.request_url(), "https://gateway.example/v1/responses");
        assert_eq!(cfg.model, "text-only");
        assert_eq!(
            Config::route(&db, "route_vision_ocr").unwrap().model,
            "vision-pro"
        );
        win.update(&mut cx, |d, _, cx| {
            d.close_settings(cx);
            d.open_providers_modal(cx);
            assert_eq!(d.forms.enabled.len(), 2);
            set(&d.forms.model, "vision-pro", cx);
            d.select_model("vision-pro");
            assert!(d.forms.vision);
            assert!(!d.provider_changed(cx));
            d.forms.unstage_model("text-only", cx);
            assert!(d.provider_changed(cx));
            assert_eq!(
                Config::route(&db, "route_ai_chat").unwrap().model,
                "text-only"
            );
            d.save_route(cx).unwrap();
            assert!(Config::route(&db, "route_ai_chat").is_err());
            assert_eq!(
                Config::route(&db, "route_vision_ocr").unwrap().model,
                "vision-pro"
            );
            d.close_settings(cx);
        })
        .unwrap();
    }

    #[test]
    fn providers_modal_scroll_isolation_and_routes() {
        use super::*;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let mut cx = TestAppContext::single();
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let p = db
            .upsert_provider(UpsertProviderInput {
                id: None,
                name: "Sample".into(),
                format: "openai".into(),
                base_url: "https://example.org/v1".into(),
                api_key: "fixture".into(),
                enabled_models: r#"["gpt-6-astra","gpt-6-sol","gpt-6.1-sol","gpt-6.2-astra","gpt-6.2-sol","gpt-6.3-astra","gpt-6.4-sol","gpt-6.5-sol","gpt-6.6-sol"]"#.into(),
            })
            .unwrap();
        let reader = sample_reader(&dir, &db);
        let win = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.tabs.push(reader.item.clone());
            d.reader = Some(reader);
            d.open_providers_modal(cx);
            d
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        let (fs, ms) = win
            .read_with(&cx, |d, _| {
                (d.forms.form_scroll.clone(), d.forms.model_scroll.clone())
            })
            .unwrap();

        // 1. Scroll outer form down so modal-models is visible; background PDF must stay at 0.
        let fpos = fs.bounds().center();
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                ScrollEvent {
                    position: fpos,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-220.))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let form_y_before = f32::from(fs.offset().y);
        assert!(form_y_before < -50., "outer form should scroll");
        win.read_with(&cx, |d, _| {
            if let Some(r) = &d.reader {
                assert_eq!(
                    r.scroll, 0.,
                    "background reader must not scroll while modal is open"
                );
            }
        })
        .unwrap();

        // 2. Scroll over modal-models: ONLY modal-models should scroll; outer form & PDF stay put.
        assert!(
            f32::from(ms.max_offset().y) > 10.,
            "model list should overflow"
        );
        let mpos = ms.bounds().center();
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                ScrollEvent {
                    position: mpos,
                    delta: ScrollDelta::Lines(point(0., -2.)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert!(
            f32::from(ms.offset().y) < -10.,
            "model list must scroll on wheel"
        );
        assert!(
            (f32::from(fs.offset().y) - form_y_before).abs() < 0.5,
            "outer form must not move while model list still has scroll room"
        );
        win.read_with(&cx, |d, _| {
            if let Some(r) = &d.reader {
                assert_eq!(r.scroll, 0., "background reader must not scroll");
            }
        })
        .unwrap();

        // 3. Unified default + per-scene override persist via save_route.
        win.update(&mut cx, |d, _, cx| {
            d.set_all_routes(RouteTarget::Saved(p.id, "gpt-6.3-astra".into()));
            d.forms.route_targets[2] = Some(RouteTarget::Saved(p.id, "gpt-6-astra".into()));
            d.save_route(cx).unwrap();
        })
        .unwrap();
        let settings = db.get_all_settings().unwrap();
        assert_eq!(
            providers::routes(&settings, Some(p.id), "gpt-6.3-astra"),
            [true, true, false, true]
        );
        assert_eq!(
            providers::routes(&settings, Some(p.id), "gpt-6-astra"),
            [false, false, true, false]
        );
    }

    #[test]
    fn reader_selects_single_word_and_phrase_accurately() {
        use super::*;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let mut cx = TestAppContext::single();
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let reader = sample_reader(&dir, &db);
        let win = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.tabs.push(reader.item.clone());
            d.mode = 0;
            d.zoom = 0.5;
            d.reader = Some(reader);
            d
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();

        let (rem_start, rem_end, gap_before_how, gap_after_param, multi_mid, margin_pt) = win
            .update(&mut cx, |d, w, _| {
                let r = d.reader.as_ref().unwrap();
                let p = &r.doc.pages[0];
                let left_w = d
                    .sidebar_width
                    .min((f32::from(w.viewport_size().width) - 360.).max(195.));
                let pane_x = left_w + LEFT_HANDLE_W;
                let pane_y = 123.;
                let vw = (f32::from(w.viewport_size().width) - pane_x).max(100.);
                let width = ((vw - 26.) * d.zoom).max(75.).round();
                let x = ((vw - width) / 2.).max(0.);
                let h = (width * p.height / p.width).round().max(1.);
                let pt =
                    |u: f32, v: f32| point(px(pane_x + x + u * width), px(pane_y + 8. + v * h));
                let rem = p.words.iter().find(|w| w.text == "remanent").unwrap().bbox;
                let mag = p
                    .words
                    .iter()
                    .find(|w| w.text == "magnetization" && (w.bbox.y - rem.y).abs() < 0.005)
                    .unwrap()
                    .bbox;
                let how = p
                    .words
                    .iter()
                    .find(|w| w.text == "However" && (w.bbox.y - rem.y).abs() < 0.005)
                    .unwrap()
                    .bbox;
                let multi = p
                    .words
                    .iter()
                    .find(|w| w.text == "multidimensional" && (w.bbox.y - rem.y).abs() < 0.005)
                    .unwrap()
                    .bbox;
                let param = p
                    .words
                    .iter()
                    .find(|w| w.text == "parameters" && (w.bbox.y - rem.y).abs() < 0.005)
                    .unwrap()
                    .bbox;
                let of_w = p
                    .words
                    .iter()
                    .find(|w| w.text == "of" && (w.bbox.y - rem.y).abs() < 0.005)
                    .unwrap()
                    .bbox;
                let mid_y = rem.y + rem.h * 0.5;
                (
                    pt(rem.x + rem.w * 0.15, mid_y),
                    pt(rem.x + rem.w * 0.85, mid_y),
                    pt((mag.right() + how.x) * 0.5 + 0.002, mid_y),
                    pt((param.right() + of_w.x) * 0.5 - 0.001, mid_y),
                    pt(multi.x + multi.w * 0.5, mid_y),
                    pt(0.02, mid_y),
                )
            })
            .unwrap();

        let drag = |cx: &mut TestAppContext, from: Point<Pixels>, to: Point<Pixels>| {
            cx.update_window(win.into(), |_, w, cx| {
                w.dispatch_event(
                    MouseDownEvent {
                        button: MouseButton::Left,
                        position: from,
                        click_count: 1,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                w.dispatch_event(
                    MouseMoveEvent {
                        pressed_button: Some(MouseButton::Left),
                        position: to,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                w.dispatch_event(
                    MouseUpEvent {
                        button: MouseButton::Left,
                        position: to,
                        click_count: 1,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                w.draw(cx).clear(cx);
            })
            .unwrap();
        };

        // 1. Single-word drag must select ONLY "remanent", NOT the whole line.
        drag(&mut cx, rem_start, rem_end);
        let sel1 = win
            .read_with(&cx, |d, _| {
                d.reader
                    .as_ref()
                    .unwrap()
                    .selection
                    .as_ref()
                    .map(|s| s.content.text.clone())
            })
            .unwrap();
        assert_eq!(sel1.as_deref(), Some("remanent"));

        // 2. Phrase drag starting/ending in inter-word spaces selects exact phrase.
        drag(&mut cx, gap_before_how, gap_after_param);
        let sel2 = win
            .read_with(&cx, |d, _| {
                d.reader
                    .as_ref()
                    .unwrap()
                    .selection
                    .as_ref()
                    .map(|s| s.content.text.clone())
            })
            .unwrap();
        assert_eq!(
            sel2.as_deref(),
            Some("However, the multidimensional parameters")
        );

        // 3. Single click on a word selects only that single word.
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: multi_mid,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: multi_mid,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let sel3 = win
            .read_with(&cx, |d, _| {
                d.reader
                    .as_ref()
                    .unwrap()
                    .selection
                    .as_ref()
                    .map(|s| s.content.text.clone())
            })
            .unwrap();
        assert_eq!(sel3.as_deref(), Some("multidimensional"));

        // 4. Single click on empty margin clears selection.
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: margin_pt,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: margin_pt,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let sel4 = win
            .read_with(&cx, |d, _| d.reader.as_ref().unwrap().selection.is_some())
            .unwrap();
        assert!(!sel4);
    }

    #[test]
    fn right_panel_margin_drag_and_trans_engine_persistence() {
        use super::*;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let mut cx = TestAppContext::single();
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let win = cx.add_window(|window, cx| {
            let mut d = Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx);
            d.left = false;
            d.right = true;
            d.panel_width = 320.;
            d
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();

        // 1. Dragging inside the right panel's left padding edge (6px right of divider) must resize panel_width.
        let start_x = win.read_with(&cx, |d, _| d.panel_width).unwrap();
        let vp_w = cx
            .update_window(win.into(), |_, w, _| f32::from(w.viewport_size().width))
            .unwrap();
        let edge_inside_padding = vp_w - start_x + 6.;
        let drag_target = edge_inside_padding - 90.;
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(edge_inside_padding), px(220.)),
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseMoveEvent {
                    pressed_button: Some(MouseButton::Left),
                    position: point(px(drag_target), px(220.)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: point(px(drag_target), px(220.)),
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let new_width = win.read_with(&cx, |d, _| d.panel_width).unwrap();
        assert!(
            new_width > start_x + 60.,
            "dragging right-panel inner left edge should widen panel: before={start_x}, after={new_width}"
        );

        // 2. Switching translation engine persists across restart.
        win.update(&mut cx, |d, _, _| {
            d.set_trans_engine(TransEngine::AiBatch);
        })
        .unwrap();
        let win2 = cx.add_window(|window, cx| {
            Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx)
        });
        let restored = win2.read_with(&cx, |d, _| d.trans_engine).unwrap();
        assert_eq!(restored, TransEngine::AiBatch);
    }

    #[test]
    fn external_file_drop_and_folder_all_filter_work() {
        use super::*;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let mut cx = TestAppContext::single();
        let sample = dir.join("sample.pdf");
        sample_pdf(&sample);
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap());
        let f_mvi = db.create_folder("MVI", None).unwrap();
        let _f_img = db.create_folder("图像处理", None).unwrap();

        let win = cx.add_window(|window, cx| {
            Desktop::new(db.clone(), dir.clone(), dir.clone(), window, cx)
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();

        // 1. Simulate OS drag-enter -> paint drop overlay -> drag-over -> drop submit.
        let drop_pos = point(px(460.), px(320.));
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Entered {
                    position: drop_pos,
                    paths: ExternalPaths(vec![sample.clone()].into()),
                }),
                cx,
            );
            assert!(cx.has_active_drag(), "drag must be active after Entered");
            w.draw(cx).clear(cx);
            w.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Pending { position: drop_pos }),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Submit { position: drop_pos }),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        // Wait for background import task to finish.
        for _ in 0..80 {
            cx.run_until_parked();
            let done = win
                .read_with(&cx, |d, _| d.importing == 0 && d.library_total == 1)
                .unwrap();
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let (lib_total, uncat_total, cur_total) = win
            .read_with(&cx, |d, _| {
                (d.library_total, d.uncategorized_total, d.total)
            })
            .unwrap();
        assert_eq!(
            lib_total, 1,
            "dropped PDF must be imported even while drop-overlay is visible"
        );
        assert_eq!(uncat_total, 1);
        assert_eq!(cur_total, 1);

        // 2. Selecting an empty folder keeps library_total == 1, and clicking "全部文献" resets folder filter.
        win.update(&mut cx, |d, _, cx| {
            d.folder = Some(f_mvi.id);
            d.refresh(cx);
        })
        .unwrap();
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        let (lib_total_in_empty, filtered_total_in_empty, mvi_count) = win
            .read_with(&cx, |d, _| {
                (
                    d.library_total,
                    d.total,
                    d.folder_counts.get(&f_mvi.id).copied().unwrap_or(99),
                )
            })
            .unwrap();
        assert_eq!(lib_total_in_empty, 1);
        assert_eq!(filtered_total_in_empty, 0);
        assert_eq!(mvi_count, 0);

        // Clicking "全部文献 · 1" button directly via mouse coordinates clears folder filter.
        let all_btn_pos = point(px(72.), px(148.));
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: all_btn_pos,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: all_btn_pos,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let (folder_after, total_after) = win.read_with(&cx, |d, _| (d.folder, d.total)).unwrap();
        assert_eq!(
            folder_after, None,
            "clicking '全部文献' must clear selected folder"
        );
        assert_eq!(total_after, 1);

        // Selecting MVI again, then clicking "查看全部文献 (1)" in the empty state card also clears filter.
        win.update(&mut cx, |d, _, cx| {
            d.folder = Some(f_mvi.id);
            d.read_status = Some("unread".into());
            d.refresh(cx);
        })
        .unwrap();
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        win.update(&mut cx, |d, _, cx| d.reset_filters(cx)).unwrap();
        let (folder_reset, status_reset, total_reset) = win
            .read_with(&cx, |d, _| (d.folder, d.read_status.clone(), d.total))
            .unwrap();
        assert_eq!(folder_reset, None);
        assert_eq!(status_reset, None);
        assert_eq!(total_reset, 1);

        // 3. Drag-and-drop works even when a modal (.occlude()) is open.
        win.update(&mut cx, |d, _, cx| {
            d.modal = Some(Modal::General);
            cx.notify();
        })
        .unwrap();
        cx.update_window(win.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
            w.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Entered {
                    position: drop_pos,
                    paths: ExternalPaths(vec![sample.clone()].into()),
                }),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Submit { position: drop_pos }),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert!(!cx.update(|cx| cx.has_active_drag()));
    }
}
