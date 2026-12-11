import React, { useEffect, useRef, useState } from "react";
import {
  BookOpen,
  BookText,
  Camera,
  ChevronDown,
  Columns2,
  FileText,
  Languages,
  Link2,
  Link2Off,
  Moon,
  PanelLeft,
  PanelRight,
  Rows2,
  Search,
  Settings,
  Sliders,
  Sparkles,
  Square,
  Sun,
  X,
} from "lucide-react";
import { useAppStore } from "../../store/useAppStore";

export const TopToolbar: React.FC = () => {
  const {
    filter,
    setFilter,
    viewMode,
    setViewMode,
    dualLayout,
    toggleDualLayout,
    syncScrollLocked,
    toggleSyncScroll,
    appendTranslateMode,
    toggleAppendTranslateMode,
    appendBuffer,
    screenshotMode,
    setScreenshotMode,
    activePaperId,
    activeTransTasks,
    startTranslation,
    cancelTranslation,
    leftCollapsed,
    rightCollapsed,
    toggleLeftCollapsed,
    toggleRightCollapsed,
    settings,
    updateSettingsBatch,
    setSettingsModal,
    sidecarStatus,
  } = useAppStore();

  const [searchInput, setSearchInput] = useState(filter.query ?? "");
  const [showTransMenu, setShowTransMenu] = useState(false);
  const [customPages, setCustomPages] = useState("");
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      if ((filter.query ?? "") !== searchInput) {
        setFilter({ query: searchInput });
      }
    }, 240);
    return () => window.clearTimeout(timer);
  }, [searchInput]);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setShowTransMenu(false);
      }
    };
    document.addEventListener("mousedown", onDocClick);
    return () => document.removeEventListener("mousedown", onDocClick);
  }, []);

  const currentTask = activePaperId ? activeTransTasks[activePaperId] : undefined;
  const isDark = settings.theme === "dark";

  const toggleTheme = () => {
    updateSettingsBatch({ theme: isDark ? "light" : "dark" });
  };

  return (
    <header className="h-12 shrink-0 border-b border-slate-200 dark:border-slate-800 bg-white dark:bg-slate-900 px-3 flex items-center justify-between gap-2 select-none z-30">
      {/* Left: Brand + Sidebar toggle + Global FTS5 Search */}
      <div className="flex items-center gap-2 min-w-0">
        <button
          onClick={toggleLeftCollapsed}
          title={leftCollapsed ? "展开左侧栏" : "折叠左侧栏"}
          className="p-1.5 rounded-md hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300"
        >
          <PanelLeft className="w-4 h-4" />
        </button>

        <div className="flex items-center gap-1.5 pr-1">
          <div className="w-6 h-6 rounded-md bg-gradient-to-br from-violet-600 to-violet-600 flex items-center justify-center text-white font-bold text-[11px] shadow-sm tracking-tight">
            PL
          </div>
          <span className="font-semibold text-sm tracking-tight text-slate-800 dark:text-slate-100 hidden xl:inline">
            PaperLoom
          </span>
        </div>

        <div className="relative w-52 lg:w-64">
          <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            type="text"
            value={searchInput}
            onChange={(e) => setSearchInput(e.target.value)}
            placeholder="全文检索标题/作者/正文/笔记..."
            className="w-full h-8 pl-8 pr-7 text-xs rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800/80 text-slate-800 dark:text-slate-100 placeholder:text-slate-400 focus:outline-none focus:ring-2 focus:ring-indigo-500/40 focus:border-indigo-500"
          />
          {searchInput && (
            <button
              onClick={() => setSearchInput("")}
              className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-600"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
      </div>

      {/* Center: View Mode + Sync Lock + Append Translate + Screenshot OCR + Full Translate */}
      <div className="flex items-center gap-1.5">
        <div className="flex items-center bg-slate-100 dark:bg-slate-800 p-0.5 rounded-lg border border-slate-200/70 dark:border-slate-700">
          {(
            [
              { id: "original", label: "仅原文", icon: FileText },
              { id: "dual", label: "双屏对照", icon: Columns2 },
              { id: "translated", label: "仅译文", icon: BookOpen },
            ] as const
          ).map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              onClick={() => setViewMode(id)}
              className={`px-2.5 py-1 rounded-md text-xs font-medium flex items-center gap-1 transition ${
                viewMode === id
                  ? "bg-white dark:bg-slate-700 text-indigo-700 dark:text-indigo-300 shadow-xs"
                  : "text-slate-600 dark:text-slate-400 hover:text-slate-900 dark:hover:text-slate-200"
              }`}
            >
              <Icon className="w-3.5 h-3.5" />
              <span className="hidden md:inline">{label}</span>
            </button>
          ))}
        </div>

        {viewMode === "dual" && (
          <>
            <button
              onClick={toggleSyncScroll}
              title={
                syncScrollLocked
                  ? "双屏关联同步滚动已开启（滑一侧另一侧同步滑，点击可解锁独立滚动）"
                  : "双屏自由滚动（点击重新关联同步）"
              }
              className={`h-8 px-2 rounded-lg text-xs font-medium border flex items-center gap-1 transition ${
                syncScrollLocked
                  ? "border-indigo-200 dark:border-indigo-800 bg-indigo-50 dark:bg-indigo-950/50 text-indigo-700 dark:text-indigo-300"
                  : "border-slate-200 dark:border-slate-700 text-slate-600 dark:text-slate-400 hover:bg-slate-100 dark:hover:bg-slate-800"
              }`}
            >
              {syncScrollLocked ? <Link2 className="w-3.5 h-3.5" /> : <Link2Off className="w-3.5 h-3.5" />}
              <span className="hidden xl:inline">{syncScrollLocked ? "双屏关联" : "已解锁"}</span>
            </button>
            <button
              onClick={toggleDualLayout}
              title={dualLayout === "horizontal" ? "切换为上下对照视图" : "切换为左右对照视图"}
              className={`h-8 px-2 rounded-lg text-xs font-medium border flex items-center gap-1 transition ${
                dualLayout === "vertical"
                  ? "border-indigo-200 dark:border-indigo-800 bg-indigo-50 dark:bg-indigo-950/50 text-indigo-700 dark:text-indigo-300"
                  : "border-slate-200 dark:border-slate-700 text-slate-600 dark:text-slate-400 hover:bg-slate-100 dark:hover:bg-slate-800"
              }`}
            >
              <Rows2 className="w-3.5 h-3.5" />
              <span className="hidden xl:inline">{dualLayout === "vertical" ? "左右视图" : "上下视图"}</span>
            </button>
          </>
        )}

        <button
          onClick={toggleAppendTranslateMode}
          title="连翻累加模式 (Alt+C)：跨页/跨栏分段划选自动拼接翻译"
          className={`h-8 px-2.5 rounded-lg text-xs font-medium border flex items-center gap-1 transition ${
            appendTranslateMode
              ? "border-amber-300 bg-amber-50 dark:bg-amber-950/60 dark:border-amber-700 text-amber-800 dark:text-amber-300"
              : "border-slate-200 dark:border-slate-700 text-slate-600 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"
          }`}
        >
          <Sparkles className="w-3.5 h-3.5" />
          <span>连翻</span>
          {appendBuffer.length > 0 && (
            <span className="px-1.5 py-0.2 rounded-full bg-amber-500 text-white text-[10px]">
              {appendBuffer.length}
            </span>
          )}
        </button>

        <button
          onClick={() => setScreenshotMode(screenshotMode === "ocr" ? null : "ocr")}
          disabled={!activePaperId}
          title="框选截图识别公式/图表/扫描件 (Alt+S)"
          className={`h-8 px-2.5 rounded-lg text-xs font-medium border flex items-center gap-1 transition disabled:opacity-40 ${
            screenshotMode === "ocr"
              ? "border-indigo-500 bg-indigo-600 text-white"
              : "border-slate-200 dark:border-slate-700 text-slate-600 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"
          }`}
        >
          <Camera className="w-3.5 h-3.5" />
          <span className="hidden lg:inline">截图识图</span>
        </button>

        {/* Full-text Layout-Preserving Translate Control */}
        <div className="relative" ref={menuRef}>
          {currentTask ? (
            <div
              title={`${currentTask.stage} (${currentTask.percent}%)`}
              className="h-8 px-2.5 rounded-lg bg-indigo-50 dark:bg-indigo-950/60 border border-indigo-200 dark:border-indigo-800 flex items-center gap-2 text-xs"
            >
              <div className="w-16 h-1.5 bg-indigo-200 dark:bg-indigo-900 rounded-full overflow-hidden shrink-0">
                <div
                  className="h-full bg-indigo-600 transition-all duration-300"
                  style={{ width: `${Math.max(4, currentTask.percent)}%` }}
                />
              </div>
              <span className="text-indigo-800 dark:text-indigo-200 font-medium whitespace-nowrap max-w-[140px] truncate">
                {currentTask.stage} {currentTask.percent}%
              </span>
              <button
                onClick={() => activePaperId && cancelTranslation(activePaperId)}
                title="取消翻译任务"
                className="p-0.5 rounded hover:bg-red-100 dark:hover:bg-red-900/40 text-red-600 shrink-0"
              >
                <Square className="w-3 h-3 fill-current" />
              </button>
            </div>
          ) : (
            <div className="flex items-center">
              <button
                disabled={!activePaperId}
                onClick={() =>
                  activePaperId && startTranslation(activePaperId, { engine: "fast_free", pipeline: "fast" })
                }
                title="极速原位排版翻译（数秒出整篇，自动建立双屏段落对照联动）"
                className="h-8 pl-2.5 pr-2 rounded-l-lg bg-indigo-600 hover:bg-indigo-700 disabled:opacity-40 text-white text-xs font-medium flex items-center gap-1.5 transition"
              >
                <Languages className="w-3.5 h-3.5" />
                <span>极速全文翻译</span>
              </button>
              <button
                disabled={!activePaperId}
                onClick={() => setShowTransMenu((v) => !v)}
                className="h-8 px-1.5 rounded-r-lg bg-indigo-600 hover:bg-indigo-700 disabled:opacity-40 text-white border-l border-indigo-500/60 transition"
                title="切换翻译引擎（极速免费 / AI 批量精翻 / BabelDOC 深度精排 / 指定页码）"
              >
                <ChevronDown className="w-3.5 h-3.5" />
              </button>
            </div>
          )}

          {showTransMenu && activePaperId && (
            <div className="absolute right-0 mt-1.5 w-76 rounded-xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-xl p-3 z-50 space-y-2 text-xs">
              <div className="font-semibold text-slate-700 dark:text-slate-200">选择原位排版翻译引擎</div>
              <button
                onClick={() => {
                  setShowTransMenu(false);
                  startTranslation(activePaperId, {
                    engine: "fast_free",
                    pipeline: "fast",
                    pages: customPages.trim() || undefined,
                  });
                }}
                className="w-full text-left px-2.5 py-2 rounded-lg bg-indigo-50 dark:bg-indigo-950/60 hover:bg-indigo-100 dark:hover:bg-indigo-900/60 border border-indigo-200 dark:border-indigo-800 text-indigo-800 dark:text-indigo-200"
              >
                <div className="font-semibold">⚡ 极速免费原位翻译（约 3~10 秒整篇）</div>
                <div className="text-[10px] opacity-80">不耗 Token，保公式图表，支持双屏段落精准联动高亮</div>
              </button>
              <button
                onClick={() => {
                  setShowTransMenu(false);
                  startTranslation(activePaperId, {
                    engine: "ai",
                    pipeline: "fast",
                    pages: customPages.trim() || undefined,
                  });
                }}
                className="w-full text-left px-2.5 py-2 rounded-lg bg-violet-50/70 dark:bg-violet-950/40 hover:bg-violet-100/70 border border-violet-200 dark:border-violet-800 text-violet-800 dark:text-violet-200"
              >
                <div className="font-semibold">✨ AI 批量原位精翻（带自定义术语表）</div>
                <div className="text-[10px] opacity-80">每页打包批量调用你配置的 AI 模型，快且译文地道</div>
              </button>
              <button
                onClick={() => {
                  setShowTransMenu(false);
                  startTranslation(activePaperId, {
                    engine: "fast_free",
                    pipeline: "babeldoc",
                    pages: customPages.trim() || undefined,
                  });
                }}
                className="w-full text-left px-2.5 py-1.5 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-700 dark:text-slate-200"
              >
                <div className="font-medium">🎯 BabelDOC 深度行内公式精排（较慢，约 1~2 分钟）</div>
                <div className="text-[10px] text-slate-400">适合满页复杂行内公式或扫描件 PDF</div>
              </button>
              <div className="space-y-1 pt-1 border-t border-slate-100 dark:border-slate-800">
                <label className="text-[11px] text-slate-500">可选：仅翻译指定页码（如 1-5 或 2,6）</label>
                <input
                  value={customPages}
                  onChange={(e) => setCustomPages(e.target.value)}
                  placeholder="留空则默认翻译正文全篇"
                  className="w-full h-7 px-2 rounded border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-xs"
                />
              </div>
              <button
                onClick={() => {
                  setShowTransMenu(false);
                  startTranslation(activePaperId, {
                    engine: "fast_free",
                    pipeline: "fast",
                    ignoreCache: true,
                    pages: customPages.trim() || undefined,
                  });
                }}
                className="w-full text-left px-2 py-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 text-[11px] text-slate-500"
              >
                忽略本地缓存，重新极速翻译
              </button>
            </div>
          )}
        </div>
      </div>

      {/* Right: Engine status + Settings + Theme + Right Panel toggle */}
      <div className="flex items-center gap-1">
        <button
          onClick={() => setSettingsModal("general")}
          title={
            sidecarStatus.checking
              ? "正在检查本地 PDF 翻译引擎..."
              : sidecarStatus.ready
                ? "本地引擎与离线模型就绪（点击查看详情）"
                : `本地引擎异常: ${sidecarStatus.error || "未知"}`
          }
          className="h-8 px-2 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1.5 text-xs text-slate-600 dark:text-slate-300"
        >
          <span
            className={`w-2 h-2 rounded-full ${
              sidecarStatus.checking
                ? "bg-amber-400 animate-pulse"
                : sidecarStatus.ready
                  ? "bg-teal-500"
                  : "bg-red-500"
            }`}
          />
          <span className="hidden 2xl:inline">
            {sidecarStatus.checking ? "自检中" : sidecarStatus.ready ? "离线引擎就绪" : "引擎异常"}
          </span>
        </button>

        <button
          onClick={() => setSettingsModal("glossary")}
          title="术语表管理"
          className="h-8 px-2 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300 flex items-center gap-1 text-xs"
        >
          <BookText className="w-3.5 h-3.5" />
          <span className="hidden xl:inline">术语表</span>
        </button>

        <button
          onClick={() => setSettingsModal("providers")}
          title="AI 接口与模型场景分配"
          className="h-8 px-2 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300 flex items-center gap-1 text-xs"
        >
          <Sliders className="w-3.5 h-3.5" />
          <span className="hidden xl:inline">AI 接口</span>
        </button>

        <button
          onClick={() => setSettingsModal("general")}
          title="通用设置与本地备份"
          className="p-1.5 rounded-md hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300"
        >
          <Settings className="w-4 h-4" />
        </button>

        <button
          onClick={toggleTheme}
          title={isDark ? "切换浅色模式" : "切换深色模式"}
          className="p-1.5 rounded-md hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300"
        >
          {isDark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
        </button>

        <button
          onClick={toggleRightCollapsed}
          title={rightCollapsed ? "展开右侧辅助栏" : "折叠右侧辅助栏"}
          className="p-1.5 rounded-md hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-600 dark:text-slate-300"
        >
          <PanelRight className="w-4 h-4" />
        </button>
      </div>
    </header>
  );
};
