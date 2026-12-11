import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import type {
  Annotation,
  ApiProvider,
  ChatMessage,
  CorpusEntry,
  Folder,
  GlossaryEntry,
  Note,
  NoteTemplate,
  PaperDetail,
  PaperFilePaths,
  PaperFilter,
  PaperListItem,
  PaperPage,
  Tag,
  TransProgressEvent,
} from "../types";

export interface AppInfo {
  data_dir: string;
  db_path: string;
  sidecar: {
    resource_dir: string;
    bundled_sidecar_exists: boolean;
    bundled_offline_assets_exists: boolean;
  };
}

export interface ImportedPaperResult {
  paper: PaperListItem;
  already_existed: boolean;
  original_path: string;
  paper_dir: string;
}

export interface ProxyHttpRequest {
  url: string;
  method: string;
  headers: Record<string, string>;
  body?: string | null;
  timeout_secs?: number;
}

export interface ProxyHttpResponse {
  status: number;
  headers: Record<string, string>;
  body: string;
}

export interface StreamChunkEvent {
  request_id: string;
  chunk: string;
  done: boolean;
  status: number | null;
  error: string | null;
}

export interface IngestPaperResponse {
  paper: PaperDetail | null;
  needs_llm_metadata: boolean;
  first_two_pages: string;
  is_scanned: boolean;
}

// ---------- System ----------
export const getAppInfo = () => invoke<AppInfo>("get_app_info");
export const changeDataDir = (newDir: string) =>
  invoke<{ migrated_to: string; restart_required: boolean }>("change_data_dir", { newDir });

// ---------- Settings & Providers ----------
export const getAllSettings = () => invoke<Record<string, string>>("get_all_settings");
export const setSetting = (key: string, value: string) =>
  invoke<void>("set_setting", { key, value });
export const setSettingsBatch = (entries: Record<string, string>) =>
  invoke<void>("set_settings_batch", { entries });

export const listProviders = () => invoke<ApiProvider[]>("list_providers");
export const upsertProvider = (input: {
  id?: number | null;
  name: string;
  format: string;
  base_url: string;
  api_key: string;
  enabled_models: string;
}) => invoke<ApiProvider>("upsert_provider", { input });
export const deleteProvider = (id: number) => invoke<void>("delete_provider", { id });

// ---------- Folders & Tags ----------
export const listFolders = () => invoke<Folder[]>("list_folders");
export const createFolder = (name: string, parentId: number | null) =>
  invoke<Folder>("create_folder", { name, parentId });
export const renameFolder = (id: number, name: string) =>
  invoke<void>("rename_folder", { id, name });
export const moveFolder = (id: number, parentId: number | null) =>
  invoke<void>("move_folder", { id, parentId });
export const deleteFolder = (id: number) => invoke<void>("delete_folder", { id });

export const listTags = () => invoke<Tag[]>("list_tags");
export const createTag = (name: string) => invoke<Tag>("create_tag", { name });
export const deleteTag = (id: number) => invoke<void>("delete_tag", { id });
export const setPaperTags = (paperId: number, tagIds: number[]) =>
  invoke<void>("set_paper_tags", { paperId, tagIds });

// ---------- Papers & Files ----------
export const importPdfPaths = (paths: string[], folderId: number | null) =>
  invoke<ImportedPaperResult[]>("import_pdf_paths", { paths, folderId });
export const listPapers = (filter?: PaperFilter) =>
  invoke<PaperListItem[]>("list_papers", { filter: filter ?? {} });
export const getPaper = (id: number) => invoke<PaperDetail | null>("get_paper", { id });
export const getPaperFilePaths = (fileHash: string) =>
  invoke<PaperFilePaths>("get_paper_file_paths", { fileHash });

export const readPaperBinary = async (fileHash: string, relPath: string): Promise<Uint8Array> => {
  const buf = await invoke<ArrayBuffer>("read_paper_binary", { fileHash, relPath });
  return new Uint8Array(buf);
};

