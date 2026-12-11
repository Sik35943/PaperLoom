import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  BookmarkPlus,
  Bot,
  ChevronDown,
  ChevronUp,
  Loader2,
  RefreshCw,
  Send,
  Sparkles,
  Trash2,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { chatWithPaperStream, generatePaperSummaryCards } from "../../services/llmClient";
import { parseJumpUrl, renderRichAcademicMarkdown } from "../../services/markdownCodec";
import { useAppStore } from "../../store/useAppStore";
import type { AiSummaryCards } from "../../types";

const QUICK_QUESTIONS = [
  "用通俗语言拆解本文的核心方法架构与关键步骤",
  "本文相比前人工作最本质的创新点是什么？",
  "总结主实验的数据集、评价指标与核心量化结论",
  "消融实验验证了哪些关键组件的有效性？",
  "这篇论文有哪些局限性或隐含假设？",
  "如果要在我的课题中复现或改进该方法，重点注意什么？",
];

const SUMMARY_FIELDS: { key: keyof AiSummaryCards; title: string; badge: string }[] = [
  { key: "background", title: "研究背景", badge: "bg-sky-100 text-sky-800 dark:bg-sky-950 dark:text-sky-300" },
  { key: "problem", title: "核心痛点", badge: "bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300" },
  { key: "method", title: "提出方法", badge: "bg-indigo-100 text-indigo-800 dark:bg-indigo-950 dark:text-indigo-300" },
  { key: "findings", title: "实验结论", badge: "bg-violet-100 text-violet-800 dark:bg-violet-950 dark:text-violet-300" },
  { key: "limitations", title: "局限与边界", badge: "bg-rose-100 text-rose-800 dark:bg-rose-950 dark:text-rose-300" },
];

