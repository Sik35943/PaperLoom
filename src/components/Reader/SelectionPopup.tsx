import React, { useEffect, useRef, useState } from "react";
import {
  BookmarkPlus,
  BookOpenCheck,
  Check,
  Copy,
  Highlighter,
  Loader2,
  Plus,
  RefreshCw,
  Sparkles,
  Trash2,
  Volume2,
  X,
  Zap,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import {
  fastLookupWord,
  fastTranslateText,
  lookupAcademicWord,
  translateSelectionStream,
} from "../../services/llmClient";
import { useAppStore } from "../../store/useAppStore";
import type { AnnotationRect, GlossaryEntry, WordLookupResult } from "../../types";

export interface ActiveSelectionInfo {
  paperId: number;
  page: number;
  side: "original" | "translated";
  text: string;
  isSingleWord: boolean;
  rects: AnnotationRect[];
  x: number;
  y: number;
  alignedCounterpart?: string;
}

interface Props {
  selection: ActiveSelectionInfo | null;
  onClose: () => void;
}

export const SelectionPopup: React.FC<Props> = ({ selection, onClose }) => {
  const {
    settings,
    updateSettingsBatch,
    getRoute,
    glossary,
    setSettingsModal,
    activeHighlightColor,
    activeAnnotationTool,
    refreshAnnotations,
    refreshCorpus,
    appendSnippetToNote,
    appendTranslateMode,
    appendBuffer,
    removeAppendFragment,
    clearAppendBuffer,
    toggleAppendTranslateMode,
    pushToast,
  } = useAppStore();

  const preferredEngine: "fast" | "ai" = settings.selection_trans_engine === "ai" ? "ai" : "fast";
  const [engine, setEngine] = useState<"fast" | "ai">(preferredEngine);
  const [engineBadge, setEngineBadge] = useState("");
  const [sourceDraft, setSourceDraft] = useState("");
  const [editingSource, setEditingSource] = useState(false);
  const [translation, setTranslation] = useState("");
  const [wordInfo, setWordInfo] = useState<WordLookupResult | null>(null);
  const [matchedGlossary, setMatchedGlossary] = useState<GlossaryEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [thinking, setThinking] = useState(false);
  const [elapsedMs, setElapsedMs] = useState<number | null>(null);
  const [copied, setCopied] = useState(false);
  const [errorMsg, setErrorMsg] = useState("");
  const abortRef = useRef<AbortController | null>(null);

  // Append mode merged translation state
  const [appendTrans, setAppendTrans] = useState("");
  const [appendLoading, setAppendLoading] = useState(false);

  const runTranslate = async (text: string, isWord: boolean, targetEngine: "fast" | "ai") => {
    abortRef.current?.abort();
    const ctrl = new AbortController();
    abortRef.current = ctrl;

    setEngine(targetEngine);
    setLoading(true);
    setThinking(false);
    setErrorMsg("");
    setTranslation("");
    setWordInfo(null);
    setMatchedGlossary([]);
    setEngineBadge("");
    setElapsedMs(null);
    const t0 = performance.now();

    try {
      if (targetEngine === "fast") {
        if (isWord) {
          const res = await fastLookupWord(text);
          if (ctrl.signal.aborted) return;
          setWordInfo(res);
          setTranslation(res.academicMeaning);
          setEngineBadge("有道极速词典");
        } else {
          const res = await fastTranslateText(text, glossary);
          if (ctrl.signal.aborted) return;
          setTranslation(res.translation);
          setMatchedGlossary(res.matchedGlossary);
          setEngineBadge(res.engine);
        }
        setElapsedMs(Math.round(performance.now() - t0));
        return;
      }

      // AI academic translation / contextual dictionary
      const route = getRoute("route_selection_trans");
      if (!route) {
        setErrorMsg("尚未绑定【划词/划句翻译】AI 模型，可先用「极速」或前往配置 AI");
        return;
      }
      setEngineBadge(route.model.id);
      if (isWord) {
        const res = await lookupAcademicWord(text, "", route, glossary);
        if (ctrl.signal.aborted) return;
        setWordInfo(res);
        setTranslation(res.academicMeaning);
      } else {
        const res = await translateSelectionStream(
          text,
          route,
          glossary,
          (_d, full) => {
            setThinking(false);
            setTranslation(full);
          },
          ctrl.signal,
          () => setThinking(true)
        );
        if (ctrl.signal.aborted) return;
        setMatchedGlossary(res.matchedGlossary);
      }
      setElapsedMs(Math.round(performance.now() - t0));
    } catch (err) {
      if (!ctrl.signal.aborted) {
        setErrorMsg(String(err));
      }
    } finally {
      if (!ctrl.signal.aborted) {
        setLoading(false);
        setThinking(false);
      }
    }
  };

  useEffect(() => {
    if (!selection) {
      abortRef.current?.abort();
      return;
    }
    setSourceDraft(selection.text);
    setEditingSource(false);
    // When selecting Chinese on the translated pane, instantly display the aligned English original!
    if (selection.side === "translated" && selection.alignedCounterpart) {
      setLoading(false);
      setThinking(false);
      setErrorMsg("");
      setWordInfo(null);
      setMatchedGlossary([]);
      setTranslation(selection.alignedCounterpart);
      setEngineBadge("对照原文");
      setElapsedMs(0);
      return;
    }
    runTranslate(selection.text, selection.isSingleWord, preferredEngine);
    return () => abortRef.current?.abort();
  }, [selection]);

  const switchEngine = (next: "fast" | "ai") => {
    updateSettingsBatch({ selection_trans_engine: next }).catch(() => {});
    if (selection) {
      runTranslate(sourceDraft || selection.text, selection.isSingleWord, next);
    }
  };

  const handleHighlight = async () => {
    if (!selection) return;
    const anno = await ipc.createAnnotation({
      paper_id: selection.paperId,
      page: selection.page,
      type: activeAnnotationTool,
      side: selection.side,
      rects: JSON.stringify(selection.rects),
      color: activeHighlightColor,
      quote: selection.text,
      comment: translation ? `译文：${translation}` : "",
      img_path: "",
    });
    await refreshAnnotations(selection.paperId);
    pushToast("success", `已添加到第 ${selection.page} 页高亮批注`);
    return anno;
  };

  const handleSaveCorpus = async (kind: "word" | "sentence") => {
    if (!selection) return;
    await ipc.addCorpusEntry({
      type: kind,
      source_text: sourceDraft,
      phonetic: wordInfo?.phonetic ?? "",
      translation: translation || wordInfo?.academicMeaning || "",
      context_sentence: wordInfo?.exampleZh ?? "",
      paper_id: selection.paperId,
      page: selection.page,
    });
    await refreshCorpus();
    pushToast("success", kind === "word" ? "已加入生词本" : "已加入好句语料库");
  };

  const handleAppendTranslate = async (mode: "fast" | "ai") => {
    if (appendBuffer.length === 0) return;
    const merged = appendBuffer
      .map((f) => f.text)
      .join(" ")
      .replace(/([A-Za-z])-\s+([A-Za-z])/g, "$1$2");

    setAppendLoading(true);
    setAppendTrans("");
    try {
      if (mode === "fast") {
        const res = await fastTranslateText(merged, glossary);
        setAppendTrans(res.translation);
      } else {
        const route = getRoute("route_selection_trans");
        if (!route) {
          pushToast("error", "请先在「AI 接口设置」中绑定【划词/划句翻译】模型");
          setSettingsModal("providers");
          return;
        }
        await translateSelectionStream(merged, route, glossary, (_d, full) => setAppendTrans(full));
      }
    } catch (err) {
      setAppendTrans(`翻译失败: ${String(err)}`);
    } finally {
      setAppendLoading(false);
    }
  };

  const speakWord = (w: string) => {
    if ("speechSynthesis" in window) {
      window.speechSynthesis.cancel();
      const u = new SpeechSynthesisUtterance(w);
      u.lang = "en-US";
      window.speechSynthesis.speak(u);
    }
  };

  return (
    <>
      {/* 1. Standard Selection / Word Dictionary Floating Popup */}
      {selection && !appendTranslateMode && (
        <div
          style={{
            left: `${Math.min(window.innerWidth - 450, Math.max(16, selection.x - 200))}px`,
            top: `${Math.min(window.innerHeight - 330, Math.max(60, selection.y + 14))}px`,
          }}
          onMouseDown={(e) => e.stopPropagation()}
          className="fixed w-[430px] rounded-xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-2xl z-50 overflow-hidden text-xs"
        >
          <div className="px-3 py-2 border-b border-slate-100 dark:border-slate-800 flex items-center justify-between gap-2 bg-slate-50/80 dark:bg-slate-800/60">
            <div className="flex items-center gap-1.5">
              {/* Instant Fast vs AI Engine Toggle Pill */}
              <div className="flex items-center bg-slate-200/80 dark:bg-slate-900 p-0.5 rounded-md">
                <button
                  onClick={() => switchEngine("fast")}
                  title="极速翻译（0.2~0.6 秒秒出，免等 AI 思考）"
                  className={`px-2 py-0.5 rounded text-[11px] font-medium flex items-center gap-0.5 transition ${
                    engine === "fast"
                      ? "bg-white dark:bg-slate-700 text-indigo-700 dark:text-indigo-300 shadow-2xs"
                      : "text-slate-500 hover:text-slate-800"
                  }`}
                >
                  <Zap className="w-3 h-3" /> 极速
                </button>
                <button
                  onClick={() => switchEngine("ai")}
                  title="AI 学术精翻（使用自定义大模型 + 专业术语表）"
                  className={`px-2 py-0.5 rounded text-[11px] font-medium flex items-center gap-0.5 transition ${
                    engine === "ai"
                      ? "bg-white dark:bg-slate-700 text-violet-700 dark:text-violet-300 shadow-2xs"
                      : "text-slate-500 hover:text-slate-800"
                  }`}
                >
                  <Sparkles className="w-3 h-3" /> AI 精翻
                </button>
              </div>

              {loading ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin text-indigo-600" />
              ) : elapsedMs !== null ? (
                <span className="text-[10px] text-slate-400">
                  {engineBadge ? `${engineBadge} · ` : ""}
                  {elapsedMs < 1000 ? `${elapsedMs}ms` : `${(elapsedMs / 1000).toFixed(1)}s`}
                </span>
              ) : null}
            </div>

            <div className="flex items-center gap-1 shrink-0">
              <button
                onClick={() => setEditingSource((v) => !v)}
                className="px-1.5 py-0.5 rounded hover:bg-slate-200/70 dark:hover:bg-slate-700 text-[11px] text-slate-500"
              >
                {editingSource ? "收起原文" : "改原文"}
              </button>
              <button
                onClick={() => {
                  toggleAppendTranslateMode();
                  useAppStore.getState().addAppendFragment(selection.page, sourceDraft);
                  onClose();
                }}
                title="转入跨页连翻累加模式"
                className="px-1.5 py-0.5 rounded bg-amber-100 dark:bg-amber-900/50 text-amber-800 dark:text-amber-200 text-[11px] font-medium"
              >
                连翻
              </button>
              <button
                onClick={onClose}
                className="p-0.5 rounded hover:bg-slate-200 dark:hover:bg-slate-700 text-slate-400"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>

          <div className="p-3 space-y-2.5 max-h-72 overflow-y-auto">
            {editingSource && (
              <div className="space-y-1.5">
                <textarea
                  rows={3}
                  value={sourceDraft}
                  onChange={(e) => setSourceDraft(e.target.value)}
                  className="w-full p-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-xs"
                />
                <button
                  onClick={() => runTranslate(sourceDraft, selection.isSingleWord, engine)}
                  className="h-6 px-2.5 rounded bg-indigo-600 text-white text-[11px] flex items-center gap-1"
                >
                  <RefreshCw className="w-3 h-3" /> 重新翻译
                </button>
              </div>
            )}

            {errorMsg ? (
              <div className="p-2.5 rounded-lg bg-red-50 dark:bg-red-950/50 text-red-600 dark:text-red-300 space-y-1.5">
                <div>{errorMsg}</div>
                <div className="flex gap-3">
                  {engine === "ai" && (
                    <button onClick={() => switchEngine("fast")} className="underline font-medium">
                      切回极速翻译
                    </button>
                  )}
                  <button
                    onClick={() => setSettingsModal("providers")}
                    className="underline font-medium"
                  >
                    配置 AI 接口 →
                  </button>
                </div>
              </div>
            ) : wordInfo ? (
              <div className="space-y-2">
                <div className="flex items-center gap-2">
                  <span className="text-base font-bold text-slate-900 dark:text-slate-100">
                    {wordInfo.word}
                  </span>
                  {wordInfo.phonetic && (
                    <span className="text-slate-500 font-mono">{wordInfo.phonetic}</span>
                  )}
                  {wordInfo.partOfSpeech && (
                    <span className="px-1.5 py-0.5 rounded bg-indigo-50 dark:bg-indigo-950 text-indigo-700 dark:text-indigo-300 text-[10px]">
                      {wordInfo.partOfSpeech}
                    </span>
                  )}
                  <button
                    onClick={() => speakWord(wordInfo.word)}
                    title="朗读发音"
                    className="p-1 rounded-full hover:bg-slate-100 dark:hover:bg-slate-800 text-indigo-600"
                  >
                    <Volume2 className="w-3.5 h-3.5" />
                  </button>
                  {engine === "fast" && (
                    <button
                      onClick={() => runTranslate(wordInfo.word, true, "ai")}
                      className="ml-auto text-[11px] text-violet-600 dark:text-violet-400 hover:underline flex items-center gap-0.5"
                    >
                      <Sparkles className="w-3 h-3" /> AI 学科精讲
                    </button>
                  )}
                </div>
                <div className="text-slate-800 dark:text-slate-100 leading-relaxed whitespace-pre-wrap">
                  {wordInfo.academicMeaning}
                </div>
                {wordInfo.generalMeaning && (
                  <div className="text-[11px] text-slate-500 dark:text-slate-400">
                    网络/专业释义：{wordInfo.generalMeaning}
                  </div>
                )}
                {wordInfo.exampleZh && (
                  <div className="p-2 rounded bg-slate-50 dark:bg-slate-800/70 text-slate-600 dark:text-slate-300">
                    {wordInfo.exampleZh}
                  </div>
                )}
              </div>
            ) : (
              <div className="text-slate-800 dark:text-slate-100 leading-relaxed whitespace-pre-wrap">
                {translation ||
                  (thinking
                    ? "当前 AI 模型正在深度思考中（如需秒出结果可点击左上角「⚡ 极速」）..."
                    : loading
                      ? engine === "fast"
                        ? "极速翻译中..."
                        : "AI 流式翻译中..."
                      : "")}
              </div>
            )}

            {matchedGlossary.length > 0 && (
              <div className="flex flex-wrap gap-1 pt-1 border-t border-slate-100 dark:border-slate-800">
                <span className="text-[10px] text-slate-400 self-center">命中术语:</span>
                {matchedGlossary.map((g) => (
                  <span
                    key={g.id}
                    className="px-1.5 py-0.5 rounded bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 text-[10px]"
                  >
                    {g.term} → {g.translation}
                  </span>
                ))}
              </div>
            )}
          </div>

          <div className="px-2.5 py-2 border-t border-slate-100 dark:border-slate-800 bg-slate-50/70 dark:bg-slate-800/40 flex items-center justify-between gap-1">
            <div className="flex items-center gap-1">
              <button
                onClick={handleHighlight}
                className="h-7 px-2 rounded-md hover:bg-slate-200/70 dark:hover:bg-slate-700 text-slate-700 dark:text-slate-200 flex items-center gap-1"
              >
                <Highlighter className="w-3.5 h-3.5 text-amber-500" /> 高亮
              </button>
              <button
                onClick={() => handleSaveCorpus(selection.isSingleWord ? "word" : "sentence")}
                className="h-7 px-2 rounded-md hover:bg-slate-200/70 dark:hover:bg-slate-700 text-slate-700 dark:text-slate-200 flex items-center gap-1"
              >
                <Plus className="w-3.5 h-3.5 text-indigo-600" />
                {selection.isSingleWord ? "生词" : "好句"}
              </button>
              <button
                onClick={async () => {
                  const anno = await handleHighlight();
                  await appendSnippetToNote(selection.paperId, {
                    label: `P.${selection.page} 引文`,
                    text: `${sourceDraft}${translation ? `\n  > 译：${translation}` : ""}`,
                    page: selection.page,
                    annoId: anno?.id,
                  });
                  onClose();
                }}
                className="h-7 px-2 rounded-md hover:bg-slate-200/70 dark:hover:bg-slate-700 text-slate-700 dark:text-slate-200 flex items-center gap-1"
              >
                <BookmarkPlus className="w-3.5 h-3.5 text-blue-600" /> 笔记
              </button>
            </div>

            <button
              onClick={async () => {
                await navigator.clipboard.writeText(translation || sourceDraft);
                setCopied(true);
                setTimeout(() => setCopied(false), 1500);
              }}
              className="h-7 px-2 rounded-md hover:bg-slate-200/70 dark:hover:bg-slate-700 text-slate-600 dark:text-slate-300 flex items-center gap-1"
            >
              {copied ? <Check className="w-3.5 h-3.5 text-indigo-600" /> : <Copy className="w-3.5 h-3.5" />}
              复制
            </button>
          </div>
        </div>
      )}

      {/* 2. Docked Cross-Page Append-Translate Bar */}
      {appendTranslateMode && (
        <div className="fixed bottom-4 left-1/2 -translate-x-1/2 w-[560px] max-w-[92vw] rounded-2xl bg-white dark:bg-slate-900 border-2 border-amber-400/80 shadow-2xl z-50 overflow-hidden text-xs">
          <div className="px-3.5 py-2 bg-amber-50 dark:bg-amber-950/60 border-b border-amber-200/70 dark:border-amber-800 flex items-center justify-between">
            <span className="font-semibold text-amber-900 dark:text-amber-200 flex items-center gap-1.5">
              <BookOpenCheck className="w-4 h-4" />
              跨页连翻模式已开启（划选多段自动累加，避开页眉页脚）
            </span>
            <div className="flex items-center gap-1.5">
              <button
                onClick={() => {
                  clearAppendBuffer();
                  setAppendTrans("");
                }}
                className="px-2 py-0.5 rounded hover:bg-amber-200/50 text-amber-800 dark:text-amber-300"
              >
                清空
              </button>
              <button
                onClick={() => {
                  toggleAppendTranslateMode();
                  setAppendTrans("");
                }}
                className="p-0.5 rounded hover:bg-amber-200/50 text-amber-800 dark:text-amber-300"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
          </div>

          <div className="p-3 space-y-2 max-h-64 overflow-y-auto">
            {appendBuffer.length === 0 ? (
              <div className="text-slate-400 text-center py-2">
                请在 PDF 中依次划选第 1 页末尾段落、翻页后划选第 2 页开头段落...
              </div>
            ) : (
              <div className="space-y-1.5">
                {appendBuffer.map((frag, idx) => (
                  <div
                    key={frag.id}
                    className="flex items-start gap-2 bg-slate-50 dark:bg-slate-800 rounded-lg px-2.5 py-1.5"
                  >
                    <span className="px-1.5 py-0.5 rounded bg-amber-100 dark:bg-amber-900/50 text-amber-800 dark:text-amber-200 text-[10px] shrink-0">
                      #{idx + 1} P.{frag.page}
                    </span>
                    <span className="flex-1 text-slate-700 dark:text-slate-200 line-clamp-2">
                      {frag.text}
                    </span>
                    <button
                      onClick={() => removeAppendFragment(frag.id)}
                      className="text-slate-400 hover:text-red-500"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            )}

            {appendTrans && (
              <div className="p-2.5 rounded-lg bg-indigo-50/70 dark:bg-indigo-950/40 border border-indigo-200 dark:border-indigo-800 text-slate-800 dark:text-slate-100 leading-relaxed whitespace-pre-wrap">
                {appendTrans}
              </div>
            )}
          </div>

          <div className="px-3.5 py-2 border-t border-slate-100 dark:border-slate-800 flex items-center justify-between">
            <span className="text-[11px] text-slate-400">已暂存 {appendBuffer.length} 段文本</span>
            <div className="flex gap-1.5">
              {appendTrans && (
                <button
                  onClick={() => navigator.clipboard.writeText(appendTrans)}
                  className="h-7 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800"
                >
                  复制译文
                </button>
              )}
              <button
                disabled={appendBuffer.length === 0 || appendLoading}
                onClick={() => handleAppendTranslate("fast")}
                className="h-7 px-3 rounded-lg bg-indigo-600 hover:bg-indigo-700 disabled:opacity-40 text-white font-medium flex items-center gap-1"
              >
                {appendLoading ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Zap className="w-3.5 h-3.5" />}
                极速合并翻译
              </button>
              <button
                disabled={appendBuffer.length === 0 || appendLoading}
                onClick={() => handleAppendTranslate("ai")}
                className="h-7 px-3 rounded-lg border border-violet-300 dark:border-violet-700 bg-violet-50 dark:bg-violet-950/50 text-violet-700 dark:text-violet-300 font-medium flex items-center gap-1 disabled:opacity-40"
              >
                <Sparkles className="w-3.5 h-3.5" /> AI 精翻
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
};