// Object URL cache for figure/clip images
const blobUrlCache = new Map<string, string>();
export const getPaperImageObjectUrl = async (fileHash: string, relPath: string): Promise<string> => {
  const key = `${fileHash}::${relPath}`;
  const cached = blobUrlCache.get(key);
  if (cached) return cached;
  const bytes = await readPaperBinary(fileHash, relPath);
  const blob = new Blob([bytes as unknown as BlobPart], { type: "image/png" });
  const url = URL.createObjectURL(blob);
  blobUrlCache.set(key, url);
  return url;
};

export const readPaperImageBase64 = async (fileHash: string, relPath: string): Promise<string> => {
  const bytes = await readPaperBinary(fileHash, relPath);
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
};

export const saveClipImage = (fileHash: string, base64Png: string) =>
  invoke<string>("save_clip_image", { fileHash, base64Png });

export const updatePaperMetadata = (input: {
  id: number;
  title: string;
  authors: string;
  journal: string;
  year: number | null;
  doi: string;
  arxiv_id: string;
  abstract_text: string;
  folder_id: number | null;
}) => invoke<void>("update_paper_metadata", { input });

export const updatePaperReadingState = (params: {
  id: number;
  lastPage?: number;
  readStatus?: string;
  isPinned?: boolean;
  folderId?: number | null;
}) =>
  invoke<void>("update_paper_reading_state", {
    id: params.id,
    lastPage: params.lastPage ?? null,
    readStatus: params.readStatus ?? null,
    isPinned: params.isPinned ?? null,
    folderId: params.folderId === undefined ? null : params.folderId,
  });

export const updatePaperFigures = (id: number, figuresJson: string) =>
  invoke<void>("update_paper_figures", { id, figuresJson });

export const updatePaperAiSummary = (id: number, aiSummary: string) =>
  invoke<void>("update_paper_ai_summary", { id, aiSummary });

export const deletePaper = (id: number) => invoke<void>("delete_paper", { id });
export const getPaperPages = (paperId: number) =>
  invoke<PaperPage[]>("get_paper_pages", { paperId });
export const searchPaperPages = (paperId: number, query: string, limit = 6) =>
  invoke<PaperPage[]>("search_paper_pages", { paperId, query, limit });

// ---------- Annotations, Notes, Templates, Chat, Glossary, Corpus ----------
export const listAnnotations = (paperId: number) =>
  invoke<Annotation[]>("list_annotations", { paperId });
export const createAnnotation = (input: {
  paper_id: number;
  page: number;
  type: "highlight" | "underline" | "area";
  side: "original" | "translated";
  rects: string;
  color: string;
  quote: string;
  comment: string;
  img_path: string;
}) => invoke<Annotation>("create_annotation", { input });
export const updateAnnotation = (id: number, color?: string, comment?: string) =>
  invoke<void>("update_annotation", { id, color: color ?? null, comment: comment ?? null });
export const deleteAnnotation = (id: number) => invoke<void>("delete_annotation", { id });

export const getNote = (paperId: number) => invoke<Note>("get_note", { paperId });
export const saveNote = (paperId: number, content: string) =>
  invoke<Note>("save_note", { paperId, content });

export const listNoteTemplates = () => invoke<NoteTemplate[]>("list_note_templates");
export const upsertNoteTemplate = (id: number | null, name: string, content: string) =>
  invoke<NoteTemplate>("upsert_note_template", { id, name, content });
export const deleteNoteTemplate = (id: number) => invoke<void>("delete_note_template", { id });

export const listChatMessages = (paperId: number) =>
  invoke<ChatMessage[]>("list_chat_messages", { paperId });
export const addChatMessage = (paperId: number, role: "user" | "assistant", content: string) =>
  invoke<ChatMessage>("add_chat_message", { paperId, role, content });
export const clearChatMessages = (paperId: number) =>
  invoke<void>("clear_chat_messages", { paperId });

export const listGlossary = () => invoke<GlossaryEntry[]>("list_glossary");
export const upsertGlossaryEntry = (term: string, translation: string, domain: string) =>
  invoke<GlossaryEntry>("upsert_glossary_entry", { term, translation, domain });
export const deleteGlossaryEntry = (id: number) => invoke<void>("delete_glossary_entry", { id });
export const importGlossaryBatch = (entries: [string, string, string][]) =>
  invoke<number>("import_glossary_batch", { entries });

