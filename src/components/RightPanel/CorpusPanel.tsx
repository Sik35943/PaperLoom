import React, { useEffect, useState } from "react";
import { Download, ExternalLink, Plus, Search, Trash2, Volume2 } from "lucide-react";
import * as ipc from "../../services/ipc";
import { useAppStore } from "../../store/useAppStore";

export const CorpusPanel: React.FC = () => {
  const { corpus, refreshCorpus, openPaperInTab, activePaperId, currentPageByPaper, pushToast } =
    useAppStore();

  const [kindFilter, setKindFilter] = useState<"" | "word" | "sentence">("");
  const [query, setQuery] = useState("");
  const [adding, setAdding] = useState(false);
  const [newKind, setNewKind] = useState<"word" | "sentence">("word");
  const [newSource, setNewSource] = useState("");
  const [newTrans, setNewTrans] = useState("");

  useEffect(() => {
    const t = window.setTimeout(() => {
      refreshCorpus(kindFilter || undefined, query || undefined);
    }, 180);
    return () => window.clearTimeout(t);
  }, [kindFilter, query, refreshCorpus]);

  const handleAdd = async () => {
    if (!newSource.trim() || !newTrans.trim()) return;
    await ipc.addCorpusEntry({
      type: newKind,
      source_text: newSource.trim(),
      phonetic: "",
      translation: newTrans.trim(),
      context_sentence: "",
      paper_id: activePaperId,
      page: activePaperId ? currentPageByPaper[activePaperId] ?? 1 : null,
    });
    setNewSource("");
    setNewTrans("");
    setAdding(false);
    await refreshCorpus(kindFilter || undefined, query || undefined);
    pushToast("success", "已添加到语料库");
  };

  const handleExport = async () => {
    const dest = await ipc.pickSaveFileDialog("PaperLoom_语料库.md", "Markdown 文件", ["md"]);
    if (!dest) return;
    const md = corpus
      .map(
        (c) =>
          `- **[${c.type === "word" ? "生词" : "好句"}] ${c.source_text}**${
            c.phonetic ? ` (${c.phonetic})` : ""
          }\n  - 译文：${c.translation}${
            c.paper_title ? `\n  - 出处：《${c.paper_title}》 P.${c.page ?? 1}` : ""
          }`
      )
      .join("\n\n");
    await ipc.exportTextFile(`# PaperLoom 生词本与好句语料库\n\n${md}\n`, dest);
    pushToast("success", "语料库导出成功");
  };

  const speak = (text: string) => {
    if ("speechSynthesis" in window) {
      window.speechSynthesis.cancel();
      const u = new SpeechSynthesisUtterance(text);
      u.lang = "en-US";
      window.speechSynthesis.speak(u);
    }
  };

  return (
    <div className="h-full flex flex-col min-h-0 text-xs">
      <div className="p-2.5 border-b border-slate-200 dark:border-slate-800 space-y-2 shrink-0">
        <div className="flex items-center justify-between gap-1.5">
          <div className="flex bg-slate-100 dark:bg-slate-800 p-0.5 rounded-lg">
            {(
              [
                { id: "", label: "全部" },
                { id: "word", label: "生词本" },
                { id: "sentence", label: "好句库" },
              ] as const
            ).map((tab) => (
              <button
                key={tab.id}
                onClick={() => setKindFilter(tab.id)}
                className={`px-2.5 py-1 rounded-md text-[11px] font-medium transition ${
                  kindFilter === tab.id
                    ? "bg-white dark:bg-slate-700 text-indigo-700 dark:text-indigo-300 shadow-2xs"
                    : "text-slate-500"
                }`}
              >
                {tab.label}
              </button>
            ))}
          </div>
          <div className="flex gap-1">
            <button
              onClick={() => setAdding((v) => !v)}
              className="h-7 px-2 rounded-md bg-indigo-600 text-white flex items-center gap-1 text-[11px]"
            >
              <Plus className="w-3.5 h-3.5" /> 添加
            </button>
            <button
              onClick={handleExport}
              title="导出语料库"
              className="h-7 px-2 rounded-md border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800"
            >
              <Download className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>

        <div className="relative">
          <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索生词、好句或译文..."
            className="w-full h-7 pl-8 pr-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-xs"
          />
        </div>

        {adding && (
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-slate-800/70 border border-slate-200 dark:border-slate-700 space-y-2">
            <div className="flex gap-2">
              <select
                value={newKind}
                onChange={(e) => setNewKind(e.target.value as "word" | "sentence")}
                className="h-7 px-2 rounded border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-900"
              >
                <option value="word">生词</option>
                <option value="sentence">好句</option>
              </select>
              <input
                value={newSource}
                onChange={(e) => setNewSource(e.target.value)}
                placeholder="英文单词或地道学术句..."
                className="flex-1 h-7 px-2 rounded border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-900"
              />
            </div>
            <input
              value={newTrans}
              onChange={(e) => setNewTrans(e.target.value)}
              placeholder="中文释义 / 翻译..."
              className="w-full h-7 px-2 rounded border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-900"
            />
            <div className="flex justify-end gap-1.5">
              <button onClick={() => setAdding(false)} className="px-2 py-1 text-slate-500">
                取消
              </button>
              <button onClick={handleAdd} className="px-3 py-1 rounded bg-indigo-600 text-white">
                保存
              </button>
            </div>
          </div>
        )}
      </div>

      <div className="flex-1 overflow-y-auto p-2.5 space-y-2">
        {corpus.length === 0 ? (
          <div className="text-center text-slate-400 py-10 space-y-1">
            <div>语料库为空</div>
            <div className="text-[11px]">双击单词或划选地道英文句即可一键收藏并绑定原页出处</div>
          </div>
        ) : (
          corpus.map((item) => (
            <div
              key={item.id}
              className="p-2.5 rounded-xl border border-slate-200 dark:border-slate-800 bg-white dark:bg-slate-900 space-y-1.5"
            >
              <div className="flex items-start justify-between gap-2">
                <div className="font-medium text-slate-800 dark:text-slate-100 leading-snug">
                  <span
                    className={`inline-block mr-1.5 px-1.5 py-0.2 rounded text-[10px] ${
                      item.type === "word"
                        ? "bg-blue-100 text-blue-700 dark:bg-blue-950 dark:text-blue-300"
                        : "bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300"
                    }`}
                  >
                    {item.type === "word" ? "词" : "句"}
                  </span>
                  {item.source_text}
                  {item.phonetic && (
                    <span className="ml-1.5 font-mono text-[11px] text-slate-400">
                      {item.phonetic}
                    </span>
                  )}
                </div>
                <div className="flex items-center gap-0.5 shrink-0">
                  {item.type === "word" && (
                    <button
                      onClick={() => speak(item.source_text)}
                      className="p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 text-indigo-600"
                    >
                      <Volume2 className="w-3.5 h-3.5" />
                    </button>
                  )}
                  <button
                    onClick={async () => {
                      await ipc.deleteCorpusEntry(item.id);
                      await refreshCorpus(kindFilter || undefined, query || undefined);
                    }}
                    className="p-1 rounded hover:bg-red-50 dark:hover:bg-red-950/40 text-slate-400 hover:text-red-500"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>

              <div className="text-slate-600 dark:text-slate-300 leading-relaxed">
                {item.translation}
              </div>

              {item.context_sentence && (
                <div className="text-[11px] text-slate-500 bg-slate-50 dark:bg-slate-800/70 rounded px-2 py-1">
                  {item.context_sentence}
                </div>
              )}

              {item.paper_id && (
                <button
                  onClick={() => openPaperInTab(item.paper_id!, item.page ?? 1)}
                  className="inline-flex items-center gap-1 text-[11px] text-indigo-700 dark:text-indigo-400 hover:underline max-w-full"
                >
                  <ExternalLink className="w-3 h-3 shrink-0" />
                  <span className="truncate">
                    {item.paper_title || `文献 #${item.paper_id}`} · P.{item.page ?? 1}
                  </span>
                </button>
              )}
            </div>
          ))
        )}
      </div>
    </div>
  );
};
