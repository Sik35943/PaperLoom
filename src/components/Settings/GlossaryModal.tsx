import React, { useMemo, useState } from "react";
import { BookText, Download, Plus, Search, Trash2, Upload, X } from "lucide-react";
import * as ipc from "../../services/ipc";
import { useAppStore } from "../../store/useAppStore";

export const GlossaryModal: React.FC = () => {
  const { settingsModal, setSettingsModal, glossary, refreshGlossary, pushToast } = useAppStore();

  const [term, setTerm] = useState("");
  const [translation, setTranslation] = useState("");
  const [domain, setDomain] = useState("custom");
  const [search, setSearch] = useState("");
  const [importText, setImportText] = useState("");
  const [showImport, setShowImport] = useState(false);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return glossary;
    return glossary.filter(
      (g) =>
        g.term.toLowerCase().includes(q) ||
        g.translation.toLowerCase().includes(q) ||
        g.domain.toLowerCase().includes(q)
    );
  }, [glossary, search]);

  if (settingsModal !== "glossary") return null;

  const handleAdd = async () => {
    if (!term.trim() || !translation.trim()) return;
    await ipc.upsertGlossaryEntry(term.trim(), translation.trim(), domain.trim() || "custom");
    setTerm("");
    setTranslation("");
    await refreshGlossary();
    pushToast("success", "术语已保存（后续翻译命中自动生效）");
  };

  const handleBatchImport = async () => {
    const raw = importText.trim();
    if (!raw) return;
    const entries: [string, string, string][] = [];
    try {
      if (raw.startsWith("[")) {
        const arr = JSON.parse(raw);
        for (const item of arr) {
          if (item.term && item.translation) {
            entries.push([String(item.term), String(item.translation), String(item.domain || "custom")]);
          }
        }
      } else {
        // CSV / TSV: term,translation,domain
        for (const line of raw.split(/\r?\n/)) {
          const parts = line.split(/[,，\t]/).map((s) => s.trim());
          if (parts.length >= 2 && parts[0] && parts[1] && parts[0].toLowerCase() !== "term") {
            entries.push([parts[0], parts[1], parts[2] || "custom"]);
          }
        }
      }
      if (!entries.length) {
        pushToast("error", "未识别到有效术语行（支持 JSON 数组或 英文,中文,学科 CSV）");
        return;
      }
      const n = await ipc.importGlossaryBatch(entries);
      await refreshGlossary();
      setImportText("");
      setShowImport(false);
      pushToast("success", `成功导入 ${n} 条术语`);
    } catch (err) {
      pushToast("error", `导入失败: ${String(err)}`);
    }
  };

  const handleExportJson = async () => {
    const dest = await ipc.pickSaveFileDialog("PaperLoom_术语表.json", "JSON 文件", ["json"]);
    if (!dest) return;
    const payload = JSON.stringify(
      glossary.map(({ term: t, translation: tr, domain: d }) => ({
        term: t,
        translation: tr,
        domain: d,
      })),
      null,
      2
    );
    await ipc.exportTextFile(payload, dest);
    pushToast("success", "术语表 JSON 已导出");
  };

  return (
    <div className="fixed inset-0 bg-black/50 backdrop-blur-[1px] z-50 flex items-center justify-center p-4">
      <div className="w-full max-w-2xl max-h-[84vh] rounded-2xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-2xl flex flex-col overflow-hidden text-xs">
        <div className="px-5 py-3.5 border-b border-slate-200 dark:border-slate-800 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <BookText className="w-4 h-4 text-indigo-600" />
            <h2 className="font-semibold text-sm text-slate-800 dark:text-slate-100">
              学科与自定义术语表（共 {glossary.length} 条 · 翻译前自动按需挂载）
            </h2>
          </div>
          <button
            onClick={() => setSettingsModal(null)}
            className="p-1 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-4 border-b border-slate-200 dark:border-slate-800 space-y-3">
          <div className="grid grid-cols-12 gap-2">
            <input
              value={term}
              onChange={(e) => setTerm(e.target.value)}
              placeholder="英文术语（如 Self-Attention）"
              className="col-span-4 h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
            />
            <input
              value={translation}
              onChange={(e) => setTranslation(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && handleAdd()}
              placeholder="固定中文译名（如 自注意力机制）"
              className="col-span-4 h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
            />
            <input
              value={domain}
              onChange={(e) => setDomain(e.target.value)}
              placeholder="学科"
              className="col-span-2 h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
            />
            <button
              onClick={handleAdd}
              className="col-span-2 h-8 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white font-medium flex items-center justify-center gap-1"
            >
              <Plus className="w-3.5 h-3.5" /> 添加
            </button>
          </div>

          <div className="flex items-center justify-between gap-2">
            <div className="relative flex-1">
              <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2" />
              <input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="搜索术语..."
                className="w-full h-7 pl-8 pr-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
              />
            </div>
            <button
              onClick={() => setShowImport((v) => !v)}
              className="h-7 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1"
            >
              <Upload className="w-3.5 h-3.5" /> 批量导入 CSV/JSON
            </button>
            <button
              onClick={handleExportJson}
              className="h-7 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1"
            >
              <Download className="w-3.5 h-3.5" /> 导出 JSON
            </button>
          </div>

          {showImport && (
            <div className="p-3 rounded-xl bg-slate-50 dark:bg-slate-800/70 border border-slate-200 dark:border-slate-700 space-y-2">
              <textarea
                rows={4}
                value={importText}
                onChange={(e) => setImportText(e.target.value)}
                placeholder={'粘贴 CSV（每行：英文术语,中文译名,学科）或 JSON 数组：\nAttention,注意力,NLP\nAblation Study,消融实验,ML'}
                className="w-full p-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-900 font-mono text-[11px]"
              />
              <div className="flex justify-end gap-2">
                <button onClick={() => setShowImport(false)} className="px-2.5 py-1 text-slate-500">
                  取消
                </button>
                <button
                  onClick={handleBatchImport}
                  className="px-3 py-1 rounded-lg bg-indigo-600 text-white font-medium"
                >
                  确认导入
                </button>
              </div>
            </div>
          )}
        </div>

        <div className="flex-1 overflow-y-auto divide-y divide-slate-100 dark:divide-slate-800">
          {filtered.length === 0 ? (
            <div className="p-10 text-center text-slate-400">暂无术语条目</div>
          ) : (
            filtered.map((g) => (
              <div
                key={g.id}
                className="px-5 py-2 flex items-center justify-between hover:bg-slate-50 dark:hover:bg-slate-800/40"
              >
                <div className="flex items-center gap-3 min-w-0">
                  <span className="font-medium text-slate-800 dark:text-slate-100">{g.term}</span>
                  <span className="text-slate-400">→</span>
                  <span className="text-indigo-700 dark:text-indigo-300 font-medium">
                    {g.translation}
                  </span>
                  <span className="px-1.5 py-0.5 rounded bg-slate-100 dark:bg-slate-800 text-[10px] text-slate-500">
                    {g.domain}
                  </span>
                </div>
                <button
                  onClick={async () => {
                    await ipc.deleteGlossaryEntry(g.id);
                    await refreshGlossary();
                  }}
                  className="p-1 rounded hover:bg-red-50 dark:hover:bg-red-950/50 text-slate-400 hover:text-red-500"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </button>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
};
