import { create } from "zustand";
import * as ipc from "../services/ipc";
import {
  chatStream,
  extractMetadataWithLlm,
  resolveRouteConfig,
  type ChatTurn,
} from "../services/llmClient";
import { buildJumpUrl } from "../services/markdownCodec";
import type {
  Annotation,
  ApiProvider,
  ChatMessage,
  CorpusEntry,
  Folder,
  GlossaryEntry,
  JumpTarget,
  LeftTab,
  NoteTemplate,
  PaperDetail,
  PaperFilePaths,
  PaperFigure,
  PaperFilter,
  PaperListItem,
  PaperPage,
  RightTab,
  RouteKey,
  Tag,
  TocItem,
  ViewMode,
} from "../types";

export interface FigureChatEntry {
  role: "user" | "assistant";
  content: string;
  created_at: string;
}

export interface StoredFigure extends PaperFigure {
  ai_chat?: FigureChatEntry[];
}

export interface RunningFigureJob {
  paperId: number;
  figId: string;
  streaming: string;
  thinking: boolean;
  abortController: AbortController;
}

export interface BatchFigureProgress {
  paperId: number;
  total: number;
  completed: number;
  cancelled: boolean;
}

export interface ToastItem {
  id: string;
  type: "info" | "success" | "error";
  message: string;
}

export interface ActiveTransTask {
  taskId: string;
  stage: string;
  percent: number;
  message: string;
}

export interface AppendFragment {
  id: string;
  page: number;
  text: string;
}

interface AppStoreState {
  bootstrapped: boolean;
  appInfo: ipc.AppInfo | null;
  sidecarStatus: {
    ready: boolean;
    checking: boolean;
    error: string | null;
    rapidocrReady: boolean;
  };

  settings: Record<string, string>;
  providers: ApiProvider[];
  glossary: GlossaryEntry[];
  noteTemplates: NoteTemplate[];
  corpus: CorpusEntry[];

  folders: Folder[];
  tags: Tag[];
  papers: PaperListItem[];
  filter: PaperFilter;

  // Multi-tab reader state
  openTabs: number[];
  activePaperId: number | null;
  paperDetails: Record<number, PaperDetail>;
  paperPaths: Record<number, PaperFilePaths>;
  paperPages: Record<number, PaperPage[]>;
  paperToc: Record<number, TocItem[]>;
  annotationsByPaper: Record<number, Annotation[]>;
  notesByPaper: Record<number, string>;
  chatByPaper: Record<number, ChatMessage[]>;
  ingestingPaperIds: Record<number, boolean>;
  activeTransTasks: Record<number, ActiveTransTask>;
  runningFigureJobs: Record<string, RunningFigureJob>;
  batchFigureProgress: Record<number, BatchFigureProgress>;

  // Layout & reader controls
  leftTab: LeftTab;
  rightTab: RightTab;
  leftCollapsed: boolean;
  rightCollapsed: boolean;
  viewMode: ViewMode;
  dualLayout: "horizontal" | "vertical";
  syncScrollLocked: boolean;
  scale: number;
  currentPageByPaper: Record<number, number>;

  // Interactive reading tools
  appendTranslateMode: boolean;
  appendBuffer: AppendFragment[];
  highlightLockMode: boolean;
  activeAnnotationTool: "highlight" | "underline";
  activeHighlightColor: string;
  screenshotMode: null | "ocr" | "area";
  jumpTarget: JumpTarget | null;

  // Modals & notifications
  settingsModal: null | "providers" | "glossary" | "general";
  metadataModalPaperId: number | null;
  activeFigureChatId: string | null;
  toasts: ToastItem[];

  // Actions
  bootstrap: () => Promise<void>;
  checkSidecar: () => Promise<void>;
  pushToast: (type: ToastItem["type"], message: string) => void;
  dismissToast: (id: string) => void;

  refreshSettings: () => Promise<void>;
  updateSettingsBatch: (entries: Record<string, string>) => Promise<void>;
  refreshProviders: () => Promise<void>;
  refreshGlossary: () => Promise<void>;
  refreshNoteTemplates: () => Promise<void>;
  refreshCorpus: (kind?: string, query?: string) => Promise<void>;
  refreshFoldersAndTags: () => Promise<void>;
  refreshPapers: (overrideFilter?: PaperFilter) => Promise<void>;
  setFilter: (patch: Partial<PaperFilter>) => Promise<void>;

  importPaths: (paths: string[], folderId?: number | null) => Promise<void>;
  openPaperInTab: (paperId: number, targetPage?: number, annoId?: number) => Promise<void>;
  closeTab: (paperId: number) => void;
  reloadPaperDetail: (paperId: number) => Promise<void>;
  deletePaperById: (paperId: number) => Promise<void>;

