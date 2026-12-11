import React, { useEffect, useState } from "react";
import { Loader2, Sparkles, X } from "lucide-react";
import * as ipc from "../../services/ipc";
import { extractMetadataWithLlm } from "../../services/llmClient";
import { useAppStore } from "../../store/useAppStore";
import { parseAuthors } from "../../types";

export const MetadataModal: React.FC = () => {
  const {
    metadataModalPaperId,
    setMetadataModalPaperId,
    folders,
    tags,
    refreshPapers,
    reloadPaperDetail,
    getRoute,
    pushToast,
  } = useAppStore();

  const [title, setTitle] = useState("");
  const [authorsStr, setAuthorsStr] = useState("");
  const [journal, setJournal] = useState("");
  const [year, setYear] = useState("");
  const [doi, setDoi] = useState("");
  const [arxivId, setArxivId] = useState("");
  const [abstractText, setAbstractText] = useState("");
  const [folderId, setFolderId] = useState<number | null>(null);
  const [selectedTags, setSelectedTags] = useState<number[]>([]);
  const [extracting, setExtracting] = useState(false);

  useEffect(() => {
    if (!metadataModalPaperId) return;
    ipc.getPaper(metadataModalPaperId).then((p) => {
      if (!p) return;
      setTitle(p.title);
      setAuthorsStr(parseAuthors(p.authors).join(", "));
      setJournal(p.journal);
      setYear(p.year ? String(p.year) : "");
      setDoi(p.doi);
      setArxivId(p.arxiv_id);
      setAbstractText(p.abstract_text);
      setFolderId(p.folder_id);
      setSelectedTags(p.tag_ids);
    });
  }, [metadataModalPaperId]);

  if (!metadataModalPaperId) return null;

  const handleSave = async () => {
    const authors = authorsStr
      .split(/[,;，；]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    const parsedYear = year.trim() ? Number(year.trim()) : null;
    await ipc.updatePaperMetadata({
      id: metadataModalPaperId,
      title: title.trim() || "Untitled",
      authors: JSON.stringify(authors),
      journal: journal.trim(),
      year: parsedYear && Number.isFinite(parsedYear) ? parsedYear : null,
      doi: doi.trim(),
      arxiv_id: arxivId.trim(),
      abstract_text: abstractText.trim(),
      folder_id: folderId,
    });
    await ipc.setPaperTags(metadataModalPaperId, selectedTags);
    await reloadPaperDetail(metadataModalPaperId);
    await refreshPapers();
    pushToast("success", "文献元数据已保存");
    setMetadataModalPaperId(null);
  };

  const handleAiExtract = async () => {
    const route = getRoute("route_ai_chat");
    if (!route) {
      pushToast("error", "请先配置「文献速读与问答」模型");
      return;
    }
    setExtracting(true);
    try {
      const pages = await ipc.getPaperPages(metadataModalPaperId);
      const text = pages
        .slice(0, 2)
        .map((p) => p.text)
        .join("\n\n");
      if (!text.trim()) {
        pushToast("error", "未找到可提取的文本内容");
        return;
      }
      const meta = await extractMetadataWithLlm(text, route);
      if (meta) {
        if (meta.title) setTitle(meta.title);
        if (meta.authors.length) setAuthorsStr(meta.authors.join(", "));
        if (meta.journal) setJournal(meta.journal);
        if (meta.year) setYear(String(meta.year));
        if (meta.abstract) setAbstractText(meta.abstract);
        pushToast("success", "AI 已提取元数据，确认后点击保存");
      }
    } catch (err) {
      pushToast("error", `AI 提取失败: ${String(err)}`);
    } finally {
      setExtracting(false);
    }
  };

  const toggleTag = (tid: number) => {
    setSelectedTags((prev) =>
      prev.includes(tid) ? prev.filter((x) => x !== tid) : [...prev, tid]
    );
  };

  return (
    <div className="fixed inset-0 bg-black/45 backdrop-blur-[1px] z-50 flex items-center justify-center p-4">
      <div className="w-full max-w-xl rounded-2xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-2xl overflow-hidden flex flex-col max-h-[88vh]">
        <div className="px-5 py-3.5 border-b border-slate-200 dark:border-slate-800 flex items-center justify-between">
          <h3 className="font-semibold text-sm text-slate-800 dark:text-slate-100">
            编辑文献元数据与分类
          </h3>
          <div className="flex items-center gap-2">
            <button
              disabled={extracting}
              onClick={handleAiExtract}
              className="h-7 px-2.5 rounded-lg bg-indigo-50 dark:bg-indigo-950 text-indigo-700 dark:text-indigo-300 border border-indigo-200 dark:border-indigo-800 text-xs font-medium flex items-center gap-1"
            >
              {extracting ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Sparkles className="w-3.5 h-3.5" />}
              AI 重新提取
            </button>
            <button
              onClick={() => setMetadataModalPaperId(null)}
              className="p-1 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        <div className="p-5 overflow-y-auto space-y-3 text-xs">
          <div>
            <label className="block text-slate-500 mb-1">标题</label>
            <input
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
            />
          </div>
          <div>
            <label className="block text-slate-500 mb-1">作者（逗号分隔）</label>
            <input
              value={authorsStr}
              onChange={(e) => setAuthorsStr(e.target.value)}
              className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
            />
          </div>
          <div className="grid grid-cols-3 gap-3">
            <div className="col-span-2">
              <label className="block text-slate-500 mb-1">期刊 / 会议</label>
              <input
                value={journal}
                onChange={(e) => setJournal(e.target.value)}
                className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
              />
            </div>
            <div>
              <label className="block text-slate-500 mb-1">年份</label>
              <input
                value={year}
                onChange={(e) => setYear(e.target.value)}
                placeholder="2025"
                className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
              />
            </div>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className="block text-slate-500 mb-1">DOI</label>
              <input
                value={doi}
                onChange={(e) => setDoi(e.target.value)}
                className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
              />
            </div>
            <div>
              <label className="block text-slate-500 mb-1">arXiv ID</label>
              <input
                value={arxivId}
                onChange={(e) => setArxivId(e.target.value)}
                className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
              />
            </div>
          </div>
          <div>
            <label className="block text-slate-500 mb-1">所属文件夹</label>
            <select
              value={folderId ?? ""}
              onChange={(e) => setFolderId(e.target.value ? Number(e.target.value) : null)}
              className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
            >
              <option value="">未分类</option>
              {folders.map((f) => (
                <option key={f.id} value={f.id}>
                  {f.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="block text-slate-500 mb-1">标签</label>
            <div className="flex flex-wrap gap-1.5">
              {tags.length === 0 ? (
                <span className="text-slate-400">暂无标签（可在左侧栏新增）</span>
              ) : (
                tags.map((t) => (
                  <button
                    key={t.id}
                    type="button"
                    onClick={() => toggleTag(t.id)}
                    className={`px-2.5 py-1 rounded-full text-xs border transition ${
                      selectedTags.includes(t.id)
                        ? "bg-indigo-600 text-white border-indigo-600"
                        : "bg-slate-50 dark:bg-slate-800 text-slate-600 dark:text-slate-300 border-slate-200 dark:border-slate-700"
                    }`}
                  >
                    #{t.name}
                  </button>
                ))
              )}
            </div>
          </div>
          <div>
            <label className="block text-slate-500 mb-1">摘要</label>
            <textarea
              rows={4}
              value={abstractText}
              onChange={(e) => setAbstractText(e.target.value)}
              className="w-full p-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 resize-y"
            />
          </div>
        </div>

        <div className="px-5 py-3 border-t border-slate-200 dark:border-slate-800 flex justify-end gap-2">
          <button
            onClick={() => setMetadataModalPaperId(null)}
            className="h-8 px-4 rounded-lg border border-slate-200 dark:border-slate-700 text-xs"
          >
            取消
          </button>
          <button
            onClick={handleSave}
            className="h-8 px-4 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium"
          >
            保存更改
          </button>
        </div>
      </div>
    </div>
  );
};
