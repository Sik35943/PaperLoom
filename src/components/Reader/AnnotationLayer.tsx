import React, { useState } from "react";
import { BookmarkPlus, MessageSquare, Trash2, X } from "lucide-react";
import * as ipc from "../../services/ipc";
import { useAppStore } from "../../store/useAppStore";
import type { Annotation, AnnotationRect } from "../../types";

const COLORS = ["#FFE066", "#86EFAC", "#93C5FD", "#FCA5A5", "#DDD6FE"];

interface Props {
  paperId: number;
  page: number;
  side: "original" | "translated";
  annotations: Annotation[];
  flashingAnnoId: number | null;
}

export const AnnotationLayer: React.FC<Props> = ({
  paperId,
  page,
  side,
  annotations,
  flashingAnnoId,
}) => {
  const { refreshAnnotations, appendSnippetToNote, pushToast } = useAppStore();
  const [editing, setEditing] = useState<Annotation | null>(null);
  const [commentDraft, setCommentDraft] = useState("");

  const pageAnnos = annotations.filter((a) => a.page === page && a.side === side);
  if (pageAnnos.length === 0) return null;

  const openEditor = (anno: Annotation) => {
    setEditing(anno);
    setCommentDraft(anno.comment || "");
  };

  const handleSaveComment = async () => {
    if (!editing) return;
    await ipc.updateAnnotation(editing.id, editing.color, commentDraft);
    await refreshAnnotations(paperId);
    setEditing(null);
    pushToast("success", "批注已保存");
  };

  const handleChangeColor = async (anno: Annotation, color: string) => {
    await ipc.updateAnnotation(anno.id, color, undefined);
    setEditing({ ...anno, color });
    await refreshAnnotations(paperId);
  };

  const handleDelete = async (id: number) => {
    await ipc.deleteAnnotation(id);
    setEditing(null);
    await refreshAnnotations(paperId);
  };

  return (
    <div className="absolute inset-0 pointer-events-none z-20">
      {pageAnnos.map((anno) => {
        let rects: AnnotationRect[] = [];
        try {
          rects = JSON.parse(anno.rects);
        } catch {
          rects = [];
        }
        const isFlashing = flashingAnnoId === anno.id;

        return (
          <React.Fragment key={anno.id}>
            {rects.map((r, idx) => {
              const style: React.CSSProperties = {
                left: `${r.x * 100}%`,
                top: `${r.y * 100}%`,
                width: `${r.w * 100}%`,
                height: `${r.h * 100}%`,
              };

              if (anno.type === "underline") {
                return (
                  <div
                    key={idx}
                    onClick={(e) => {
                      e.stopPropagation();
                      openEditor(anno);
                    }}
                    style={{
                      ...style,
                      borderBottom: `2.5px solid ${anno.color}`,
                    }}
                    title={anno.comment || anno.quote}
                    className={`absolute pointer-events-auto cursor-pointer hover:bg-black/5 transition ${
                      isFlashing ? "pl-anno-flash rounded-xs" : ""
                    }`}
                  />
                );
              }

              if (anno.type === "area") {
                return (
                  <div
                    key={idx}
                    onClick={(e) => {
                      e.stopPropagation();
                      openEditor(anno);
                    }}
                    style={{
                      ...style,
                      border: `2px dashed ${anno.color}`,
                      backgroundColor: `${anno.color}22`,
                    }}
                    title={anno.comment || "区域截图批注（点击编辑）"}
                    className={`absolute pointer-events-auto cursor-pointer rounded-xs transition ${
                      isFlashing ? "pl-anno-flash" : ""
                    }`}
                  />
                );
              }

              // highlight
              return (
                <div
                  key={idx}
                  onClick={(e) => {
                    e.stopPropagation();
                    openEditor(anno);
                  }}
                  style={{
                    ...style,
                    backgroundColor: anno.color,
                    opacity: 0.36,
                    mixBlendMode: "multiply",
                  }}
                  title={anno.comment || anno.quote}
                  className={`absolute pointer-events-auto cursor-pointer rounded-[2px] hover:opacity-55 transition ${
                    isFlashing ? "pl-anno-flash" : ""
                  }`}
                />
              );
            })}
          </React.Fragment>
        );
      })}

      {/* Floating Annotation Editor Popover */}
      {editing && (
        <div
          onClick={(e) => e.stopPropagation()}
          className="fixed bottom-6 left-1/2 -translate-x-1/2 w-96 rounded-xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-2xl p-3.5 pointer-events-auto z-50 space-y-2.5 text-xs"
        >
          <div className="flex items-center justify-between">
            <span className="font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
              <MessageSquare className="w-3.5 h-3.5 text-indigo-600" />
              第 {editing.page} 页批注
            </span>
            <div className="flex items-center gap-1.5">
              {COLORS.map((c) => (
                <button
                  key={c}
                  onClick={() => handleChangeColor(editing, c)}
                  style={{ backgroundColor: c }}
                  className={`w-4 h-4 rounded-full border ${
                    editing.color === c ? "border-slate-900 scale-110" : "border-black/15"
                  }`}
                />
              ))}
              <button
                onClick={() => setEditing(null)}
                className="p-0.5 rounded hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-400"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>

          {editing.quote && (
            <div className="max-h-20 overflow-y-auto text-[11px] text-slate-600 dark:text-slate-300 bg-slate-50 dark:bg-slate-800/80 border-l-2 border-indigo-500 pl-2 py-1 rounded-r">
              {editing.quote}
            </div>
          )}

          <textarea
            rows={3}
            value={commentDraft}
            onChange={(e) => setCommentDraft(e.target.value)}
            placeholder="写下你的批注想法..."
            className="w-full p-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-800 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500/40"
          />

          <div className="flex items-center justify-between pt-1">
            <div className="flex items-center gap-1.5">
              <button
                onClick={() =>
                  appendSnippetToNote(paperId, {
                    label: `P.${editing.page} 批注`,
                    text: editing.comment
                      ? `${editing.quote ? `“${editing.quote}” — ` : ""}${editing.comment}`
                      : editing.quote || "区域批注",
                    page: editing.page,
                    annoId: editing.id,
                  })
                }
                className="h-7 px-2.5 rounded-md bg-indigo-50 dark:bg-indigo-950 text-indigo-700 dark:text-indigo-300 border border-indigo-200 dark:border-indigo-800 flex items-center gap-1 hover:bg-indigo-100"
              >
                <BookmarkPlus className="w-3.5 h-3.5" /> 摘录到笔记
              </button>
              <button
                onClick={() => handleDelete(editing.id)}
                className="h-7 px-2 rounded-md hover:bg-red-50 dark:hover:bg-red-950/40 text-red-600 flex items-center gap-1"
              >
                <Trash2 className="w-3.5 h-3.5" /> 删除
              </button>
            </div>
            <button
              onClick={handleSaveComment}
              className="h-7 px-3 rounded-md bg-indigo-600 hover:bg-indigo-700 text-white font-medium"
            >
              保存
            </button>
          </div>
        </div>
      )}
    </div>
  );
};
