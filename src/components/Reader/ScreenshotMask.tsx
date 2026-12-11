import React, { useMemo, useRef, useState } from "react";
import { BookmarkPlus, Check, Copy, Loader2, Sparkles, X } from "lucide-react";
import * as ipc from "../../services/ipc";
import { ocrScreenshotStream } from "../../services/llmClient";
import { renderRichAcademicMarkdown } from "../../services/markdownCodec";
import { useAppStore } from "../../store/useAppStore";

interface PageOverlayProps {
  paperId: number;
  fileHash: string;
  page: number;
  side: "original" | "translated";
  canvasRef: React.RefObject<HTMLCanvasElement | null>;
  onCapturedForOcr: (payload: {
    page: number;
    side: "original" | "translated";
    normRect: { x: number; y: number; w: number; h: number };
    dataUrl: string;
    base64: string;
  }) => void;
}

export const ScreenshotPageOverlay: React.FC<PageOverlayProps> = ({
  paperId,
  fileHash,
  page,
  side,
  canvasRef,
  onCapturedForOcr,
}) => {
  const {
    screenshotMode,
    setScreenshotMode,
    activeHighlightColor,
    refreshAnnotations,
    pushToast,
  } = useAppStore();

  const overlayRef = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<{ x0: number; y0: number; x1: number; y1: number } | null>(null);

  if (!screenshotMode) return null;

  const getRelPos = (e: React.MouseEvent) => {
    const rect = overlayRef.current!.getBoundingClientRect();
    return {
      x: Math.max(0, Math.min(rect.width, e.clientX - rect.left)),
      y: Math.max(0, Math.min(rect.height, e.clientY - rect.top)),
      w: rect.width,
      h: rect.height,
    };
  };

  const handleMouseDown = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const p = getRelPos(e);
    setDrag({ x0: p.x, y0: p.y, x1: p.x, y1: p.y });
  };

  const handleMouseMove = (e: React.MouseEvent) => {
    if (!drag) return;
    const p = getRelPos(e);
    setDrag({ ...drag, x1: p.x, y1: p.y });
  };

  const handleMouseUp = async (e: React.MouseEvent) => {
    if (!drag || !overlayRef.current || !canvasRef.current) {
      setDrag(null);
      return;
    }
    const p = getRelPos(e);
    const left = Math.min(drag.x0, p.x);
    const top = Math.min(drag.y0, p.y);
    const width = Math.abs(p.x - drag.x0);
    const height = Math.abs(p.y - drag.y0);
    setDrag(null);

    if (width < 12 || height < 12) return;

    const normRect = {
      x: Number((left / p.w).toFixed(5)),
      y: Number((top / p.h).toFixed(5)),
      w: Number((width / p.w).toFixed(5)),
      h: Number((height / p.h).toFixed(5)),
    };

    const srcCanvas = canvasRef.current;
    const sx = Math.floor(normRect.x * srcCanvas.width);
    const sy = Math.floor(normRect.y * srcCanvas.height);
    const sw = Math.max(2, Math.floor(normRect.w * srcCanvas.width));
    const sh = Math.max(2, Math.floor(normRect.h * srcCanvas.height));

    const off = document.createElement("canvas");
    off.width = sw;
    off.height = sh;
    const ctx = off.getContext("2d");
    if (!ctx) return;
    ctx.drawImage(srcCanvas, sx, sy, sw, sh, 0, 0, sw, sh);
    const dataUrl = off.toDataURL("image/png");
    const base64 = dataUrl.split(",")[1] || "";

    if (screenshotMode === "area") {
      try {
        const relPath = await ipc.saveClipImage(fileHash, dataUrl);
        await ipc.createAnnotation({
          paper_id: paperId,
          page,
          type: "area",
          side,
          rects: JSON.stringify([normRect]),
          color: activeHighlightColor,
          quote: `[区域截图 P.${page}]`,
          comment: "",
          img_path: relPath,
        });
        await refreshAnnotations(paperId);
        setScreenshotMode(null);
        pushToast("success", `已保存第 ${page} 页区域截图批注`);
      } catch (err) {
        pushToast("error", `保存区域批注失败: ${String(err)}`);
      }
      return;
    }

    setScreenshotMode(null);
    onCapturedForOcr({ page, side, normRect, dataUrl, base64 });
  };

  const boxStyle = drag
    ? {
        left: `${Math.min(drag.x0, drag.x1)}px`,
        top: `${Math.min(drag.y0, drag.y1)}px`,
        width: `${Math.abs(drag.x1 - drag.x0)}px`,
        height: `${Math.abs(drag.y1 - drag.y0)}px`,
      }
    : null;

  return (
    <div
      ref={overlayRef}
      onMouseDown={handleMouseDown}
      onMouseMove={handleMouseMove}
      onMouseUp={handleMouseUp}
      className="absolute inset-0 z-30 cursor-crosshair bg-indigo-950/10"
    >
      {boxStyle && (
        <div
          style={boxStyle}
          className="absolute border-2 border-indigo-500 bg-indigo-400/20 shadow-sm pointer-events-none"
        />
      )}
    </div>
  );
};