export const listCorpus = (kind?: string, query?: string) =>
  invoke<CorpusEntry[]>("list_corpus", { kind: kind ?? null, query: query ?? null });
export const addCorpusEntry = (input: {
  type: "word" | "sentence";
  source_text: string;
  phonetic: string;
  translation: string;
  context_sentence: string;
  paper_id: number | null;
  page: number | null;
}) => invoke<CorpusEntry>("add_corpus_entry", { input });
export const deleteCorpusEntry = (id: number) => invoke<void>("delete_corpus_entry", { id });

// ---------- Export & Backup ----------
export const exportTranslatedPdf = (fileHash: string, destPath: string) =>
  invoke<void>("export_translated_pdf", { fileHash, destPath });
export const exportTextFile = (content: string, destPath: string) =>
  invoke<void>("export_text_file", { content, destPath });
export const exportBinaryFile = (base64Data: string, destPath: string) =>
  invoke<void>("export_binary_file", { base64Data, destPath });
export const backupLibraryZip = (destPath: string) =>
  invoke<number>("backup_library_zip", { destPath });

// ---------- HTTP Proxy ----------
export const proxyHttpRequest = (req: ProxyHttpRequest) =>
  invoke<ProxyHttpResponse>("proxy_http_request", { req });
export const proxySseStream = (requestId: string, req: ProxyHttpRequest) =>
  invoke<void>("proxy_sse_stream", { requestId, req });
export const cancelHttpStream = (requestId: string) =>
  invoke<void>("cancel_http_stream", { requestId });
export const onHttpStreamChunk = (handler: (ev: StreamChunkEvent) => void): Promise<UnlistenFn> =>
  listen<StreamChunkEvent>("http-stream-chunk", (e) => handler(e.payload));

// ---------- Sidecar ----------
export const sidecarHealthCheck = () =>
  invoke<{
    ready: boolean;
    doclayout_ready: boolean;
    rapidocr_ready: boolean;
    cache_dir: string;
    offline_assets_zip: string | null;
  }>("sidecar_health_check");
export const sidecarRecentLogs = () => invoke<string[]>("sidecar_recent_logs");
export const sidecarIngestPaper = (paperId: number) =>
  invoke<IngestPaperResponse>("sidecar_ingest_paper", { paperId });
export const sidecarTranslatePaper = (req: {
  paper_id: number;
  task_id: string;
  api_config: Record<string, unknown>;
  pipeline?: "fast" | "babeldoc";
  pages?: string | null;
  skip_references?: boolean;
  concurrency?: number;
  ocr_scanned?: boolean;
  ignore_cache?: boolean;
}) =>
  invoke<{ cancelled: boolean; output_pdf_path: string; total_seconds?: number }>(
    "sidecar_translate_paper",
    { req }
  );
export const sidecarCancelTask = (taskId: string) =>
  invoke<{ cancelled: boolean }>("sidecar_cancel_task", { taskId });

export const onTransProgress = (handler: (ev: TransProgressEvent) => void): Promise<UnlistenFn> =>
  listen<TransProgressEvent>("trans-progress", (e) => handler(e.payload));

// ---------- Native Dialog Helpers ----------
export const pickPdfFilesDialog = async (): Promise<string[]> => {
  const res = await openDialog({
    multiple: true,
    filters: [{ name: "PDF 学术文献", extensions: ["pdf"] }],
    title: "选择要导入的英文 PDF 文献",
  });
  if (!res) return [];
  return Array.isArray(res) ? res : [res];
};

export const pickDirectoryDialog = async (title = "选择文件夹"): Promise<string | null> => {
  const res = await openDialog({ directory: true, multiple: false, title });
  return typeof res === "string" ? res : null;
};

export const pickSaveFileDialog = async (
  defaultPath: string,
  filterName: string,
  extensions: string[]
): Promise<string | null> => {
  const res = await saveDialog({
    defaultPath,
    filters: [{ name: filterName, extensions }],
  });
  return res ?? null;
};

export const pickOpenTextFileDialog = async (
  filterName: string,
  extensions: string[]
): Promise<string | null> => {
  const res = await openDialog({
    multiple: false,
    filters: [{ name: filterName, extensions }],
  });
  return typeof res === "string" ? res : null;
};
