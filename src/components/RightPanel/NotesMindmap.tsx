import React, { useEffect, useRef, useState } from "react";
import { EditorContent, useEditor } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import Link from "@tiptap/extension-link";
import Placeholder from "@tiptap/extension-placeholder";
import TaskList from "@tiptap/extension-task-list";
import TaskItem from "@tiptap/extension-task-item";
import {
  Bold,
  Code2,
  Download,
  FileCode2,
  GitBranch,
  Heading2,
  Italic,
  LayoutTemplate,
  List,
  PenLine,
  Quote,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { generateMindmapMarkdown } from "../../services/llmClient";
import { htmlToMarkdown, markdownToHtml, parseJumpUrl } from "../../services/markdownCodec";
import { useAppStore } from "../../store/useAppStore";
import { InteractiveMindmap } from "./InteractiveMindmap";

export const NotesMindmap: React.FC = () => {
  const {
    activePaperId,
    paperDetails,
    paperPages,
    notesByPaper,
    noteTemplates,
    getRoute,
    setSettingsModal,
    saveNoteContent,
    refreshNoteTemplates,
    triggerJump,
    pushToast,
  } = useAppStore();

  const detail = activePaperId ? paperDetails[activePaperId] : null;
  const pages = activePaperId ? paperPages[activePaperId] ?? [] : [];
  const storedMarkdown = activePaperId ? notesByPaper[activePaperId] ?? "" : "";

  const [mode, setMode] = useState<"wysiwyg" | "source" | "mindmap">("wysiwyg");
  const [draft, setDraft] = useState(storedMarkdown);
  const [saving, setSaving] = useState(false);
  const [generatingAiMap, setGeneratingAiMap] = useState(false);
  const [showTemplateMenu, setShowTemplateMenu] = useState(false);
  const [newTplName, setNewTplName] = useState("");
  const saveTimerRef = useRef<number | null>(null);
  const suppressEditorSync = useRef(false);

  const scheduleSave = (paperId: number, md: string) => {
    if (saveTimerRef.current) window.clearTimeout(saveTimerRef.current);
    setSaving(true);
    saveTimerRef.current = window.setTimeout(async () => {
      try {
        await saveNoteContent(paperId, md);
      } finally {
        setSaving(false);
      }
    }, 450);
  };

  const editor = useEditor({
    extensions: [
      StarterKit,
      Link.configure({
        openOnClick: false,
        protocols: ["http", "https", "pl"],
      }),
      Placeholder.configure({
        placeholder:
          "在这里记录文献精读笔记，使用 # 标题、## 分支、- 要点即可一键生成树状思维导图，支持点击绿色锚点跳回 PDF 原页...",
      }),
      TaskList,
      TaskItem.configure({ nested: true }),
    ],
    content: markdownToHtml(storedMarkdown),
    editorProps: {
      attributes: {
        class: "pl-prose min-h-[320px] p-3 text-slate-800 dark:text-slate-100",
      },
      handleClick: (_view, _pos, event) => {
        const anchor = (event.target as HTMLElement)?.closest("a");
        if (!anchor) return false;
        const href = anchor.getAttribute("href") || "";
        const parsed = parseJumpUrl(href);
        if (parsed && activePaperId) {
          event.preventDefault();
          triggerJump(activePaperId, parsed.page, parsed.annoId);
          return true;
        }
        return false;
      },
    },
    onUpdate: ({ editor: ed }) => {
      if (suppressEditorSync.current || !activePaperId) return;
      const md = htmlToMarkdown(ed.getHTML());
      setDraft(md);
      scheduleSave(activePaperId, md);
    },
  });

  // Sync external note updates (e.g. paper switched, AI generated mindmap, or snippet appended)
  useEffect(() => {
    setDraft(storedMarkdown);
    if (editor && mode === "wysiwyg") {
      const currentMd = htmlToMarkdown(editor.getHTML());
      if (currentMd.trim() !== storedMarkdown.trim()) {
        suppressEditorSync.current = true;
        editor.commands.setContent(markdownToHtml(storedMarkdown), { emitUpdate: false });
        suppressEditorSync.current = false;
      }
    }
  }, [activePaperId, storedMarkdown, editor, mode]);

  if (!detail) {
    return (
      <div className="h-full flex items-center justify-center text-xs text-slate-400 p-6">
        打开一篇文献后即可记随篇笔记并一键切换交互式思维导图
      </div>
    );
  }

  const updateMarkdownFromMindmap = (nextMd: string) => {
    setDraft(nextMd);
    scheduleSave(detail.id, nextMd);
  };

  const applyTemplate = async (content: string) => {
    const next = draft.trim() ? `${draft.trimEnd()}\n\n${content}` : content;
    setDraft(next);
    if (editor) {
      suppressEditorSync.current = true;
      editor.commands.setContent(markdownToHtml(next), { emitUpdate: false });
      suppressEditorSync.current = false;
    }
    await saveNoteContent(detail.id, next);
    setShowTemplateMenu(false);
    pushToast("success", "已套用笔记模板");
  };

  const handleSaveAsTemplate = async () => {
    if (!newTplName.trim() || !draft.trim()) return;
    try {
      await ipc.upsertNoteTemplate(null, newTplName.trim(), draft);
      await refreshNoteTemplates();
      setNewTplName("");
      pushToast("success", "已保存为自定义科研笔记模板");
    } catch (err) {
      pushToast("error", `保存模板失败: ${String(err)}`);
    }
  };

  const handleAiGenerateMindmap = async () => {
    const route = getRoute("route_ai_chat");
    if (!route) {
      pushToast("error", "请先在「AI 接口设置」中绑定【AI 文献速读与全文问答】模型");
      setSettingsModal("providers");
      return;
    }
    if (!detail.full_text.trim()) {
      pushToast("info", "文献正文仍在解析中，请稍后再试");
      return;
    }
    setGeneratingAiMap(true);
    try {
      const md = await generateMindmapMarkdown(detail, pages, route);
      if (md.trim()) {
        setDraft(md);
        await saveNoteContent(detail.id, md);
        setMode("mindmap");
        pushToast("success", "AI 结构化思维导图已生成并同步到笔记");
      }
    } catch (err) {
      pushToast("error", `生成导图失败: ${String(err)}`);
    } finally {
      setGeneratingAiMap(false);
    }
  };

  const handleExportMarkdown = async () => {
    const safe = detail.title.replace(/[\\/:*?"<>|]/g, "_").slice(0, 50);
    const dest = await ipc.pickSaveFileDialog(`${safe}_笔记.md`, "Markdown 文件", ["md"]);
    if (!dest) return;
    await ipc.exportTextFile(draft, dest);
    pushToast("success", "Markdown 笔记已导出");
  };

  return (
    <div className="h-full flex flex-col min-h-0">
      {/* Top Bar: Mode switcher + Templates + Export */}
      <div className="px-2.5 py-2 border-b border-slate-200 dark:border-slate-800 flex items-center justify-between gap-1.5 text-xs shrink-0">
        <div className="flex items-center bg-slate-100 dark:bg-slate-800 p-0.5 rounded-lg">
          {(
            [
              { id: "wysiwyg", label: "笔记", icon: PenLine },
              { id: "source", label: "源码", icon: FileCode2 },
              { id: "mindmap", label: "思维导图", icon: GitBranch },
            ] as const
          ).map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              onClick={() => setMode(id)}
              className={`px-2 py-1 rounded-md text-[11px] font-medium flex items-center gap-1 transition ${
                mode === id
                  ? "bg-white dark:bg-slate-700 text-indigo-700 dark:text-indigo-300 shadow-2xs"
                  : "text-slate-500 hover:text-slate-800 dark:hover:text-slate-200"
              }`}
            >
              <Icon className="w-3 h-3" />
              {label}
            </button>
          ))}
        </div>

        <div className="flex items-center gap-1 relative">
          <span className="text-[10px] text-slate-400 mr-1">{saving ? "保存中..." : "已保存"}</span>

          <button
            onClick={() => setShowTemplateMenu((v) => !v)}
            title="科研笔记模板"
            className="h-6 px-2 rounded border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1 text-[11px]"
          >
            <LayoutTemplate className="w-3 h-3" /> 模板
          </button>

          {mode !== "mindmap" && (
            <button
              onClick={handleExportMarkdown}
              title="导出 Markdown 笔记"
              className="h-6 px-2 rounded border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1 text-[11px]"
            >
              <Download className="w-3 h-3" />
            </button>
          )}

          {showTemplateMenu && (
            <div className="absolute right-0 top-8 w-60 rounded-xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-xl p-2 z-40 space-y-1.5">
              <div className="text-[11px] font-semibold text-slate-500 px-1">套用科研笔记模板</div>
              {noteTemplates.map((tpl) => (
                <button
                  key={tpl.id}
                  onClick={() => applyTemplate(tpl.content)}
                  className="w-full text-left px-2 py-1.5 rounded-md hover:bg-indigo-50 dark:hover:bg-indigo-950/50 text-xs text-slate-700 dark:text-slate-200"
                >
                  {tpl.name}
                </button>
              ))}
              <div className="pt-1.5 border-t border-slate-100 dark:border-slate-800 space-y-1">
                <div className="text-[10px] text-slate-400 px-1">将当前笔记存为新模板</div>
                <div className="flex gap-1">
                  <input
                    value={newTplName}
                    onChange={(e) => setNewTplName(e.target.value)}
                    placeholder="模板名称..."
                    className="flex-1 h-6 px-2 rounded border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-[11px]"
                  />
                  <button
                    onClick={handleSaveAsTemplate}
                    className="px-2 h-6 rounded bg-indigo-600 text-white text-[11px]"
                  >
                    存
                  </button>
                </div>
              </div>
            </div>
          )}
        </div>
      </div>

      {/* WYSIWYG Formatting Bar */}
      {mode === "wysiwyg" && editor && (
        <div className="px-2.5 py-1 border-b border-slate-100 dark:border-slate-800 flex items-center gap-1 text-slate-600 dark:text-slate-300 shrink-0">
          <button
            onClick={() => editor.chain().focus().toggleHeading({ level: 2 }).run()}
            title="二级标题（导图一级分支）"
            className={`p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 ${
              editor.isActive("heading", { level: 2 })
                ? "bg-indigo-100 dark:bg-indigo-900/50 text-indigo-700"
                : ""
            }`}
          >
            <Heading2 className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => editor.chain().focus().toggleBold().run()}
            title="加粗"
            className={`p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 ${
              editor.isActive("bold")
                ? "bg-indigo-100 dark:bg-indigo-900/50 text-indigo-700"
                : ""
            }`}
          >
            <Bold className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => editor.chain().focus().toggleItalic().run()}
            title="斜体"
            className={`p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 ${
              editor.isActive("italic")
                ? "bg-indigo-100 dark:bg-indigo-900/50 text-indigo-700"
                : ""
            }`}
          >
            <Italic className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => editor.chain().focus().toggleBulletList().run()}
            title="无序列表（导图分支要点）"
            className={`p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 ${
              editor.isActive("bulletList")
                ? "bg-indigo-100 dark:bg-indigo-900/50 text-indigo-700"
                : ""
            }`}
          >
            <List className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => editor.chain().focus().toggleBlockquote().run()}
            title="引用"
            className={`p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 ${
              editor.isActive("blockquote")
                ? "bg-indigo-100 dark:bg-indigo-900/50 text-indigo-700"
                : ""
            }`}
          >
            <Quote className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => editor.chain().focus().toggleCodeBlock().run()}
            title="代码块"
            className={`p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 ${
              editor.isActive("codeBlock")
                ? "bg-indigo-100 dark:bg-indigo-900/50 text-indigo-700"
                : ""
            }`}
          >
            <Code2 className="w-3.5 h-3.5" />
          </button>
          <span className="ml-auto text-[10px] text-slate-400">点击靛蓝锚点可跳回 PDF 原页</span>
        </div>
      )}

      {/* Editor / Source / True Interactive Mindmap */}
      <div className="flex-1 min-h-0 overflow-hidden relative">
        {mode === "wysiwyg" && (
          <div className="h-full overflow-y-auto">
            <EditorContent editor={editor} />
          </div>
        )}

        {mode === "source" && (
          <textarea
            value={draft}
            onChange={(e) => {
              const v = e.target.value;
              setDraft(v);
              scheduleSave(detail.id, v);
            }}
            placeholder="# 论文核心主题&#10;## 研究背景&#10;- 痛点一&#10;## 核心方法&#10;- 创新模块"
            className="w-full h-full p-3 font-mono text-xs bg-slate-50 dark:bg-slate-950 text-slate-800 dark:text-slate-100 resize-none focus:outline-none leading-relaxed"
          />
        )}

        {mode === "mindmap" && (
          <InteractiveMindmap
            markdown={draft}
            paperTitle={detail.title}
            onChangeMarkdown={updateMarkdownFromMindmap}
            onJumpToPdf={(page, annoId) => triggerJump(detail.id, page, annoId)}
            onAiGenerateMindmap={handleAiGenerateMindmap}
            generatingAi={generatingAiMap}
          />
        )}
      </div>
    </div>
  );
};
