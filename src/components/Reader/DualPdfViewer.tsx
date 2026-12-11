import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import * as pdfjsLib from "pdfjs-dist";
import pdfWorkerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import {
  Camera,
  FileText,
  Hand,
  Highlighter,
  Languages,
  Loader2,
  Lock,
  Maximize2,
  MoveHorizontal,
  SquareDashedMousePointer,
  Underline,
  Unlock,
  X,
  Zap,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { cleanPdfSelectionText } from "../../services/llmClient";
import { useAppStore } from "../../store/useAppStore";
import type { Annotation, AnnotationRect, TocItem } from "../../types";
import { AnnotationLayer } from "./AnnotationLayer";
import { FigureChatModal, type ExtendedPaperFigure } from "./FigureChatModal";
import { ScreenshotOcrModal, ScreenshotPageOverlay } from "./ScreenshotMask";
import { SelectionPopup, type ActiveSelectionInfo } from "./SelectionPopup";

pdfjsLib.GlobalWorkerOptions.workerSrc = pdfWorkerUrl;

const HIGHLIGHT_COLORS = ["#FFE066", "#86EFAC", "#93C5FD", "#FCA5A5", "#DDD6FE"];

interface BlockAlignItem {
  id: string;
  page: number;
  rect: AnnotationRect;
  en: string;
  zh: string;
}

interface MirrorHighlight {
  page: number;
  side: "original" | "translated";
  rects: AnnotationRect[];
}

interface PdfPageSlotProps {
  doc: pdfjsLib.PDFDocumentProxy;
  paperId: number;
  fileHash: string;
  pageNumber: number;
  side: "original" | "translated";
  scale: number;
  shouldRender: boolean;
  handMode: boolean;
  defaultAspect: number;
  annotations: Annotation[];
  flashingAnnoId: number | null;
  mirrorRects: AnnotationRect[];
  pageFigures: ExtendedPaperFigure[];
  runningFigureIds: Record<string, boolean>;
  onOpenFigureChat: (figId: string) => void;
  onSelectText: (info: ActiveSelectionInfo) => void;
  onCapturedForOcr: (payload: {
    page: number;
    side: "original" | "translated";
    normRect: { x: number; y: number; w: number; h: number };
    dataUrl: string;
    base64: string;
  }) => void;
}

const PdfPageSlot: React.FC<PdfPageSlotProps> = React.memo(
  ({
    doc,
    paperId,
    fileHash,
    pageNumber,
    side,
    scale,
    shouldRender,
    handMode,
    defaultAspect,
    annotations,
    flashingAnnoId,
    mirrorRects,
    pageFigures,
    runningFigureIds,
    onOpenFigureChat,
    onSelectText,
    onCapturedForOcr,
  }) => {
    const containerRef = useRef<HTMLDivElement>(null);
    const canvasRef = useRef<HTMLCanvasElement>(null);
    const textLayerRef = useRef<HTMLDivElement>(null);
    const [dims, setDims] = useState<{ w: number; h: number }>({
      w: Math.round(595 * scale),
      h: Math.round(595 * scale * defaultAspect),
    });

    useEffect(() => {
      let cancelled = false;
      let renderTask: pdfjsLib.RenderTask | null = null;
      let textLayerInstance: pdfjsLib.TextLayer | null = null;

      const render = async () => {
        if (!shouldRender) return;
        const page = await doc.getPage(pageNumber);
        if (cancelled) return;

        const viewport = page.getViewport({ scale });
        const cssW = Math.floor(viewport.width);
        const cssH = Math.floor(viewport.height);
        setDims({ w: cssW, h: cssH });

        const canvas = canvasRef.current;
        if (canvas) {
          const dpr = Math.min(window.devicePixelRatio || 1, 2);
          canvas.width = Math.floor(cssW * dpr);
          canvas.height = Math.floor(cssH * dpr);
          canvas.style.width = `${cssW}px`;
          canvas.style.height = `${cssH}px`;
          const ctx = canvas.getContext("2d");
          if (ctx) {
            ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
            renderTask = page.render({ canvasContext: ctx, viewport });
            try {
              await renderTask.promise;
            } catch {
              // Cancelled on quick scroll/zoom
            }
          }
        }

        if (cancelled) return;
        const tlDiv = textLayerRef.current;
        if (tlDiv) {
          tlDiv.innerHTML = "";
          tlDiv.style.setProperty("--scale-factor", String(scale));
          try {
            const textContent = await page.getTextContent();
            if (cancelled) return;
            textLayerInstance = new pdfjsLib.TextLayer({
              textContentSource: textContent,
              container: tlDiv,
              viewport,
            });
            await textLayerInstance.render();
          } catch {
            // TextLayer cancelled
          }
        }
      };

      render();
      return () => {
        cancelled = true;
        renderTask?.cancel();
        textLayerInstance?.cancel();
      };
    }, [doc, pageNumber, scale, shouldRender]);

    const extractSelectionFromDom = (isDblClick: boolean, clientX: number, clientY: number) => {
      const sel = window.getSelection();
      if (!sel || sel.isCollapsed || !containerRef.current) return;
      const raw = sel.toString();
      const cleaned = cleanPdfSelectionText(raw);
      if (!cleaned) return;

      const pageRect = containerRef.current.getBoundingClientRect();
      if (pageRect.width <= 0 || pageRect.height <= 0) return;

      const range = sel.getRangeAt(0);
      const clientRects = Array.from(range.getClientRects()).filter(
        (r) => r.width > 1 && r.height > 1
      );
      const normRects: AnnotationRect[] = clientRects.map((r) => ({
        x: Number(Math.max(0, (r.left - pageRect.left) / pageRect.width).toFixed(5)),
        y: Number(Math.max(0, (r.top - pageRect.top) / pageRect.height).toFixed(5)),
        w: Number(Math.min(1, r.width / pageRect.width).toFixed(5)),
        h: Number(Math.min(1, r.height / pageRect.height).toFixed(5)),
      }));

      const singleWord =
        isDblClick || (/^[A-Za-z][A-Za-z0-9'-]{1,32}$/.test(cleaned) && !cleaned.includes(" "));

      onSelectText({
        paperId,
        page: pageNumber,
        side,
        text: cleaned,
        isSingleWord: singleWord,
        rects: normRects,
        x: clientX,
        y: clientY,
      });
    };

    return (
      <div
        ref={containerRef}
        data-side={side}
        data-page-number={pageNumber}
        style={{ width: `${dims.w}px`, height: `${dims.h}px` }}
        onMouseUp={(e) => {
          if (e.detail >= 2) return; // Handled by onDoubleClick
          extractSelectionFromDom(false, e.clientX, e.clientY);
        }}
        onDoubleClick={(e) => extractSelectionFromDom(true, e.clientX, e.clientY)}
        className="relative mx-auto my-3 bg-white shadow-md border border-slate-200/80 dark:border-slate-700 overflow-hidden shrink-0"
      >
        {shouldRender ? (
          <>
            <canvas ref={canvasRef} className="block" />
            <div
              ref={textLayerRef}
              className={`pl-text-layer ${handMode ? "pointer-events-none select-none" : ""}`}
            />
            {/* Cross-pane synchronized selection mirror highlight */}
            {mirrorRects.length > 0 && (
              <div className="absolute inset-0 pointer-events-none z-15">
                {mirrorRects.map((r, idx) => (
                  <div
                    key={idx}
                    style={{
                      left: `${r.x * 100}%`,
                      top: `${r.y * 100}%`,
                      width: `${r.w * 100}%`,
                      height: `${r.h * 100}%`,
                    }}
                    className="absolute bg-violet-500/25 border-b-[1.5px] border-violet-500/70 rounded-[2px] transition-all duration-100"
                  />
                ))}
              </div>
            )}
            <AnnotationLayer
              paperId={paperId}
              page={pageNumber}
              side={side}
              annotations={annotations}
              flashingAnnoId={flashingAnnoId}
            />
            {/* Interactive Figure Pop-out Pin Badges directly on PDF page */}
            {pageFigures.length > 0 && (
              <div className="absolute inset-0 pointer-events-none z-25">
                {pageFigures.map((fig) => {
                  const isRunning = Boolean(runningFigureIds[fig.id]);
                  const chatCount =
                    fig.ai_chat?.length || (fig.ai_analysis && fig.ai_analysis.trim() ? 1 : 0);
                  const hasAnalysis = chatCount > 0;
                  const topPct = Math.max(0.5, Math.min(94, fig.bbox.y * 100));
                  const rightEdgePct = Math.max(8, Math.min(98, (fig.bbox.x + fig.bbox.w) * 100));
                  return (
                    <button
                      key={fig.id}
                      type="button"
                      onMouseDown={(e) => e.stopPropagation()}
                      onClick={(e) => {
                        e.stopPropagation();
                        onOpenFigureChat(fig.id);
                      }}
                      style={{
                        top: `${topPct}%`,
                        left: `${rightEdgePct}%`,
                        transform: "translate(-100%, -4px)",
                      }}
                      title={
                        isRunning
                          ? `${fig.id} 正在后台解读中（点击打开实时进度窗）`
                          : hasAnalysis
                            ? `点击展开 ${fig.id} 已保存的 AI 解读与追问对话（共 ${chatCount} 条记录）`
                            : `点击弹出 ${fig.id} 的 AI 图表解读对话窗`
                      }
                      className={`absolute pointer-events-auto h-6 px-2 rounded-full text-[11px] font-medium flex items-center gap-1 shadow-md border transition cursor-pointer ${
                        isRunning
                          ? "bg-amber-500 text-white border-amber-600 animate-pulse opacity-100"
                          : hasAnalysis
                            ? "bg-indigo-600 text-white border-indigo-700 hover:bg-indigo-700 opacity-95"
                            : "bg-white/85 dark:bg-slate-900/85 text-indigo-700 dark:text-indigo-300 border-indigo-300/80 hover:bg-indigo-600 hover:text-white opacity-60 hover:opacity-100"
                      }`}
                    >
                      <span>{isRunning ? "⏳" : "✨"}</span>
                      <span>
                        {isRunning ? "解读中..." : hasAnalysis ? `图解(${chatCount})` : "解读"}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}
            <ScreenshotPageOverlay
              paperId={paperId}
              fileHash={fileHash}
              page={pageNumber}
              side={side}
              canvasRef={canvasRef}
              onCapturedForOcr={onCapturedForOcr}
            />
          </>
        ) : (
          <div className="w-full h-full flex items-center justify-center text-xs text-slate-300 dark:text-slate-600">
            第 {pageNumber} 页
          </div>
        )}
        <div className="absolute bottom-1 right-2 text-[10px] text-slate-400/80 pointer-events-none select-none z-20">
          {pageNumber}
        </div>
      </div>
    );
  }
);

export const DualPdfViewer: React.FC = () => {
  const {
    openTabs,
    activePaperId,
    paperDetails,
    paperPaths,
    annotationsByPaper,
    viewMode,
    dualLayout,
    syncScrollLocked,
    scale,
    setScale,
    setPaperToc,
    currentPageByPaper,
    setCurrentPage,
    jumpTarget,
    openPaperInTab,
    closeTab,
    appendTranslateMode,
    addAppendFragment,
    highlightLockMode,
    setHighlightLockMode,
    activeAnnotationTool,
    setActiveAnnotationTool,
    activeHighlightColor,
    setActiveHighlightColor,
    screenshotMode,
    setScreenshotMode,
    activeTransTasks,
    startTranslation,
    refreshAnnotations,
    runningFigureJobs,
    activeFigureChatId,
    setActiveFigureChatId,
    pushToast,
  } = useAppStore();

  const detail = activePaperId ? paperDetails[activePaperId] : null;
  const paths = activePaperId ? paperPaths[activePaperId] : null;
  const annotations = activePaperId ? annotationsByPaper[activePaperId] ?? [] : [];
  const currentPage = activePaperId ? currentPageByPaper[activePaperId] ?? 1 : 1;

  const paperFigures: ExtendedPaperFigure[] = useMemo(() => {
    if (!detail?.figures_json) return [];
    try {
      const arr = JSON.parse(detail.figures_json);
      return Array.isArray(arr) ? arr : [];
    } catch {
      return [];
    }
  }, [detail?.figures_json]);

  const runningFigureIds = useMemo(() => {
    const map: Record<string, boolean> = {};
    if (!detail) return map;
    for (const job of Object.values(runningFigureJobs)) {
      if (job.paperId === detail.id) map[job.figId] = true;
    }
    return map;
  }, [runningFigureJobs, detail?.id]);

  const activeFigureForChat = useMemo(
    () => (activeFigureChatId ? paperFigures.find((f) => f.id === activeFigureChatId) ?? null : null),
    [activeFigureChatId, paperFigures]
  );

  const [origDoc, setOrigDoc] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [transDoc, setTransDoc] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [blocksMap, setBlocksMap] = useState<BlockAlignItem[]>([]);
  const [mirrorHighlight, setMirrorHighlight] = useState<MirrorHighlight | null>(null);
  const [loadingPdf, setLoadingPdf] = useState(false);
  const [defaultPageDims, setDefaultPageDims] = useState<{ w: number; h: number }>({
    w: 595,
    h: 842,
  });
  const defaultAspect = defaultPageDims.h / Math.max(1, defaultPageDims.w);
  const [visibleCenterPage, setVisibleCenterPage] = useState(1);
  const [pageInput, setPageInput] = useState("1");
  const [selection, setSelection] = useState<ActiveSelectionInfo | null>(null);
  const [flashingAnnoId, setFlashingAnnoId] = useState<number | null>(null);
  const [ocrCapture, setOcrCapture] = useState<{
    page: number;
    side: "original" | "translated";
    normRect: { x: number; y: number; w: number; h: number };
    dataUrl: string;
    base64: string;
  } | null>(null);

  const viewportWrapRef = useRef<HTMLDivElement>(null);
  const leftScrollRef = useRef<HTMLDivElement>(null);
  const rightScrollRef = useRef<HTMLDivElement>(null);
  const syncGuardRef = useRef<"left" | "right" | null>(null);
  const syncTimerRef = useRef<number | null>(null);
  const scaleRef = useRef(scale);
  scaleRef.current = scale;

  // Dual-mode center divider split percentage (15% ~ 85%, double-click to reset to 50%)
  const [dualSplitPct, setDualSplitPct] = useState(50);
  const draggingDualSplitRef = useRef(false);

  // Hand-pan drag (toggle button, Spacebar hold, or Middle Mouse Button)
  const [handMode, setHandMode] = useState(false);
  const [spaceHeld, setSpaceHeld] = useState(false);
  const [isPanning, setIsPanning] = useState(false);
  const panStateRef = useRef<{
    el: HTMLDivElement;
    startX: number;
    startY: number;
    scrollLeft: number;
    scrollTop: number;
  } | null>(null);

  const effectiveHandMode = handMode || spaceHeld;

  useEffect(() => {
    const onMove = (e: MouseEvent) => {
      if (draggingDualSplitRef.current && viewportWrapRef.current) {
        const rect = viewportWrapRef.current.getBoundingClientRect();
        if (dualLayout === "vertical") {
          if (rect.height > 0) {
            const pct = ((e.clientY - rect.top) / rect.height) * 100;
            setDualSplitPct(Math.max(18, Math.min(82, pct)));
          }
        } else if (rect.width > 0) {
          const pct = ((e.clientX - rect.left) / rect.width) * 100;
          setDualSplitPct(Math.max(15, Math.min(85, pct)));
        }
        return;
      }
      if (panStateRef.current) {
        const ps = panStateRef.current;
        ps.el.scrollLeft = ps.scrollLeft - (e.clientX - ps.startX);
        ps.el.scrollTop = ps.scrollTop - (e.clientY - ps.startY);
      }
    };
    const onUp = () => {
      if (draggingDualSplitRef.current) {
        draggingDualSplitRef.current = false;
        document.body.style.cursor = "";
        document.body.style.userSelect = "";
      }
      if (panStateRef.current) {
        panStateRef.current = null;
        setIsPanning(false);
        document.body.style.cursor = "";
        document.body.style.userSelect = "";
      }
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [dualLayout]);

  // Spacebar temporary hand-pan hold
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.code !== "Space" || e.repeat) return;
      const tag = (e.target as HTMLElement)?.tagName;
      const editable = (e.target as HTMLElement)?.isContentEditable;
      if (tag === "INPUT" || tag === "TEXTAREA" || editable) return;
      e.preventDefault();
      setSpaceHeld(true);
    };
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === "Space") setSpaceHeld(false);
    };
    const onBlur = () => setSpaceHeld(false);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  const handlePaneMouseDown = (e: React.MouseEvent<HTMLDivElement>, el: HTMLDivElement | null) => {
    if (!el) return;
    // Middle button OR hand mode / Spacebar hold -> free drag pan
    if (e.button === 1 || (e.button === 0 && effectiveHandMode && !screenshotMode)) {
      e.preventDefault();
      e.stopPropagation();
      setSelection(null);
      panStateRef.current = {
        el,
        startX: e.clientX,
        startY: e.clientY,
        scrollLeft: el.scrollLeft,
        scrollTop: el.scrollTop,
      };
      setIsPanning(true);
      document.body.style.cursor = "grabbing";
      document.body.style.userSelect = "none";
    }
  };

  const fitWidth = useCallback(() => {
    const pane = leftScrollRef.current ?? rightScrollRef.current;
    if (!pane) return;
    const avail = Math.max(240, pane.clientWidth - 44);
    const next = avail / Math.max(1, defaultPageDims.w);
    setScale(Math.max(0.5, Math.min(3.0, next)));
  }, [defaultPageDims.w, setScale]);

  const fitPage = useCallback(() => {
    const pane = leftScrollRef.current ?? rightScrollRef.current;
    if (!pane) return;
    const availW = Math.max(240, pane.clientWidth - 44);
    const availH = Math.max(240, pane.clientHeight - 36);
    const next = Math.min(availW / Math.max(1, defaultPageDims.w), availH / Math.max(1, defaultPageDims.h));
    setScale(Math.max(0.5, Math.min(3.0, next)));
  }, [defaultPageDims.w, defaultPageDims.h, setScale]);

  // Free Ctrl+Wheel & Trackpad Pinch-to-Zoom on the PDF viewport
  useEffect(() => {
    const el = viewportWrapRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      // Trackpad pinch emits smaller deltaY; mouse wheel emits ~100
      const step = Math.abs(e.deltaY) < 25 ? -e.deltaY * 0.01 : e.deltaY < 0 ? 0.1 : -0.1;
      setScale(scaleRef.current + step);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [setScale, detail?.id]);

  // Keyboard zoom shortcuts: Ctrl+=, Ctrl+-, Ctrl+0 (Fit Width)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (e.key === "=" || e.key === "+") {
        e.preventDefault();
        setScale(scaleRef.current + 0.15);
      } else if (e.key === "-") {
        e.preventDefault();
        setScale(scaleRef.current - 0.15);
      } else if (e.key === "0") {
        e.preventDefault();
        fitWidth();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [setScale, fitWidth]);

  // Extract PDF TOC outline recursively
  const resolveOutline = useCallback(
    async (doc: pdfjsLib.PDFDocumentProxy): Promise<TocItem[]> => {
      try {
        const raw = await doc.getOutline();
        if (!raw || raw.length === 0) return [];
        const walk = async (items: typeof raw): Promise<TocItem[]> => {
          const out: TocItem[] = [];
          for (const item of items) {
            let pageNum: number | null = null;
            try {
              let dest = item.dest;
              if (typeof dest === "string") {
                dest = await doc.getDestination(dest);
              }
              if (Array.isArray(dest) && dest[0]) {
                const idx = await doc.getPageIndex(dest[0]);
                pageNum = idx + 1;
              }
            } catch {
              pageNum = null;
            }
            out.push({
              title: item.title || "(无标题)",
              page: pageNum,
              items: item.items?.length ? await walk(item.items) : [],
            });
          }
          return out;
        };
        return await walk(raw);
      } catch {
        return [];
      }
    },
    []
  );

  // Load original.pdf and translated.pdf (if present) whenever active paper or translated status changes
  useEffect(() => {
    let alive = true;
    let loadedOrig: pdfjsLib.PDFDocumentProxy | null = null;
    let loadedTrans: pdfjsLib.PDFDocumentProxy | null = null;

    setSelection(null);
    setOcrCapture(null);

    if (!detail || !paths) {
      setOrigDoc(null);
      setTransDoc(null);
      return;
    }

    const load = async () => {
      setLoadingPdf(true);
      try {
        const origBytes = await ipc.readPaperBinary(detail.file_hash, "original.pdf");
        if (!alive) return;
        loadedOrig = await pdfjsLib.getDocument({ data: origBytes }).promise;
        if (!alive) {
          loadedOrig.destroy();
          return;
        }
        const firstPage = await loadedOrig.getPage(1);
        const vp = firstPage.getViewport({ scale: 1 });
        setDefaultPageDims({ w: vp.width, h: vp.height });
        setOrigDoc(loadedOrig);

        const toc = await resolveOutline(loadedOrig);
        if (alive) setPaperToc(detail.id, toc);

        if (paths.translated_exists) {
          try {
            const transBytes = await ipc.readPaperBinary(detail.file_hash, "translated.pdf");
            if (!alive) return;
            loadedTrans = await pdfjsLib.getDocument({ data: transBytes }).promise;
            if (!alive) {
              loadedTrans.destroy();
              return;
            }
            setTransDoc(loadedTrans);
          } catch {
            setTransDoc(null);
          }
          // Load 1:1 paragraph alignment map (generated by fast in-place engine)
          try {
            const mapBytes = await ipc.readPaperBinary(detail.file_hash, "blocks_map.json");
            if (alive) {
              const parsed = JSON.parse(new TextDecoder("utf-8").decode(mapBytes));
              setBlocksMap(Array.isArray(parsed) ? parsed : []);
            }
          } catch {
            if (alive) setBlocksMap([]);
          }
        } else {
          setTransDoc(null);
          setBlocksMap([]);
        }
      } catch (err) {
        pushToast("error", `加载 PDF 失败: ${String(err)}`);
      } finally {
        if (alive) setLoadingPdf(false);
      }
    };

    load();
    return () => {
      alive = false;
      loadedOrig?.destroy();
      loadedTrans?.destroy();
    };
  }, [detail?.id, detail?.file_hash, paths?.translated_exists, detail?.trans_status]);

  // Compute fractional page position (pageIndex + intra-page ratio) for 1:1 sync scroll
  const readScrollProgress = (container: HTMLDivElement): { page: number; ratio: number } => {
    const pages = container.querySelectorAll<HTMLDivElement>("[data-page-number]");
    const st = container.scrollTop;
    for (let i = 0; i < pages.length; i++) {
      const el = pages[i];
      const top = el.offsetTop;
      const h = Math.max(1, el.offsetHeight + 12);
      if (st < top + h || i === pages.length - 1) {
        const ratio = Math.max(0, Math.min(1, (st - top) / h));
        return { page: i + 1, ratio };
      }
    }
    return { page: 1, ratio: 0 };
  };

  const applyScrollProgress = (container: HTMLDivElement, page: number, ratio: number) => {
    const target = container.querySelector<HTMLDivElement>(`[data-page-number="${page}"]`);
    if (!target) return;
    const h = Math.max(1, target.offsetHeight + 12);
    container.scrollTop = target.offsetTop + ratio * h;
  };

  const handlePaneScroll = (source: "left" | "right") => {
    if (syncGuardRef.current && syncGuardRef.current !== source) return;
    const srcEl = source === "left" ? leftScrollRef.current : rightScrollRef.current;
    const dstEl = source === "left" ? rightScrollRef.current : leftScrollRef.current;
    if (!srcEl) return;

    const { page, ratio } = readScrollProgress(srcEl);
    setVisibleCenterPage(page);
    setPageInput(String(page));
    if (activePaperId) setCurrentPage(activePaperId, page);

    if (syncScrollLocked && viewMode === "dual" && dstEl) {
      syncGuardRef.current = source;
      const targetLeft = srcEl.scrollLeft;
      requestAnimationFrame(() => {
        applyScrollProgress(dstEl, page, ratio);
        dstEl.scrollLeft = targetLeft;
      });
      if (syncTimerRef.current) window.clearTimeout(syncTimerRef.current);
      syncTimerRef.current = window.setTimeout(() => {
        syncGuardRef.current = null;
      }, 35);
    }
  };

  // Compute tight line-level mirror highlight on the opposite pane + aligned counterpart text
  const computeMirrorForSelection = useCallback(
    (
      sourceSide: "original" | "translated",
      page: number,
      normRects: AnnotationRect[]
    ): { highlight: MirrorHighlight; counterpartText?: string } | null => {
      if (viewMode !== "dual" || !transDoc || normRects.length === 0) return null;
      const targetSide: "original" | "translated" =
        sourceSide === "original" ? "translated" : "original";

      const x0 = Math.min(...normRects.map((r) => r.x));
      const y0 = Math.min(...normRects.map((r) => r.y));
      const x1 = Math.max(...normRects.map((r) => r.x + r.w));
      const y1 = Math.max(...normRects.map((r) => r.y + r.h));

      // 1. Match overlapping aligned block(s) in blocks_map.json if available
      const pageBlocks = blocksMap.filter((b) => b.page === page);
      let matchedBlock: BlockAlignItem | null = null;
      let bestOverlap = 0;
      for (const b of pageBlocks) {
        const ix0 = Math.max(x0, b.rect.x);
        const iy0 = Math.max(y0, b.rect.y);
        const ix1 = Math.min(x1, b.rect.x + b.rect.w);
        const iy1 = Math.min(y1, b.rect.y + b.rect.h);
        if (ix1 > ix0 && iy1 > iy0) {
          const area = (ix1 - ix0) * (iy1 - iy0);
          if (area > bestOverlap) {
            bestOverlap = area;
            matchedBlock = b;
          }
        }
      }

      let bandX0 = Math.max(0, x0 - 0.04);
      let bandX1 = Math.min(1, x1 + 0.04);
      let bandY0 = Math.max(0, y0 - 0.008);
      let bandY1 = Math.min(1, y1 + 0.012);
      let counterpartText: string | undefined;

      if (matchedBlock) {
        const b = matchedBlock;
        const bh = Math.max(0.01, b.rect.h);
        const startFrac = Math.max(0, Math.min(1, (y0 - b.rect.y) / bh));
        const endFrac = Math.max(startFrac + 0.06, Math.min(1, (y1 - b.rect.y) / bh));
        bandX0 = Math.max(0, b.rect.x - 0.012);
        bandX1 = Math.min(1, b.rect.x + b.rect.w + 0.018);
        bandY0 = Math.max(0, b.rect.y + startFrac * bh - 0.008);
        bandY1 = Math.min(1, b.rect.y + endFrac * bh + 0.014);
        counterpartText = sourceSide === "translated" ? b.en : b.zh;
      }

      // 2. Snap to real DOM TextLayer spans on the opposite page for crisp line-level highlight!
      const oppositePageEl = viewportWrapRef.current?.querySelector<HTMLDivElement>(
        `[data-side="${targetSide}"][data-page-number="${page}"]`
      );
      const snappedLines: AnnotationRect[] = [];
      const domTexts: string[] = [];

      if (oppositePageEl) {
        const pageBox = oppositePageEl.getBoundingClientRect();
        if (pageBox.width > 0 && pageBox.height > 0) {
          const spans = oppositePageEl.querySelectorAll<HTMLSpanElement>(".pl-text-layer span");
          const rawHits: { x0: number; y0: number; x1: number; y1: number; text: string }[] = [];
          spans.forEach((sp) => {
            const txt = (sp.textContent || "").trim();
            if (!txt) return;
            const sr = sp.getBoundingClientRect();
            if (sr.width < 1 || sr.height < 1) return;
            const sx0 = (sr.left - pageBox.left) / pageBox.width;
            const sy0 = (sr.top - pageBox.top) / pageBox.height;
            const sx1 = (sr.right - pageBox.left) / pageBox.width;
            const sy1 = (sr.bottom - pageBox.top) / pageBox.height;
            const cy = (sy0 + sy1) * 0.5;
            const cx = (sx0 + sx1) * 0.5;
            if (cy >= bandY0 && cy <= bandY1 && cx >= bandX0 && cx <= bandX1) {
              rawHits.push({ x0: sx0, y0: sy0, x1: sx1, y1: sy1, text: txt });
            }
          });

          // Group spans on the same horizontal visual line into clean merged line boxes
          rawHits.sort((a, b) => a.y0 - b.y0 || a.x0 - b.x0);
          for (const h of rawHits) {
            domTexts.push(h.text);
            const prev = snappedLines[snappedLines.length - 1];
            if (prev && Math.abs(prev.y - h.y0) < 0.012) {
              const nx0 = Math.min(prev.x, h.x0);
              const ny0 = Math.min(prev.y, h.y0);
              const nx1 = Math.max(prev.x + prev.w, h.x1);
              const ny1 = Math.max(prev.y + prev.h, h.y1);
              prev.x = nx0;
              prev.y = ny0;
              prev.w = nx1 - nx0;
              prev.h = ny1 - ny0;
            } else {
              snappedLines.push({
                x: Math.max(0, h.x0),
                y: Math.max(0, h.y0),
                w: Math.min(1, h.x1 - h.x0),
                h: Math.min(1, h.y1 - h.y0),
              });
            }
          }
        }
      }

      if (!counterpartText && domTexts.length > 0) {
        counterpartText = domTexts.join(targetSide === "original" ? " " : "");
      }

      const finalRects =
        snappedLines.length > 0
          ? snappedLines
          : [{ x: bandX0, y: bandY0, w: Math.max(0.02, bandX1 - bandX0), h: Math.max(0.015, bandY1 - bandY0) }];

      return {
        highlight: { page, side: targetSide, rects: finalRects },
        counterpartText,
      };
    },
    [viewMode, transDoc, blocksMap]
  );

  // Live cross-pane synchronized selection highlighting WHILE dragging selection!
  useEffect(() => {
    if (viewMode !== "dual" || !transDoc) {
      setMirrorHighlight(null);
      return;
    }
    let rafId = 0;
    const onSelChange = () => {
      if (rafId) cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        const sel = window.getSelection();
        if (!sel || sel.isCollapsed || sel.rangeCount === 0) return;
        const anchorNode = sel.anchorNode;
        if (!anchorNode) return;
        const anchorEl =
          anchorNode.nodeType === Node.ELEMENT_NODE
            ? (anchorNode as HTMLElement)
            : anchorNode.parentElement;
        const pageEl = anchorEl?.closest<HTMLDivElement>("[data-side][data-page-number]");
        if (!pageEl || !viewportWrapRef.current?.contains(pageEl)) return;

        const side = pageEl.dataset.side as "original" | "translated";
        const page = Number(pageEl.dataset.pageNumber || "0");
        if (!page) return;

        const pageBox = pageEl.getBoundingClientRect();
        if (pageBox.width <= 0 || pageBox.height <= 0) return;
        const range = sel.getRangeAt(0);
        const clientRects = Array.from(range.getClientRects()).filter(
          (r) => r.width > 1 && r.height > 1
        );
        if (!clientRects.length) return;
        const normRects: AnnotationRect[] = clientRects.map((r) => ({
          x: Math.max(0, (r.left - pageBox.left) / pageBox.width),
          y: Math.max(0, (r.top - pageBox.top) / pageBox.height),
          w: Math.min(1, r.width / pageBox.width),
          h: Math.min(1, r.height / pageBox.height),
        }));
        const mirror = computeMirrorForSelection(side, page, normRects);
        if (mirror) setMirrorHighlight(mirror.highlight);
      });
    };
    document.addEventListener("selectionchange", onSelChange);
    return () => {
      document.removeEventListener("selectionchange", onSelChange);
      if (rafId) cancelAnimationFrame(rafId);
    };
  }, [viewMode, transDoc, computeMirrorForSelection]);

  const scrollToPage = useCallback(
    (page: number) => {
      const total = origDoc?.numPages ?? 1;
      const clamped = Math.max(1, Math.min(total, page));
      setVisibleCenterPage(clamped);
      setPageInput(String(clamped));
      if (activePaperId) setCurrentPage(activePaperId, clamped);
      if (leftScrollRef.current) applyScrollProgress(leftScrollRef.current, clamped, 0);
      if (rightScrollRef.current) applyScrollProgress(rightScrollRef.current, clamped, 0);
    },
    [origDoc?.numPages, activePaperId, setCurrentPage]
  );

  // React to bidirectional jump targets (from notes, mindmap, figures, TOC, corpus, chat [Page N])
  useEffect(() => {
    if (!jumpTarget || jumpTarget.paperId !== activePaperId || !origDoc) return;
    const timer = window.setTimeout(() => {
      scrollToPage(jumpTarget.page);
      if (jumpTarget.annoId) {
        setFlashingAnnoId(jumpTarget.annoId);
        window.setTimeout(() => setFlashingAnnoId(null), 3000);
      }
    }, 80);
    return () => window.clearTimeout(timer);
  }, [jumpTarget, activePaperId, origDoc, scrollToPage]);

  // Handle text selection from PdfPageSlot
  const handleSelectText = useCallback(
    async (info: ActiveSelectionInfo) => {
      if (highlightLockMode) {
        await ipc.createAnnotation({
          paper_id: info.paperId,
          page: info.page,
          type: activeAnnotationTool,
          side: info.side,
          rects: JSON.stringify(info.rects),
          color: activeHighlightColor,
          quote: info.text,
          comment: "",
          img_path: "",
        });
        await refreshAnnotations(info.paperId);
        window.getSelection()?.removeAllRanges();
        return;
      }

      if (appendTranslateMode) {
        addAppendFragment(info.page, info.text);
        window.getSelection()?.removeAllRanges();
        pushToast("info", `已加入连翻片段 (P.${info.page})`);
        return;
      }

      const mirror = computeMirrorForSelection(info.side, info.page, info.rects);
      if (mirror) {
        setMirrorHighlight(mirror.highlight);
      }
      setSelection({
        ...info,
        alignedCounterpart: mirror?.counterpartText,
      });
    },
    [
      highlightLockMode,
      activeAnnotationTool,
      activeHighlightColor,
      appendTranslateMode,
      addAppendFragment,
      refreshAnnotations,
      pushToast,
      computeMirrorForSelection,
    ]
  );

  const pageNumbers = useMemo(() => {
    const n = origDoc?.numPages ?? 0;
    return Array.from({ length: n }, (_, i) => i + 1);
  }, [origDoc?.numPages]);

  const activeTask = activePaperId ? activeTransTasks[activePaperId] : undefined;

  return (
    <main className="h-full flex flex-col bg-slate-100/90 dark:bg-slate-950 min-w-0 relative">
      {/* Multi-Tab Bar */}
      {openTabs.length > 0 && (
        <div className="h-8 shrink-0 bg-slate-200/70 dark:bg-slate-900 border-b border-slate-200 dark:border-slate-800 px-1.5 flex items-center gap-1 overflow-x-auto select-none">
          {openTabs.map((pid) => {
            const p = paperDetails[pid];
            const isAct = pid === activePaperId;
            return (
              <div
                key={pid}
                onClick={() => openPaperInTab(pid)}
                className={`group h-7 max-w-[210px] px-2.5 rounded-t-md flex items-center gap-1.5 text-xs cursor-pointer transition shrink-0 ${
                  isAct
                    ? "bg-white dark:bg-slate-800 text-indigo-700 dark:text-indigo-300 font-medium shadow-2xs"
                    : "text-slate-600 dark:text-slate-400 hover:bg-slate-200/80 dark:hover:bg-slate-800/60"
                }`}
              >
                <FileText className="w-3 h-3 shrink-0" />
                <span className="truncate">{p?.title || `文献 #${pid}`}</span>
                <button
                  onClick={(e) => {
                    e.stopPropagation();
                    closeTab(pid);
                  }}
                  className="p-0.5 rounded hover:bg-slate-200 dark:hover:bg-slate-700 opacity-60 group-hover:opacity-100"
                >
                  <X className="w-3 h-3" />
                </button>
              </div>
            );
          })}
        </div>
      )}

      {/* Reader Sub-Toolbar */}
      {detail && (
        <div className="h-9 shrink-0 bg-white dark:bg-slate-900 border-b border-slate-200 dark:border-slate-800 px-3 flex items-center justify-between gap-2 text-xs select-none">
          {/* Page nav + Zoom */}
          <div className="flex items-center gap-2">
            <div className="flex items-center gap-1">
              <input
                value={pageInput}
                onChange={(e) => setPageInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") scrollToPage(Number(pageInput) || 1);
                }}
                onBlur={() => scrollToPage(Number(pageInput) || currentPage)}
                className="w-10 h-6 text-center rounded border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
              />
              <span className="text-slate-400">/ {origDoc?.numPages ?? detail.page_count ?? 0}</span>
            </div>

            <div className="h-4 w-px bg-slate-200 dark:bg-slate-700" />

            <button
              onClick={() => setScale(scale - 0.15)}
              title="缩小 (Ctrl + - 或 Ctrl + 滚轮)"
              className="p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800"
            >
              <ZoomOut className="w-3.5 h-3.5" />
            </button>
            <select
              value={String(Math.round(scale * 100))}
              onChange={(e) => setScale(Number(e.target.value) / 100)}
              title="选择缩放比例（也支持 Ctrl + 滚轮 / 双指捏合自由缩放）"
              className="h-6 px-1 rounded border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-[11px] font-mono text-slate-700 dark:text-slate-200 focus:outline-none"
            >
              {![50, 75, 100, 115, 125, 150, 175, 200, 250, 300].includes(Math.round(scale * 100)) && (
                <option value={String(Math.round(scale * 100))}>{Math.round(scale * 100)}%</option>
              )}
              {[50, 75, 100, 115, 125, 150, 175, 200, 250, 300].map((pct) => (
                <option key={pct} value={String(pct)}>
                  {pct}%
                </option>
              ))}
            </select>
            <button
              onClick={() => setScale(scale + 0.15)}
              title="放大 (Ctrl + + 或 Ctrl + 滚轮)"
              className="p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800"
            >
              <ZoomIn className="w-3.5 h-3.5" />
            </button>
            <button
              onClick={fitWidth}
              title="适应窗口宽度 (Ctrl + 0)"
              className="h-6 px-1.5 rounded border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 text-[11px] text-slate-600 dark:text-slate-300 flex items-center gap-0.5"
            >
              <MoveHorizontal className="w-3 h-3" /> 适宽
            </button>
            <button
              onClick={fitPage}
              title="适应整页高度"
              className="h-6 px-1.5 rounded border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 text-[11px] text-slate-600 dark:text-slate-300 flex items-center gap-0.5"
            >
              <Maximize2 className="w-3 h-3" /> 适页
            </button>
            <button
              onClick={() => setHandMode((v) => !v)}
              title="抓手拖动平移（也可随时按住空格+左键，或按住鼠标中键自由拖动画布）"
              className={`h-6 px-1.5 rounded border text-[11px] flex items-center gap-0.5 transition ${
                effectiveHandMode
                  ? "border-indigo-500 bg-indigo-600 text-white font-medium"
                  : "border-slate-200 dark:border-slate-700 text-slate-600 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"
              }`}
            >
              <Hand className="w-3 h-3" /> 抓手
            </button>
          </div>

          {/* Annotation & Clip tools */}
          <div className="flex items-center gap-1.5">
            <div className="flex items-center gap-1 pr-1">
              {HIGHLIGHT_COLORS.map((c) => (
                <button
                  key={c}
                  onClick={() => setActiveHighlightColor(c)}
                  style={{ backgroundColor: c }}
                  title="选择批注颜色"
                  className={`w-4 h-4 rounded-full border transition ${
                    activeHighlightColor === c
                      ? "border-slate-900 dark:border-white scale-115"
                      : "border-black/15"
                  }`}
                />
              ))}
            </div>

            <button
              onClick={() => setActiveAnnotationTool("highlight")}
              title="高亮工具"
              className={`h-6 px-2 rounded flex items-center gap-1 ${
                activeAnnotationTool === "highlight"
                  ? "bg-amber-100 dark:bg-amber-900/50 text-amber-900 dark:text-amber-200"
                  : "hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
              }`}
            >
              <Highlighter className="w-3.5 h-3.5" />
            </button>
            <button
              onClick={() => setActiveAnnotationTool("underline")}
              title="下划线工具"
              className={`h-6 px-2 rounded flex items-center gap-1 ${
                activeAnnotationTool === "underline"
                  ? "bg-amber-100 dark:bg-amber-900/50 text-amber-900 dark:text-amber-200"
                  : "hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
              }`}
            >
              <Underline className="w-3.5 h-3.5" />
            </button>
            <button
              onClick={() => setHighlightLockMode(!highlightLockMode)}
              title="连续高亮锁定模式：开启后划选即自动高亮，不弹窗"
              className={`h-6 px-2 rounded flex items-center gap-1 border text-[11px] ${
                highlightLockMode
                  ? "border-indigo-400 bg-indigo-50 dark:bg-indigo-950 text-indigo-700 dark:text-indigo-300 font-medium"
                  : "border-slate-200 dark:border-slate-700 text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
              }`}
            >
              {highlightLockMode ? <Lock className="w-3 h-3" /> : <Unlock className="w-3 h-3" />}
              连标
            </button>

            <button
              onClick={() => setScreenshotMode(screenshotMode === "area" ? null : "area")}
              title="区域框选截图批注"
              className={`h-6 px-2 rounded flex items-center gap-1 border text-[11px] ${
                screenshotMode === "area"
                  ? "border-indigo-500 bg-indigo-600 text-white"
                  : "border-slate-200 dark:border-slate-700 text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
              }`}
            >
              <SquareDashedMousePointer className="w-3.5 h-3.5" /> 区域批注
            </button>

            {screenshotMode && (
              <span className="px-2 py-0.5 rounded bg-indigo-100 dark:bg-indigo-900/60 text-indigo-800 dark:text-indigo-200 text-[11px] flex items-center gap-1">
                <Camera className="w-3 h-3" />
                {screenshotMode === "ocr" ? "拖动框选公式/图表识图（ESC 取消）" : "拖动框选保存区域批注（ESC 取消）"}
              </span>
            )}
          </div>
        </div>
      )}

      {/* Main Reader Viewport */}
      {!detail ? (
        <div className="flex-1 flex flex-col items-center justify-center text-slate-400 gap-3 p-8 text-center">
          <div className="w-16 h-16 rounded-2xl bg-indigo-50 dark:bg-indigo-950/50 border border-indigo-200 dark:border-indigo-800 flex items-center justify-center text-indigo-600">
            <FileText className="w-8 h-8" />
          </div>
          <div className="text-base font-semibold text-slate-700 dark:text-slate-200">
            欢迎使用 PaperLoom 纯本地双语文献阅读器
          </div>
          <div className="text-xs max-w-md leading-relaxed text-slate-500">
            直接将英文 PDF 文献拖入窗口，或从左侧导入。支持 1:1 保留双栏公式图表的原位排版翻译、同屏同步滚动、划词/双击查词/跨页连翻、截图识别公式、AI 速读问答与 Markdown 思维导图双向定位。
          </div>
        </div>
      ) : loadingPdf ? (
        <div className="flex-1 flex items-center justify-center gap-2 text-xs text-slate-500">
          <Loader2 className="w-5 h-5 animate-spin text-indigo-600" />
          正在加载 PDF 文献...
        </div>
      ) : (
        <div
          ref={viewportWrapRef}
          className={`flex-1 flex min-h-0 overflow-hidden ${
            viewMode === "dual" && dualLayout === "vertical" ? "flex-col" : "flex-row"
          }`}
          onMouseDown={() => {
            setSelection(null);
            setMirrorHighlight(null);
          }}
        >
          {/* Left / Top Pane: Original English PDF */}
          {(viewMode === "original" || viewMode === "dual") && (
            <div
              ref={leftScrollRef}
              onScroll={() => handlePaneScroll("left")}
              onMouseDown={(e) => handlePaneMouseDown(e, leftScrollRef.current)}
              style={
                viewMode === "dual"
                  ? dualLayout === "vertical"
                    ? { height: `${dualSplitPct}%`, flex: "none" }
                    : { width: `${dualSplitPct}%`, flex: "none" }
                  : { flex: 1 }
              }
              className={`min-w-0 min-h-0 overflow-auto px-4 py-2 ${
                effectiveHandMode
                  ? isPanning
                    ? "cursor-grabbing select-none"
                    : "cursor-grab select-none"
                  : ""
              }`}
            >
              {origDoc &&
                pageNumbers.map((pno) => (
                  <PdfPageSlot
                    key={`orig-${detail.id}-${pno}`}
                    doc={origDoc}
                    paperId={detail.id}
                    fileHash={detail.file_hash}
                    pageNumber={pno}
                    side="original"
                    scale={scale}
                    shouldRender={Math.abs(pno - visibleCenterPage) <= 2}
                    handMode={effectiveHandMode}
                    defaultAspect={defaultAspect}
                    annotations={annotations}
                    flashingAnnoId={flashingAnnoId}
                    mirrorRects={
                      mirrorHighlight?.side === "original" && mirrorHighlight.page === pno
                        ? mirrorHighlight.rects
                        : []
                    }
                    pageFigures={paperFigures.filter((f) => f.page === pno)}
                    runningFigureIds={runningFigureIds}
                    onOpenFigureChat={setActiveFigureChatId}
                    onSelectText={handleSelectText}
                    onCapturedForOcr={setOcrCapture}
                  />
                ))}
            </div>
          )}

          {/* Draggable Center Divider in Dual Mode (Horizontal or Vertical; double-click to reset 50/50) */}
          {viewMode === "dual" && (
            <div
              title={
                dualLayout === "vertical"
                  ? "上下拖动调整原文/译文高度比例（双击恢复 50:50）"
                  : "左右拖动调整原文/译文宽度比例（双击恢复 50:50）"
              }
              onDoubleClick={() => setDualSplitPct(50)}
              onMouseDown={(e) => {
                e.preventDefault();
                e.stopPropagation();
                draggingDualSplitRef.current = true;
                document.body.style.cursor =
                  dualLayout === "vertical" ? "row-resize" : "col-resize";
                document.body.style.userSelect = "none";
              }}
              className={`group shrink-0 bg-slate-200/80 dark:bg-slate-800 hover:bg-indigo-500/40 active:bg-indigo-500/70 flex items-center justify-center transition select-none z-20 ${
                dualLayout === "vertical"
                  ? "h-2 w-full cursor-row-resize"
                  : "w-2 h-full cursor-col-resize"
              }`}
            >
              <div
                className={`rounded-full bg-slate-400/70 group-hover:bg-indigo-600 dark:group-hover:bg-indigo-400 transition ${
                  dualLayout === "vertical" ? "h-0.5 w-10" : "w-0.5 h-10"
                }`}
              />
            </div>
          )}

          {/* Right / Bottom Pane: Translated In-Place Chinese PDF */}
          {(viewMode === "translated" || viewMode === "dual") && (
            <div
              ref={rightScrollRef}
              onScroll={() => handlePaneScroll("right")}
              onMouseDown={(e) => handlePaneMouseDown(e, rightScrollRef.current)}
              className={`flex-1 min-w-0 min-h-0 overflow-auto px-4 py-2 ${
                effectiveHandMode
                  ? isPanning
                    ? "cursor-grabbing select-none"
                    : "cursor-grab select-none"
                  : ""
              }`}
            >
              {transDoc ? (
                pageNumbers.map((pno) => (
                  <PdfPageSlot
                    key={`trans-${detail.id}-${pno}`}
                    doc={transDoc}
                    paperId={detail.id}
                    fileHash={detail.file_hash}
                    pageNumber={pno}
                    side="translated"
                    scale={scale}
                    shouldRender={Math.abs(pno - visibleCenterPage) <= 2}
                    handMode={effectiveHandMode}
                    defaultAspect={defaultAspect}
                    annotations={annotations}
                    flashingAnnoId={flashingAnnoId}
                    mirrorRects={
                      mirrorHighlight?.side === "translated" && mirrorHighlight.page === pno
                        ? mirrorHighlight.rects
                        : []
                    }
                    pageFigures={paperFigures.filter((f) => f.page === pno)}
                    runningFigureIds={runningFigureIds}
                    onOpenFigureChat={setActiveFigureChatId}
                    onSelectText={handleSelectText}
                    onCapturedForOcr={setOcrCapture}
                  />
                ))
              ) : (
                <div className="h-full flex flex-col items-center justify-center text-center px-6 gap-3">
                  <div className="w-12 h-12 rounded-xl bg-indigo-50 dark:bg-indigo-950/60 border border-indigo-200 dark:border-indigo-800 flex items-center justify-center text-indigo-600">
                    <Languages className="w-6 h-6" />
                  </div>
                  <div className="text-sm font-semibold text-slate-700 dark:text-slate-200">
                    尚未生成原位排版中文译文
                  </div>
                  <p className="text-xs text-slate-500 max-w-xs leading-relaxed">
                    极速原位引擎约 3~10 秒即可整篇出炉，保留公式、图表与原版式，并自动建立左右段落双向联动高亮！
                  </p>
                  {activeTask ? (
                    <div className="w-72 space-y-1.5">
                      <div className="h-2 bg-slate-200 dark:bg-slate-800 rounded-full overflow-hidden">
                        <div
                          className="h-full bg-indigo-600 transition-all duration-300"
                          style={{ width: `${Math.max(4, activeTask.percent)}%` }}
                        />
                      </div>
                      <div className="text-xs text-indigo-700 dark:text-indigo-300">
                        {activeTask.stage} · {activeTask.percent}%
                      </div>
                    </div>
                  ) : (
                    <div className="flex flex-wrap items-center justify-center gap-2">
                      <button
                        onClick={() =>
                          startTranslation(detail.id, { engine: "fast_free", pipeline: "fast" })
                        }
                        className="h-9 px-4 rounded-xl bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium flex items-center gap-1.5 shadow-sm"
                      >
                        <Zap className="w-4 h-4" /> 极速原位翻译（约 3~10 秒）
                      </button>
                      <button
                        onClick={() =>
                          startTranslation(detail.id, { engine: "ai", pipeline: "fast" })
                        }
                        className="h-9 px-4 rounded-xl border border-indigo-300 dark:border-indigo-700 bg-white dark:bg-slate-900 hover:bg-indigo-50 dark:hover:bg-indigo-950/50 text-indigo-700 dark:text-indigo-300 text-xs font-medium flex items-center gap-1.5"
                      >
                        <Languages className="w-4 h-4" /> AI 批量原位精翻
                      </button>
                    </div>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      )}

      {/* Floating Selection Popup & Docked Append-Translate Bar */}
      <SelectionPopup
        selection={selection}
        onClose={() => {
          setSelection(null);
          setMirrorHighlight(null);
        }}
      />

      {/* Screenshot Vision OCR / Formula Modal */}
      {detail && (
        <ScreenshotOcrModal
          paperId={detail.id}
          fileHash={detail.file_hash}
          capture={ocrCapture}
          onClose={() => setOcrCapture(null)}
        />
      )}

      {/* Draggable & Resizable Pop-out Persistent Figure AI Analysis & Follow-Up Chat */}
      {detail && activeFigureForChat && (
        <FigureChatModal
          paperId={detail.id}
          fileHash={detail.file_hash}
          figure={activeFigureForChat}
          onClose={() => setActiveFigureChatId(null)}
        />
      )}
    </main>
  );
};
