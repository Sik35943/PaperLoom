import React, { useEffect, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { AlertCircle, CheckCircle2, Info, X } from "lucide-react";
import { TopToolbar } from "./components/Layout/TopToolbar";
import { LibrarySidebar } from "./components/Library/LibrarySidebar";
import { MetadataModal } from "./components/Library/MetadataModal";
import { DualPdfViewer } from "./components/Reader/DualPdfViewer";
import { RightPanel } from "./components/RightPanel/RightPanel";
import { GeneralModal } from "./components/Settings/GeneralModal";
import { GlossaryModal } from "./components/Settings/GlossaryModal";
import { ProviderModal } from "./components/Settings/ProviderModal";
import { useAppStore } from "./store/useAppStore";

export const App: React.FC = () => {
  const {
    bootstrap,
    importPaths,
    leftCollapsed,
    rightCollapsed,
    toggleAppendTranslateMode,
    screenshotMode,
    setScreenshotMode,
    activePaperId,
    toasts,
    dismissToast,
  } = useAppStore();

  const [leftWidth, setLeftWidth] = useState(275);
  const [rightWidth, setRightWidth] = useState(370);
  const [isDragOver, setIsDragOver] = useState(false);
  const draggingRef = useRef<"left" | "right" | null>(null);

  useEffect(() => {
    bootstrap();
  }, [bootstrap]);

  // Native Tauri v2 OS drag-drop listener for PDF files & folders
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    try {
      getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === "over" || event.payload.type === "enter") {
            setIsDragOver(true);
          } else if (event.payload.type === "leave") {
            setIsDragOver(false);
          } else if (event.payload.type === "drop") {
            setIsDragOver(false);
            if (event.payload.paths?.length) {
              importPaths(event.payload.paths);
            }
          }
        })
        .then((fn) => {
          unlisten = fn;
        })
        .catch(() => {});
    } catch {
      // Browser preview fallback
    }
    return () => {
      unlisten?.();
    };
  }, [importPaths]);

  // Global Windows keyboard shortcuts: Alt+C (连翻), Alt+S (截图识图), Esc (退出框选)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && screenshotMode) {
        setScreenshotMode(null);
      } else if (e.altKey && (e.key === "c" || e.key === "C")) {
        e.preventDefault();
        toggleAppendTranslateMode();
      } else if (e.altKey && (e.key === "s" || e.key === "S")) {
        if (activePaperId) {
          e.preventDefault();
          setScreenshotMode(screenshotMode === "ocr" ? null : "ocr");
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [screenshotMode, setScreenshotMode, toggleAppendTranslateMode, activePaperId]);

  // Resizable panel splitters
  useEffect(() => {
    const onMouseMove = (e: MouseEvent) => {
      if (!draggingRef.current) return;
      if (draggingRef.current === "left") {
        setLeftWidth(Math.max(210, Math.min(460, e.clientX)));
      } else if (draggingRef.current === "right") {
        setRightWidth(Math.max(280, Math.min(620, window.innerWidth - e.clientX)));
      }
    };
    const onMouseUp = () => {
      draggingRef.current = null;
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };
    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };
  }, []);

  return (
    <div className="h-screen w-screen flex flex-col overflow-hidden bg-slate-50 dark:bg-slate-950 text-slate-900 dark:text-slate-100">
      <TopToolbar />

      <div className="flex-1 flex min-h-0 overflow-hidden relative">
        {/* Left Sidebar */}
        {!leftCollapsed && (
          <>
            <div style={{ width: `${leftWidth}px` }} className="shrink-0 h-full overflow-hidden">
              <LibrarySidebar />
            </div>
            <div
              onMouseDown={() => {
                draggingRef.current = "left";
                document.body.style.cursor = "col-resize";
                document.body.style.userSelect = "none";
              }}
              title="左右拖动调整左侧栏宽度"
              className="group w-1.5 shrink-0 cursor-col-resize hover:bg-indigo-500/40 active:bg-indigo-500/70 flex items-center justify-center transition"
            >
              <div className="w-0.5 h-8 rounded-full bg-slate-300 dark:bg-slate-700 group-hover:bg-indigo-600 transition" />
            </div>
          </>
        )}

        {/* Center Dual Bilingual Reader */}
        <div className="flex-1 min-w-0 h-full overflow-hidden">
          <DualPdfViewer />
        </div>

        {/* Right Multi-Tab Assistant Panel */}
        {!rightCollapsed && (
          <>
            <div
              onMouseDown={() => {
                draggingRef.current = "right";
                document.body.style.cursor = "col-resize";
                document.body.style.userSelect = "none";
              }}
              title="左右拖动调整右侧栏宽度"
              className="group w-1.5 shrink-0 cursor-col-resize hover:bg-indigo-500/40 active:bg-indigo-500/70 flex items-center justify-center transition"
            >
              <div className="w-0.5 h-8 rounded-full bg-slate-300 dark:bg-slate-700 group-hover:bg-indigo-600 transition" />
            </div>
            <div style={{ width: `${rightWidth}px` }} className="shrink-0 h-full overflow-hidden">
              <RightPanel />
            </div>
          </>
        )}

        {/* Drag-and-Drop Overlay */}
        {isDragOver && (
          <div className="absolute inset-0 z-50 bg-indigo-950/45 backdrop-blur-[2px] flex items-center justify-center pointer-events-none">
            <div className="px-10 py-7 rounded-2xl bg-white dark:bg-slate-900 border-2 border-dashed border-indigo-500 shadow-2xl text-center space-y-1.5">
              <div className="text-base font-bold text-indigo-700 dark:text-indigo-300">
                松开鼠标导入 PDF 文献或文件夹
              </div>
              <div className="text-xs text-slate-500">
                纯本地 SHA-256 自动去重，并提取元数据与图表
              </div>
            </div>
          </div>
        )}
      </div>

      {/* Modals */}
      <ProviderModal />
      <GlossaryModal />
      <GeneralModal />
      <MetadataModal />

      {/* Toast Stack */}
      <div className="fixed bottom-4 right-4 z-[60] flex flex-col gap-2 pointer-events-none">
        {toasts.map((t) => (
          <div
            key={t.id}
            className={`pointer-events-auto flex items-center gap-2 px-3.5 py-2.5 rounded-xl shadow-lg border text-xs max-w-sm ${
              t.type === "error"
                ? "bg-red-50 dark:bg-red-950 border-red-200 dark:border-red-800 text-red-700 dark:text-red-200"
                : t.type === "success"
                  ? "bg-indigo-50 dark:bg-indigo-950 border-indigo-200 dark:border-indigo-800 text-indigo-800 dark:text-indigo-200"
                  : "bg-white dark:bg-slate-800 border-slate-200 dark:border-slate-700 text-slate-700 dark:text-slate-200"
            }`}
          >
            {t.type === "error" ? (
              <AlertCircle className="w-4 h-4 shrink-0" />
            ) : t.type === "success" ? (
              <CheckCircle2 className="w-4 h-4 shrink-0" />
            ) : (
              <Info className="w-4 h-4 shrink-0" />
            )}
            <span className="flex-1 leading-snug">{t.message}</span>
            <button onClick={() => dismissToast(t.id)} className="opacity-60 hover:opacity-100">
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        ))}
      </div>
    </div>
  );
};

export default App;
