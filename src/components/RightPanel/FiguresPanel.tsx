import React, { useEffect, useMemo, useState } from "react";
import {
  BookmarkPlus,
  ExternalLink,
  Image as ImageIcon,
  Languages,
  Loader2,
  Lock,
  MessageSquareText,
  Sparkles,
  Square,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { translateCaptionText } from "../../services/llmClient";
import { useAppStore, type StoredFigure } from "../../store/useAppStore";

const FigureThumb: React.FC<{
  fileHash: string;
  relPath: string;
  onClick: () => void;
}> = ({ fileHash, relPath, onClick }) => {
  const [url, setUrl] = useState<string>("");

  useEffect(() => {
    let alive = true;
    ipc
      .getPaperImageObjectUrl(fileHash, relPath)
      .then((u) => alive && setUrl(u))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [fileHash, relPath]);

  return (
    <div
      onClick={onClick}
      className="bg-slate-100 dark:bg-slate-950 rounded-lg p-1.5 flex items-center justify-center min-h-[96px] cursor-pointer hover:ring-2 hover:ring-indigo-500/50 transition"
    >
      {url ? (
        <img src={url} alt="figure" className="max-h-44 object-contain rounded" />
      ) : (
        <ImageIcon className="w-6 h-6 text-slate-300" />
      )}
    </div>
  );
};

export const FiguresPanel: React.FC = () => {
  const {
    activePaperId,
    paperDetails,
    glossary,
    getRoute,
    setSettingsModal,
    reloadPaperDetail,
    triggerJump,
    appendSnippetToNote,
    setActiveFigureChatId,
    runningFigureJobs,
    batchFigureProgress,
    analyzeAllFiguresInBackground,
    stopAllFigureAnalysisJobs,
    pushToast,
  } = useAppStore();

  const detail = activePaperId ? paperDetails[activePaperId] : null;
  const figures: StoredFigure[] = useMemo(() => {
    if (!detail?.figures_json) return [];
    try {
      const arr = JSON.parse(detail.figures_json);
      return Array.isArray(arr) ? arr : [];
    } catch {
      return [];
    }
  }, [detail?.figures_json]);

  const [translatingIds, setTranslatingIds] = useState<Record<string, boolean>>({});

  if (!detail) {
    return (
      <div className="h-full flex items-center justify-center text-xs text-slate-400 p-6">
        打开一篇文献后即可查看自动提取的图表一览
      </div>
    );
  }

  const batchJob = batchFigureProgress[detail.id];
  const unanalyzedCount = figures.filter(
    (f) => !(f.ai_chat && f.ai_chat.length > 0) && !(f.ai_analysis && f.ai_analysis.trim())
  ).length;

  const handleTranslateCaption = async (fig: StoredFigure) => {
    const route = getRoute("route_selection_trans") ?? getRoute("route_ai_chat");
    if (!route) {
      pushToast("error", "请先在「AI 接口设置」中配置翻译模型");
      setSettingsModal("providers");
      return;
    }
    if (!fig.caption.trim()) {
      pushToast("info", "该图表未检测到英文图注");
      return;
    }
    setTranslatingIds((s) => ({ ...s, [fig.id]: true }));
    try {
      const zh = await translateCaptionText(fig.caption, route, glossary);
      const latest = await ipc.getPaper(detail.id);
      let latestFigs = figures;
      if (latest?.figures_json) {
        try {
          latestFigs = JSON.parse(latest.figures_json);
        } catch {
          latestFigs = figures;
        }
      }
      const updated = latestFigs.map((f) => (f.id === fig.id ? { ...f, caption_zh: zh } : f));
      await ipc.updatePaperFigures(detail.id, JSON.stringify(updated));
      await reloadPaperDetail(detail.id);
    } catch (err) {
      pushToast("error", `图注翻译失败: ${String(err)}`);
    } finally {
      setTranslatingIds((s) => {
        const c = { ...s };
        delete c[fig.id];
        return c;
      });
    }
  };

  const handleTranslateAllCaptions = async () => {
    for (const fig of figures) {
      if (fig.caption.trim() && !fig.caption_zh.trim()) {
        await handleTranslateCaption(fig);
      }
    }
  };

  return (
    <div className="h-full flex flex-col min-h-0">
      <div className="px-3 py-2 border-b border-slate-200 dark:border-slate-800 flex items-center justify-between gap-1.5 text-xs flex-wrap">
        <span className="font-semibold text-slate-700 dark:text-slate-200">
          图表一览 ({figures.length})
        </span>
        {figures.length > 0 && (
          <div className="flex items-center gap-1.5">
            {batchJob ? (
              <button
                onClick={() => stopAllFigureAnalysisJobs(detail.id)}
                className="h-6 px-2 rounded-md bg-amber-100 dark:bg-amber-900/60 border border-amber-300 dark:border-amber-700 text-amber-900 dark:text-amber-200 text-[11px] font-medium flex items-center gap-1"
              >
                <Loader2 className="w-3 h-3 animate-spin" />
                解读中 {batchJob.completed}/{batchJob.total}
                <Square className="w-2.5 h-2.5 fill-red-500 text-red-500 ml-0.5" />
              </button>
            ) : (
              <button
                disabled={unanalyzedCount === 0}
                onClick={() => analyzeAllFiguresInBackground(detail.id)}
                title="后台批量解读全部未解读的图表（自动跳过已解读图表）"
                className="h-6 px-2 rounded-md bg-indigo-600 hover:bg-indigo-700 disabled:opacity-40 text-white text-[11px] font-medium flex items-center gap-1"
              >
                <Sparkles className="w-3 h-3" />
                {unanalyzedCount > 0 ? `全部解读 (${unanalyzedCount})` : "已全部解读"}
              </button>
            )}
            <button
              onClick={handleTranslateAllCaptions}
              title="批量翻译英文图注"
              className="h-6 px-2 rounded-md border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 text-[11px] flex items-center gap-1"
            >
              <Languages className="w-3 h-3" /> 译图注
            </button>
          </div>
        )}
      </div>

      <div className="px-3 py-1.5 bg-indigo-50/50 dark:bg-indigo-950/20 border-b border-slate-100 dark:border-slate-800 text-[11px] text-slate-500">
        解读在后台独立运行且永久保存：关闭弹窗不会中断，PDF 原图右上角标记可直接反复打开或追问。
      </div>

      <div className="flex-1 overflow-y-auto p-3 space-y-3">
        {figures.length === 0 ? (
          <div className="text-xs text-slate-400 text-center py-10 space-y-1">
            <div>暂未检测到自动裁剪的图表</div>
            <div className="text-[11px]">可使用顶部「截图识图 (Alt+S)」任意框选论文图表解读</div>
          </div>
        ) : (
          figures.map((fig) => {
            const busyCaption = Boolean(translatingIds[fig.id]);
            const isRunning = Boolean(runningFigureJobs[`${detail.id}:${fig.id}`]);
            const chatCount =
              fig.ai_chat?.length || (fig.ai_analysis && fig.ai_analysis.trim() ? 1 : 0);
            const hasAnalysis = chatCount > 0;

            return (
              <div
                key={fig.id}
                className={`rounded-xl border p-2.5 space-y-2 text-xs transition ${
                  isRunning
                    ? "border-amber-400 bg-amber-50/30 dark:bg-amber-950/20"
                    : "border-slate-200 dark:border-slate-800 bg-white dark:bg-slate-900 hover:border-indigo-300 dark:hover:border-indigo-700"
                }`}
              >
                <div className="flex items-center justify-between gap-1">
                  <div className="flex items-center gap-1.5 font-semibold text-slate-700 dark:text-slate-200 min-w-0">
                    <span>
                      {fig.type === "table" ? "表格" : "图表"} {fig.id}
                    </span>
                    <span className="text-[10px] font-normal text-slate-400">P.{fig.page}</span>
                    {isRunning ? (
                      <span className="px-1.5 py-0.2 rounded-full bg-amber-100 dark:bg-amber-900/60 text-amber-800 dark:text-amber-200 text-[10px] font-medium flex items-center gap-0.5">
                        <Lock className="w-2.5 h-2.5" /> 解读中
                      </span>
                    ) : hasAnalysis ? (
                      <span className="px-1.5 py-0.2 rounded-full bg-indigo-100 dark:bg-indigo-900/60 text-indigo-700 dark:text-indigo-300 text-[10px] font-medium">
                        已解读 ({chatCount})
                      </span>
                    ) : null}
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    <button
                      onClick={() => triggerJump(detail.id, fig.page)}
                      title="跳转到原文所在页"
                      className="h-6 px-1.5 rounded hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300 flex items-center gap-0.5 text-[11px]"
                    >
                      <ExternalLink className="w-3 h-3" /> 跳转
                    </button>
                    <button
                      onClick={() => {
                        triggerJump(detail.id, fig.page);
                        setActiveFigureChatId(fig.id);
                      }}
                      className={`h-6 px-2 rounded-md text-[11px] font-medium flex items-center gap-1 transition ${
                        isRunning
                          ? "bg-amber-500 hover:bg-amber-600 text-white"
                          : hasAnalysis
                            ? "bg-indigo-600 hover:bg-indigo-700 text-white"
                            : "bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 border border-indigo-200 dark:border-indigo-800 hover:bg-indigo-100"
                      }`}
                    >
                      {isRunning ? (
                        <>
                          <Loader2 className="w-3 h-3 animate-spin" /> 正在解读
                        </>
                      ) : hasAnalysis ? (
                        <>
                          <MessageSquareText className="w-3 h-3" /> 查看/追问
                        </>
                      ) : (
                        <>
                          <Sparkles className="w-3 h-3" /> AI 解读
                        </>
                      )}
                    </button>
                  </div>
                </div>

                <FigureThumb
                  fileHash={detail.file_hash}
                  relPath={fig.img_path}
                  onClick={() => {
                    triggerJump(detail.id, fig.page);
                    setActiveFigureChatId(fig.id);
                  }}
                />

                {fig.caption && (
                  <div className="text-[11px] text-slate-600 dark:text-slate-400 leading-relaxed">
                    {fig.caption}
                  </div>
                )}

                {fig.caption_zh && (
                  <div className="p-2 rounded-lg bg-indigo-50/70 dark:bg-indigo-950/40 text-slate-800 dark:text-slate-100 text-[11px] leading-relaxed">
                    {fig.caption_zh}
                  </div>
                )}

                <div className="flex items-center justify-between pt-1 border-t border-slate-100 dark:border-slate-800">
                  <button
                    disabled={busyCaption || !fig.caption.trim()}
                    onClick={() => handleTranslateCaption(fig)}
                    className="text-[11px] text-indigo-700 dark:text-indigo-400 hover:underline disabled:opacity-40 flex items-center gap-1"
                  >
                    {busyCaption ? (
                      <Loader2 className="w-3 h-3 animate-spin" />
                    ) : (
                      <Languages className="w-3 h-3" />
                    )}
                    {fig.caption_zh ? "重译图注" : "翻译图注"}
                  </button>
                  <button
                    onClick={() =>
                      appendSnippetToNote(detail.id, {
                        label: `P.${fig.page} ${fig.id}`,
                        text: fig.ai_analysis || fig.caption_zh || fig.caption || fig.id,
                        page: fig.page,
                        figId: fig.id,
                      })
                    }
                    className="text-[11px] text-slate-500 hover:text-indigo-600 flex items-center gap-1"
                  >
                    <BookmarkPlus className="w-3 h-3" /> 摘录笔记
                  </button>
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
};
