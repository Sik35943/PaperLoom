import {
  cancelHttpStream,
  onHttpStreamChunk,
  proxyHttpRequest,
  proxySseStream,
  searchPaperPages,
} from "./ipc";
import {
  inferDisableTemp,
  inferVisionModel,
  parseProviderModels,
  type AiSummaryCards,
  type ApiProvider,
  type ChatMessage,
  type GlossaryEntry,
  type ModelRoute,
  type PaperDetail,
  type PaperPage,
  type ProviderModelOption,
  type WordLookupResult,
} from "../types";

export interface ResolvedModelConfig {
  provider: ApiProvider;
  model: ProviderModelOption;
}

export interface ChatTurn {
  role: "system" | "user" | "assistant";
  content: string;
  images?: { mimeType: string; base64: string }[];
}

export function cleanPdfSelectionText(raw: string): string {
  return raw
    .replace(/([A-Za-z])-\s*\r?\n\s*([A-Za-z])/g, "$1$2")
    .replace(/\r?\n+/g, " ")
    .replace(/\s{2,}/g, " ")
    .trim();
}

export function matchGlossaryTerms(text: string, glossary: GlossaryEntry[]): GlossaryEntry[] {
  if (!text || !glossary.length) return [];
  const lower = text.toLowerCase();
  return glossary.filter((g) => g.term.trim() && lower.includes(g.term.trim().toLowerCase()));
}

export function buildGlossaryPromptSuffix(matched: GlossaryEntry[]): string {
  if (!matched.length) return "";
  const lines = matched.slice(0, 40).map((g) => `- ${g.term} -> ${g.translation}`);
  return `\n必须严格遵守以下术语译名：\n${lines.join("\n")}`;
}

export function resolveRouteConfig(
  routeJson: string | undefined,
  providers: ApiProvider[]
): ResolvedModelConfig | null {
  if (!routeJson) return null;
  try {
    const route = JSON.parse(routeJson) as ModelRoute;
    const provider = providers.find((p) => p.id === route.provider_id);
    if (!provider || !route.model_id) return null;
    const models = parseProviderModels(provider.enabled_models);
    const matched = models.find((m) => m.id === route.model_id) ?? {
      id: route.model_id,
      vision: inferVisionModel(route.model_id),
      disable_temp: inferDisableTemp(route.model_id),
    };
    return { provider, model: matched };
  } catch {
    return null;
  }
}

function normalizeBaseUrl(format: ApiProvider["format"], raw: string): string {
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (format === "openai") {
    if (!trimmed) return "https://api.openai.com/v1";
    if (trimmed.endsWith("/chat/completions")) {
      return trimmed.slice(0, -"/chat/completions".length);
    }
    if (trimmed.endsWith("/models")) {
      return trimmed.slice(0, -"/models".length);
    }
    return trimmed;
  }
  if (format === "gemini") {
    if (!trimmed) return "https://generativelanguage.googleapis.com";
    return trimmed.replace(/\/v1beta$/, "");
  }
  // anthropic
  if (!trimmed) return "https://api.anthropic.com";
  return trimmed.replace(/\/v1\/messages$/, "").replace(/\/v1$/, "");
}

