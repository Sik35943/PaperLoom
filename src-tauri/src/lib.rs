pub mod db;
pub mod fs_manager;
pub mod http_proxy;
pub mod sidecar;

use db::{
    AddCorpusInput, Annotation, ApiProvider, ChatMessage, CorpusEntry, CreateAnnotationInput,
    Database, Folder, GlossaryEntry, IngestPaperDbInput, Note, NoteTemplate, PaperDetail,
    PaperFilter, PaperListItem, PaperPage, PaperPageInput, Tag, UpdatePaperMetadataInput,
    UpsertProviderInput,
};
use fs_manager::{ImportedPaperResult, PaperFilePaths};
use http_proxy::{HttpProxyState, ProxyHttpRequest, ProxyHttpResponse};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sidecar::SidecarManager;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::ipc::Response as IpcResponse;
use tauri::{AppHandle, Manager, RunEvent, State};

pub struct AppState {
    pub db: Arc<Database>,
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub resource_dir: PathBuf,
    pub http_proxy: HttpProxyState,
    pub sidecar: Arc<SidecarManager>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslatePaperRequest {
    pub paper_id: i64,
    pub task_id: String,
    pub api_config: Value,
    pub pipeline: Option<String>,
    pub pages: Option<String>,
    pub skip_references: Option<bool>,
    pub concurrency: Option<i64>,
    pub ocr_scanned: Option<bool>,
    pub ignore_cache: Option<bool>,
}

// ---------- System & Data Dir Commands ----------

#[tauri::command]
fn get_app_info(state: State<'_, AppState>) -> Result<Value, String> {
    Ok(json!({
        "data_dir": state.data_dir.to_string_lossy(),
        "db_path": state.db.db_path().to_string_lossy(),
        "sidecar": sidecar::check_sidecar_paths_summary(&state.resource_dir),
    }))
}

#[tauri::command]
fn change_data_dir(state: State<'_, AppState>, new_dir: String) -> Result<Value, String> {
    let target = PathBuf::from(new_dir.trim());
    if target.as_os_str().is_empty() {
        return Err("target directory cannot be empty".to_string());
    }
    fs_manager::migrate_data_dir(&state.db, &state.config_dir, &state.data_dir, &target)?;
    Ok(json!({
        "migrated_to": target.to_string_lossy(),
        "restart_required": true
    }))
}

// ---------- Settings & Providers ----------

#[tauri::command]
fn get_all_settings(state: State<'_, AppState>) -> Result<HashMap<String, String>, String> {
    state.db.get_all_settings()
}

#[tauri::command]
fn set_setting(state: State<'_, AppState>, key: String, value: String) -> Result<(), String> {
    state.db.set_setting(&key, &value)
}

#[tauri::command]
fn set_settings_batch(
    state: State<'_, AppState>,
    entries: HashMap<String, String>,
) -> Result<(), String> {
    state.db.set_settings_batch(entries)
}

#[tauri::command]
fn list_providers(state: State<'_, AppState>) -> Result<Vec<ApiProvider>, String> {
    state.db.list_providers()
}

#[tauri::command]
fn upsert_provider(
    state: State<'_, AppState>,
    input: UpsertProviderInput,
) -> Result<ApiProvider, String> {
    state.db.upsert_provider(input)
}

#[tauri::command]
fn delete_provider(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_provider(id)
}

// ---------- Folders & Tags ----------

#[tauri::command]
fn list_folders(state: State<'_, AppState>) -> Result<Vec<Folder>, String> {
    state.db.list_folders()
}

#[tauri::command]
fn create_folder(
    state: State<'_, AppState>,
    name: String,
    parent_id: Option<i64>,
) -> Result<Folder, String> {
    state.db.create_folder(&name, parent_id)
}

#[tauri::command]
fn rename_folder(state: State<'_, AppState>, id: i64, name: String) -> Result<(), String> {
    state.db.rename_folder(id, &name)
}

#[tauri::command]
fn move_folder(
    state: State<'_, AppState>,
    id: i64,
    parent_id: Option<i64>,
) -> Result<(), String> {
    state.db.move_folder(id, parent_id)
}

#[tauri::command]
fn delete_folder(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_folder(id)
}

#[tauri::command]
fn list_tags(state: State<'_, AppState>) -> Result<Vec<Tag>, String> {
    state.db.list_tags()
}

#[tauri::command]
fn create_tag(state: State<'_, AppState>, name: String) -> Result<Tag, String> {
    state.db.create_tag(&name)
}

#[tauri::command]
fn delete_tag(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_tag(id)
}

#[tauri::command]
fn set_paper_tags(
    state: State<'_, AppState>,
    paper_id: i64,
    tag_ids: Vec<i64>,
) -> Result<(), String> {
    state.db.set_paper_tags(paper_id, tag_ids)
}

// ---------- Papers & Files ----------

#[tauri::command]
fn import_pdf_paths(
    state: State<'_, AppState>,
    paths: Vec<String>,
    folder_id: Option<i64>,
) -> Result<Vec<ImportedPaperResult>, String> {
    fs_manager::import_pdf_paths(&state.db, &state.data_dir, &paths, folder_id)
}

#[tauri::command]
fn list_papers(
    state: State<'_, AppState>,
    filter: Option<PaperFilter>,
) -> Result<Vec<PaperListItem>, String> {
    state.db.list_papers(filter.unwrap_or_default())
}

#[tauri::command]
fn get_paper(state: State<'_, AppState>, id: i64) -> Result<Option<PaperDetail>, String> {
    state.db.get_paper(id)
}

#[tauri::command]
fn get_paper_file_paths(
    state: State<'_, AppState>,
    file_hash: String,
) -> Result<PaperFilePaths, String> {
    Ok(fs_manager::get_paper_file_paths(
        &state.data_dir,
        &file_hash,
    ))
}

#[tauri::command]
fn read_paper_binary(
    state: State<'_, AppState>,
    file_hash: String,
    rel_path: String,
) -> Result<IpcResponse, String> {
    let bytes = fs_manager::read_paper_relative_bytes(&state.data_dir, &file_hash, &rel_path)?;
    Ok(IpcResponse::new(bytes))
}

#[tauri::command]
fn save_clip_image(
    state: State<'_, AppState>,
    file_hash: String,
    base64_png: String,
) -> Result<String, String> {
    fs_manager::save_clip_image(&state.data_dir, &file_hash, &base64_png)
}

#[tauri::command]
fn update_paper_metadata(
    state: State<'_, AppState>,
    input: UpdatePaperMetadataInput,
) -> Result<(), String> {
    state.db.update_paper_metadata(input)
}

#[tauri::command]
fn update_paper_reading_state(
    state: State<'_, AppState>,
    id: i64,
    last_page: Option<i64>,
    read_status: Option<String>,
    is_pinned: Option<bool>,
    folder_id: Option<Option<i64>>,
) -> Result<(), String> {
    state
        .db
        .update_paper_reading_state(id, last_page, read_status, is_pinned, folder_id)
}

#[tauri::command]
fn update_paper_figures(
    state: State<'_, AppState>,
    id: i64,
    figures_json: String,
) -> Result<(), String> {
    state.db.update_paper_figures(id, &figures_json)
}

#[tauri::command]
fn update_paper_ai_summary(
    state: State<'_, AppState>,
    id: i64,
    ai_summary: String,
) -> Result<(), String> {
    state.db.update_paper_ai_summary(id, &ai_summary)
}

#[tauri::command]
fn delete_paper(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    if let Some(hash) = state.db.delete_paper(id)? {
        let _ = fs_manager::remove_paper_files(&state.data_dir, &hash);
    }
    Ok(())
}

#[tauri::command]
fn get_paper_pages(state: State<'_, AppState>, paper_id: i64) -> Result<Vec<PaperPage>, String> {
    state.db.get_paper_pages(paper_id)
}

#[tauri::command]
fn search_paper_pages(
    state: State<'_, AppState>,
    paper_id: i64,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<PaperPage>, String> {
    state
        .db
        .search_paper_pages(paper_id, &query, limit.unwrap_or(6))
}

// ---------- Annotations, Notes, Templates, Chat, Glossary, Corpus ----------

#[tauri::command]
fn list_annotations(state: State<'_, AppState>, paper_id: i64) -> Result<Vec<Annotation>, String> {
    state.db.list_annotations(paper_id)
}

#[tauri::command]
fn create_annotation(
    state: State<'_, AppState>,
    input: CreateAnnotationInput,
) -> Result<Annotation, String> {
    state.db.create_annotation(input)
}

#[tauri::command]
fn update_annotation(
    state: State<'_, AppState>,
    id: i64,
    color: Option<String>,
    comment: Option<String>,
) -> Result<(), String> {
    state.db.update_annotation(id, color, comment)
}

#[tauri::command]
fn delete_annotation(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_annotation(id)
}

#[tauri::command]
fn get_note(state: State<'_, AppState>, paper_id: i64) -> Result<Note, String> {
    state.db.get_note(paper_id)
}

#[tauri::command]
fn save_note(state: State<'_, AppState>, paper_id: i64, content: String) -> Result<Note, String> {
    state.db.save_note(paper_id, &content)
}

#[tauri::command]
fn list_note_templates(state: State<'_, AppState>) -> Result<Vec<NoteTemplate>, String> {
    state.db.list_note_templates()
}

#[tauri::command]
fn upsert_note_template(
    state: State<'_, AppState>,
    id: Option<i64>,
    name: String,
    content: String,
) -> Result<NoteTemplate, String> {
    state.db.upsert_note_template(id, &name, &content)
}

#[tauri::command]
fn delete_note_template(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_note_template(id)
}

#[tauri::command]
fn list_chat_messages(
    state: State<'_, AppState>,
    paper_id: i64,
) -> Result<Vec<ChatMessage>, String> {
    state.db.list_chat_messages(paper_id)
}

#[tauri::command]
fn add_chat_message(
    state: State<'_, AppState>,
    paper_id: i64,
    role: String,
    content: String,
) -> Result<ChatMessage, String> {
    state.db.add_chat_message(paper_id, &role, &content)
}

#[tauri::command]
fn clear_chat_messages(state: State<'_, AppState>, paper_id: i64) -> Result<(), String> {
    state.db.clear_chat_messages(paper_id)
}

#[tauri::command]
fn list_glossary(state: State<'_, AppState>) -> Result<Vec<GlossaryEntry>, String> {
    state.db.list_glossary()
}

#[tauri::command]
fn upsert_glossary_entry(
    state: State<'_, AppState>,
    term: String,
    translation: String,
    domain: String,
) -> Result<GlossaryEntry, String> {
    state.db.upsert_glossary_entry(&term, &translation, &domain)
}

#[tauri::command]
fn delete_glossary_entry(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_glossary_entry(id)
}

#[tauri::command]
fn import_glossary_batch(
    state: State<'_, AppState>,
    entries: Vec<(String, String, String)>,
) -> Result<usize, String> {
    state.db.import_glossary_batch(entries)
}

#[tauri::command]
fn list_corpus(
    state: State<'_, AppState>,
    kind: Option<String>,
    query: Option<String>,
) -> Result<Vec<CorpusEntry>, String> {
    state.db.list_corpus(kind, query)
}

#[tauri::command]
fn add_corpus_entry(
    state: State<'_, AppState>,
    input: AddCorpusInput,
) -> Result<CorpusEntry, String> {
    state.db.add_corpus_entry(input)
}

#[tauri::command]
fn delete_corpus_entry(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_corpus_entry(id)
}

// ---------- Export & Backup ----------

#[tauri::command]
fn export_translated_pdf(
    state: State<'_, AppState>,
    file_hash: String,
    dest_path: String,
) -> Result<(), String> {
    fs_manager::export_translated_pdf(&state.data_dir, &file_hash, &dest_path)
}

#[tauri::command]
fn export_text_file(content: String, dest_path: String) -> Result<(), String> {
    fs_manager::export_text_file(&content, &dest_path)
}

#[tauri::command]
fn export_binary_file(base64_data: String, dest_path: String) -> Result<(), String> {
    fs_manager::export_binary_file(&base64_data, &dest_path)
}

#[tauri::command]
fn backup_library_zip(state: State<'_, AppState>, dest_path: String) -> Result<u64, String> {
    fs_manager::backup_library_zip(&state.db, &state.data_dir, &dest_path)
}

// ---------- HTTP Proxy (CORS-Free AI Calls) ----------

#[tauri::command]
async fn proxy_http_request(
    state: State<'_, AppState>,
    req: ProxyHttpRequest,
) -> Result<ProxyHttpResponse, String> {
    state.http_proxy.send_request(req).await
}

#[tauri::command]
async fn proxy_sse_stream(
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    req: ProxyHttpRequest,
) -> Result<(), String> {
    state.http_proxy.start_stream(app, request_id, req).await
}

#[tauri::command]
fn cancel_http_stream(state: State<'_, AppState>, request_id: String) -> Result<(), String> {
    state.http_proxy.cancel_stream(&request_id);
    Ok(())
}

// ---------- Python Sidecar RPC Commands ----------

#[tauri::command]
async fn sidecar_health_check(state: State<'_, AppState>) -> Result<Value, String> {
    state.sidecar.call("health_check", json!({}), 180).await
}

#[tauri::command]
fn sidecar_recent_logs(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    Ok(state.sidecar.get_recent_logs())
}

#[tauri::command]
async fn sidecar_ingest_paper(
    state: State<'_, AppState>,
    paper_id: i64,
) -> Result<Value, String> {
    let paper = state
        .db
        .get_paper(paper_id)?
        .ok_or_else(|| format!("paper {paper_id} not found"))?;
    let paths = fs_manager::get_paper_file_paths(&state.data_dir, &paper.file_hash);

    let res = state
        .sidecar
        .call(
            "ingest_paper",
            json!({
                "paper_id": paper_id,
                "pdf_path": paths.original_pdf,
                "output_dir": paths.paper_dir,
            }),
            300,
        )
        .await?;

    let pages: Vec<PaperPageInput> = res
        .get("pages")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(PaperPageInput {
                        page_no: item.get("page_no")?.as_i64()?,
                        text: item.get("text")?.as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let figures_json = res
        .get("figures")
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".to_string()))
        .unwrap_or_else(|| "[]".to_string());

    let authors_json = res.get("authors").and_then(|v| {
        if v.is_array() {
            serde_json::to_string(v).ok()
        } else {
            None
        }
    });

    let input = IngestPaperDbInput {
        id: paper_id,
        title: res
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string()),
        authors: authors_json,
        journal: res
            .get("journal")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        year: res.get("year").and_then(|v| v.as_i64()),
        doi: res
            .get("doi")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        arxiv_id: res
            .get("arxiv_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        abstract_text: res
            .get("abstract")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        full_text: res
            .get("full_text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        page_count: res.get("page_count").and_then(|v| v.as_i64()).unwrap_or(0),
        figures_json,
        pages,
    };

    state.db.update_paper_ingest_result(input)?;

    Ok(json!({
        "paper": state.db.get_paper(paper_id)?,
        "needs_llm_metadata": res.get("needs_llm_metadata").and_then(|v| v.as_bool()).unwrap_or(false),
        "first_two_pages": res.get("first_two_pages").and_then(|v| v.as_str()).unwrap_or(""),
        "is_scanned": res.get("is_scanned").and_then(|v| v.as_bool()).unwrap_or(false),
    }))
}

#[tauri::command]
async fn sidecar_translate_paper(
    state: State<'_, AppState>,
    req: TranslatePaperRequest,
) -> Result<Value, String> {
    let paper = state
        .db
        .get_paper(req.paper_id)?
        .ok_or_else(|| format!("paper {} not found", req.paper_id))?;
    let paths = fs_manager::get_paper_file_paths(&state.data_dir, &paper.file_hash);
    let glossary = state.db.list_glossary()?;
    let glossary_payload: Vec<Value> = glossary
        .into_iter()
        .map(|g| json!({ "term": g.term, "translation": g.translation, "domain": g.domain }))
        .collect();

    state
        .db
        .update_paper_translation_state(req.paper_id, "running", 0, "")?;

    let rpc_res = state
        .sidecar
        .call(
            "translate_pdf_inplace",
            json!({
                "task_id": req.task_id,
                "paper_id": req.paper_id,
                "pdf_path": paths.original_pdf,
                "output_pdf_path": paths.translated_pdf,
                "api_config": req.api_config,
                "glossary_list": glossary_payload,
                "options": {
                    "pipeline": req.pipeline.unwrap_or_else(|| "fast".to_string()),
                    "pages": req.pages,
                    "skip_references": req.skip_references.unwrap_or(true),
                    "concurrency": req.concurrency.unwrap_or(6),
                    "ocr_scanned": req.ocr_scanned.unwrap_or(true),
                    "ignore_cache": req.ignore_cache.unwrap_or(false),
                }
            }),
            3600,
        )
        .await;

    match rpc_res {
        Ok(val) => {
            let cancelled = val
                .get("cancelled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if cancelled {
                state
                    .db
                    .update_paper_translation_state(req.paper_id, "cancelled", 0, "")?;
            } else {
                state
                    .db
                    .update_paper_translation_state(req.paper_id, "done", 100, "")?;
            }
            Ok(val)
        }
        Err(err) => {
            state
                .db
                .update_paper_translation_state(req.paper_id, "error", 0, &err)?;
            Err(err)
        }
    }
}

#[tauri::command]
async fn sidecar_cancel_task(state: State<'_, AppState>, task_id: String) -> Result<Value, String> {
    state
        .sidecar
        .call("cancel_task", json!({ "task_id": task_id }), 15)
        .await
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let default_app_data = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let resource_dir = app
                .path()
                .resource_dir()
                .unwrap_or_else(|_| PathBuf::from("."));

            let data_dir = fs_manager::resolve_data_dir(&config_dir, &default_app_data);
            let db_path = data_dir.join("library.db");
            let db = Arc::new(Database::open(&db_path)?);
            let sidecar = Arc::new(SidecarManager::new(
                app.handle().clone(),
                db.clone(),
                data_dir.clone(),
                resource_dir.clone(),
            ));

            app.manage(AppState {
                db,
                data_dir,
                config_dir,
                resource_dir,
                http_proxy: HttpProxyState::new(),
                sidecar,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            change_data_dir,
            get_all_settings,
            set_setting,
            set_settings_batch,
            list_providers,
            upsert_provider,
            delete_provider,
            list_folders,
            create_folder,
            rename_folder,
            move_folder,
            delete_folder,
            list_tags,
            create_tag,
            delete_tag,
            set_paper_tags,
            import_pdf_paths,
            list_papers,
            get_paper,
            get_paper_file_paths,
            read_paper_binary,
            save_clip_image,
            update_paper_metadata,
            update_paper_reading_state,
            update_paper_figures,
            update_paper_ai_summary,
            delete_paper,
            get_paper_pages,
            search_paper_pages,
            list_annotations,
            create_annotation,
            update_annotation,
            delete_annotation,
            get_note,
            save_note,
            list_note_templates,
            upsert_note_template,
            delete_note_template,
            list_chat_messages,
            add_chat_message,
            clear_chat_messages,
            list_glossary,
            upsert_glossary_entry,
            delete_glossary_entry,
            import_glossary_batch,
            list_corpus,
            add_corpus_entry,
            delete_corpus_entry,
            export_translated_pdf,
            export_text_file,
            export_binary_file,
            backup_library_zip,
            proxy_http_request,
            proxy_sse_stream,
            cancel_http_stream,
            sidecar_health_check,
            sidecar_recent_logs,
            sidecar_ingest_paper,
            sidecar_translate_paper,
            sidecar_cancel_task,
        ])
        .build(tauri::generate_context!())
        .expect("error while building PaperLoom Tauri application");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            if let Some(state) = handle.try_state::<AppState>() {
                state.sidecar.shutdown();
            }
        }
    });
}