  setLeftTab: (tab: LeftTab) => void;
  setRightTab: (tab: RightTab) => void;
  toggleLeftCollapsed: () => void;
  toggleRightCollapsed: () => void;
  setViewMode: (mode: ViewMode) => void;
  toggleDualLayout: () => void;
  toggleSyncScroll: () => void;
  setScale: (scale: number) => void;
  setPaperToc: (paperId: number, items: TocItem[]) => void;
  setCurrentPage: (paperId: number, page: number) => void;

  toggleAppendTranslateMode: () => void;
  addAppendFragment: (page: number, text: string) => void;
  removeAppendFragment: (id: string) => void;
  clearAppendBuffer: () => void;

  setHighlightLockMode: (on: boolean) => void;
  setActiveAnnotationTool: (tool: "highlight" | "underline") => void;
  setActiveHighlightColor: (color: string) => void;
  setScreenshotMode: (mode: null | "ocr" | "area") => void;
  triggerJump: (paperId: number, page: number, annoId?: number) => Promise<void>;

  refreshAnnotations: (paperId: number) => Promise<void>;
  saveNoteContent: (paperId: number, content: string) => Promise<void>;
  appendSnippetToNote: (
    paperId: number,
    opts: { label: string; text: string; page: number; annoId?: number; figId?: string }
  ) => Promise<void>;
  refreshChat: (paperId: number) => Promise<void>;

  startTranslation: (
    paperId: number,
    options?: {
      pages?: string;
      ignoreCache?: boolean;
      engine?: "ai" | "fast_free";
      pipeline?: "fast" | "babeldoc";
    }
  ) => Promise<void>;
  cancelTranslation: (paperId: number) => Promise<void>;

  setSettingsModal: (m: null | "providers" | "glossary" | "general") => void;
  setMetadataModalPaperId: (id: number | null) => void;
  setActiveFigureChatId: (figId: string | null) => void;
  startFigureAnalysisJob: (
    paperId: number,
    figId: string,
    opts?: { userPrompt?: string; isInitial?: boolean; silentToast?: boolean }
  ) => Promise<void>;
  stopFigureAnalysisJob: (paperId: number, figId: string) => void;
  clearFigureChat: (paperId: number, figId: string) => Promise<void>;
  analyzeAllFiguresInBackground: (paperId: number) => Promise<void>;
  stopAllFigureAnalysisJobs: (paperId: number) => void;
  getRoute: (key: RouteKey) => ReturnType<typeof resolveRouteConfig>;
}

let progressUnlisten: (() => void) | null = null;
const lastPageTimers = new Map<number, number>();