export async function fetchProviderModels(
  format: ApiProvider["format"],
  baseUrl: string,
  apiKey: string
): Promise<ProviderModelOption[]> {
  const base = normalizeBaseUrl(format, baseUrl);
  let url = "";
  const headers: Record<string, string> = {};

  if (format === "openai") {
    url = `${base}/models`;
    headers["Authorization"] = `Bearer ${apiKey.trim()}`;
  } else if (format === "gemini") {
    url = `${base}/v1beta/models?key=${encodeURIComponent(apiKey.trim())}`;
  } else {
    url = `${base}/v1/models`;
    headers["x-api-key"] = apiKey.trim();
    headers["anthropic-version"] = "2023-06-01";
  }

  let resp = await proxyHttpRequest({ url, method: "GET", headers, timeout_secs: 30 });
  // OpenAI compatibility fallback: try appending /v1/models if baseUrl omitted /v1
  if (format === "openai" && resp.status >= 400 && !base.endsWith("/v1")) {
    resp = await proxyHttpRequest({
      url: `${base}/v1/models`,
      method: "GET",
      headers,
      timeout_secs: 30,
    });
  }
  if (resp.status >= 400) {
    throw new Error(`拉取模型列表失败 (HTTP ${resp.status}): ${resp.body.slice(0, 300)}`);
  }

  const parsed = JSON.parse(resp.body);
  let ids: string[] = [];
  if (format === "gemini") {
    const arr = Array.isArray(parsed.models) ? parsed.models : [];
    ids = arr
      .map((m: { name?: string }) => String(m.name || "").replace(/^models\//, ""))
      .filter(Boolean);
  } else {
    const arr = Array.isArray(parsed.data) ? parsed.data : [];
    ids = arr.map((m: { id?: string }) => String(m.id || "")).filter(Boolean);
  }

  const unique = Array.from(new Set(ids)).sort((a, b) => a.localeCompare(b));
  return unique.map((id) => ({
    id,
    vision: inferVisionModel(id),
    disable_temp: inferDisableTemp(id),
  }));
}

function buildChatRequest(
  cfg: ResolvedModelConfig,
  messages: ChatTurn[],
  stream: boolean,
  temperature = 0.2
): { url: string; headers: Record<string, string>; body: string } {
  const { provider, model } = cfg;
  const base = normalizeBaseUrl(provider.format, provider.base_url);

  if (provider.format === "openai") {
    const endpoint = base.endsWith("/v1") || base.includes("/v1/")
      ? `${base}/chat/completions`
      : `${base}/chat/completions`;
    const oaiMsgs = messages.map((m) => {
      if (m.images && m.images.length > 0) {
        return {
          role: m.role,
          content: [
            { type: "text", text: m.content },
            ...m.images.map((img) => ({
              type: "image_url",
              image_url: { url: `data:${img.mimeType};base64,${img.base64}` },
            })),
          ],
        };
      }
      return { role: m.role, content: m.content };
    });
    const payload: Record<string, unknown> = {
      model: model.id,
      messages: oaiMsgs,
      stream,
    };
    if (!model.disable_temp) {
      payload.temperature = temperature;
    }
    return {
      url: endpoint,
      headers: {
        Authorization: `Bearer ${provider.api_key.trim()}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(payload),
    };
  }

  if (provider.format === "gemini") {
    const modelId = model.id.replace(/^models\//, "");
    const action = stream ? "streamGenerateContent?alt=sse&" : "generateContent?";
    const url = `${base}/v1beta/models/${modelId}:${action}key=${encodeURIComponent(
      provider.api_key.trim()
    )}`;
    const sysMsg = messages.find((m) => m.role === "system");
    const contents = messages
      .filter((m) => m.role !== "system")
      .map((m) => {
        const parts: Record<string, unknown>[] = [{ text: m.content }];
        if (m.images) {
          for (const img of m.images) {
            parts.push({ inlineData: { mimeType: img.mimeType, data: img.base64 } });
          }
        }
        return {
          role: m.role === "assistant" ? "model" : "user",
          parts,
        };
      });
    const payload: Record<string, unknown> = { contents };
    if (sysMsg) {
      payload.systemInstruction = { parts: [{ text: sysMsg.content }] };
    }
    if (!model.disable_temp) {
      payload.generationConfig = { temperature };
    }
    return {
      url,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    };
  }

  // Anthropic
  const sysMsg = messages.find((m) => m.role === "system");
  const anthMsgs = messages
    .filter((m) => m.role !== "system")
    .map((m) => {
      if (m.images && m.images.length > 0) {
        return {
          role: m.role,
          content: [
            ...m.images.map((img) => ({
              type: "image",
              source: { type: "base64", media_type: img.mimeType, data: img.base64 },
            })),
            { type: "text", text: m.content },
          ],
        };
      }
      return { role: m.role, content: m.content };
    });
  const payload: Record<string, unknown> = {
    model: model.id,
    max_tokens: 4096,
    messages: anthMsgs,
    stream,
  };
  if (sysMsg) payload.system = sysMsg.content;
  if (!model.disable_temp) payload.temperature = temperature;

  return {
    url: `${base}/v1/messages`,
    headers: {
      "x-api-key": provider.api_key.trim(),
      "anthropic-version": "2023-06-01",
      "Content-Type": "application/json",
    },
    body: JSON.stringify(payload),
  };
}

export async function chatComplete(
  cfg: ResolvedModelConfig,
  messages: ChatTurn[],
  temperature = 0.2
): Promise<string> {
  const req = buildChatRequest(cfg, messages, false, temperature);
  const resp = await proxyHttpRequest({
    url: req.url,
    method: "POST",
    headers: req.headers,
    body: req.body,
    timeout_secs: 180,
  });
  if (resp.status >= 400) {
    throw new Error(`AI 请求失败 (HTTP ${resp.status}): ${resp.body.slice(0, 400)}`);
  }
  const data = JSON.parse(resp.body);
  if (cfg.provider.format === "openai") {
    return String(data?.choices?.[0]?.message?.content ?? "").trim();
  }
  if (cfg.provider.format === "gemini") {
    const parts = data?.candidates?.[0]?.content?.parts ?? [];
    return parts.map((p: { text?: string }) => p.text ?? "").join("").trim();
  }
  const blocks = Array.isArray(data?.content) ? data.content : [];
  return blocks
    .filter((b: { type?: string }) => b.type === "text")
    .map((b: { text?: string }) => b.text ?? "")
    .join("")
    .trim();
}

export async function chatStream(
  cfg: ResolvedModelConfig,
  messages: ChatTurn[],
  onDelta: (delta: string, fullText: string) => void,
  options?: { temperature?: number; signal?: AbortSignal; onThinking?: () => void }
): Promise<string> {
  const requestId = `req_${Date.now()}_${Math.random().toString(36).slice(2, 9)}`;
  const req = buildChatRequest(cfg, messages, true, options?.temperature ?? 0.2);

  let fullText = "";
  let sseBuffer = "";

  const extractDeltaFromJson = (jsonStr: string): { content: string; thinking: boolean } => {
    try {
      const obj = JSON.parse(jsonStr);
      if (cfg.provider.format === "openai") {
        const d = obj?.choices?.[0]?.delta;
        const content = d?.content ?? "";
        const thinking = Boolean(!content && (d?.reasoning_content || d?.reasoning));
        return { content, thinking };
      }
      if (cfg.provider.format === "gemini") {
        const parts = obj?.candidates?.[0]?.content?.parts ?? [];
        const content = parts.map((p: { text?: string }) => p.text ?? "").join("");
        return { content, thinking: false };
      }
      if (obj?.type === "content_block_delta" && obj?.delta?.type === "text_delta") {
        return { content: obj.delta.text ?? "", thinking: false };
      }
      if (obj?.type === "content_block_delta" && obj?.delta?.type === "thinking_delta") {
        return { content: "", thinking: true };
      }
      return { content: "", thinking: false };
    } catch {
      return { content: "", thinking: false };
    }
  };

  return new Promise<string>((resolve, reject) => {
    let settled = false;
    let unlistenFn: (() => void) | null = null;

    const cleanup = () => {
      if (unlistenFn) {
        unlistenFn();
        unlistenFn = null;
      }
      options?.signal?.removeEventListener("abort", onAbort);
    };

    const onAbort = () => {
      cancelHttpStream(requestId).catch(() => {});
      if (!settled) {
        settled = true;
        cleanup();
        resolve(fullText);
      }
    };

    if (options?.signal) {
      if (options.signal.aborted) {
        resolve("");
        return;
      }
      options.signal.addEventListener("abort", onAbort);
    }

    onHttpStreamChunk((ev) => {
      if (ev.request_id !== requestId || settled) return;
      if (ev.error) {
        settled = true;
        cleanup();
        reject(new Error(ev.error));
        return;
      }
      if (ev.chunk) {
        sseBuffer += ev.chunk;
        const lines = sseBuffer.split(/\r?\n/);
        sseBuffer = lines.pop() ?? "";
        for (const rawLine of lines) {
          const line = rawLine.trim();
          if (!line.startsWith("data:")) continue;
          const payload = line.slice(5).trim();
          if (!payload || payload === "[DONE]") continue;
          const { content, thinking } = extractDeltaFromJson(payload);
          if (thinking) options?.onThinking?.();
          if (content) {
            fullText += content;
            onDelta(content, fullText);
          }
        }
      }
      if (ev.done) {
        if (sseBuffer.trim().startsWith("data:")) {
          const payload = sseBuffer.trim().slice(5).trim();
          if (payload && payload !== "[DONE]") {
            const { content } = extractDeltaFromJson(payload);
            if (content) {
              fullText += content;
              onDelta(content, fullText);
            }
          }
        }
        settled = true;
        cleanup();
        resolve(fullText);
      }
    })
      .then((unlisten) => {
        unlistenFn = unlisten;
        return proxySseStream(requestId, {
          url: req.url,
          method: "POST",
          headers: req.headers,
          body: req.body,
          timeout_secs: 300,
        });
      })
      .catch((err) => {
        if (!settled) {
          settled = true;
          cleanup();
          reject(err);
        }
      });
  });
}

// ---------- Instant Free Translation & Dictionary (0.2s ~ 0.6s, Zero LLM Thinking Latency) ----------

const fastTransCache = new Map<string, string>();
const fastWordCache = new Map<string, WordLookupResult>();

const BROWSER_UA =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

export async function fastTranslateText(
  text: string,
  glossary: GlossaryEntry[]
): Promise<{ translation: string; engine: string; matchedGlossary: GlossaryEntry[]; cached: boolean }> {
  const clean = text.trim();
  const matchedGlossary = matchGlossaryTerms(clean, glossary);
  if (!clean) {
    return { translation: "", engine: "fast", matchedGlossary, cached: true };
  }

  const cached = fastTransCache.get(clean);
  if (cached) {
    return { translation: cached, engine: "缓存秒出", matchedGlossary, cached: true };
  }

  // Primary: Google GTX (0.4~0.6s, handles full academic paragraphs cleanly)
  try {
    const url = `https://translate.googleapis.com/translate_a/single?client=gtx&sl=en&tl=zh-CN&dt=t&q=${encodeURIComponent(
      clean
    )}`;
    const resp = await proxyHttpRequest({
      url,
      method: "GET",
      headers: { "User-Agent": BROWSER_UA },
      timeout_secs: 10,
    });
    if (resp.status >= 200 && resp.status < 300) {
      const data = JSON.parse(resp.body);
      if (Array.isArray(data) && Array.isArray(data[0])) {
        const translated = data[0]
          .map((seg: unknown) => (Array.isArray(seg) && typeof seg[0] === "string" ? seg[0] : ""))
          .join("")
          .trim();
        if (translated) {
          fastTransCache.set(clean, translated);
          return { translation: translated, engine: "极速机翻", matchedGlossary, cached: false };
        }
      }
    }
  } catch {
    // Fallback below
  }

  // Fallback: MyMemory
  const mmUrl = `https://api.mymemory.translated.net/get?q=${encodeURIComponent(
    clean.slice(0, 500)
  )}&langpair=en|zh-CN`;
  const resp2 = await proxyHttpRequest({
    url: mmUrl,
    method: "GET",
    headers: { "User-Agent": BROWSER_UA },
    timeout_secs: 10,
  });
  if (resp2.status >= 200 && resp2.status < 300) {
    const data2 = JSON.parse(resp2.body);
    const translated = String(data2?.responseData?.translatedText || "").trim();
    if (translated) {
      fastTransCache.set(clean, translated);
      return { translation: translated, engine: "备用机翻", matchedGlossary, cached: false };
    }
  }

  throw new Error("极速机翻网络不可达，请切换为「AI 精翻」或检查网络");
}

export async function fastLookupWord(word: string): Promise<WordLookupResult> {
  const clean = word.trim();
  const key = clean.toLowerCase();
  const cached = fastWordCache.get(key);
  if (cached) return cached;

  // Primary: Youdao Dict JSONAPI (~0.2s in mainland China!)
  try {
    const url = `https://dict.youdao.com/jsonapi_s?doctype=json&jsonversion=4&q=${encodeURIComponent(
      clean
    )}`;
    const resp = await proxyHttpRequest({
      url,
      method: "GET",
      headers: { "User-Agent": BROWSER_UA },
      timeout_secs: 8,
    });
    if (resp.status >= 200 && resp.status < 300) {
      const data = JSON.parse(resp.body);
      const w = data?.ec?.word;
      if (w) {
        const us = w.usphone ? `/${w.usphone}/` : "";
        const uk = w.ukphone ? `/${w.ukphone}/` : "";
        const phonetic = us || uk;
        const trs: { pos?: string; tran?: string }[] = Array.isArray(w.trs) ? w.trs : [];
        const lines = trs
          .map((t) => `${t.pos ? `${t.pos} ` : ""}${t.tran || ""}`.trim())
          .filter(Boolean);
        const pos = trs[0]?.pos || "";
        const webTrans: string[] = Array.isArray(data?.web_trans?.["web-translation"])
          ? data.web_trans["web-translation"]
              .slice(0, 2)
              .map((wt: { key?: string; trans?: { value?: string }[] }) => {
                const vals = (wt.trans || []).map((x) => x.value).filter(Boolean).join("；");
                return wt.key && vals ? `${wt.key}: ${vals}` : "";
              })
              .filter(Boolean)
          : [];

        const result: WordLookupResult = {
          word: clean,
          phonetic,
          partOfSpeech: pos,
          academicMeaning: lines.join("\n") || clean,
          generalMeaning: webTrans.join(" | "),
          exampleZh: "",
        };
        fastWordCache.set(key, result);
        return result;
      }
    }
  } catch {
    // Fallback to fastTranslateText
  }

  const fallback = await fastTranslateText(clean, []);
  const res: WordLookupResult = {
    word: clean,
    phonetic: "",
    partOfSpeech: "",
    academicMeaning: fallback.translation,
    generalMeaning: "",
    exampleZh: "",
  };
  fastWordCache.set(key, res);
  return res;
}

// ---------- High-Level Academic Workflows ----------

export async function translateSelectionStream(
  text: string,
  cfg: ResolvedModelConfig,
  glossary: GlossaryEntry[],
  onDelta: (delta: string, full: string) => void,
  signal?: AbortSignal,
  onThinking?: () => void
): Promise<{ translation: string; matchedGlossary: GlossaryEntry[] }> {
  const matched = matchGlossaryTerms(text, glossary);
  const sys =
    "你是一名专业的学术英文文献翻译专家。请将用户选中的英文学术文本翻译为流畅、准确、符合中文科研论文表达规范的简体中文。保留数学符号与专有名词缩写，直接输出译文，不要附加额外解释。" +
    buildGlossaryPromptSuffix(matched);
  const translation = await chatStream(
    cfg,
    [
      { role: "system", content: sys },
      { role: "user", content: text },
    ],
    onDelta,
    { temperature: 0.1, signal, onThinking }
  );
  return { translation, matchedGlossary: matched };
}

export async function lookupAcademicWord(
  word: string,
  contextSentence: string,
  cfg: ResolvedModelConfig,
  glossary: GlossaryEntry[]
): Promise<WordLookupResult> {
  const matched = matchGlossaryTerms(word, glossary);
  const sys =
    "你是学术英汉词典助手。只返回一个严格 JSON 对象（不要 markdown 代码块），包含字段：" +
    'word, phonetic (IPA音标), partOfSpeech (词性), academicMeaning (学术语境精准释义), generalMeaning (常见释义), exampleZh (结合原文语境的中文例句解释)。' +
    buildGlossaryPromptSuffix(matched);
  const raw = await chatComplete(
    cfg,
    [
      { role: "system", content: sys },
      {
        role: "user",
        content: `单词: ${word}\n原文语境: ${contextSentence || "(无)"}`,
      },
    ],
    0.1
  );
  const cleaned = raw.replace(/^```(?:json)?\s*/i, "").replace(/\s*```$/, "").trim();
  try {
    const obj = JSON.parse(cleaned);
    return {
      word: obj.word || word,
      phonetic: obj.phonetic || "",
      partOfSpeech: obj.partOfSpeech || "",
      academicMeaning: obj.academicMeaning || cleaned,
      generalMeaning: obj.generalMeaning || "",
      exampleZh: obj.exampleZh || "",
    };
  } catch {
    return {
      word,
      phonetic: "",
      partOfSpeech: "",
      academicMeaning: raw,
      generalMeaning: "",
      exampleZh: "",
    };
  }
}

export async function ocrScreenshotStream(
  base64Png: string,
  mode: "formula" | "figure" | "translate",
  cfg: ResolvedModelConfig,
  glossary: GlossaryEntry[],
  onDelta: (delta: string, full: string) => void,
  signal?: AbortSignal
): Promise<string> {
  const prompts: Record<typeof mode, string> = {
    formula:
      "请识别截图中的数学公式、符号与文字：\n1. 先使用 $$...$$ 输出完整准确的 LaTeX 公式；\n2. 逐项解释公式中每个变量与符号的物理/数学含义；\n3. 用简洁学术中文总结该公式的作用与直觉。",
    figure:
      "请深度解读这张科研文献中的图表：\n1. 识别坐标轴、图例、关键数据或流程结构；\n2. 提炼该图表展示的核心实验趋势或方法机制；\n3. 总结该图表支撑的论文核心论点。",
    translate:
      "请识别截图中的所有英文文字（含表格/图注/扫描件内容），保留原有逻辑结构并准确翻译为学术简体中文；如有公式请使用 LaTeX ($...$ / $$...$$) 还原。",
  };
  const glossNote =
    glossary.length > 0
      ? "\n参考术语表：" +
        glossary
          .slice(0, 30)
          .map((g) => `${g.term}=${g.translation}`)
          .join("；")
      : "";
  return chatStream(
    cfg,
    [
      {
        role: "user",
        content: prompts[mode] + glossNote,
        images: [{ mimeType: "image/png", base64: base64Png }],
      },
    ],
    onDelta,
    { temperature: 0.1, signal }
  );
}

export async function extractMetadataWithLlm(
  firstTwoPages: string,
  cfg: ResolvedModelConfig
): Promise<{
  title: string;
  authors: string[];
  journal: string;
  year: number | null;
  abstract: string;
} | null> {
  const sys =
    "从英文学术论文前两页文本中提取元数据，严格只输出 JSON（不要代码块），字段：" +
    'title (string), authors (string[]), journal (string, 期刊或会议名, 未知为空字符串), year (number|null), abstract (string)。';
  const raw = await chatComplete(
    cfg,
    [
      { role: "system", content: sys },
      { role: "user", content: firstTwoPages.slice(0, 6500) },
    ],
    0.0
  );
  const cleaned = raw.replace(/^```(?:json)?\s*/i, "").replace(/\s*```$/, "").trim();
  const obj = JSON.parse(cleaned);
  return {
    title: String(obj.title || "").trim(),
    authors: Array.isArray(obj.authors) ? obj.authors.map(String) : [],
    journal: String(obj.journal || "").trim(),
    year: typeof obj.year === "number" ? obj.year : null,
    abstract: String(obj.abstract || "").trim(),
  };
}

export async function generatePaperSummaryCards(
  paper: PaperDetail,
  pages: PaperPage[],
  cfg: ResolvedModelConfig
): Promise<AiSummaryCards> {
  const context =
    paper.full_text.length <= 55000
      ? paper.full_text
      : [
          ...pages.slice(0, 6),
          ...pages.slice(Math.max(6, pages.length - 3)),
        ]
          .map((p) => `[Page ${p.page_no}]\n${p.text}`)
          .join("\n\n")
          .slice(0, 55000);

  const sys =
    "你是顶级学术论文速读专家。请根据论文全文输出严格 JSON 对象（不要代码块），用精炼、高信息密度的简体中文填写以下 5 个字段（每项可用要点换行）：\n" +
    '- "background": 研究背景与意义\n' +
    '- "problem": 现有工作的核心痛点与本文要解决的问题\n' +
    '- "method": 提出的核心方法、架构与关键创新\n' +
    '- "findings": 主要实验设置、核心量化结论与消融发现\n' +
    '- "limitations": 论文局限性、适用边界与未来方向';
  const raw = await chatComplete(
    cfg,
    [
      { role: "system", content: sys },
      { role: "user", content: `论文标题：${paper.title}\n\n${context}` },
    ],
    0.2
  );
  const cleaned = raw.replace(/^```(?:json)?\s*/i, "").replace(/\s*```$/, "").trim();
  const obj = JSON.parse(cleaned);
  return {
    background: String(obj.background || ""),
    problem: String(obj.problem || ""),
    method: String(obj.method || ""),
    findings: String(obj.findings || ""),
    limitations: String(obj.limitations || ""),
  };
}

export async function chatWithPaperStream(
  paper: PaperDetail,
  pages: PaperPage[],
  history: ChatMessage[],
  question: string,
  cfg: ResolvedModelConfig,
  onDelta: (delta: string, full: string) => void,
  signal?: AbortSignal
): Promise<string> {
  let contextText = "";
  if (paper.full_text.length <= 55000) {
    contextText = paper.full_text;
  } else {
    // Long paper: retrieve most relevant pages via SQLite FTS5 + always include Page 1
    const retrieved = await searchPaperPages(paper.id, question, 6);
    const pageMap = new Map<number, PaperPage>();
    if (pages.length > 0) pageMap.set(pages[0].page_no, pages[0]);
    for (const p of retrieved) pageMap.set(p.page_no, p);
    const selected = Array.from(pageMap.values()).sort((a, b) => a.page_no - b.page_no);
    contextText = selected
      .map((p) => `[Page ${p.page_no}]\n${p.text}`)
      .join("\n\n")
      .slice(0, 55000);
  }

  const sys =
    "你是 PaperLoom 内置学术精读助手。请严格基于给定论文内容用清晰、准确的简体中文回答问题。\n" +
    "要求：\n" +
    "1. 回答中凡引用论文具体内容、实验数据或公式处，务必标注页码，格式严格使用 [Page N]（例如 [Page 3]），以便客户端生成一键跳转链接；\n" +
    "2. 公式请使用标准 LaTeX ($...$ 或 $$...$$)；\n" +
    "3. 若论文中未提及相关内容，请明确说明，不要臆造。\n\n" +
    `当前论文标题：${paper.title}\n\n论文内容：\n${contextText}`;

  const turns: ChatTurn[] = [
    { role: "system", content: sys },
    ...history.slice(-10).map((m) => ({ role: m.role, content: m.content })),
    { role: "user", content: question },
  ];
  return chatStream(cfg, turns, onDelta, { temperature: 0.25, signal });
}

export async function translateCaptionText(
  caption: string,
  cfg: ResolvedModelConfig,
  glossary: GlossaryEntry[]
): Promise<string> {
  const matched = matchGlossaryTerms(caption, glossary);
  const sys =
    "请将以下英文学术论文图注/表注精准翻译为简体中文，保留 Figure/Table 编号或译为“图/表”，只输出译文。" +
    buildGlossaryPromptSuffix(matched);
  return chatComplete(
    cfg,
    [
      { role: "system", content: sys },
      { role: "user", content: caption },
    ],
    0.1
  );
}

export async function generateMindmapMarkdown(
  paper: PaperDetail,
  pages: PaperPage[],
  cfg: ResolvedModelConfig
): Promise<string> {
  const context =
    paper.full_text.length <= 50000
      ? paper.full_text
      : [...pages.slice(0, 6), ...pages.slice(Math.max(6, pages.length - 3))]
          .map((p) => `[Page ${p.page_no}]\n${p.text}`)
          .join("\n\n")
          .slice(0, 50000);

  const sys =
    "你是学术文献思维导图专家。请把论文提炼成结构清晰、层级分明的 Markdown 思维导图（不要输出代码块）：\n" +
    "1. 第 1 行用 `# 简短中文标题（<=22字）` 作为中心根节点；\n" +
    "2. 用 5 个 `##` 一级分支：研究背景与痛点、核心方法框架、关键技术/公式、实验与主要结论、局限与启发；\n" +
    "3. 每个一级分支下写 2~4 条 `- 简练要点（每条不超过 22 字）`，必要时在二级要点下缩进两格写 `  - 细节点`；\n" +
    "4. 关键节点前可带来源页码链接 `[P.N](pl://jump?page=N)` 以便一键跳回原文。";

  const raw = await chatComplete(
    cfg,
    [
      { role: "system", content: sys },
      { role: "user", content: `论文标题：${paper.title}\n\n${context}` },
    ],
    0.25
  );
  return raw.replace(/^```(?:markdown|md)?\s*/i, "").replace(/\s*```$/, "").trim();
}

export async function analyzeFiguresStream(
  paperTitle: string,
  items: { id: string; page: number; caption: string; base64Png: string }[],
  cfg: ResolvedModelConfig,
  onDelta: (delta: string, full: string) => void,
  signal?: AbortSignal
): Promise<string> {
  const desc = items
    .map((it, i) => `图/表 ${i + 1}（${it.id}，位于 [Page ${it.page}]）图注：${it.caption || "无"}`)
    .join("\n");
  return chatStream(
    cfg,
    [
      {
        role: "user",
        content:
          `请结合论文《${paperTitle}》对以下 ${items.length} 张图表进行深度学术解读，逐一说明图表含义、关键实验数据/对比结论以及它们对论文论点的支撑作用：\n${desc}`,
        images: items.map((it) => ({ mimeType: "image/png", base64: it.base64Png })),
      },
    ],
    onDelta,
    { temperature: 0.2, signal }
  );
}
