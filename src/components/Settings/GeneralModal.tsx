import React, { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  Archive,
  CheckCircle2,
  ExternalLink,
  FolderOpen,
  HardDrive,
  Loader2,
  RefreshCw,
  Settings,
  Trash2,
  X,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { useAppStore } from "../../store/useAppStore";

export const GeneralModal: React.FC = () => {
  const {
    settingsModal,
    setSettingsModal,
    appInfo,
    settings,
    updateSettingsBatch,
    sidecarStatus,
    checkSidecar,
    noteTemplates,
    refreshNoteTemplates,
    pushToast,
  } = useAppStore();

  const [concurrency, setConcurrency] = useState(settings.trans_concurrency || "3");
  const [skipRefs, setSkipRefs] = useState(settings.skip_references !== "false");
  const [ocrScanned, setOcrScanned] = useState(settings.ocr_scanned !== "false");
  const [backingUp, setBackingUp] = useState(false);
  const [logs, setLogs] = useState<string[] | null>(null);

  React.useEffect(() => {
    if (settingsModal === "general") {
      setConcurrency(settings.trans_concurrency || "3");
      setSkipRefs(settings.skip_references !== "false");
      setOcrScanned(settings.ocr_scanned !== "false");
      setLogs(null);
    }
  }, [settingsModal, settings]);

  if (settingsModal !== "general") return null;

  const handleSaveGeneral = async () => {
    await updateSettingsBatch({
      trans_concurrency: String(Math.max(1, Math.min(8, Number(concurrency) || 3))),
      skip_references: skipRefs ? "true" : "false",
      ocr_scanned: ocrScanned ? "true" : "false",
    });
    pushToast("success", "通用与翻译引擎设置已保存");
  };

  const handleChangeDataDir = async () => {
    const dir = await ipc.pickDirectoryDialog("选择新的本地文献数据目录");
    if (!dir) return;
    try {
      const res = await ipc.changeDataDir(dir);
      pushToast("success", `数据已迁移至 ${res.migrated_to}，重启客户端后生效`);
    } catch (err) {
      pushToast("error", `迁移数据目录失败: ${String(err)}`);
    }
  };

  const handleBackupZip = async () => {
    const dest = await ipc.pickSaveFileDialog(
      `PaperLoom_Backup_${new Date().toISOString().slice(0, 10)}.zip`,
      "ZIP 压缩包",
      ["zip"]
    );
    if (!dest) return;
    setBackingUp(true);
    try {
      const bytes = await ipc.backupLibraryZip(dest);
      pushToast("success", `全库备份完成（${(bytes / (1024 * 1024)).toFixed(2)} MB）`);
    } catch (err) {
      pushToast("error", `备份失败: ${String(err)}`);
    } finally {
      setBackingUp(false);
    }
  };

  const handleLoadLogs = async () => {
    const l = await ipc.sidecarRecentLogs();
    setLogs(l);
  };

  return (
    <div className="fixed inset-0 bg-black/50 backdrop-blur-[1px] z-50 flex items-center justify-center p-4">
      <div className="w-full max-w-2xl max-h-[85vh] rounded-2xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-2xl flex flex-col overflow-hidden text-xs">
        <div className="px-5 py-3.5 border-b border-slate-200 dark:border-slate-800 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Settings className="w-4 h-4 text-indigo-600" />
            <h2 className="font-semibold text-sm text-slate-800 dark:text-slate-100">
              通用设置、本地存储与离线引擎状态
            </h2>
          </div>
          <button
            onClick={() => setSettingsModal(null)}
            className="p-1 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex-1 overflow-y-auto p-5 space-y-5">
          {/* 1. Translation Engine Options */}
          <div className="space-y-3">
            <div className="font-semibold text-slate-700 dark:text-slate-200">
              1. 原位排版翻译偏好
            </div>
            <div className="p-3.5 rounded-xl border border-slate-200 dark:border-slate-800 space-y-3 bg-slate-50/60 dark:bg-slate-800/40">
              <div className="flex items-center justify-between">
                <div>
                  <div className="font-medium text-slate-800 dark:text-slate-100">
                    全文翻译并发线程数 (1~8)
                  </div>
                  <div className="text-[11px] text-slate-400">
                    并发越高翻译越快，遇到 API 429 限流时建议调低至 2~3
                  </div>
                </div>
                <input
                  type="number"
                  min={1}
                  max={8}
                  value={concurrency}
                  onChange={(e) => setConcurrency(e.target.value)}
                  className="w-16 h-8 px-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-900 text-center"
                />
              </div>

              <label className="flex items-center justify-between cursor-pointer">
                <div>
                  <div className="font-medium text-slate-800 dark:text-slate-100">
                    默认跳过末尾纯参考文献页（References）
                  </div>
                  <div className="text-[11px] text-slate-400">
                    保留英文参考文献原样，显著节省 Token 与翻译耗时
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={skipRefs}
                  onChange={(e) => setSkipRefs(e.target.checked)}
                  className="w-4 h-4 accent-indigo-600"
                />
              </label>

              <label className="flex items-center justify-between cursor-pointer">
                <div>
                  <div className="font-medium text-slate-800 dark:text-slate-100">
                    扫描件 PDF 自动启用本地 RapidOCR 兜底
                  </div>
                  <div className="text-[11px] text-slate-400">
                    遇到纯图片扫描页时自动离线 OCR 生成文字层后再进行原位排版翻译
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={ocrScanned}
                  onChange={(e) => setOcrScanned(e.target.checked)}
                  className="w-4 h-4 accent-indigo-600"
                />
              </label>

              <div className="flex justify-end pt-1">
                <button
                  onClick={handleSaveGeneral}
                  className="h-7 px-3.5 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white font-medium"
                >
                  保存翻译偏好
                </button>
              </div>
            </div>
          </div>

          {/* 2. Local Data Storage & Backup */}
          <div className="space-y-2.5">
            <div className="font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
              <HardDrive className="w-4 h-4 text-indigo-600" />
              2. 本地数据目录与全库备份（100% 本地所有权）
            </div>
            <div className="p-3.5 rounded-xl border border-slate-200 dark:border-slate-800 space-y-2.5 bg-slate-50/60 dark:bg-slate-800/40">
              <div className="text-[11px] text-slate-500">当前数据目录：</div>
              <div className="font-mono text-[11px] p-2 rounded-lg bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 break-all">
                {appInfo?.data_dir || "加载中..."}
              </div>
              <div className="flex gap-2">
                <button
                  onClick={handleChangeDataDir}
                  className="h-8 px-3 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1.5"
                >
                  <FolderOpen className="w-3.5 h-3.5" /> 迁移到其他文件夹
                </button>
                <button
                  disabled={backingUp}
                  onClick={handleBackupZip}
                  className="h-8 px-3 rounded-lg bg-slate-800 dark:bg-slate-200 text-white dark:text-slate-900 font-medium flex items-center gap-1.5 disabled:opacity-50"
                >
                  {backingUp ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Archive className="w-3.5 h-3.5" />}
                  一键打包备份整库 (.zip)
                </button>
              </div>
            </div>
          </div>

          {/* 3. Custom Note Templates */}
          <div className="space-y-2">
            <div className="font-semibold text-slate-700 dark:text-slate-200">
              3. 科研笔记模板（共 {noteTemplates.length} 套）
            </div>
            <div className="rounded-xl border border-slate-200 dark:border-slate-800 divide-y divide-slate-100 dark:divide-slate-800">
              {noteTemplates.map((tpl) => (
                <div key={tpl.id} className="px-3.5 py-2 flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <span className="font-medium text-slate-700 dark:text-slate-200">
                      {tpl.name}
                    </span>
                    {tpl.is_builtin && (
                      <span className="px-1.5 py-0.2 rounded bg-slate-100 dark:bg-slate-800 text-[10px] text-slate-400">
                        内置
                      </span>
                    )}
                  </div>
                  {!tpl.is_builtin && (
                    <button
                      onClick={async () => {
                        await ipc.deleteNoteTemplate(tpl.id);
                        await refreshNoteTemplates();
                      }}
                      className="text-slate-400 hover:text-red-500"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  )}
                </div>
              ))}
            </div>
          </div>

          {/* 4. Offline Sidecar Engine Diagnostics */}
          <div className="space-y-2">
            <div className="font-semibold text-slate-700 dark:text-slate-200">
              4. 本地离线 PDF 引擎状态（BabelDOC + DocLayout-YOLO + RapidOCR）
            </div>
            <div className="p-3.5 rounded-xl border border-slate-200 dark:border-slate-800 space-y-2.5 bg-slate-50/60 dark:bg-slate-800/40">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2">
                  {sidecarStatus.ready ? (
                    <CheckCircle2 className="w-4 h-4 text-indigo-600" />
                  ) : (
                    <span className="w-2.5 h-2.5 rounded-full bg-amber-500" />
                  )}
                  <span className="font-medium text-slate-700 dark:text-slate-200">
                    {sidecarStatus.checking
                      ? "正在自检离线引擎与模型权重..."
                      : sidecarStatus.ready
                        ? `离线引擎就绪（DocLayout-YOLO ✓ · RapidOCR ${sidecarStatus.rapidocrReady ? "✓" : "✗"}）`
                        : `引擎未就绪: ${sidecarStatus.error || "请点击自检"}`}
                  </span>
                </div>
                <div className="flex gap-1.5">
                  <button
                    disabled={sidecarStatus.checking}
                    onClick={checkSidecar}
                    className="h-7 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-1"
                  >
                    <RefreshCw className={`w-3 h-3 ${sidecarStatus.checking ? "animate-spin" : ""}`} />
                    重新自检
                  </button>
                  <button
                    onClick={handleLoadLogs}
                    className="h-7 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800"
                  >
                    查看日志
                  </button>
                </div>
              </div>
              {logs && (
                <pre className="max-h-36 overflow-auto p-2 rounded-lg bg-slate-950 text-slate-300 font-mono text-[10px] leading-relaxed">
                  {logs.length > 0 ? logs.join("\n") : "(当前无 stderr 日志输出)"}
                </pre>
              )}
            </div>
          </div>

          {/* 5. About & GitHub */}
          <div className="space-y-2">
            <div className="font-semibold text-slate-700 dark:text-slate-200">
              5. 关于 PaperLoom（开源项目）
            </div>
            <div className="p-3.5 rounded-xl border border-slate-200 dark:border-slate-800 bg-slate-50/60 dark:bg-slate-800/40 flex items-center justify-between gap-3">
              <div className="space-y-0.5">
                <div className="font-medium text-slate-800 dark:text-slate-100">
                  PaperLoom v1.0.0 · 纯本地学术文献管理与双语阅读器
                </div>
                <div className="text-[11px] text-slate-400">
                  开源协议：GNU AGPL-3.0（免费开源，禁止闭源商用套壳）
                </div>
              </div>
              <button
                onClick={() => openUrl("https://github.com/Sik35943/PaperLoom").catch(() => {})}
                className="h-8 px-3 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white font-medium flex items-center gap-1.5 shrink-0"
              >
                <ExternalLink className="w-3.5 h-3.5" /> GitHub 仓库
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
};
