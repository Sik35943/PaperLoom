import React, { useMemo, useState } from "react";
import {
  BookMarked,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Download,
  Edit3,
  FileUp,
  Folder as FolderIcon,
  FolderPlus,
  Highlighter,
  Inbox,
  ListTree,
  Loader2,
  MoreHorizontal,
  Pin,
  Plus,
  Tag as TagIcon,
  Trash2,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { useAppStore } from "../../store/useAppStore";
import { parseAuthors, type Folder, type PaperListItem, type TocItem } from "../../types";

export const LibrarySidebar: React.FC = () => {
  const {
    leftTab,
    setLeftTab,
    folders,
    tags,
    papers,
    filter,
    setFilter,
    refreshFoldersAndTags,
    refreshPapers,
    importPaths,
    openPaperInTab,
    activePaperId,
    paperToc,
    annotationsByPaper,
    ingestingPaperIds,
    activeTransTasks,
    triggerJump,
    deletePaperById,
    setMetadataModalPaperId,
    pushToast,
  } = useAppStore();

  const [expandedFolders, setExpandedFolders] = useState<Record<number, boolean>>({});
  const [creatingFolderParent, setCreatingFolderParent] = useState<number | null | undefined>(undefined);
  const [newFolderName, setNewFolderName] = useState("");
  const [addingTag, setAddingTag] = useState(false);
  const [newTagName, setNewTagName] = useState("");
  const [openMenuPaperId, setOpenMenuPaperId] = useState<number | null>(null);

  const folderChildrenMap = useMemo(() => {
    const map = new Map<number | null, Folder[]>();
    for (const f of folders) {
      const key = f.parent_id ?? null;
      const list = map.get(key) ?? [];
      list.push(f);
      map.set(key, list);
    }
    return map;
  }, [folders]);

  const handleImportFiles = async () => {
    const paths = await ipc.pickPdfFilesDialog();
    if (paths.length) await importPaths(paths);
  };

  const handleImportFolder = async () => {
    const dir = await ipc.pickDirectoryDialog("选择包含英文 PDF 的文件夹");
    if (dir) await importPaths([dir]);
  };

  const handleCreateFolder = async () => {
    if (!newFolderName.trim()) {
      setCreatingFolderParent(undefined);
      return;
    }
    try {
      await ipc.createFolder(newFolderName.trim(), creatingFolderParent ?? null);
      setNewFolderName("");
      setCreatingFolderParent(undefined);
      await refreshFoldersAndTags();
    } catch (err) {
      pushToast("error", `创建文件夹失败: ${String(err)}`);
    }
  };

  const handleCreateTag = async () => {
    if (!newTagName.trim()) {
      setAddingTag(false);
      return;
    }
    try {
      await ipc.createTag(newTagName.trim());
      setNewTagName("");
      setAddingTag(false);
      await refreshFoldersAndTags();
    } catch (err) {
      pushToast("error", `创建标签失败: ${String(err)}`);
    }
  };

  const handleExportTranslated = async (paper: PaperListItem) => {
    setOpenMenuPaperId(null);
    const safeName = (paper.title || "translated").replace(/[\\/:*?"<>|]/g, "_").slice(0, 60);
    const dest = await ipc.pickSaveFileDialog(`${safeName}_中文译文.pdf`, "PDF 文件", ["pdf"]);
    if (!dest) return;
    try {
      await ipc.exportTranslatedPdf(paper.file_hash, dest);
      pushToast("success", "译文 PDF 导出成功");
    } catch (err) {
      pushToast("error", `导出失败: ${String(err)}`);
    }
  };

  const renderFolderNode = (folder: Folder, depth: number) => {
    const children = folderChildrenMap.get(folder.id) ?? [];
    const isExpanded = expandedFolders[folder.id] ?? true;
    const isSelected = filter.folder_id === folder.id;

    return (
      <div key={folder.id}>
        <div
          style={{ paddingLeft: `${8 + depth * 14}px` }}
          className={`group flex items-center justify-between pr-1.5 py-1 rounded-md text-xs cursor-pointer transition ${
            isSelected
              ? "bg-indigo-100/80 dark:bg-indigo-900/40 text-indigo-800 dark:text-indigo-200 font-medium"
              : "text-slate-700 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"
          }`}
          onClick={() => setFilter({ folder_id: isSelected ? null : folder.id })}
        >
          <div className="flex items-center gap-1 min-w-0">
            <button
              onClick={(e) => {
                e.stopPropagation();
                setExpandedFolders((s) => ({ ...s, [folder.id]: !isExpanded }));
              }}
              className="w-4 h-4 flex items-center justify-center text-slate-400"
            >
              {children.length > 0 ? (
                isExpanded ? (
                  <ChevronDown className="w-3 h-3" />
                ) : (
                  <ChevronRight className="w-3 h-3" />
                )
              ) : null}
            </button>
            <FolderIcon className="w-3.5 h-3.5 text-indigo-600 dark:text-indigo-400 shrink-0" />
            <span className="truncate">{folder.name}</span>
          </div>
          <div className="hidden group-hover:flex items-center gap-0.5 shrink-0">
            <button
              title="新建子文件夹"
              onClick={(e) => {
                e.stopPropagation();
                setCreatingFolderParent(folder.id);
                setNewFolderName("");
              }}
              className="p-0.5 rounded hover:bg-slate-200 dark:hover:bg-slate-700"
            >
              <Plus className="w-3 h-3" />
            </button>
            <button
              title="删除文件夹（不删文献）"
              onClick={async (e) => {
                e.stopPropagation();
                await ipc.deleteFolder(folder.id);
                if (filter.folder_id === folder.id) await setFilter({ folder_id: null });
                await refreshFoldersAndTags();
                await refreshPapers();
              }}
              className="p-0.5 rounded hover:bg-red-100 dark:hover:bg-red-900/40 text-red-500"
            >
              <Trash2 className="w-3 h-3" />
            </button>
          </div>
        </div>
        {isExpanded && children.map((child) => renderFolderNode(child, depth + 1))}
      </div>
    );
  };

  const renderTocNodes = (items: TocItem[], depth = 0) =>
    items.map((item, idx) => (
      <div key={`${depth}-${idx}-${item.title}`}>
        <button
          disabled={item.page === null}
          onClick={() => activePaperId && item.page && triggerJump(activePaperId, item.page)}
          style={{ paddingLeft: `${10 + depth * 12}px` }}
          className="w-full text-left py-1.5 pr-2 rounded-md text-xs text-slate-700 dark:text-slate-300 hover:bg-indigo-50 dark:hover:bg-indigo-950/40 hover:text-indigo-700 dark:hover:text-indigo-300 flex items-center justify-between gap-2 disabled:opacity-50"
        >
          <span className="truncate">{item.title}</span>
          {item.page && <span className="text-[10px] text-slate-400 shrink-0">P.{item.page}</span>}
        </button>
        {item.items?.length > 0 && renderTocNodes(item.items, depth + 1)}
      </div>
    ));

  const activeToc = activePaperId ? paperToc[activePaperId] ?? [] : [];
  const activeAnnotations = activePaperId ? annotationsByPaper[activePaperId] ?? [] : [];

  return (
    <aside className="h-full flex flex-col bg-white dark:bg-slate-900 border-r border-slate-200 dark:border-slate-800 select-none">
      {/* Left Sidebar Tab Switcher */}
      <div className="h-9 shrink-0 px-2 border-b border-slate-200 dark:border-slate-800 flex items-center gap-1">
        {(
          [
            { id: "library", label: "文献库", icon: BookMarked },
            { id: "toc", label: "目录", icon: ListTree },
            { id: "annotations", label: `批注${activeAnnotations.length ? `(${activeAnnotations.length})` : ""}`, icon: Highlighter },
          ] as const
        ).map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            onClick={() => setLeftTab(id)}
            className={`flex-1 h-7 rounded-md text-xs font-medium flex items-center justify-center gap-1 transition ${
              leftTab === id
                ? "bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300"
                : "text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
            }`}
          >
            <Icon className="w-3.5 h-3.5" />
            <span className="truncate">{label}</span>
          </button>
        ))}
      </div>

      {/* TAB 1: Library */}
      {leftTab === "library" && (
        <div className="flex-1 flex flex-col min-h-0">
          {/* Import buttons */}
          <div className="p-2 border-b border-slate-100 dark:border-slate-800 flex gap-1.5">
            <button
              onClick={handleImportFiles}
              className="flex-1 h-8 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium flex items-center justify-center gap-1.5 transition"
            >
              <FileUp className="w-3.5 h-3.5" />
              <span>导入 PDF</span>
            </button>
            <button
              onClick={handleImportFolder}
              title="批量导入整个文件夹的 PDF"
              className="h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300 text-xs flex items-center gap-1"
            >
              <FolderPlus className="w-3.5 h-3.5" />
            </button>
          </div>

          {/* Folders & Tags collapsible filter area */}
          <div className="max-h-56 overflow-y-auto px-2 py-2 border-b border-slate-200 dark:border-slate-800 space-y-2">
            {/* Quick system filters */}
            <div className="space-y-0.5">
              <button
                onClick={() => setFilter({ folder_id: null, pinned_only: false, read_status: null })}
                className={`w-full flex items-center justify-between px-2 py-1 rounded-md text-xs ${
                  !filter.folder_id && !filter.pinned_only && !filter.read_status
                    ? "bg-indigo-100/80 dark:bg-indigo-900/40 text-indigo-800 dark:text-indigo-200 font-medium"
                    : "text-slate-700 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"
                }`}
              >
                <span className="flex items-center gap-1.5">
                  <Inbox className="w-3.5 h-3.5 text-slate-500" />
                  全部文献
                </span>
                <span className="text-[10px] text-slate-400">{papers.length}</span>
              </button>
              <button
                onClick={() => setFilter({ pinned_only: !filter.pinned_only })}
                className={`w-full flex items-center justify-between px-2 py-1 rounded-md text-xs ${
                  filter.pinned_only
                    ? "bg-amber-100/80 dark:bg-amber-900/40 text-amber-800 dark:text-amber-200 font-medium"
                    : "text-slate-700 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"
                }`}
              >
                <span className="flex items-center gap-1.5">
                  <Pin className="w-3.5 h-3.5 text-amber-500" />
                  置顶文献
                </span>
              </button>
            </div>

            {/* Folder tree */}
            <div>
              <div className="flex items-center justify-between px-1 mb-1">
                <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-400">
                  文件夹
                </span>
                <button
                  onClick={() => {
                    setCreatingFolderParent(null);
                    setNewFolderName("");
                  }}
                  title="新建根文件夹"
                  className="p-0.5 rounded hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
                >
                  <Plus className="w-3.5 h-3.5" />
                </button>
              </div>
              {creatingFolderParent !== undefined && (
                <div className="flex gap-1 mb-1.5 px-1">
                  <input
                    autoFocus
                    value={newFolderName}
                    onChange={(e) => setNewFolderName(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") handleCreateFolder();
                      if (e.key === "Escape") setCreatingFolderParent(undefined);
                    }}
                    placeholder="输入文件夹名..."
                    className="flex-1 h-6 px-2 text-xs rounded border border-indigo-400 bg-white dark:bg-slate-800 focus:outline-none"
                  />
                  <button
                    onClick={handleCreateFolder}
                    className="px-2 h-6 rounded bg-indigo-600 text-white text-[11px]"
                  >
                    确定
                  </button>
                </div>
              )}
              <div className="space-y-0.5">
                {(folderChildrenMap.get(null) ?? []).map((f) => renderFolderNode(f, 0))}
              </div>
            </div>

            {/* Tags */}
            <div>
              <div className="flex items-center justify-between px-1 mb-1">
                <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-400">
                  标签
                </span>
                <button
                  onClick={() => {
                    setAddingTag(true);
                    setNewTagName("");
                  }}
                  className="p-0.5 rounded hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
                >
                  <Plus className="w-3.5 h-3.5" />
                </button>
              </div>
              {addingTag && (
                <div className="flex gap-1 mb-1.5 px-1">
                  <input
                    autoFocus
                    value={newTagName}
                    onChange={(e) => setNewTagName(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") handleCreateTag();
                      if (e.key === "Escape") setAddingTag(false);
                    }}
                    placeholder="新标签名..."
                    className="flex-1 h-6 px-2 text-xs rounded border border-indigo-400 bg-white dark:bg-slate-800 focus:outline-none"
                  />
                  <button
                    onClick={handleCreateTag}
                    className="px-2 h-6 rounded bg-indigo-600 text-white text-[11px]"
                  >
                    添加
                  </button>
                </div>
              )}
              <div className="flex flex-wrap gap-1 px-1">
                {tags.map((t) => {
                  const active = filter.tag_id === t.id;
                  return (
                    <span
                      key={t.id}
                      onClick={() => setFilter({ tag_id: active ? null : t.id })}
                      className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] cursor-pointer transition ${
                        active
                          ? "bg-indigo-600 text-white"
                          : "bg-slate-100 dark:bg-slate-800 text-slate-600 dark:text-slate-300 hover:bg-slate-200 dark:hover:bg-slate-700"
                      }`}
                    >
                      <TagIcon className="w-2.5 h-2.5" />
                      {t.name}
                    </span>
                  );
                })}
              </div>
            </div>

            {/* Read status pills */}
            <div className="flex gap-1 px-1 pt-0.5">
              {(
                [
                  { id: null, label: "全部" },
                  { id: "unread", label: "未读" },
                  { id: "reading", label: "在读" },
                  { id: "done", label: "已读" },
                ] as const
              ).map((st) => (
                <button
                  key={String(st.id)}
                  onClick={() => setFilter({ read_status: st.id })}
                  className={`flex-1 py-0.5 rounded text-[11px] transition ${
                    (filter.read_status ?? null) === st.id
                      ? "bg-slate-800 dark:bg-slate-200 text-white dark:text-slate-900 font-medium"
                      : "bg-slate-100 dark:bg-slate-800 text-slate-500 hover:text-slate-700"
                  }`}
                >
                  {st.label}
                </button>
              ))}
            </div>
          </div>

          {/* Paper List */}
          <div className="flex-1 overflow-y-auto p-2 space-y-1.5">
            {papers.length === 0 ? (
              <div className="h-44 flex flex-col items-center justify-center text-center px-4 text-slate-400 text-xs gap-2 border-2 border-dashed border-slate-200 dark:border-slate-800 rounded-xl">
                <FileUp className="w-7 h-7 text-indigo-500/70" />
                <div>将英文 PDF 直接拖入窗口</div>
                <div className="text-[11px]">自动去重、提取元数据与图表</div>
              </div>
            ) : (
              papers.map((paper) => {
                const isActive = activePaperId === paper.id;
                const authors = parseAuthors(paper.authors);
                const task = activeTransTasks[paper.id];
                const isIngesting = Boolean(ingestingPaperIds[paper.id]);

                return (
                  <div
                    key={paper.id}
                    onClick={() => openPaperInTab(paper.id)}
                    className={`relative group rounded-lg p-2.5 border cursor-pointer transition ${
                      isActive
                        ? "border-indigo-400 dark:border-indigo-600 bg-indigo-50/70 dark:bg-indigo-950/30 shadow-xs"
                        : "border-slate-200/80 dark:border-slate-800 hover:border-slate-300 dark:hover:border-slate-700 bg-white dark:bg-slate-900"
                    }`}
                  >
                    <div className="flex items-start justify-between gap-1.5">
                      <div className="text-xs font-medium text-slate-800 dark:text-slate-100 line-clamp-2 leading-snug">
                        {paper.is_pinned && (
                          <Pin className="w-3 h-3 text-amber-500 inline mr-1 -mt-0.5 fill-amber-500" />
                        )}
                        {paper.title}
                      </div>
                      <button
                        onClick={(e) => {
                          e.stopPropagation();
                          setOpenMenuPaperId(openMenuPaperId === paper.id ? null : paper.id);
                        }}
                        className="p-0.5 rounded hover:bg-slate-200/70 dark:hover:bg-slate-700 text-slate-400 shrink-0"
                      >
                        <MoreHorizontal className="w-3.5 h-3.5" />
                      </button>
                    </div>

                    <div className="mt-1 text-[11px] text-slate-500 dark:text-slate-400 truncate">
                      {authors.slice(0, 2).join(", ")}
                      {authors.length > 2 ? " et al." : ""}
                      {paper.year ? ` · ${paper.year}` : ""}
                      {paper.journal ? ` · ${paper.journal}` : ""}
                    </div>

                    <div className="mt-1.5 flex items-center flex-wrap gap-1">
                      {isIngesting && (
                        <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-blue-50 dark:bg-blue-950 text-blue-600 dark:text-blue-300 text-[10px]">
                          <Loader2 className="w-2.5 h-2.5 animate-spin" /> 解析中
                        </span>
                      )}
                      {task ? (
                        <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-indigo-100 dark:bg-indigo-900/50 text-indigo-700 dark:text-indigo-300 text-[10px]">
                          <Loader2 className="w-2.5 h-2.5 animate-spin" /> 翻译 {task.percent}%
                        </span>
                      ) : paper.trans_status === "done" ? (
                        <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-indigo-100 dark:bg-indigo-900/40 text-indigo-700 dark:text-indigo-300 text-[10px]">
                          <CheckCircle2 className="w-2.5 h-2.5" /> 已译
                        </span>
                      ) : null}

                      {paper.page_count > 0 && (
                        <span className="px-1.5 py-0.5 rounded bg-slate-100 dark:bg-slate-800 text-slate-500 text-[10px]">
                          {paper.last_page}/{paper.page_count}页
                        </span>
                      )}

                      {paper.tag_ids.map((tid) => {
                        const tag = tags.find((x) => x.id === tid);
                        if (!tag) return null;
                        return (
                          <span
                            key={tid}
                            className="px-1.5 py-0.5 rounded bg-slate-100 dark:bg-slate-800 text-slate-600 dark:text-slate-400 text-[10px]"
                          >
                            #{tag.name}
                          </span>
                        );
                      })}
                    </div>

                    {/* Context Action Popover */}
                    {openMenuPaperId === paper.id && (
                      <div
                        onClick={(e) => e.stopPropagation()}
                        className="absolute right-2 top-8 w-40 rounded-lg bg-white dark:bg-slate-800 border border-slate-200 dark:border-slate-700 shadow-lg py-1 z-40 text-xs"
                      >
                        <button
                          onClick={() => {
                            setOpenMenuPaperId(null);
                            setMetadataModalPaperId(paper.id);
                          }}
                          className="w-full px-3 py-1.5 text-left hover:bg-slate-100 dark:hover:bg-slate-700 flex items-center gap-2"
                        >
                          <Edit3 className="w-3.5 h-3.5" /> 编辑元数据/标签
                        </button>
                        <button
                          onClick={async () => {
                            setOpenMenuPaperId(null);
                            await ipc.updatePaperReadingState({
                              id: paper.id,
                              isPinned: !paper.is_pinned,
                            });
                            await refreshPapers();
                          }}
                          className="w-full px-3 py-1.5 text-left hover:bg-slate-100 dark:hover:bg-slate-700 flex items-center gap-2"
                        >
                          <Pin className="w-3.5 h-3.5" /> {paper.is_pinned ? "取消置顶" : "置顶文献"}
                        </button>
                        <button
                          onClick={async () => {
                            setOpenMenuPaperId(null);
                            const nextStatus =
                              paper.read_status === "done" ? "reading" : "done";
                            await ipc.updatePaperReadingState({
                              id: paper.id,
                              readStatus: nextStatus,
                            });
                            await refreshPapers();
                          }}
                          className="w-full px-3 py-1.5 text-left hover:bg-slate-100 dark:hover:bg-slate-700 flex items-center gap-2"
                        >
                          <CheckCircle2 className="w-3.5 h-3.5" />{" "}
                          {paper.read_status === "done" ? "标为在读" : "标为已读"}
                        </button>
                        {paper.trans_status === "done" && (
                          <button
                            onClick={() => handleExportTranslated(paper)}
                            className="w-full px-3 py-1.5 text-left hover:bg-slate-100 dark:hover:bg-slate-700 flex items-center gap-2"
                          >
                            <Download className="w-3.5 h-3.5" /> 导出译文 PDF
                          </button>
                        )}
                        <div className="my-1 border-t border-slate-100 dark:border-slate-700" />
                        <button
                          onClick={() => {
                            setOpenMenuPaperId(null);
                            deletePaperById(paper.id);
                          }}
                          className="w-full px-3 py-1.5 text-left hover:bg-red-50 dark:hover:bg-red-950/50 text-red-600 flex items-center gap-2"
                        >
                          <Trash2 className="w-3.5 h-3.5" /> 删除文献
                        </button>
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </div>
        </div>
      )}

      {/* TAB 2: PDF Outline / TOC */}
      {leftTab === "toc" && (
        <div className="flex-1 overflow-y-auto p-2">
          {!activePaperId ? (
            <div className="text-xs text-slate-400 text-center py-10">请先打开一篇文献</div>
          ) : activeToc.length === 0 ? (
            <div className="text-xs text-slate-400 text-center py-10">
              该 PDF 未包含内嵌书签目录
            </div>
          ) : (
            <div className="space-y-0.5">{renderTocNodes(activeToc)}</div>
          )}
        </div>
      )}

      {/* TAB 3: Annotations List */}
      {leftTab === "annotations" && (
        <div className="flex-1 overflow-y-auto p-2 space-y-2">
          {!activePaperId ? (
            <div className="text-xs text-slate-400 text-center py-10">请先打开一篇文献</div>
          ) : activeAnnotations.length === 0 ? (
            <div className="text-xs text-slate-400 text-center py-10">
              暂无批注。在正文中划选文字即可创建高亮或批注
            </div>
          ) : (
            activeAnnotations.map((a) => (
              <div
                key={a.id}
                onClick={() => triggerJump(a.paper_id, a.page, a.id)}
                className="p-2.5 rounded-lg border border-slate-200 dark:border-slate-800 hover:border-indigo-400 cursor-pointer bg-white dark:bg-slate-900 space-y-1 text-xs"
              >
                <div className="flex items-center justify-between text-[11px] text-slate-400">
                  <span className="flex items-center gap-1.5">
                    <span
                      className="w-2.5 h-2.5 rounded-full inline-block border border-black/10"
                      style={{ backgroundColor: a.color }}
                    />
                    P.{a.page} · {a.type === "area" ? "区域批注" : a.type === "underline" ? "下划线" : "高亮"}
                  </span>
                  <button
                    onClick={async (e) => {
                      e.stopPropagation();
                      await ipc.deleteAnnotation(a.id);
                      await useAppStore.getState().refreshAnnotations(a.paper_id);
                    }}
                    className="text-slate-400 hover:text-red-500"
                  >
                    <Trash2 className="w-3 h-3" />
                  </button>
                </div>
                {a.quote && (
                  <div className="text-slate-700 dark:text-slate-300 line-clamp-3 border-l-2 border-indigo-400 pl-2">
                    {a.quote}
                  </div>
                )}
                {a.comment && (
                  <div className="text-slate-600 dark:text-slate-400 bg-slate-50 dark:bg-slate-800/70 rounded px-2 py-1">
                    {a.comment}
                  </div>
                )}
              </div>
            ))
          )}
        </div>
      )}
    </aside>
  );
};
