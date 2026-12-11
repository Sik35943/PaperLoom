import React from "react";
import { BookA, Image as ImageIcon, NotebookPen, Sparkles } from "lucide-react";
import { useAppStore } from "../../store/useAppStore";
import { AiAssistant } from "./AiAssistant";
import { CorpusPanel } from "./CorpusPanel";
import { FiguresPanel } from "./FiguresPanel";
import { NotesMindmap } from "./NotesMindmap";

export const RightPanel: React.FC = () => {
  const { rightTab, setRightTab } = useAppStore();

  return (
    <aside className="h-full flex flex-col bg-white dark:bg-slate-900 border-l border-slate-200 dark:border-slate-800">
      <div className="h-9 shrink-0 px-1.5 border-b border-slate-200 dark:border-slate-800 flex items-center gap-1 select-none">
        {(
          [
            { id: "ai", label: "AI 速读", icon: Sparkles },
            { id: "figures", label: "图表", icon: ImageIcon },
            { id: "notes", label: "笔记导图", icon: NotebookPen },
            { id: "corpus", label: "语料库", icon: BookA },
          ] as const
        ).map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            onClick={() => setRightTab(id)}
            className={`flex-1 h-7 rounded-md text-xs font-medium flex items-center justify-center gap-1 transition ${
              rightTab === id
                ? "bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300"
                : "text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
            }`}
          >
            <Icon className="w-3.5 h-3.5" />
            <span className="truncate">{label}</span>
          </button>
        ))}
      </div>

      <div className="flex-1 min-h-0 overflow-hidden">
        {rightTab === "ai" && <AiAssistant />}
        {rightTab === "figures" && <FiguresPanel />}
        {rightTab === "notes" && <NotesMindmap />}
        {rightTab === "corpus" && <CorpusPanel />}
      </div>
    </aside>
  );
};
