import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  BookmarkPlus,
  GripHorizontal,
  Image as ImageIcon,
  Loader2,
  Lock,
  Maximize2,
  Minimize2,
  RefreshCw,
  RotateCcw,
  Send,
  Sparkles,
  Square,
  Trash2,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { parseJumpUrl, renderRichAcademicMarkdown } from "../../services/markdownCodec";
import {
  useAppStore,
  type FigureChatEntry,
  type StoredFigure,
} from "../../store/useAppStore";

export type ExtendedPaperFigure = StoredFigure;

const QUICK_FIGURE_QUESTIONS = [
  "坐标轴、图例和颜色条各自代表什么物理/数学含义？",
  "各子图（如 a/b/c）之间对比得出了什么核心结论？",
  "这张图体现了本文方法的哪些优势或局限？",
  "请提炼 2 句适合放进组会 PPT 的精炼解说词",
];

interface Props {
  paperId: number;
  fileHash: string;
  figure: StoredFigure;
  autoStartIfEmpty?: boolean;
  onClose: () => void;
}

export const FigureChatModal: React.FC<Props> = ({
  paperId,
  fileHash,
  figure,
  autoStartIfEmpty = true,
  onClose,
}) => {
  const {
    runningFigureJobs,
    startFigureAnalysisJob,
    stopFigureAnalysisJob,
    clearFigureChat,
    appendSnippetToNote,
    triggerJump,
  } = useAppStore();

  const jobKey = `${paperId}:${figure.id}`;
  const runningJob = runningFigureJobs[jobKey];
  const isRunning = Boolean(runningJob);

  const [imgUrl, setImgUrl] = useState("");
  const [imgZoomed, setImgZoomed] = useState(false);
  const [imgScale, setImgScale] = useState(1);
  const [imgBoxHeight, setImgBoxHeight] = useState(260);
  const [question, setQuestion] = useState("");
  const [maximized, setMaximized] = useState(false);

  // Draggable & Resizable floating window geometry + draggable inner split
  const [rect, setRect] = useState(() => {
    const w = Math.min(920, Math.round(window.innerWidth * 0.72));
    const h = Math.min(660, Math.round(window.innerHeight * 0.78));
    return {
      x: Math.max(24, Math.round((window.innerWidth - w) / 2)),
      y: Math.max(32, Math.round((window.innerHeight - h) / 2)),
      w: Math.max(580, w),
      h: Math.max(420, h),
    };
  });
  const [leftImgWidthPct, setLeftImgWidthPct] = useState(40);

  const interactionRef = useRef<
    | null
    | {
        mode: "drag" | "resize-se" | "resize-e" | "resize-s" | "split" | "img-height";
        sx: number;
        sy: number;
        ox: number;
        oy: number;
        ow: number;
        oh: number;
        oPct: number;
        oImgH: number;
      }
  >(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const bottomRef = useRef<HTMLDivElement>(null);
  const autoStartedRef = useRef<string | null>(null);

  const chatHistory: FigureChatEntry[] = useMemo(() => {
    if (Array.isArray(figure.ai_chat) && figure.ai_chat.length > 0) {
      return figure.ai_chat;
    }
    if (figure.ai_analysis && figure.ai_analysis.trim()) {
      return [
        {
          role: "assistant",
          content: figure.ai_analysis.trim(),
          created_at: new Date().toISOString(),
        },
      ];
    }
    return [];
  }, [figure.ai_chat, figure.ai_analysis]);

  useEffect(() => {
    let alive = true;
    ipc
      .getPaperImageObjectUrl(fileHash, figure.img_path)
      .then((u) => alive && setImgUrl(u))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [fileHash, figure.img_path]);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [chatHistory.length, runningJob?.streaming]);

  // Auto-start analysis in global background store ONLY if empty and not already running
  // Notice: NO abort on unmount! Closing the modal lets the job keep running cleanly in background.
  useEffect(() => {
    if (
      autoStartIfEmpty &&
      chatHistory.length === 0 &&
      !isRunning &&
      autoStartedRef.current !== jobKey
    ) {
      autoStartedRef.current = jobKey;
      startFigureAnalysisJob(paperId, figure.id, { isInitial: true });
    }
  }, [jobKey, autoStartIfEmpty, chatHistory.length, isRunning, paperId, figure.id, startFigureAnalysisJob]);

  useEffect(() => {
    const onMove = (e: MouseEvent) => {
      const act = interactionRef.current;
      if (!act) return;
      const dx = e.clientX - act.sx;
      const dy = e.clientY - act.sy;
      if (act.mode === "drag") {
        setRect((r) => ({
          ...r,
          x: Math.max(8, Math.min(window.innerWidth - 260, act.ox + dx)),
          y: Math.max(8, Math.min(window.innerHeight - 80, act.oy + dy)),
        }));
      } else if (act.mode === "resize-se") {
        setRect((r) => ({
          ...r,
          w: Math.max(520, Math.min(window.innerWidth - r.x - 12, act.ow + dx)),
          h: Math.max(360, Math.min(window.innerHeight - r.y - 12, act.oh + dy)),
        }));
      } else if (act.mode === "resize-e") {
        setRect((r) => ({
          ...r,
          w: Math.max(520, Math.min(window.innerWidth - r.x - 12, act.ow + dx)),
        }));
      } else if (act.mode === "resize-s") {
        setRect((r) => ({
          ...r,
          h: Math.max(360, Math.min(window.innerHeight - r.y - 12, act.oh + dy)),
        }));
      } else if (act.mode === "split" && bodyRef.current) {
        const box = bodyRef.current.getBoundingClientRect();
        if (box.width > 0) {
          const pct = ((e.clientX - box.left) / box.width) * 100;
          setLeftImgWidthPct(Math.max(22, Math.min(68, pct)));
        }
      } else if (act.mode === "img-height") {
        setImgBoxHeight(Math.max(140, Math.min(720, act.oImgH + dy)));
      }
    };
    const onUp = () => {
      if (interactionRef.current) {
        interactionRef.current = null;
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
  }, []);

  const beginInteract = (
    mode: "drag" | "resize-se" | "resize-e" | "resize-s" | "split" | "img-height",
    e: React.MouseEvent,
    cursor: string
  ) => {
    e.preventDefault();
    e.stopPropagation();
    interactionRef.current = {
      mode,
      sx: e.clientX,
      sy: e.clientY,
      ox: rect.x,
      oy: rect.y,
      ow: rect.w,
      oh: rect.h,
      oPct: leftImgWidthPct,
      oImgH: imgBoxHeight,
    };
    document.body.style.cursor = cursor;
    document.body.style.userSelect = "none";
  };

  const handleSendFollowUp = (text?: string) => {
    const q = (text ?? question).trim();
    if (!q || isRunning) return;
    setQuestion("");
    startFigureAnalysisJob(paperId, figure.id, { userPrompt: q, isInitial: false });
  };

  const handleHtmlClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const anchor = (e.target as HTMLElement).closest("a");
    if (!anchor) return;
    const parsed = parseJumpUrl(anchor.getAttribute("href") || "");
    if (parsed) {
      e.preventDefault();
      triggerJump(paperId, parsed.page, parsed.annoId);
    }
  };

  const windowStyle: React.CSSProperties = maximized
    ? { left: "16px", top: "16px", width: "calc(100vw - 32px)", height: "calc(100vh - 32px)" }
    : { left: `${rect.x}px`, top: `${rect.y}px`, width: `${rect.w}px`, height: `${rect.h}px` };

  return (
    <div
      style={windowStyle}
      onMouseDown={(e) => e.stopPropagation()}
      className="fixed rounded-2xl bg-white dark:bg-slate-900 border border-indigo-300/80 dark:border-indigo-700 shadow-2xl z-50 flex flex-col overflow-hidden text-xs"
    >
      {/* Draggable Title Bar */}
      <div
        onMouseDown={(e) => !maximized && beginInteract("drag", e, "move")}
        onDoubleClick={() => setMaximized((v) => !v)}
        className="px-4 py-2.5 border-b border-slate-200 dark:border-slate-800 bg-indigo-50/75 dark:bg-indigo-950/40 flex items-center justify-between cursor-move select-none shrink-0 gap-2"
      >
        <div className="flex items-center gap-2 min-w-0">
          <GripHorizontal className="w-4 h-4 text-indigo-600 shrink-0" />
          <Sparkles className="w-4 h-4 text-indigo-600 shrink-0" />
          <span className="font-semibold text-sm text-slate-800 dark:text-slate-100 truncate">
            {figure.type === "table" ? "表格" : "图表"} {figure.id} 深度解读与追问
          </span>
          <button
            onMouseDown={(e) => e.stopPropagation()}
            onClick={() => triggerJump(paperId, figure.page)}
            className="px-2 py-0.5 rounded-full bg-white dark:bg-slate-800 border border-indigo-200 dark:border-indigo-800 text-[11px] text-indigo-700 dark:text-indigo-300 hover:bg-indigo-100 shrink-0"
          >
            定位第 {figure.page} 页
          </button>
          {isRunning ? (
            <span className="px-2 py-0.5 rounded-full bg-amber-100 dark:bg-amber-900/60 text-amber-800 dark:text-amber-200 text-[10px] font-medium flex items-center gap-1 shrink-0">
              <Lock className="w-2.5 h-2.5" /> 正在解读（关闭窗口仍在后台继续）
            </span>
          ) : (
            <span className="text-[10px] text-slate-400 hidden xl:inline truncate">
              边缘可拖拽缩放 · 关闭不中断后台任务
            </span>
          )}
        </div>

        <div
          onMouseDown={(e) => e.stopPropagation()}
          className="flex items-center gap-1 shrink-0"
        >
          {isRunning ? (
            <button
              onClick={() => stopFigureAnalysisJob(paperId, figure.id)}
              title="中止当前解读任务"
              className="h-7 px-2.5 rounded-lg bg-red-50 dark:bg-red-950/60 border border-red-200 dark:border-red-800 text-red-600 dark:text-red-300 hover:bg-red-100 flex items-center gap-1 text-[11px] font-medium"
            >
              <Square className="w-3 h-3 fill-current" /> 停止生成
            </button>
          ) : (
            <button
              onClick={() => startFigureAnalysisJob(paperId, figure.id, { isInitial: true })}
              title="重新生成初始解读"
              className="h-7 px-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-800 hover:bg-slate-50 flex items-center gap-1 text-[11px]"
            >
              <RefreshCw className="w-3 h-3" /> 重解读
            </button>
          )}
          {chatHistory.length > 0 && !isRunning && (
            <button
              onClick={() => clearFigureChat(paperId, figure.id)}
              title="清空此图解读记录"
              className="h-7 px-1.5 rounded-lg hover:bg-red-50 dark:hover:bg-red-950/40 text-slate-400 hover:text-red-500"
            >
              <Trash2 className="w-3.5 h-3.5" />
            </button>
          )}
          <button
            onClick={() => setMaximized((v) => !v)}
            title={maximized ? "还原悬浮窗大小" : "最大化查看（大图+解读更清晰）"}
            className="p-1 rounded-lg hover:bg-slate-200/70 dark:hover:bg-slate-800 text-slate-500"
          >
            {maximized ? <Minimize2 className="w-4 h-4" /> : <Maximize2 className="w-4 h-4" />}
          </button>
          <button
            onClick={onClose}
            title={isRunning ? "隐藏窗口（后台继续解读，完成后自动保存）" : "关闭窗口"}
            className="p-1 rounded-lg hover:bg-slate-200/70 dark:hover:bg-slate-800 text-slate-500"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
      </div>

      {/* Body: Resizable Left Figure Preview + Right Multi-turn Analysis Conversation */}
      <div ref={bodyRef} className="flex-1 flex min-h-0 overflow-hidden">
        {/* Left: Figure High-Res Preview (freely zoomable & vertically resizable) & Captions */}
        <div
          style={{ width: `${leftImgWidthPct}%` }}
          className="shrink-0 p-3 flex flex-col gap-2 overflow-y-auto bg-slate-50/70 dark:bg-slate-950/40"
        >
          <div className="rounded-xl border border-slate-200 dark:border-slate-800 bg-white dark:bg-slate-900 overflow-hidden flex flex-col shrink-0">
            {/* Inline Image Zoom Controls */}
            <div className="px-2 py-1 border-b border-slate-100 dark:border-slate-800 flex items-center justify-between text-[11px] text-slate-500 bg-slate-50/80 dark:bg-slate-900">
              <span>图片缩放 (Ctrl+滚轮 / 拖底边调高)</span>
              <div className="flex items-center gap-0.5">
                <button
                  type="button"
                  onClick={() => setImgScale((s) => Math.max(0.5, Number((s - 0.25).toFixed(2))))}
                  title="缩小图片"
                  className="p-1 rounded hover:bg-slate-200/70 dark:hover:bg-slate-800"
                >
                  <ZoomOut className="w-3 h-3" />
                </button>
                <span className="font-mono text-[10px] w-9 text-center">
                  {Math.round(imgScale * 100)}%
                </span>
                <button
                  type="button"
                  onClick={() => setImgScale((s) => Math.min(3.5, Number((s + 0.25).toFixed(2))))}
                  title="放大图片"
                  className="p-1 rounded hover:bg-slate-200/70 dark:hover:bg-slate-800"
                >
                  <ZoomIn className="w-3 h-3" />
                </button>
                <button
                  type="button"
                  onClick={() => setImgScale(1)}
                  title="重置 100%"
                  className="p-1 rounded hover:bg-slate-200/70 dark:hover:bg-slate-800"
                >
                  <RotateCcw className="w-3 h-3" />
                </button>
                <button
                  type="button"
                  onClick={() => imgUrl && setImgZoomed(true)}
                  title="全屏灯箱查看大图"
                  className="p-1 rounded hover:bg-slate-200/70 dark:hover:bg-slate-800 text-indigo-600"
                >
                  <Maximize2 className="w-3 h-3" />
                </button>
              </div>
            </div>

            <div
              style={{ height: `${imgBoxHeight}px` }}
              onWheel={(e) => {
                if (!e.ctrlKey && !e.metaKey) return;
                e.preventDefault();
                setImgScale((s) =>
                  Math.max(0.5, Math.min(3.5, Number((s + (e.deltaY < 0 ? 0.15 : -0.15)).toFixed(2))))
                );
              }}
              className="overflow-auto p-2 flex items-center justify-center bg-white dark:bg-slate-900"
            >
              {imgUrl ? (
                <img
                  src={imgUrl}
                  alt={figure.id}
                  onDoubleClick={() => setImgZoomed(true)}
                  style={{
                    width: `${Math.round(imgScale * 100)}%`,
                    maxWidth: "none",
                  }}
                  className="object-contain rounded cursor-zoom-in transition-[width] duration-75"
                />
              ) : (
                <ImageIcon className="w-8 h-8 text-slate-300" />
              )}
            </div>

            {/* Bottom Draggable Resize Handle for Image Box Height */}
            <div
              onMouseDown={(e) => beginInteract("img-height", e, "ns-resize")}
              title="上下拖动自由调整图片预览区高度"
              className="h-2 bg-slate-100 dark:bg-slate-800 hover:bg-indigo-200 dark:hover:bg-indigo-900/60 cursor-ns-resize flex items-center justify-center transition"
            >
              <div className="w-10 h-0.5 rounded-full bg-slate-400/70" />
            </div>
          </div>

          {figure.caption_zh && (
            <div className="p-2.5 rounded-lg bg-indigo-50/80 dark:bg-indigo-950/40 border border-indigo-200/70 dark:border-indigo-800/70 text-[11px] text-slate-800 dark:text-slate-100 leading-relaxed">
              <div className="font-semibold text-indigo-700 dark:text-indigo-300 mb-0.5">中文图注</div>
              {figure.caption_zh}
            </div>
          )}

          {figure.caption && (
            <div className="p-2.5 rounded-lg bg-white dark:bg-slate-900 border border-slate-200/80 dark:border-slate-800 text-[11px] text-slate-600 dark:text-slate-400 leading-relaxed">
              <div className="font-semibold text-slate-500 mb-0.5">英文原图注</div>
              {figure.caption}
            </div>
          )}

          <div className="space-y-1 pt-1">
            <div className="text-[10px] font-semibold text-slate-400 uppercase">继续追问快捷模板</div>
            {QUICK_FIGURE_QUESTIONS.map((q) => (
              <button
                key={q}
                disabled={isRunning}
                onClick={() => handleSendFollowUp(q)}
                className="w-full text-left px-2 py-1.5 rounded-lg border border-slate-200 dark:border-slate-800 bg-white dark:bg-slate-900 hover:border-indigo-400 text-[11px] text-slate-700 dark:text-slate-300 transition disabled:opacity-40"
              >
                {q}
              </button>
            ))}
          </div>
        </div>

        {/* Inner Draggable Splitter between Image and Chat */}
        <div
          onMouseDown={(e) => beginInteract("split", e, "col-resize")}
          title="左右拖动调整图片与解读区域宽度比例"
          className="group w-1.5 shrink-0 bg-slate-200/80 dark:bg-slate-800 hover:bg-indigo-500/50 cursor-col-resize flex items-center justify-center transition"
        >
          <div className="w-0.5 h-8 rounded-full bg-slate-400/70 group-hover:bg-indigo-600" />
        </div>

        {/* Right: Persistent Multi-Turn Conversation */}
        <div className="flex-1 flex flex-col min-w-0 min-h-0">
          <div className="flex-1 overflow-y-auto p-4 space-y-3" onClick={handleHtmlClick}>
            {chatHistory.length === 0 && !isRunning && (
              <div className="h-full flex flex-col items-center justify-center text-slate-400 gap-2">
                <Sparkles className="w-7 h-7 text-indigo-500/70" />
                <div>点击右上角「重解读」或在下方输入针对此图的问题</div>
              </div>
            )}

            {chatHistory.map((m, idx) => (
              <div
                key={idx}
                className={`rounded-xl p-3 ${
                  m.role === "user"
                    ? "bg-indigo-600 text-white ml-12"
                    : "bg-slate-50 dark:bg-slate-800/80 border border-slate-200/80 dark:border-slate-700/80 mr-3"
                }`}
              >
                {m.role === "user" ? (
                  <div className="whitespace-pre-wrap leading-relaxed">{m.content}</div>
                ) : (
                  <div className="space-y-2">
                    <div
                      className="pl-prose text-slate-800 dark:text-slate-100"
                      dangerouslySetInnerHTML={{ __html: renderRichAcademicMarkdown(m.content) }}
                    />
                    <div className="flex justify-end pt-1.5 border-t border-slate-200/60 dark:border-slate-700/60">
                      <button
                        onClick={() =>
                          appendSnippetToNote(paperId, {
                            label: `P.${figure.page} ${figure.id} 图解`,
                            text: m.content.slice(0, 1800),
                            page: figure.page,
                            figId: figure.id,
                          })
                        }
                        className="text-[11px] text-indigo-700 dark:text-indigo-400 hover:underline flex items-center gap-1"
                      >
                        <BookmarkPlus className="w-3.5 h-3.5" /> 摘录到笔记（含双向定位）
                      </button>
                    </div>
                  </div>
                )}
              </div>
            ))}

            {isRunning && (
              <div className="rounded-xl p-3 bg-slate-50 dark:bg-slate-800/80 border border-indigo-300 dark:border-indigo-700 mr-3">
                {runningJob?.streaming ? (
                  <div
                    className="pl-prose text-slate-800 dark:text-slate-100"
                    dangerouslySetInnerHTML={{
                      __html: renderRichAcademicMarkdown(runningJob.streaming),
                    }}
                  />
                ) : (
                  <div className="flex items-center gap-2 text-slate-500 py-2">
                    <Loader2 className="w-4 h-4 animate-spin text-indigo-600" />
                    <span>
                      {runningJob?.thinking
                        ? "多模态模型正在深度分析图像（可关闭窗口，后台继续解读）..."
                        : "正在读取图表并生成深度解读（关闭窗口不会中断）..."}
                    </span>
                  </div>
                )}
              </div>
            )}
            <div ref={bottomRef} />
          </div>

          {/* Follow-up Question Bar */}
          <div className="p-3 border-t border-slate-200 dark:border-slate-800 bg-white dark:bg-slate-900 flex gap-2">
            <textarea
              rows={2}
              disabled={isRunning}
              value={question}
              onChange={(e) => setQuestion(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  handleSendFollowUp();
                }
              }}
              placeholder={
                isRunning
                  ? "正在解读中（已锁定防重复请求）..."
                  : `基于 ${figure.id} 继续追问（例如：右下角虚线框代表什么？）... Enter 发送`
              }
              className="flex-1 p-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-xs resize-none focus:outline-none focus:ring-2 focus:ring-indigo-500/40 disabled:opacity-60"
            />
            <button
              disabled={isRunning || !question.trim()}
              onClick={() => handleSendFollowUp()}
              className="w-10 self-end h-10 rounded-xl bg-indigo-600 hover:bg-indigo-700 disabled:opacity-40 text-white flex items-center justify-center shrink-0"
            >
              {isRunning ? (
                <Loader2 className="w-4 h-4 animate-spin" />
              ) : (
                <Send className="w-4 h-4" />
              )}
            </button>
          </div>
        </div>
      </div>

      {/* Edge & Corner Resize Handles (when not maximized) */}
      {!maximized && (
        <>
          <div
            onMouseDown={(e) => beginInteract("resize-e", e, "ew-resize")}
            className="absolute top-10 right-0 bottom-4 w-1.5 cursor-ew-resize"
          />
          <div
            onMouseDown={(e) => beginInteract("resize-s", e, "ns-resize")}
            className="absolute left-4 right-4 bottom-0 h-1.5 cursor-ns-resize"
          />
          <div
            onMouseDown={(e) => beginInteract("resize-se", e, "nwse-resize")}
            title="拖拽右下角自由调整窗口大小"
            className="absolute right-0 bottom-0 w-4 h-4 cursor-nwse-resize flex items-end justify-end p-0.5 text-slate-400 hover:text-indigo-600"
          >
            <svg width="10" height="10" viewBox="0 0 10 10">
              <path d="M9 1L1 9M9 5L5 9" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
            </svg>
          </div>
        </>
      )}

      {/* Lightbox Image Zoom */}
      {imgZoomed && imgUrl && (
        <div
          onClick={() => setImgZoomed(false)}
          className="fixed inset-0 bg-black/80 z-[70] flex items-center justify-center p-8 cursor-zoom-out"
        >
          <img
            src={imgUrl}
            alt={figure.id}
            className="max-w-full max-h-full object-contain rounded-xl shadow-2xl bg-white p-2"
          />
        </div>
      )}
    </div>
  );
};
