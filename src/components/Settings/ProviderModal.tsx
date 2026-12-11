import React, { useEffect, useMemo, useState } from "react";
import {
  Check,
  Eye,
  EyeOff,
  Loader2,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { fetchProviderModels } from "../../services/llmClient";
import { useAppStore } from "../../store/useAppStore";
import {
  inferDisableTemp,
  inferVisionModel,
  parseProviderModels,
  type ApiFormat,
  type ModelRoute,
  type ProviderModelOption,
  type RouteKey,
} from "../../types";

const BASE_URL_PRESETS: { label: string; format: ApiFormat; url: string }[] = [
  { label: "OpenAI 官方", format: "openai", url: "https://api.openai.com/v1" },
  { label: "DeepSeek", format: "openai", url: "https://api.deepseek.com/v1" },
  { label: "硅基流动", format: "openai", url: "https://api.siliconflow.cn/v1" },
  { label: "OpenRouter", format: "openai", url: "https://openrouter.ai/api/v1" },
  { label: "Gemini 原生", format: "gemini", url: "https://generativelanguage.googleapis.com" },
  { label: "Anthropic 原生", format: "anthropic", url: "https://api.anthropic.com" },
];

const ROUTE_DESCRIPTIONS: { key: RouteKey; label: string; hint: string; visionPreferred?: boolean }[] = [
  {
    key: "route_full_trans",
    label: "全文原位排版翻译",
    hint: "高吞吐、高性价比模型（如 deepseek-chat / gpt-4o-mini / gemini-2.5-flash）",
  },
  {
    key: "route_selection_trans",
    label: "划词 / 划句 / 查词 / 连翻",
    hint: "低延迟流式响应模型，兼顾学术术语准确度",
  },
  {
    key: "route_vision_ocr",
    label: "截图公式 / 图表视觉识别",
    hint: "必须选择支持图像输入的多模态视觉模型（带 👁 标记）",
    visionPreferred: true,
  },
  {
    key: "route_ai_chat",
    label: "AI 文献速读与全文问答",
    hint: "建议选择长上下文、强推理模型（如 gemini-2.5-pro / claude-sonnet / gpt-4o）",
  },
];

export const ProviderModal: React.FC = () => {
  const {
    settingsModal,
    setSettingsModal,
    providers,
    settings,
    refreshProviders,
    updateSettingsBatch,
    pushToast,
  } = useAppStore();

  const [selectedId, setSelectedId] = useState<number | "new">("new");
  const [name, setName] = useState("");
  const [format, setFormat] = useState<ApiFormat>("openai");
  const [baseUrl, setBaseUrl] = useState("https://api.openai.com/v1");
  const [apiKey, setApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);

  const [discoveredModels, setDiscoveredModels] = useState<ProviderModelOption[]>([]);
  const [enabledModels, setEnabledModels] = useState<ProviderModelOption[]>([]);
  const [modelSearch, setModelSearch] = useState("");
  const [manualModelId, setManualModelId] = useState("");
  const [fetching, setFetching] = useState(false);
  const [saving, setSaving] = useState(false);

  const [routes, setRoutes] = useState<Record<RouteKey, string>>({
    route_full_trans: "",
    route_selection_trans: "",
    route_vision_ocr: "",
    route_ai_chat: "",
  });

  useEffect(() => {
    if (settingsModal !== "providers") return;
    setRoutes({
      route_full_trans: settings.route_full_trans || "",
      route_selection_trans: settings.route_selection_trans || "",
      route_vision_ocr: settings.route_vision_ocr || "",
      route_ai_chat: settings.route_ai_chat || "",
    });
    if (providers.length > 0 && selectedId === "new" && !name) {
      loadProviderForm(providers[0].id);
    }
  }, [settingsModal, providers, settings]);

  const loadProviderForm = (id: number | "new") => {
    setSelectedId(id);
    setModelSearch("");
    setManualModelId("");
    if (id === "new") {
      setName("");
      setFormat("openai");
      setBaseUrl("https://api.openai.com/v1");
      setApiKey("");
      setEnabledModels([]);
      setDiscoveredModels([]);
      return;
    }
    const p = providers.find((x) => x.id === id);
    if (!p) return;
    setName(p.name);
    setFormat(p.format);
    setBaseUrl(p.base_url);
    setApiKey(p.api_key);
    const parsed = parseProviderModels(p.enabled_models);
    setEnabledModels(parsed);
    setDiscoveredModels(parsed);
  };

  const allAvailableRouteOptions = useMemo(() => {
    const opts: { value: string; label: string; vision: boolean }[] = [];
    for (const p of providers) {
      const models = parseProviderModels(p.enabled_models);
      for (const m of models) {
        const val = JSON.stringify({ provider_id: p.id, model_id: m.id } satisfies ModelRoute);
        opts.push({
          value: val,
          label: `[${p.name}] ${m.id}${m.vision ? " 👁" : ""}`,
          vision: m.vision,
        });
      }
    }
    return opts;
  }, [providers]);

  const visibleChecklist = useMemo(() => {
    const map = new Map<string, ProviderModelOption>();
    for (const m of discoveredModels) map.set(m.id, m);
    for (const m of enabledModels) map.set(m.id, m);
    const all = Array.from(map.values());
    const q = modelSearch.trim().toLowerCase();
    if (!q) return all;
    return all.filter((m) => m.id.toLowerCase().includes(q));
  }, [discoveredModels, enabledModels, modelSearch]);

  if (settingsModal !== "providers") return null;

  const handleFetchModels = async () => {
    if (!baseUrl.trim() || !apiKey.trim()) {
      pushToast("error", "请先填写 API Base URL 和密钥");
      return;
    }
    setFetching(true);
    try {
      const fetched = await fetchProviderModels(format, baseUrl, apiKey);
      setDiscoveredModels(fetched);
      pushToast("success", `成功获取到 ${fetched.length} 个模型，请勾选需要的模型并保存`);
    } catch (err) {
      pushToast("error", `${String(err)}（如中转站隐藏了 /models，可直接在下方手动添加模型 ID）`);
    } finally {
      setFetching(false);
    }
  };

  const toggleModelChecked = (opt: ProviderModelOption) => {
    setEnabledModels((prev) => {
      const exists = prev.some((m) => m.id === opt.id);
      if (exists) return prev.filter((m) => m.id !== opt.id);
      return [...prev, opt];
    });
  };

  const toggleModelProp = (id: string, prop: "vision" | "disable_temp") => {
    setEnabledModels((prev) =>
      prev.map((m) => (m.id === id ? { ...m, [prop]: !m[prop] } : m))
    );
    setDiscoveredModels((prev) =>
      prev.map((m) => (m.id === id ? { ...m, [prop]: !m[prop] } : m))
    );
  };

  const handleManualAddModel = () => {
    const id = manualModelId.trim();
    if (!id) return;
    const opt: ProviderModelOption = {
      id,
      vision: inferVisionModel(id),
      disable_temp: inferDisableTemp(id),
    };
    if (!enabledModels.some((m) => m.id === id)) {
      setEnabledModels((prev) => [...prev, opt]);
    }
    if (!discoveredModels.some((m) => m.id === id)) {
      setDiscoveredModels((prev) => [opt, ...prev]);
    }
    setManualModelId("");
  };

  const handleSaveProvider = async () => {
    if (!name.trim() || !baseUrl.trim() || !apiKey.trim()) {
      pushToast("error", "渠道名称、API URL 和 API Key 均不能为空");
      return;
    }
    setSaving(true);
    try {
      const saved = await ipc.upsertProvider({
        id: selectedId === "new" ? null : selectedId,
        name: name.trim(),
        format,
        base_url: baseUrl.trim(),
        api_key: apiKey.trim(),
        enabled_models: JSON.stringify(enabledModels),
      });
      await refreshProviders();
      setSelectedId(saved.id);
      pushToast("success", `已保存渠道「${saved.name}」（共启用 ${enabledModels.length} 个模型）`);
    } catch (err) {
      pushToast("error", `保存渠道失败: ${String(err)}`);
    } finally {
      setSaving(false);
    }
  };

  const handleDeleteProvider = async (id: number) => {
    await ipc.deleteProvider(id);
    await refreshProviders();
    loadProviderForm("new");
    pushToast("info", "已删除 API 渠道");
  };

  const handleSaveRoutes = async () => {
    await updateSettingsBatch(routes);
    pushToast("success", "四路场景模型分配已保存到本地");
  };

  return (
    <div className="fixed inset-0 bg-black/50 backdrop-blur-[1px] z-50 flex items-center justify-center p-4">
      <div className="w-full max-w-4xl h-[86vh] rounded-2xl bg-white dark:bg-slate-900 border border-slate-200 dark:border-slate-700 shadow-2xl flex flex-col overflow-hidden text-xs">
        {/* Header */}
        <div className="px-5 py-3.5 border-b border-slate-200 dark:border-slate-800 flex items-center justify-between shrink-0">
          <div className="flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-indigo-600" />
            <h2 className="font-semibold text-sm text-slate-800 dark:text-slate-100">
              通用 AI 接口配置与多场景模型分配（全本地存储，不绑定厂商）
            </h2>
          </div>
          <button
            onClick={() => setSettingsModal(null)}
            className="p-1 rounded-lg hover:bg-slate-100 dark:hover:bg-slate-800 text-slate-500"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex-1 flex min-h-0 overflow-hidden">
          {/* Left: Provider List */}
          <div className="w-52 shrink-0 border-r border-slate-200 dark:border-slate-800 p-3 flex flex-col gap-2 bg-slate-50/70 dark:bg-slate-950/40">
            <button
              onClick={() => loadProviderForm("new")}
              className="w-full h-8 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white font-medium flex items-center justify-center gap-1"
            >
              <Plus className="w-3.5 h-3.5" /> 新增 API 渠道
            </button>

            <div className="flex-1 overflow-y-auto space-y-1">
              {providers.map((p) => {
                const count = parseProviderModels(p.enabled_models).length;
                return (
                  <div
                    key={p.id}
                    onClick={() => loadProviderForm(p.id)}
                    className={`group p-2 rounded-lg cursor-pointer border transition ${
                      selectedId === p.id
                        ? "border-indigo-500 bg-white dark:bg-slate-800 shadow-2xs"
                        : "border-transparent hover:bg-slate-200/60 dark:hover:bg-slate-800/60"
                    }`}
                  >
                    <div className="flex items-center justify-between">
                      <span className="font-medium text-slate-800 dark:text-slate-100 truncate">
                        {p.name}
                      </span>
                      <button
                        onClick={(e) => {
                          e.stopPropagation();
                          handleDeleteProvider(p.id);
                        }}
                        className="opacity-0 group-hover:opacity-100 text-slate-400 hover:text-red-500"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                    <div className="text-[10px] text-slate-400 mt-0.5 flex items-center justify-between">
                      <span className="uppercase">{p.format}</span>
                      <span>已选 {count} 模型</span>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>

          {/* Right: Provider Form + Model Picker + 4-Scene Routing */}
          <div className="flex-1 overflow-y-auto p-5 space-y-5">
            {/* Section 1: Provider credentials & discovery */}
            <div className="space-y-3">
              <div className="flex items-center justify-between">
                <div className="font-semibold text-slate-700 dark:text-slate-200">
                  1. 渠道协议与连接信息
                </div>
                <div className="flex flex-wrap gap-1">
                  {BASE_URL_PRESETS.map((pre) => (
                    <button
                      key={pre.label}
                      type="button"
                      onClick={() => {
                        if (!name.trim()) setName(pre.label);
                        setFormat(pre.format);
                        setBaseUrl(pre.url);
                      }}
                      className="px-2 py-0.5 rounded bg-slate-100 dark:bg-slate-800 hover:bg-indigo-50 dark:hover:bg-indigo-950 text-[10px] text-slate-600 dark:text-slate-300"
                    >
                      {pre.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="grid grid-cols-3 gap-3">
                <div>
                  <label className="block text-slate-500 mb-1">渠道名称</label>
                  <input
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder="如：我的 DeepSeek / 中转站"
                    className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
                  />
                </div>
                <div>
                  <label className="block text-slate-500 mb-1">兼容协议格式</label>
                  <select
                    value={format}
                    onChange={(e) => setFormat(e.target.value as ApiFormat)}
                    className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
                  >
                    <option value="openai">OpenAI 兼容格式</option>
                    <option value="gemini">Google Gemini 原生</option>
                    <option value="anthropic">Anthropic Claude 原生</option>
                  </select>
                </div>
                <div>
                  <label className="block text-slate-500 mb-1">API Key（仅存本地 SQLite）</label>
                  <div className="relative">
                    <input
                      type={showKey ? "text" : "password"}
                      value={apiKey}
                      onChange={(e) => setApiKey(e.target.value)}
                      placeholder="sk-..."
                      className="w-full h-8 pl-2.5 pr-8 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800"
                    />
                    <button
                      type="button"
                      onClick={() => setShowKey((v) => !v)}
                      className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400"
                    >
                      {showKey ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                    </button>
                  </div>
                </div>
              </div>

              <div className="flex gap-2 items-end">
                <div className="flex-1">
                  <label className="block text-slate-500 mb-1">API Base URL</label>
                  <input
                    value={baseUrl}
                    onChange={(e) => setBaseUrl(e.target.value)}
                    placeholder="https://api.openai.com/v1"
                    className="w-full h-8 px-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 font-mono"
                  />
                </div>
                <button
                  disabled={fetching}
                  onClick={handleFetchModels}
                  className="h-8 px-3.5 rounded-lg bg-slate-800 dark:bg-slate-200 text-white dark:text-slate-900 font-medium flex items-center gap-1.5 shrink-0 disabled:opacity-50"
                >
                  {fetching ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <RefreshCw className="w-3.5 h-3.5" />}
                  自动获取模型列表
                </button>
              </div>
            </div>

            {/* Section 2: Model checklist & manual add */}
            <div className="space-y-2 border-t border-slate-200 dark:border-slate-800 pt-4">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-slate-700 dark:text-slate-200">
                  2. 勾选保存到本地的模型（已选 {enabledModels.length} 个）
                </span>
                <div className="flex gap-2">
                  <div className="relative w-44">
                    <Search className="w-3 h-3 text-slate-400 absolute left-2 top-1/2 -translate-y-1/2" />
                    <input
                      value={modelSearch}
                      onChange={(e) => setModelSearch(e.target.value)}
                      placeholder="筛选模型..."
                      className="w-full h-7 pl-7 pr-2 rounded-md border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-[11px]"
                    />
                  </div>
                  <div className="flex gap-1">
                    <input
                      value={manualModelId}
                      onChange={(e) => setManualModelId(e.target.value)}
                      onKeyDown={(e) => e.key === "Enter" && handleManualAddModel()}
                      placeholder="手动输入模型 ID..."
                      className="w-40 h-7 px-2 rounded-md border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-[11px]"
                    />
                    <button
                      onClick={handleManualAddModel}
                      className="h-7 px-2.5 rounded-md border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 text-[11px]"
                    >
                      + 添加
                    </button>
                  </div>
                </div>
              </div>

              <div className="max-h-44 overflow-y-auto rounded-xl border border-slate-200 dark:border-slate-800 divide-y divide-slate-100 dark:divide-slate-800/80">
                {visibleChecklist.length === 0 ? (
                  <div className="p-4 text-center text-slate-400">
                    点击上方「自动获取模型列表」或手动输入模型 ID 添加
                  </div>
                ) : (
                  visibleChecklist.map((m) => {
                    const checked = enabledModels.some((x) => x.id === m.id);
                    const activeObj = enabledModels.find((x) => x.id === m.id) ?? m;
                    return (
                      <div
                        key={m.id}
                        className="px-3 py-1.5 flex items-center justify-between hover:bg-slate-50 dark:hover:bg-slate-800/40"
                      >
                        <label className="flex items-center gap-2 cursor-pointer min-w-0">
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => toggleModelChecked(activeObj)}
                            className="rounded accent-indigo-600"
                          />
                          <span className="font-mono text-slate-700 dark:text-slate-200 truncate">
                            {m.id}
                          </span>
                        </label>
                        <div className="flex items-center gap-1.5 shrink-0">
                          <button
                            type="button"
                            onClick={() => toggleModelProp(m.id, "vision")}
                            title="标记该模型是否支持多模态识图（截图公式/图表）"
                            className={`px-1.5 py-0.5 rounded text-[10px] border ${
                              activeObj.vision
                                ? "bg-indigo-50 dark:bg-indigo-950 border-indigo-300 dark:border-indigo-700 text-indigo-700 dark:text-indigo-300"
                                : "border-slate-200 dark:border-slate-700 text-slate-400"
                            }`}
                          >
                            👁 视觉
                          </button>
                          <button
                            type="button"
                            onClick={() => toggleModelProp(m.id, "disable_temp")}
                            title="部分推理模型不支持 temperature 参数，开启此项自动省略"
                            className={`px-1.5 py-0.5 rounded text-[10px] border ${
                              activeObj.disable_temp
                                ? "bg-amber-50 dark:bg-amber-950 border-amber-300 text-amber-700 dark:text-amber-300"
                                : "border-slate-200 dark:border-slate-700 text-slate-400"
                            }`}
                          >
                            无 Temp
                          </button>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>

              <div className="flex justify-end">
                <button
                  disabled={saving}
                  onClick={handleSaveProvider}
                  className="h-8 px-4 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white font-medium flex items-center gap-1.5"
                >
                  <Check className="w-3.5 h-3.5" />
                  {selectedId === "new" ? "保存新渠道与已选模型" : "更新此渠道配置"}
                </button>
              </div>
            </div>

            {/* Section 3: 4-Scene Model Routing */}
            <div className="space-y-3 border-t border-slate-200 dark:border-slate-800 pt-4">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-slate-700 dark:text-slate-200">
                  3. 按功能场景自由分配模型
                </span>
                <button
                  onClick={handleSaveRoutes}
                  className="h-7 px-3.5 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white font-medium"
                >
                  保存场景分配
                </button>
              </div>

              <div className="grid grid-cols-2 gap-3">
                {ROUTE_DESCRIPTIONS.map((item) => (
                  <div
                    key={item.key}
                    className="p-3 rounded-xl border border-slate-200 dark:border-slate-800 bg-slate-50/70 dark:bg-slate-800/40 space-y-1.5"
                  >
                    <div className="font-medium text-slate-800 dark:text-slate-100">
                      {item.label}
                    </div>
                    <div className="text-[11px] text-slate-400">{item.hint}</div>
                    <select
                      value={routes[item.key]}
                      onChange={(e) => setRoutes((r) => ({ ...r, [item.key]: e.target.value }))}
                      className="w-full h-8 px-2 rounded-lg border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-900"
                    >
                      <option value="">-- 请选择已保存的模型 --</option>
                      {allAvailableRouteOptions.map((o) => (
                        <option key={o.value} value={o.value}>
                          {o.label}
                        </option>
                      ))}
                    </select>
                  </div>
                ))}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
};