export const useAppStore = create<AppStoreState>((set, get) => ({
  bootstrapped: false,
  appInfo: null,
  sidecarStatus: { ready: false, checking: false, error: null, rapidocrReady: false },

  settings: {},
  providers: [],
  glossary: [],
  noteTemplates: [],
  corpus: [],

  folders: [],
  tags: [],
  papers: [],
  filter: {},

  openTabs: [],
  activePaperId: null,
  paperDetails: {},
  paperPaths: {},
  paperPages: {},
  paperToc: {},
  annotationsByPaper: {},
  notesByPaper: {},
  chatByPaper: {},
  ingestingPaperIds: {},
  activeTransTasks: {},
  runningFigureJobs: {},
  batchFigureProgress: {},

  leftTab: "library",
  rightTab: "ai",
  leftCollapsed: false,
  rightCollapsed: false,
  viewMode: "dual",
  dualLayout: "horizontal",
  syncScrollLocked: true,
  scale: 1.15,
  currentPageByPaper: {},

  appendTranslateMode: false,
  appendBuffer: [],
  highlightLockMode: false,
  activeAnnotationTool: "highlight",
  activeHighlightColor: "#FFE066",
  screenshotMode: null,
  jumpTarget: null,

  settingsModal: null,
  metadataModalPaperId: null,
  activeFigureChatId: null,
  toasts: [],

  pushToast: (type, message) => {
    const id = `t_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
    set((s) => ({ toasts: [...s.toasts.slice(-4), { id, type, message }] }));
    window.setTimeout(() => {
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    }, 4200);
  },

  dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  getRoute: (key) => {
    const { settings, providers } = get();
    return resolveRouteConfig(settings[key], providers);
  },

  bootstrap: async () => {
    if (get().bootstrapped) return;
    try {
      const [appInfo, settings, providers, glossary, noteTemplates, folders, tags, papers, corpus] =
        await Promise.all([
          ipc.getAppInfo(),
          ipc.getAllSettings(),
          ipc.listProviders(),
          ipc.listGlossary(),
          ipc.listNoteTemplates(),
          ipc.listFolders(),
          ipc.listTags(),
          ipc.listPapers({}),
          ipc.listCorpus(),
        ]);

      // Apply saved theme immediately
      if (settings.theme === "dark") {
        document.documentElement.classList.add("dark");
      } else {
        document.documentElement.classList.remove("dark");
      }

      set({
        bootstrapped: true,
        appInfo,
        settings,
        providers,
        glossary,
        noteTemplates,
        folders,
        tags,
        papers,
        corpus,
      });

      if (!progressUnlisten) {
        progressUnlisten = await ipc.onTransProgress((ev) => {
          if (!ev.paper_id) return;
          const pid = ev.paper_id;
          set((s) => ({
            activeTransTasks: {
              ...s.activeTransTasks,
              [pid]: {
                taskId: ev.task_id,
                stage: ev.stage,
                percent: ev.percent,
                message: ev.message || ev.stage,
              },
            },
            papers: s.papers.map((p) =>
              p.id === pid
                ? { ...p, trans_status: "running", trans_progress: ev.percent }
                : p
            ),
          }));
        });
      }

      // Run sidecar health check in background so UI loads instantly
      get().checkSidecar();
    } catch (err) {
      get().pushToast("error", `初始化失败: ${String(err)}`);
    }
  },

  checkSidecar: async () => {
    set((s) => ({ sidecarStatus: { ...s.sidecarStatus, checking: true, error: null } }));
    try {
      const res = await ipc.sidecarHealthCheck();
      set({
        sidecarStatus: {
          ready: res.ready,
          checking: false,
          error: res.ready ? null : "本地版面模型未就绪",
          rapidocrReady: res.rapidocr_ready,
        },
      });
    } catch (err) {
      set({
        sidecarStatus: {
          ready: false,
          checking: false,
          error: String(err),
          rapidocrReady: false,
        },
      });
    }
  },

  refreshSettings: async () => {
    const settings = await ipc.getAllSettings();
    if (settings.theme === "dark") {
      document.documentElement.classList.add("dark");
    } else {
      document.documentElement.classList.remove("dark");
    }
    set({ settings });
  },

  updateSettingsBatch: async (entries) => {
    await ipc.setSettingsBatch(entries);
    await get().refreshSettings();
  },

  refreshProviders: async () => {
    const providers = await ipc.listProviders();
    set({ providers });
  },

  refreshGlossary: async () => {
    const glossary = await ipc.listGlossary();
    set({ glossary });
  },

  refreshNoteTemplates: async () => {
    const noteTemplates = await ipc.listNoteTemplates();
    set({ noteTemplates });
  },

  refreshCorpus: async (kind, query) => {
    const corpus = await ipc.listCorpus(kind, query);
    set({ corpus });
  },

  refreshFoldersAndTags: async () => {
    const [folders, tags] = await Promise.all([ipc.listFolders(), ipc.listTags()]);
    set({ folders, tags });
  },

  refreshPapers: async (overrideFilter) => {
    const f = overrideFilter ?? get().filter;
    const papers = await ipc.listPapers(f);
    set({ papers });
  },

  setFilter: async (patch) => {
    const next = { ...get().filter, ...patch };
    set({ filter: next });
    await get().refreshPapers(next);
  },

  importPaths: async (paths, folderId) => {
    if (!paths.length) return;
    const targetFolder =
      folderId !== undefined
        ? folderId
        : get().filter.folder_id && (get().filter.folder_id ?? 0) > 0
          ? get().filter.folder_id!
          : null;
    try {
      const results = await ipc.importPdfPaths(paths, targetFolder);
      if (!results.length) {
        get().pushToast("info", "未检测到可导入的 PDF 文件");
        return;
      }
      const newOnes = results.filter((r) => !r.already_existed);
      const dupCount = results.length - newOnes.length;
      get().pushToast(
        "success",
        `已导入 ${newOnes.length} 篇文献${dupCount > 0 ? `（跳过 ${dupCount} 篇重复）` : ""}`
      );
      await get().refreshPapers();

      // Open the first imported paper immediately
      const firstId = results[0].paper.id;
      await get().openPaperInTab(firstId);

      // Ingest new papers via Python Sidecar (metadata + pages + figures)
      for (const item of newOnes) {
        const pid = item.paper.id;
        set((s) => ({ ingestingPaperIds: { ...s.ingestingPaperIds, [pid]: true } }));
        ipc
          .sidecarIngestPaper(pid)
          .then(async (res) => {
            if (res.paper) {
              set((s) => ({
                paperDetails: { ...s.paperDetails, [pid]: res.paper! },
              }));
              const pages = await ipc.getPaperPages(pid);
              set((s) => ({ paperPages: { ...s.paperPages, [pid]: pages } }));
            }
            // LLM fallback for metadata when DOI/arXiv absent & ai_chat route configured
            if (res.needs_llm_metadata && res.first_two_pages) {
              const chatRoute = get().getRoute("route_ai_chat");
              if (chatRoute && res.paper) {
                try {
                  const meta = await extractMetadataWithLlm(res.first_two_pages, chatRoute);
                  if (meta && meta.title) {
                    await ipc.updatePaperMetadata({
                      id: pid,
                      title: meta.title || res.paper.title,
                      authors: JSON.stringify(meta.authors),
                      journal: meta.journal || res.paper.journal,
                      year: meta.year ?? res.paper.year,
                      doi: res.paper.doi,
                      arxiv_id: res.paper.arxiv_id,
                      abstract_text: meta.abstract || res.paper.abstract_text,
                      folder_id: res.paper.folder_id,
                    });
                  }
                } catch {
                  // Ignore LLM metadata fallback failure silently
                }
              }
            }
            await get().reloadPaperDetail(pid);
            await get().refreshPapers();
          })
          .catch((err) => {
            get().pushToast("error", `文献解析失败: ${String(err)}`);
          })
          .finally(() => {
            set((s) => {
              const copy = { ...s.ingestingPaperIds };
              delete copy[pid];
              return { ingestingPaperIds: copy };
            });
          });
      }
    } catch (err) {
      get().pushToast("error", `导入失败: ${String(err)}`);
    }
  },

  reloadPaperDetail: async (paperId) => {
    const detail = await ipc.getPaper(paperId);
    if (!detail) return;
    const [paths, pages, annotations, note, chat] = await Promise.all([
      ipc.getPaperFilePaths(detail.file_hash),
      ipc.getPaperPages(paperId),
      ipc.listAnnotations(paperId),
      ipc.getNote(paperId),
      ipc.listChatMessages(paperId),
    ]);
    set((s) => ({
      paperDetails: { ...s.paperDetails, [paperId]: detail },
      paperPaths: { ...s.paperPaths, [paperId]: paths },
      paperPages: { ...s.paperPages, [paperId]: pages },
      annotationsByPaper: { ...s.annotationsByPaper, [paperId]: annotations },
      notesByPaper: { ...s.notesByPaper, [paperId]: note.content },
      chatByPaper: { ...s.chatByPaper, [paperId]: chat },
    }));
  },

  openPaperInTab: async (paperId, targetPage, annoId) => {
    const { openTabs, paperDetails } = get();
    const nextTabs = openTabs.includes(paperId) ? openTabs : [...openTabs, paperId];
    set({ openTabs: nextTabs, activePaperId: paperId });

    if (!paperDetails[paperId]) {
      await get().reloadPaperDetail(paperId);
    } else {
      // Refresh file paths in case translated.pdf just appeared
      const detail = get().paperDetails[paperId];
      if (detail) {
        const paths = await ipc.getPaperFilePaths(detail.file_hash);
        set((s) => ({ paperPaths: { ...s.paperPaths, [paperId]: paths } }));
      }
    }

    const detail = get().paperDetails[paperId];
    if (detail) {
      // Auto-recover ingest if a previous session exited before metadata/pages/figures finished
      if (detail.page_count === 0 && !get().ingestingPaperIds[paperId]) {
        set((s) => ({ ingestingPaperIds: { ...s.ingestingPaperIds, [paperId]: true } }));
        ipc
          .sidecarIngestPaper(paperId)
          .then(async () => {
            await get().reloadPaperDetail(paperId);
            await get().refreshPapers();
          })
          .catch(() => {})
          .finally(() => {
            set((s) => {
              const copy = { ...s.ingestingPaperIds };
              delete copy[paperId];
              return { ingestingPaperIds: copy };
            });
          });
      }

      // Mark as 'reading' automatically when first opened from 'unread'
      if (detail.read_status === "unread") {
        ipc.updatePaperReadingState({ id: paperId, readStatus: "reading" }).then(() => {
          get().refreshPapers();
        });
      }
      const pageToGo = targetPage ?? Math.max(1, detail.last_page || 1);
      set((s) => ({
        currentPageByPaper: { ...s.currentPageByPaper, [paperId]: pageToGo },
        jumpTarget: { paperId, page: pageToGo, annoId, nonce: Date.now() },
      }));
    }
  },

  closeTab: (paperId) => {
    const { openTabs, activePaperId } = get();
    const idx = openTabs.indexOf(paperId);
    if (idx === -1) return;
    const next = openTabs.filter((id) => id !== paperId);
    let nextActive = activePaperId;
    if (activePaperId === paperId) {
      nextActive = next[idx] ?? next[idx - 1] ?? null;
    }
    set({ openTabs: next, activePaperId: nextActive });
  },

  deletePaperById: async (paperId) => {
    await ipc.deletePaper(paperId);
    get().closeTab(paperId);
    set((s) => {
      const d = { ...s.paperDetails };
      delete d[paperId];
      return { paperDetails: d };
    });
    await get().refreshPapers();
    get().pushToast("info", "已删除文献及其本地缓存");
  },

  setLeftTab: (leftTab) => set({ leftTab }),
  setRightTab: (rightTab) => set({ rightTab }),
  toggleLeftCollapsed: () => set((s) => ({ leftCollapsed: !s.leftCollapsed })),
  toggleRightCollapsed: () => set((s) => ({ rightCollapsed: !s.rightCollapsed })),
  setViewMode: (viewMode) => set({ viewMode }),
  toggleDualLayout: () =>
    set((s) => ({ dualLayout: s.dualLayout === "horizontal" ? "vertical" : "horizontal" })),
  toggleSyncScroll: () => set((s) => ({ syncScrollLocked: !s.syncScrollLocked })),
  setScale: (scale) => set({ scale: Math.max(0.5, Math.min(3.0, Number(scale.toFixed(2)))) }),
  setPaperToc: (paperId, items) =>
    set((s) => ({ paperToc: { ...s.paperToc, [paperId]: items } })),

  setCurrentPage: (paperId, page) => {
    const safePage = Math.max(1, Math.floor(page));
    if (get().currentPageByPaper[paperId] === safePage) return;
    set((s) => ({
      currentPageByPaper: { ...s.currentPageByPaper, [paperId]: safePage },
    }));
    const existingTimer = lastPageTimers.get(paperId);
    if (existingTimer) window.clearTimeout(existingTimer);
    const timer = window.setTimeout(() => {
      ipc.updatePaperReadingState({ id: paperId, lastPage: safePage }).catch(() => {});
      lastPageTimers.delete(paperId);
    }, 800);
    lastPageTimers.set(paperId, timer);
  },

  toggleAppendTranslateMode: () =>
    set((s) => ({
      appendTranslateMode: !s.appendTranslateMode,
      appendBuffer: s.appendTranslateMode ? [] : s.appendBuffer,
    })),

  addAppendFragment: (page, text) =>
    set((s) => ({
      appendBuffer: [
        ...s.appendBuffer,
        { id: `frag_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`, page, text },
      ],
    })),

  removeAppendFragment: (id) =>
    set((s) => ({ appendBuffer: s.appendBuffer.filter((f) => f.id !== id) })),

  clearAppendBuffer: () => set({ appendBuffer: [] }),

  setHighlightLockMode: (highlightLockMode) => set({ highlightLockMode }),
  setActiveAnnotationTool: (activeAnnotationTool) => set({ activeAnnotationTool }),
  setActiveHighlightColor: (activeHighlightColor) => set({ activeHighlightColor }),
  setScreenshotMode: (screenshotMode) => set({ screenshotMode }),

  triggerJump: async (paperId, page, annoId) => {
    if (get().activePaperId !== paperId) {
      await get().openPaperInTab(paperId, page, annoId);
      return;
    }
    set((s) => ({
      currentPageByPaper: { ...s.currentPageByPaper, [paperId]: page },
      jumpTarget: { paperId, page, annoId, nonce: Date.now() },
    }));
  },

  refreshAnnotations: async (paperId) => {
    const list = await ipc.listAnnotations(paperId);
    set((s) => ({ annotationsByPaper: { ...s.annotationsByPaper, [paperId]: list } }));
  },

  saveNoteContent: async (paperId, content) => {
    set((s) => ({ notesByPaper: { ...s.notesByPaper, [paperId]: content } }));
    await ipc.saveNote(paperId, content);
  },

  appendSnippetToNote: async (paperId, opts) => {
    const current = get().notesByPaper[paperId] ?? (await ipc.getNote(paperId)).content;
    const url = buildJumpUrl({ page: opts.page, annoId: opts.annoId, figId: opts.figId });
    const raw = opts.text.trim();
    const isMultiLineStructured = raw.includes("\n") && /(?:^|\n)\s*(?:#{1,4}\s+|[-*]\s+|\d+\.\s+)/.test(raw);
    let snippet: string;
    if (isMultiLineStructured) {
      // Preserve clean Markdown heading & bullet hierarchy so Mindmap renders a real tree!
      const normalizedLines = raw
        .split(/\r?\n/)
        .map((ln) => ln.trimEnd())
        .filter((ln) => ln.trim().length > 0)
        .map((ln) => {
          // Demote top-level # to ### and ## to ### so it nests cleanly under the new ## section
          if (/^#{1,2}\s+/.test(ln)) return ln.replace(/^#{1,2}\s+/, "### ");
          return ln;
        });
      snippet = `\n\n## [${opts.label}](${url})\n${normalizedLines.join("\n")}`;
    } else {
      const cleaned = raw.replace(/\s+/g, " ");
      snippet = `\n- [${opts.label}](${url}) ${cleaned}`;
    }
    const next = current.trim() ? `${current.trimEnd()}${snippet}\n` : `# 文献笔记\n${snippet.trimStart()}\n`;
    await get().saveNoteContent(paperId, next);
    set({ rightTab: "notes", rightCollapsed: false });
    get().pushToast("success", `已摘录到笔记（含 P.${opts.page} 双向定位）`);
  },

  refreshChat: async (paperId) => {
    const list = await ipc.listChatMessages(paperId);
    set((s) => ({ chatByPaper: { ...s.chatByPaper, [paperId]: list } }));
  },

  startTranslation: async (paperId, options) => {
    const useFastFree = options?.engine !== "ai";
    const pipeline = options?.pipeline ?? "fast";
    const route = useFastFree ? null : get().getRoute("route_full_trans");
    if (!useFastFree && !route) {
      get().pushToast(
        "error",
        "未配置「全文原位翻译」AI 模型（可直接用「极速免费原位翻译」或先配置 AI）"
      );
      set({ settingsModal: "providers" });
      return;
    }
    if (get().activeTransTasks[paperId]) {
      get().pushToast("info", "该文献正在翻译中");
      return;
    }
    const { settings } = get();
    const taskId = `trans_${paperId}_${Date.now()}`;
    set((s) => ({
      activeTransTasks: {
        ...s.activeTransTasks,
        [paperId]: {
          taskId,
          stage: pipeline === "babeldoc" ? "BabelDOC 精排启动" : "极速原位启动",
          percent: 2,
          message: "正在启动本地原位排版翻译引擎...",
        },
      },
    }));

    try {
      const apiConfig = useFastFree
        ? { format: "fast_free", base_url: "", api_key: "", model: "google_gtx" }
        : {
            format: route!.provider.format,
            base_url: route!.provider.base_url,
            api_key: route!.provider.api_key,
            model: route!.model.id,
            disable_temp: Boolean(route!.model.disable_temp),
          };
      const res = await ipc.sidecarTranslatePaper({
        paper_id: paperId,
        task_id: taskId,
        api_config: apiConfig,
        pipeline,
        pages: options?.pages || null,
        skip_references: settings.skip_references !== "false",
        concurrency: useFastFree
          ? 8
          : Math.max(2, Number(settings.trans_concurrency || "3")),
        ocr_scanned: settings.ocr_scanned !== "false",
        ignore_cache: Boolean(options?.ignoreCache),
      });

      if (res.cancelled) {
        get().pushToast("info", "翻译任务已取消（已翻段落保留在本地缓存中）");
      } else {
        const secs = res.total_seconds ? `（耗时 ${res.total_seconds.toFixed(1)} 秒）` : "";
        get().pushToast("success", `全文原位排版翻译完成${secs}，已自动刷新双语对照`);
        await get().reloadPaperDetail(paperId);
        if (get().activePaperId === paperId && get().viewMode === "original") {
          set({ viewMode: "dual" });
        }
      }
    } catch (err) {
      get().pushToast("error", `全文翻译失败: ${String(err)}`);
    } finally {
      set((s) => {
        const copy = { ...s.activeTransTasks };
        delete copy[paperId];
        return { activeTransTasks: copy };
      });
      await get().refreshPapers();
      await get().reloadPaperDetail(paperId);
    }
  },

  cancelTranslation: async (paperId) => {
    const task = get().activeTransTasks[paperId];
    if (!task) return;
    try {
      await ipc.sidecarCancelTask(task.taskId);
      get().pushToast("info", "已发送取消指令，正在安全中止...");
    } catch (err) {
      get().pushToast("error", `取消失败: ${String(err)}`);
    }
  },

  setSettingsModal: (settingsModal) => set({ settingsModal }),
  setMetadataModalPaperId: (metadataModalPaperId) => set({ metadataModalPaperId }),
  setActiveFigureChatId: (activeFigureChatId) => set({ activeFigureChatId }),

  startFigureAnalysisJob: async (paperId, figId, opts) => {
    const jobKey = `${paperId}:${figId}`;
    // Lock: prevent duplicate concurrent analysis on the same figure
    if (get().runningFigureJobs[jobKey]) {
      return;
    }

    const route = get().getRoute("route_vision_ocr") ?? get().getRoute("route_ai_chat");
    if (!route) {
      get().pushToast("error", "请先在「AI 接口设置」中配置视觉多模态模型");
      set({ settingsModal: "providers" });
      return;
    }

    const detail = get().paperDetails[paperId] ?? (await ipc.getPaper(paperId));
    if (!detail) return;

    const parseFigs = (jsonStr: string): StoredFigure[] => {
      try {
        const arr = JSON.parse(jsonStr);
        return Array.isArray(arr) ? arr : [];
      } catch {
        return [];
      }
    };

    const allFigs = parseFigs(detail.figures_json);
    const fig = allFigs.find((f) => f.id === figId);
    if (!fig) return;

    const isInitial = opts?.isInitial ?? !opts?.userPrompt;
    const userPrompt = (opts?.userPrompt || "").trim();

    const ctrl = new AbortController();
    set((s) => ({
      runningFigureJobs: {
        ...s.runningFigureJobs,
        [jobKey]: {
          paperId,
          figId,
          streaming: "",
          thinking: false,
          abortController: ctrl,
        },
      },
    }));

    // Helper that re-reads latest figures_json before writing so concurrent batch figure jobs never clobber each other!
    const saveFigureChatSafe = async (nextChat: FigureChatEntry[]) => {
      const latestPaper = await ipc.getPaper(paperId);
      if (!latestPaper) return;
      const latestFigs = parseFigs(latestPaper.figures_json);
      const latestAssistant =
        [...nextChat].reverse().find((m) => m.role === "assistant")?.content || "";
      const updated = latestFigs.map((f) =>
        f.id === figId ? { ...f, ai_chat: nextChat, ai_analysis: latestAssistant } : f
      );
      await ipc.updatePaperFigures(paperId, JSON.stringify(updated));
      await get().reloadPaperDetail(paperId);
    };

    try {
      const existingHistory: FigureChatEntry[] =
        Array.isArray(fig.ai_chat) && fig.ai_chat.length > 0
          ? fig.ai_chat
          : fig.ai_analysis?.trim()
            ? [{ role: "assistant", content: fig.ai_analysis.trim(), created_at: new Date().toISOString() }]
            : [];

      const baseHistory: FigureChatEntry[] = isInitial
        ? []
        : [
            ...existingHistory,
            { role: "user", content: userPrompt, created_at: new Date().toISOString() },
          ];

      if (!isInitial) {
        await saveFigureChatSafe(baseHistory);
      }

      const base64Png = await ipc.readPaperImageBase64(detail.file_hash, fig.img_path);
      const sysMsg =
        `你是 PaperLoom 学术图表精读专家。当前正在解读论文《${detail.title}》第 ${fig.page} 页的 ${
          fig.type === "table" ? "表格" : "图表"
        }（${fig.id}）。\n` +
        `图注原文：${fig.caption || "（无）"}\n` +
        (fig.caption_zh ? `图注中文：${fig.caption_zh}\n` : "") +
        "要求：用清晰、结构化的简体中文回答，公式使用标准 LaTeX ($...$ / $$...$$)，紧密结合图像视觉细节与学术逻辑。";

      const turns: ChatTurn[] = [{ role: "system", content: sysMsg }];
      if (isInitial) {
        turns.push({
          role: "user",
          content:
            "请深度解读这张科研图表：\n" +
            "1. **图表核心定位**：一句话说明这张图展示的是方法原理还是实验结果；\n" +
            "2. **视觉要素拆解**：拆解子图、坐标轴/物理量、颜色条/图例含义；\n" +
            "3. **核心发现与论点支撑**：提炼关键趋势、对比结论以及对论文论点的支撑作用。",
          images: [{ mimeType: "image/png", base64: base64Png }],
        });
      } else {
        const prior = baseHistory.slice(0, -1);
        if (prior.length === 0) {
          turns.push({
            role: "user",
            content: userPrompt,
            images: [{ mimeType: "image/png", base64: base64Png }],
          });
        } else {
          turns.push({
            role: "user",
            content: "请参考这张学术图表回答后续问题。",
            images: [{ mimeType: "image/png", base64: base64Png }],
          });
          for (const m of prior.slice(-8)) {
            turns.push({ role: m.role, content: m.content });
          }
          turns.push({ role: "user", content: userPrompt });
        }
      }

      const answer = await chatStream(
        route,
        turns,
        (_d, full) => {
          set((s) => {
            const cur = s.runningFigureJobs[jobKey];
            if (!cur) return s;
            return {
              runningFigureJobs: {
                ...s.runningFigureJobs,
                [jobKey]: { ...cur, streaming: full, thinking: false },
              },
            };
          });
        },
        {
          temperature: 0.2,
          signal: ctrl.signal,
          onThinking: () => {
            set((s) => {
              const cur = s.runningFigureJobs[jobKey];
              if (!cur || cur.thinking) return s;
              return {
                runningFigureJobs: {
                  ...s.runningFigureJobs,
                  [jobKey]: { ...cur, thinking: true },
                },
              };
            });
          },
        }
      );

      if (!ctrl.signal.aborted && answer.trim()) {
        const finalChat: FigureChatEntry[] = [
          ...baseHistory,
          { role: "assistant", content: answer.trim(), created_at: new Date().toISOString() },
        ];
        await saveFigureChatSafe(finalChat);
        if (!opts?.silentToast) {
          get().pushToast("success", `图表 ${figId} 解读完成并已本地保存`);
        }
      }
    } catch (err) {
      if (!ctrl.signal.aborted && !opts?.silentToast) {
        get().pushToast("error", `图表 ${figId} 解读失败: ${String(err)}`);
      }
    } finally {
      set((s) => {
        const next = { ...s.runningFigureJobs };
        delete next[jobKey];
        return { runningFigureJobs: next };
      });
    }
  },

  stopFigureAnalysisJob: (paperId, figId) => {
    const jobKey = `${paperId}:${figId}`;
    const job = get().runningFigureJobs[jobKey];
    if (!job) return;
    job.abortController.abort();
    set((s) => {
      const next = { ...s.runningFigureJobs };
      delete next[jobKey];
      return { runningFigureJobs: next };
    });
    get().pushToast("info", `已中止图表 ${figId} 的解读任务`);
  },

  clearFigureChat: async (paperId, figId) => {
    const latestPaper = await ipc.getPaper(paperId);
    if (!latestPaper) return;
    let figs: StoredFigure[] = [];
    try {
      figs = JSON.parse(latestPaper.figures_json);
    } catch {
      figs = [];
    }
    const updated = figs.map((f) =>
      f.id === figId ? { ...f, ai_chat: [], ai_analysis: "" } : f
    );
    await ipc.updatePaperFigures(paperId, JSON.stringify(updated));
    await get().reloadPaperDetail(paperId);
  },

  analyzeAllFiguresInBackground: async (paperId) => {
    if (get().batchFigureProgress[paperId]) {
      get().pushToast("info", "该文献的图表批量解读正在后台运行中");
      return;
    }
    const route = get().getRoute("route_vision_ocr") ?? get().getRoute("route_ai_chat");
    if (!route) {
      get().pushToast("error", "请先在「AI 接口设置」中配置视觉多模态模型");
      set({ settingsModal: "providers" });
      return;
    }

    const detail = get().paperDetails[paperId] ?? (await ipc.getPaper(paperId));
    if (!detail) return;
    let figs: StoredFigure[] = [];
    try {
      figs = JSON.parse(detail.figures_json);
    } catch {
      figs = [];
    }

    // Only queue figures that do not yet have saved analysis
    const pendingFigs = figs.filter(
      (f) => !(f.ai_chat && f.ai_chat.length > 0) && !(f.ai_analysis && f.ai_analysis.trim())
    );
    if (pendingFigs.length === 0) {
      get().pushToast("info", "全部图表均已有保存的解读记录");
      return;
    }

    set((s) => ({
      batchFigureProgress: {
        ...s.batchFigureProgress,
        [paperId]: { paperId, total: pendingFigs.length, completed: 0, cancelled: false },
      },
    }));
    get().pushToast(
      "info",
      `开始后台批量解读 ${pendingFigs.length} 张未解读图表（可自由继续阅读）`
    );

    let cursor = 0;
    const CONCURRENCY = 2;

    const worker = async () => {
      while (true) {
        const bp = get().batchFigureProgress[paperId];
        if (!bp || bp.cancelled) return;
        const idx = cursor++;
        if (idx >= pendingFigs.length) return;
        const fig = pendingFigs[idx];
        await get().startFigureAnalysisJob(paperId, fig.id, {
          isInitial: true,
          silentToast: true,
        });
        set((s) => {
          const cur = s.batchFigureProgress[paperId];
          if (!cur) return s;
          return {
            batchFigureProgress: {
              ...s.batchFigureProgress,
              [paperId]: { ...cur, completed: cur.completed + 1 },
            },
          };
        });
      }
    };

    try {
      await Promise.all(Array.from({ length: Math.min(CONCURRENCY, pendingFigs.length) }, () => worker()));
      const finalBp = get().batchFigureProgress[paperId];
      if (finalBp && !finalBp.cancelled) {
        get().pushToast("success", `全部 ${pendingFigs.length} 张图表后台解读完成！`);
      }
    } finally {
      set((s) => {
        const next = { ...s.batchFigureProgress };
        delete next[paperId];
        return { batchFigureProgress: next };
      });
    }
  },

  stopAllFigureAnalysisJobs: (paperId) => {
    set((s) => {
      const bp = s.batchFigureProgress[paperId];
      return {
        batchFigureProgress: bp
          ? { ...s.batchFigureProgress, [paperId]: { ...bp, cancelled: true } }
          : s.batchFigureProgress,
      };
    });
    const jobs = Object.values(get().runningFigureJobs).filter((j) => j.paperId === paperId);
    for (const j of jobs) {
      get().stopFigureAnalysisJob(paperId, j.figId);
    }
    get().pushToast("info", "已停止该文献的图表批量解读");
  },
}));