interface OcrModalProps {
  paperId: number;
  fileHash: string;
  capture: {
    page: number;
    side: "original" | "translated";
    normRect: { x: number; y: number; w: number; h: number };
    dataUrl: string;
    base64: string;
  } | null;
  onClose: () => void;
}

export const ScreenshotOcrModal: React.FC<OcrModalProps> = ({
  paperId,
  fileHash,
  capture,
  onClose,
}) => {
  const {
    getRoute,
    glossary,
    setSettingsModal,
    appendSnippetToNote,
    refreshAnnotations,
    activeHighlightColor,
    pushToast,
  } = useAppStore();

  const [mode, setMode] = useState<"formula" | "figure" | "translate">("formula");
  const [result, setResult] = useState("");
  const [loading, setLoading] = useState(false);
  const [copiedLatex, setCopiedLatex] = useState(false);
  const abortRef = useRef<AbortController | null>(null);

  const runOcr = async (selectedMode: "formula" | "figure" | "translate") => {
    if (!capture) return;
    const route = getRoute("route_vision_ocr");
    if (!route) {
      pushToast("error", "请先配置「截图公式与图表视觉」多模态模型");
      setSettingsModal("providers");
      return;
    }
    abortRef.current?.abort();
    const ctrl = new AbortController();
    abortRef.current = ctrl;
    setMode(selectedMode);
    setResult("");
    setLoading(true);
    try {
      await ocrScreenshotStream(
        capture.base64,
        selectedMode,
        route,
        glossary,
        (_d, full) => setResult(full),
        ctrl.signal
      );
    } catch (err) {
      setResult(`识别失败: ${String(err)}`);
    } finally {
      setLoading(false);
    }
  };

  React.useEffect(() => {
    if (capture) {
      runOcr("formula");
    }
    return () => abortRef.current?.abort();
  }, [capture]);

  const renderedHtml = useMemo(() => renderRichAcademicMarkdown(result), [result]);

  if (!capture) return null;

  const extractLatex = () => {
    const blocks = [...result.matchAll(/\$\$([\s\S]+?)\$\$/g)].map((m) => m[1].trim());
    if (blocks.length > 0) return blocks.join("\n\n");
    const inlines = [...result.matchAll(/\$([^$\n]+?)\$/g)].map((m) => m[1].trim());
    return inlines.length > 0 ? inlines.join("\n") : result;
  };

  const handleCopyLatex = async () => {
    await navigator.clipboard.writeText(extractLatex());
    setCopiedLatex(true);
    setTimeout(() => setCopiedLatex(false), 1800);
  };

  const handleSaveAsAreaAnnotation = async () => {
    const relPath = await ipc.saveClipImage(fileHash, capture.dataUrl);
    await ipc.createAnnotation({
      paper_id: paperId,
      page: capture.page,
      type: "area",
      side: capture.side,
      rects: JSON.stringify([capture.normRect]),
      color: activeHighlightColor,
      quote: `[截图识图 P.${capture.page}]`,
      comment: result.slice(0, 1500),
      img_path: relPath,
    });
    await refreshAnnotations(paperId);
    pushToast("success", "已存为区域批注");
  };

  return (
    <div className="fixed inset-0 bg-black/45 z-50 flex items-center justify-center p-4">
      <div className="w-full max-w-2xl rounded-2xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-2xl overflow-hidden flex flex-col max-h-[85vh]">
        <div className="px-4 py-3 border-b border-slate-200 dark:border-slate-800 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-indigo-600" />
            <span className="font-semibold text-sm">截图多模态识别与公式解释 (P.{capture.page})</span>
          </div>
          <button
            onClick={() => {
              abortRef.current?.abort();
              onClose();
            }}
            className="p-1 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Mode tabs */}
        <div className="px-4 py-2 border-b border-slate-100 dark:border-slate-800 flex items-center justify-between bg-slate-50/70 dark:bg-slate-800/40">
          <div className="flex gap-1.5 text-xs">
            {(
              [
                { id: "formula", label: "公式识别 + LaTeX 解释" },
                { id: "figure", label: "图表深度解读" },
                { id: "translate", label: "扫描/图文翻译" },
              ] as const
            ).map((m) => (
              <button
                key={m.id}
                onClick={() => runOcr(m.id)}
                className={`px-3 py-1 rounded-lg font-medium transition ${
                  mode === m.id
                    ? "bg-indigo-600 text-white"
                    : "bg-white dark:bg-slate-800 border border-slate-200 dark:border-slate-700 text-slate-600 dark:text-slate-300"
                }`}
              >
                {m.label}
              </button>
            ))}
          </div>
          {loading && <Loader2 className="w-4 h-4 animate-spin text-indigo-600" />}
        </div>

        <div className="p-4 overflow-y-auto space-y-4">
          <div className="flex justify-center bg-slate-100 dark:bg-slate-950 rounded-xl p-2 border border-slate-200 dark:border-slate-800">
            <img
              src={capture.dataUrl}
              alt="截图选区"
              className="max-h-48 object-contain rounded"
            />
          </div>

          <div
            className="pl-prose text-slate-800 dark:text-slate-100 bg-slate-50/60 dark:bg-slate-800/50 rounded-xl p-4 border border-slate-200/70 dark:border-slate-700/70 min-h-[120px]"
            dangerouslySetInnerHTML={{
              __html: renderedHtml || (loading ? "<p class='text-slate-400'>正在调用视觉模型识别...</p>" : ""),
            }}
          />
        </div>

        <div className="px-4 py-3 border-t border-slate-200 dark:border-slate-800 flex items-center justify-between text-xs">
          <div className="flex gap-2">
            <button
              onClick={handleCopyLatex}
              disabled={!result}
              className="h-8 px-3 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1.5 disabled:opacity-40"
            >
              {copiedLatex ? <Check className="w-3.5 h-3.5 text-indigo-600" /> : <Copy className="w-3.5 h-3.5" />}
              {copiedLatex ? "已复制 LaTeX" : "复制 LaTeX"}
            </button>
            <button
              onClick={handleSaveAsAreaAnnotation}
              disabled={!result}
              className="h-8 px-3 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 disabled:opacity-40"
            >
              存为区域批注
            </button>
          </div>
          <button
            disabled={!result}
            onClick={() => {
              appendSnippetToNote(paperId, {
                label: `P.${capture.page} 公式/截图解读`,
                text: result.slice(0, 1200),
                page: capture.page,
              });
              onClose();
            }}
            className="h-8 px-3.5 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white font-medium flex items-center gap-1.5 disabled:opacity-40"
          >
            <BookmarkPlus className="w-3.5 h-3.5" /> 摘录到笔记
          </button>
        </div>
      </div>
    </div>
  );
};