export const AiAssistant: React.FC = () => {
  const {
    activePaperId,
    paperDetails,
    paperPages,
    chatByPaper,
    getRoute,
    setSettingsModal,
    reloadPaperDetail,
    refreshChat,
    triggerJump,
    appendSnippetToNote,
    pushToast,
  } = useAppStore();

  const detail = activePaperId ? paperDetails[activePaperId] : null;
  const pages = activePaperId ? paperPages[activePaperId] ?? [] : [];
  const messages = activePaperId ? chatByPaper[activePaperId] ?? [] : [];

  const [summaryOpen, setSummaryOpen] = useState(true);
  const [summaryLoading, setSummaryLoading] = useState(false);
  const [question, setQuestion] = useState("");
  const [streamingText, setStreamingText] = useState("");
  const [chatLoading, setChatLoading] = useState(false);
  const abortRef = useRef<AbortController | null>(null);
  const bottomRef = useRef<HTMLDivElement>(null);

  const summaryCards: AiSummaryCards | null = useMemo(() => {
    if (!detail?.ai_summary) return null;
    try {
      const obj = JSON.parse(detail.ai_summary);
      if (obj && typeof obj === "object" && ("background" in obj || "method" in obj)) {
        return obj as AiSummaryCards;
      }
      return null;
    } catch {
      return null;
    }
  }, [detail?.ai_summary]);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages.length, streamingText]);

  if (!detail) {
    return (
      <div className="h-full flex items-center justify-center text-xs text-slate-400 p-6 text-center">
        打开一篇文献后即可使用 AI 文献速读与全文问答
      </div>
    );
  }

  const handleGenerateSummary = async () => {
    const route = getRoute("route_ai_chat");
    if (!route) {
      pushToast("error", "请先在「AI 接口设置」中绑定【文献速读与问答】模型");
      setSettingsModal("providers");
      return;
    }
    if (!detail.full_text.trim()) {
      pushToast("info", "文献正文仍在解析中，请稍候再试");
      return;
    }
    setSummaryLoading(true);
    try {
      const cards = await generatePaperSummaryCards(detail, pages, route);
      await ipc.updatePaperAiSummary(detail.id, JSON.stringify(cards));
      await reloadPaperDetail(detail.id);
      setSummaryOpen(true);
      pushToast("success", "AI 文献速读已生成并本地缓存");
    } catch (err) {
      pushToast("error", `速读生成失败: ${String(err)}`);
    } finally {
      setSummaryLoading(false);
    }
  };

  const handleAsk = async (promptText?: string) => {
    const q = (promptText ?? question).trim();
    if (!q || chatLoading) return;
    const route = getRoute("route_ai_chat");
    if (!route) {
      pushToast("error", "请先在「AI 接口设置」中绑定【文献速读与问答】模型");
      setSettingsModal("providers");
      return;
    }

    setQuestion("");
    setChatLoading(true);
    setStreamingText("");

    try {
      await ipc.addChatMessage(detail.id, "user", q);
      await refreshChat(detail.id);

      const ctrl = new AbortController();
      abortRef.current = ctrl;
      const answer = await chatWithPaperStream(
        detail,
        pages,
        messages,
        q,
        route,
        (_d, full) => setStreamingText(full),
        ctrl.signal
      );

      if (answer.trim()) {
        await ipc.addChatMessage(detail.id, "assistant", answer);
        await refreshChat(detail.id);
      }
    } catch (err) {
      pushToast("error", `问答失败: ${String(err)}`);
    } finally {
      setStreamingText("");
      setChatLoading(false);
    }
  };

  const handleHtmlClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const anchor = (e.target as HTMLElement).closest("a");
    if (!anchor) return;
    const href = anchor.getAttribute("href") || "";
    const parsed = parseJumpUrl(href);
    if (parsed) {
      e.preventDefault();
      triggerJump(detail.id, parsed.page, parsed.annoId);
    }
  };

  return (
    <div className="h-full flex flex-col min-h-0">
      {/* Top: Collapsible AI 5-Card Summary */}
      <div className="border-b border-slate-200 dark:border-slate-800 shrink-0">
        <div
          onClick={() => setSummaryOpen((v) => !v)}
          className="px-3 py-2 flex items-center justify-between cursor-pointer hover:bg-slate-50 dark:hover:bg-slate-800/60"
        >
          <span className="text-xs font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
            <Sparkles className="w-3.5 h-3.5 text-indigo-600" />
            AI 文献速读（五维卡片）
          </span>
          <div className="flex items-center gap-1.5">
            <button
              disabled={summaryLoading}
              onClick={(e) => {
                e.stopPropagation();
                handleGenerateSummary();
              }}
              className="h-6 px-2 rounded-md bg-indigo-600 hover:bg-indigo-700 disabled:opacity-50 text-white text-[11px] flex items-center gap-1"
            >
              {summaryLoading ? (
                <Loader2 className="w-3 h-3 animate-spin" />
              ) : (
                <RefreshCw className="w-3 h-3" />
              )}
              {summaryCards ? "重生成" : "一键速读"}
            </button>
            {summaryOpen ? (
              <ChevronUp className="w-4 h-4 text-slate-400" />
            ) : (
              <ChevronDown className="w-4 h-4 text-slate-400" />
            )}
          </div>
        </div>

        {summaryOpen && (
          <div className="max-h-60 overflow-y-auto px-3 pb-3 space-y-2">
            {summaryCards ? (
              <>
                {SUMMARY_FIELDS.map(({ key, title, badge }) => (
                  <div
                    key={key}
                    className="p-2.5 rounded-lg bg-slate-50 dark:bg-slate-800/60 border border-slate-200/70 dark:border-slate-700/70 text-xs space-y-1"
                  >
                    <span className={`inline-block px-1.5 py-0.5 rounded text-[10px] font-semibold ${badge}`}>
                      {title}
                    </span>
                    <div className="text-slate-700 dark:text-slate-200 leading-relaxed whitespace-pre-wrap">
                      {summaryCards[key] || "—"}
                    </div>
                  </div>
                ))}
                <button
                  onClick={() => {
                    const md = SUMMARY_FIELDS.map(
                      ({ key, title }) => `## ${title}\n${summaryCards[key] || ""}`
                    ).join("\n\n");
                    appendSnippetToNote(detail.id, {
                      label: "AI 文献速读总结",
                      text: `\n${md}`,
                      page: 1,
                    });
                  }}
                  className="w-full h-7 rounded-lg border border-indigo-200 dark:border-indigo-800 bg-indigo-50/70 dark:bg-indigo-950/40 text-indigo-700 dark:text-indigo-300 text-[11px] font-medium flex items-center justify-center gap-1 hover:bg-indigo-100/70"
                >
                  <BookmarkPlus className="w-3.5 h-3.5" /> 一键导入到随篇笔记 / 思维导图
                </button>
              </>
            ) : (
              <div className="text-[11px] text-slate-400 text-center py-3">
                点击「一键速读」自动提取背景、痛点、方法、实验结论与局限性
              </div>
            )}
          </div>
        )}
      </div>

      {/* Bottom: Persistent Paper Q&A Chat */}
      <div className="flex-1 flex flex-col min-h-0">
        <div className="px-3 py-1.5 border-b border-slate-100 dark:border-slate-800 flex items-center justify-between text-[11px] text-slate-500">
          <span className="flex items-center gap-1 font-medium">
            <Bot className="w-3.5 h-3.5 text-indigo-600" />
            边读边问（支持 [Page N] 跳转 · 本地持久化）
          </span>
          {messages.length > 0 && (
            <button
              onClick={async () => {
                await ipc.clearChatMessages(detail.id);
                await refreshChat(detail.id);
              }}
              className="hover:text-red-500 flex items-center gap-0.5"
            >
              <Trash2 className="w-3 h-3" /> 清空
            </button>
          )}
        </div>

        <div className="flex-1 overflow-y-auto p-3 space-y-3" onClick={handleHtmlClick}>
          {messages.length === 0 && !streamingText && (
            <div className="space-y-2">
              <div className="text-[11px] text-slate-400">快捷科研提问（点击即问）：</div>
              <div className="flex flex-col gap-1.5">
                {QUICK_QUESTIONS.map((q) => (
                  <button
                    key={q}
                    onClick={() => handleAsk(q)}
                    className="text-left px-2.5 py-2 rounded-lg border border-slate-200 dark:border-slate-800 bg-slate-50/70 dark:bg-slate-800/40 hover:border-indigo-400 text-xs text-slate-700 dark:text-slate-300 transition"
                  >
                    {q}
                  </button>
                ))}
              </div>
            </div>
          )}

          {messages.map((m) => (
            <div
              key={m.id}
              className={`rounded-xl p-2.5 text-xs ${
                m.role === "user"
                  ? "bg-indigo-600 text-white ml-6"
                  : "bg-slate-50 dark:bg-slate-800/80 border border-slate-200/70 dark:border-slate-700/70 mr-2"
              }`}
            >
              {m.role === "user" ? (
                <div className="whitespace-pre-wrap leading-relaxed">{m.content}</div>
              ) : (
                <div className="space-y-1.5">
                  <div
                    className="pl-prose text-slate-800 dark:text-slate-100"
                    dangerouslySetInnerHTML={{ __html: renderRichAcademicMarkdown(m.content) }}
                  />
                  <div className="flex justify-end pt-1 border-t border-slate-200/60 dark:border-slate-700/60">
                    <button
                      onClick={() =>
                        appendSnippetToNote(detail.id, {
                          label: "AI 问答摘录",
                          text: m.content.slice(0, 1500),
                          page: detail.last_page || 1,
                        })
                      }
                      className="text-[11px] text-indigo-700 dark:text-indigo-400 hover:underline flex items-center gap-1"
                    >
                      <BookmarkPlus className="w-3 h-3" /> 摘录到笔记
                    </button>
                  </div>
                </div>
              )}
            </div>
          ))}

          {streamingText && (
            <div className="rounded-xl p-2.5 text-xs bg-slate-50 dark:bg-slate-800/80 border border-indigo-300 dark:border-indigo-700 mr-2">
              <div
                className="pl-prose text-slate-800 dark:text-slate-100"
                dangerouslySetInnerHTML={{ __html: renderRichAcademicMarkdown(streamingText) }}
              />
            </div>
          )}
          <div ref={bottomRef} />
        </div>

        {/* Input box */}
        <div className="p-2.5 border-t border-slate-200 dark:border-slate-800 flex gap-1.5">
          <textarea
            rows={2}
            value={question}
            onChange={(e) => setQuestion(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                handleAsk();
              }
            }}
            placeholder="针对这篇文献提问... (Enter 发送，Shift+Enter 换行)"
            className="flex-1 p-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-xs resize-none focus:outline-none focus:ring-2 focus:ring-indigo-500/40"
          />
          <button
            disabled={chatLoading || !question.trim()}
            onClick={() => handleAsk()}
            className="w-9 self-end h-9 rounded-lg bg-indigo-600 hover:bg-indigo-700 disabled:opacity-40 text-white flex items-center justify-center shrink-0"
          >
            {chatLoading ? <Loader2 className="w-4 h-4 animate-spin" /> : <Send className="w-4 h-4" />}
          </button>
        </div>
      </div>
    </div>
  );
};
