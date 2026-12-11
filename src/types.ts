export type ApiFormat = "openai" | "gemini" | "anthropic";

export interface ProviderModelOption {
  id: string;
  vision: boolean;
  disable_temp?: boolean;
}

export interface ApiProvider {
  id: number;
  name: string;
  format: ApiFormat;
  base_url: string;
  api_key: string;
  enabled_models: string; // JSON string of ProviderModelOption[]
  created_at: string;
}

export interface ModelRoute {
  provider_id: number;
  model_id: string;
}

export type RouteKey =
  | "route_full_trans"
  | "route_selection_trans"
  | "route_vision_ocr"
  | "route_ai_chat";

export interface Folder {
  id: number;
  name: string;
  parent_id: number | null;
  sort_order: number;
}

export interface Tag {
  id: number;
  name: string;
}

export type ReadStatus = "unread" | "reading" | "done";
export type TransStatus = "none" | "running" | "done" | "error" | "cancelled";

export interface PaperListItem {
  id: number;
  file_hash: string;
  folder_id: number | null;
  title: string;
  authors: string; // JSON array string
  journal: string;
  year: number | null;
  doi: string;
  arxiv_id: string;
  abstract_text: string;
  page_count: number;
  last_page: number;
  read_status: ReadStatus;
  is_pinned: boolean;
  trans_status: TransStatus;
  trans_progress: number;
  trans_error: string;
  created_at: string;
  tag_ids: number[];
}

export interface PaperDetail extends PaperListItem {
  full_text: string;
  figures_json: string;
  ai_summary: string;
}

export interface PaperPage {
  paper_id: number;
  page_no: number;
  text: string;
}

export interface PaperFilePaths {
  paper_dir: string;
  original_pdf: string;
  translated_pdf: string;
  translated_exists: boolean;
  figures_dir: string;
  clips_dir: string;
}

export interface PaperFilter {
  folder_id?: number | null;
  tag_id?: number | null;
  read_status?: string | null;
  pinned_only?: boolean;
  query?: string;
}

export interface PaperFigure {
  id: string;
  page: number;
  type: "figure" | "table";
  caption: string;
  caption_zh: string;
  img_path: string;
  bbox: { x: number; y: number; w: number; h: number };
  ai_analysis?: string;
}

export interface AiSummaryCards {
  background: string;
  problem: string;
  method: string;
  findings: string;
  limitations: string;
}

export interface AnnotationRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Annotation {
  id: number;
  paper_id: number;
  page: number;
  type: "highlight" | "underline" | "area";
  side: "original" | "translated";
  rects: string; // JSON string of AnnotationRect[]
  color: string;
  quote: string;
  comment: string;
  img_path: string;
  created_at: string;
}

export interface Note {
  paper_id: number;
  content: string;
  updated_at: string;
}

export interface NoteTemplate {
  id: number;
  name: string;
  content: string;
  is_builtin: boolean;
}

export interface ChatMessage {
  id: number;
  paper_id: number;
  role: "user" | "assistant";
  content: string;
  created_at: string;
}

export interface GlossaryEntry {
  id: number;
  term: string;
  translation: string;
  domain: string;
}

export interface CorpusEntry {
  id: number;
  type: "word" | "sentence";
  source_text: string;
  phonetic: string;
  translation: string;
  context_sentence: string;
  paper_id: number | null;
  paper_title: string | null;
  page: number | null;
  created_at: string;
}

export interface TocItem {
  title: string;
  page: number | null;
  items: TocItem[];
}

export type ViewMode = "original" | "dual" | "translated";
export type RightTab = "ai" | "figures" | "notes" | "corpus";
export type LeftTab = "library" | "toc" | "annotations";

export interface JumpTarget {
  paperId: number;
  page: number;
  annoId?: number;
  nonce: number;
}

export interface TransProgressEvent {
  paper_id: number | null;
  task_id: string;
  stage: string;
  percent: number;
  message: string | null;
}

export interface WordLookupResult {
  word: string;
  phonetic: string;
  partOfSpeech: string;
  academicMeaning: string;
  generalMeaning: string;
  exampleZh: string;
}

export function parseAuthors(raw: string): string[] {
  try {
    const arr = JSON.parse(raw);
    return Array.isArray(arr) ? arr.map(String) : [];
  } catch {
    return raw ? [raw] : [];
  }
}

export function parseProviderModels(raw: string): ProviderModelOption[] {
  try {
    const arr = JSON.parse(raw);
    if (!Array.isArray(arr)) return [];
    return arr.map((item) => {
      if (typeof item === "string") {
        return { id: item, vision: inferVisionModel(item), disable_temp: inferDisableTemp(item) };
      }
      return {
        id: String(item.id),
        vision: Boolean(item.vision),
        disable_temp: Boolean(item.disable_temp),
      };
    });
  } catch {
    return [];
  }
}

export function inferVisionModel(modelId: string): boolean {
  const m = modelId.toLowerCase();
  return (
    m.includes("gpt-4o") ||
    m.includes("gpt-4.1") ||
    m.includes("gpt-4.5") ||
    m.includes("gpt-5") ||
    m.includes("o3") ||
    m.includes("o4") ||
    m.includes("gemini-1.5") ||
    m.includes("gemini-2") ||
    m.includes("gemini-3") ||
    m.includes("gemini-4") ||
    m.includes("claude-3") ||
    m.includes("claude-4") ||
    m.includes("claude-sonnet") ||
    m.includes("claude-opus") ||
    m.includes("claude-haiku") ||
    m.includes("vision") ||
    m.includes("-vl") ||
    m.includes("pixtral") ||
    m.includes("glm-4v") ||
    m.includes("internvl")
  );
}

export function inferDisableTemp(modelId: string): boolean {
  const m = modelId.toLowerCase();
  return /^o[134](-|$)/.test(m) || m.includes("/o1") || m.includes("/o3") || m.includes("/o4");
}
