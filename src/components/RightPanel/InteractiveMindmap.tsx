import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Download,
  Expand,
  Maximize2,
  Minimize2,
  Plus,
  Sparkles,
  Trash2,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import * as ipc from "../../services/ipc";
import { parseJumpUrl } from "../../services/markdownCodec";

export interface MindNode {
  id: string;
  text: string;
  jump?: { label: string; page: number; annoId?: number; rawLink: string };
  children: MindNode[];
}

const BRANCH_PALETTES = {
  sapphire: [
    { bg: "#eef2ff", border: "#4f46e5", text: "#312e81", line: "#4f46e5" },
    { bg: "#ecfeff", border: "#0891b2", text: "#155e75", line: "#06b6d4" },
    { bg: "#fffbeb", border: "#d97706", text: "#92400e", line: "#f59e0b" },
    { bg: "#f5f3ff", border: "#7c3aed", text: "#5b21b6", line: "#8b5cf6" },
    { bg: "#fff1f2", border: "#e11d48", text: "#9f1239", line: "#f43f5e" },
    { bg: "#f0fdfa", border: "#0d9488", text: "#115e59", line: "#14b8a6" },
  ],
  ocean: [
    { bg: "#eff6ff", border: "#2563eb", text: "#1e3a8a", line: "#3b82f6" },
    { bg: "#f0f9ff", border: "#0284c7", text: "#0c4a6e", line: "#0ea5e9" },
    { bg: "#eef2ff", border: "#4338ca", text: "#312e81", line: "#6366f1" },
    { bg: "#fdf4ff", border: "#a21caf", text: "#701a75", line: "#c026d3" },
    { bg: "#f0fdfa", border: "#0f766e", text: "#134e4a", line: "#14b8a6" },
  ],
  minimal: [{ bg: "#f8fafc", border: "#64748b", text: "#1e293b", line: "#94a3b8" }],
};

type PaletteKey = keyof typeof BRANCH_PALETTES;

const LINK_RE = /\[([^\]]+)\]\((pl:\/\/jump[^)]+)\)/;

function cleanMarkdownFormatting(raw: string): string {
  return raw
    // Strip leading stray markdown heading hashes inside text
    .replace(/^#{1,6}\s*/, "")
    .replace(/\*\*(.+?)\*\*/g, "$1")
    .replace(/__(.+?)__/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    // Convert common LaTeX math snippets to clean human-readable Unicode for SVG cards
    .replace(/\\frac\{([^{}]+)\}\{([^{}]+)\}/g, "($1)/($2)")
    .replace(/\\(?:mathbf|mathrm|mathcal|text|boldsymbol)\{([^{}]+)\}/g, "$1")
    .replace(/\\(?:mathbf|mathrm)\s+([A-Za-z])/g, "$1")
    .replace(/\\phi\b/g, "φ")
    .replace(/\\alpha\b/g, "α")
    .replace(/\\beta\b/g, "β")
    .replace(/\\gamma\b/g, "γ")
    .replace(/\\sigma\b/g, "σ")
    .replace(/\\lambda\b/g, "λ")
    .replace(/\\theta\b/g, "θ")
    .replace(/\\mu\b/g, "μ")
    .replace(/\\sum\b/g, "Σ")
    .replace(/\\exp\b/g, "exp")
    .replace(/\\times\b/g, "×")
    .replace(/\\cdot\b/g, "·")
    .replace(/\\leq\b/g, "≤")
    .replace(/\\geq\b/g, "≥")
    .replace(/\\approx\b/g, "≈")
    .replace(/\\\|/g, "‖")
    .replace(/\\(?:left|right|!|,|;|quad|qquad)\b/g, "")
    .replace(/\\\[|\\\]|\\\(|\\\)/g, "")
    .replace(/\$\$([^$]+)\$\$/g, "$1")
    .replace(/\$([^$]+)\$/g, "$1")
    .replace(/\\!/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

function parseLineToNodeText(raw: string): {
  text: string;
  jump?: { label: string; page: number; annoId?: number; rawLink: string };
} {
  const m = raw.match(LINK_RE);
  if (!m) return { text: cleanMarkdownFormatting(raw) };
  const parsed = parseJumpUrl(m[2]);
  const cleanText = cleanMarkdownFormatting(raw.replace(LINK_RE, "")) || m[1];
  return {
    text: cleanText,
    jump: parsed
      ? { label: m[1], page: parsed.page, annoId: parsed.annoId, rawLink: m[0] }
      : undefined,
  };
}

/**
 * Recover flattened notes where inline "## Title" / "### Sub" / " - item" got squished onto one line!
 */
function preprocessMarkdownLines(markdown: string): string[] {
  const rawLines = markdown.split(/\r?\n/);
  const expanded: string[] = [];

  for (const raw of rawLines) {
    const trimmed = raw.trim();
    if (!trimmed) continue;

    // Detect flattened line that contains embedded "## " or "### " markers
    if (/(?:^|\s)#{2,4}\s+/.test(trimmed) && !/^#{1,6}\s+[^#]+$/.test(trimmed)) {
      // Extract leading [Label](pl://jump?...) if present as a section heading
      let rest = trimmed.replace(/^[-*+]\s+/, "");
      const linkLead = rest.match(/^(\[[^\]]+\]\(pl:\/\/jump[^)]+\))\s*(.*)$/);
      if (linkLead) {
        expanded.push(`## ${linkLead[1]}`);
        rest = linkLead[2];
      }
      // Split inline headings and inline bullet delimiters into proper nested lines
      // IMPORTANT: do NOT split numbered prefix right after "## " (e.g. "## 1. 图表核心定位")!
      const restored = rest
        .replace(/\s+(#{2,4})\s+/g, "\n$1 ")
        .replace(/\s+-\s+(?=\S)/g, "\n- ")
        .replace(/(?<!#)\s+(\d+)\.\s+(?=\*\*|[\u4e00-\u9fffA-Za-z])/g, "\n- ");
      for (const sub of restored.split("\n")) {
        const s = sub.trim();
        // Drop bare orphan heading markers like "##" or "###" with no title text
        if (!s || /^#{1,6}$/.test(s)) continue;
        expanded.push(s);
      }
      continue;
    }

    if (/^#{1,6}$/.test(trimmed)) continue;
    expanded.push(raw);
  }

  return expanded;
}

/**
 * Split overly long leaf paragraphs (> 68 chars with multiple clauses) into a concise parent card + compact child leaves
 * so NO mindmap node ever becomes a giant vertical wall of text!
 */
function normalizeLongLeafNodes(node: MindNode, nextId: () => string, depth: number): void {
  for (const ch of node.children) {
    normalizeLongLeafNodes(ch, nextId, depth + 1);
  }
  if (depth >= 1 && node.children.length === 0 && node.text.length > 68) {
    // Check for "短标题：详细解释..." or "短标题 - 详细解释..."
    const colonMatch = node.text.match(/^([^：:。；;]{2,26})[：:]\s*(.+)$/);
    const dashMatch = node.text.match(/^([^—\-。；;]{2,26})\s+[—\-]\s+(.+)$/);
    if (colonMatch) {
      node.text = colonMatch[1].trim();
      const sentences = colonMatch[2]
        .split(/[。；;]+/)
        .map((s) => s.trim())
        .filter((s) => s.length >= 2);
      if (sentences.length > 0) {
        node.children = sentences.slice(0, 5).map((s) => ({
          id: nextId(),
          text: s.length > 56 ? `${s.slice(0, 54)}…` : s,
          children: [],
        }));
        return;
      }
    } else if (dashMatch) {
      node.text = dashMatch[1].trim();
      const sentences = dashMatch[2]
        .split(/[。；;]+/)
        .map((s) => s.trim())
        .filter((s) => s.length >= 2);
      if (sentences.length > 0) {
        node.children = sentences.slice(0, 5).map((s) => ({
          id: nextId(),
          text: s.length > 56 ? `${s.slice(0, 54)}…` : s,
          children: [],
        }));
        return;
      }
    }

    // Multi-sentence long block -> first concise phrase as node, rest as child bullets
    const sentences = node.text
      .split(/[。；;]+/)
      .map((s) => s.trim())
      .filter((s) => s.length >= 2);
    if (sentences.length >= 2) {
      const head = sentences[0];
      node.text = head.length > 42 ? `${head.slice(0, 40)}…` : head;
      node.children = sentences.slice(1, 5).map((s) => ({
        id: nextId(),
        text: s.length > 54 ? `${s.slice(0, 52)}…` : s,
        children: [],
      }));
    } else if (node.text.length > 72) {
      node.text = `${node.text.slice(0, 68)}…`;
    }
  }
}

/**
 * Parse Markdown (headings #, ##, ### + nested bullet/numbered lists) into a true hierarchical mindmap tree.
 */
export function markdownToMindTree(markdown: string, fallbackTitle: string): MindNode {
  const lines = preprocessMarkdownLines(markdown);
  let seq = 0;
  const nextId = () => `mn_${++seq}`;

  const shortRoot =
    fallbackTitle && fallbackTitle.length > 34
      ? `${fallbackTitle.slice(0, 32)}…`
      : fallbackTitle || "文献思维导图";
  const root: MindNode = { id: "root", text: shortRoot, children: [] };
  if (lines.length === 0) return root;

  const stack: { level: number; node: MindNode }[] = [{ level: 0, node: root }];
  let currentHeadingLevel = 1;
  let rootSetFromH1 = false;

  for (const rawLine of lines) {
    const hMatch = rawLine.match(/^\s*(#{1,6})\s+(.+)$/);
    if (hMatch) {
      const hLevel = hMatch[1].length;
      const parsed = parseLineToNodeText(hMatch[2]);
      if (!parsed.text || /^#{1,6}$/.test(parsed.text)) continue;
      if (hLevel === 1 && !rootSetFromH1 && root.children.length === 0) {
        root.text = parsed.text;
        root.jump = parsed.jump;
        rootSetFromH1 = true;
        currentHeadingLevel = 1;
        continue;
      }
      const effectiveLevel = hLevel === 1 ? 2 : hLevel;
      while (stack.length > 1 && stack[stack.length - 1].level >= effectiveLevel) {
        stack.pop();
      }
      const node: MindNode = { id: nextId(), text: parsed.text, jump: parsed.jump, children: [] };
      stack[stack.length - 1].node.children.push(node);
      stack.push({ level: effectiveLevel, node });
      currentHeadingLevel = effectiveLevel;
      continue;
    }

    const listMatch = rawLine.match(/^(\s*)(?:[-*+]|\d+\.)\s+(?:\[[ xX]\]\s+)?(.+)$/);
    if (listMatch) {
      const indentSpaces = listMatch[1].replace(/\t/g, "  ").length;
      const indentDepth = Math.floor(indentSpaces / 2);
      const effectiveLevel = currentHeadingLevel + 1 + indentDepth;
      const parsed = parseLineToNodeText(listMatch[2]);
      while (stack.length > 1 && stack[stack.length - 1].level >= effectiveLevel) {
        stack.pop();
      }
      const node: MindNode = { id: nextId(), text: parsed.text, jump: parsed.jump, children: [] };
      stack[stack.length - 1].node.children.push(node);
      stack.push({ level: effectiveLevel, node });
      continue;
    }

    const cleaned = rawLine.replace(/^>\s*/, "").trim();
    if (!cleaned) continue;
    // Also allow pure pl:// OR legacy notes seamlessly during parse
    const parsed = parseLineToNodeText(cleaned);
    if (!parsed.text || /^#{1,6}$/.test(parsed.text)) continue;
    const effectiveLevel = currentHeadingLevel + 1;
    while (stack.length > 1 && stack[stack.length - 1].level >= effectiveLevel) {
      stack.pop();
    }
    const node: MindNode = { id: nextId(), text: parsed.text, jump: parsed.jump, children: [] };
    stack[stack.length - 1].node.children.push(node);
  }

  normalizeLongLeafNodes(root, nextId, 0);
  return root;
}

export function mindTreeToMarkdown(root: MindNode): string {
  const out: string[] = [];
  const formatText = (n: MindNode) => (n.jump ? `${n.jump.rawLink} ${n.text}`.trim() : n.text);

  out.push(`# ${formatText(root)}`);

  const walk = (nodes: MindNode[], depth: number) => {
    for (const n of nodes) {
      if (depth === 1) {
        out.push("");
        out.push(`## ${formatText(n)}`);
      } else if (depth === 2) {
        out.push(`- ${formatText(n)}`);
      } else {
        const indent = "  ".repeat(depth - 2);
        out.push(`${indent}- ${formatText(n)}`);
      }
      if (n.children.length > 0) {
        walk(n.children, depth + 1);
      }
    }
  };
  walk(root.children, 1);
  return out.join("\n").trim() + "\n";
}

// ---------- Deterministic Tidy Tree Layout Engine ----------

interface LayoutNode {
  node: MindNode;
  depth: number;
  branchIndex: number;
  x: number;
  y: number;
  w: number;
  h: number;
  lines: string[];
  collapsed: boolean;
  hiddenChildCount: number;
  children: LayoutNode[];
}

function wrapCardText(text: string, maxCharsPerLine: number): string[] {
  const words = text.match(/[A-Za-z0-9_./:-]+(?:\s+)?|\s+|./g) ?? [text];
  const lines: string[] = [];
  let cur = "";
  let curLen = 0;

  for (const w of words) {
    const wLen = Array.from(w).reduce((acc, ch) => acc + (ch.charCodeAt(0) > 255 ? 1 : 0.56), 0);
    if (curLen + wLen > maxCharsPerLine && cur.trim()) {
      lines.push(cur.trim());
      cur = w.trimStart();
      curLen = Array.from(cur).reduce((acc, ch) => acc + (ch.charCodeAt(0) > 255 ? 1 : 0.56), 0);
    } else {
      cur += w;
      curLen += wLen;
    }
  }
  if (cur.trim()) lines.push(cur.trim());
  // Never let a single card exceed 4 lines vertically
  if (lines.length > 4) {
    const trimmed = lines.slice(0, 4);
    trimmed[3] = trimmed[3].slice(0, Math.max(2, trimmed[3].length - 1)) + "…";
    return trimmed;
  }
  return lines.length > 0 ? lines : [text || "新节点"];
}

function measureCard(node: MindNode, depth: number): { w: number; h: number; lines: string[] } {
  const maxCols = depth === 0 ? 16 : depth === 1 ? 15 : 21;
  const lines = wrapCardText(node.text, maxCols);
  const longestVisual = Math.max(
    ...lines.map((l) =>
      Array.from(l).reduce((acc, ch) => acc + (ch.charCodeAt(0) > 255 ? 1 : 0.56), 0)
    ),
    4
  );
  const charPx = depth === 0 ? 14 : depth === 1 ? 12.8 : 11.8;
  const lineH = depth === 0 ? 21 : depth === 1 ? 19.5 : 18;
  const padX = depth === 0 ? 30 : 24;
  const padY = depth === 0 ? 18 : 13;
  const jumpExtra = node.jump ? 42 : 0;
  const w = Math.max(88, Math.min(295, Math.ceil(longestVisual * charPx + padX + jumpExtra)));
  const h = Math.max(depth === 0 ? 42 : 30, Math.ceil(lines.length * lineH + padY));
  return { w, h, lines };
}

function computeTreeLayout(
  root: MindNode,
  collapsedIds: Record<string, boolean>
): { layoutRoot: LayoutNode; width: number; height: number } {
  const H_GAP = 50;
  const V_GAP = 12;

  const build = (node: MindNode, depth: number, branchIndex: number): LayoutNode => {
    const { w, h, lines } = measureCard(node, depth);
    const collapsed = Boolean(collapsedIds[node.id]) && node.children.length > 0;
    const kids = collapsed
      ? []
      : node.children.map((ch, idx) => build(ch, depth + 1, depth === 0 ? idx : branchIndex));
    return {
      node,
      depth,
      branchIndex,
      x: 0,
      y: 0,
      w,
      h,
      lines,
      collapsed,
      hiddenChildCount: collapsed ? node.children.length : 0,
      children: kids,
    };
  };

  const layoutRoot = build(root, 0, 0);

  const subtreeH = new Map<LayoutNode, number>();
  const calcH = (ln: LayoutNode): number => {
    if (ln.children.length === 0) {
      subtreeH.set(ln, ln.h);
      return ln.h;
    }
    const sumKids =
      ln.children.reduce((acc, c) => acc + calcH(c), 0) + V_GAP * (ln.children.length - 1);
    const total = Math.max(ln.h, sumKids);
    subtreeH.set(ln, total);
    return total;
  };
  const totalHeight = calcH(layoutRoot);

  let maxX = 0;
  const assign = (ln: LayoutNode, x: number, topY: number) => {
    const sh = subtreeH.get(ln) ?? ln.h;
    ln.x = x;
    ln.y = topY + (sh - ln.h) / 2;
    maxX = Math.max(maxX, ln.x + ln.w);

    if (ln.children.length > 0) {
      const kidsTotal =
        ln.children.reduce((acc, c) => acc + (subtreeH.get(c) ?? c.h), 0) +
        V_GAP * (ln.children.length - 1);
      let curY = topY + (sh - kidsTotal) / 2;
      for (const ch of ln.children) {
        const chH = subtreeH.get(ch) ?? ch.h;
        assign(ch, x + ln.w + H_GAP, curY);
        curY += chH + V_GAP;
      }
    }
  };

  const PAD = 42;
  assign(layoutRoot, PAD, PAD);
  return {
    layoutRoot,
    width: maxX + PAD + 44,
    height: totalHeight + PAD * 2,
  };
}

// ---------- Component ----------

interface Props {
  markdown: string;
  paperTitle: string;
  onChangeMarkdown: (nextMd: string) => void;
  onJumpToPdf: (page: number, annoId?: number) => void;
  onAiGenerateMindmap?: () => void;
  generatingAi?: boolean;
}

export const InteractiveMindmap: React.FC<Props> = ({
  markdown,
  paperTitle,
  onChangeMarkdown,
  onJumpToPdf,
  onAiGenerateMindmap,
  generatingAi,
}) => {
  const tree = useMemo(() => markdownToMindTree(markdown, paperTitle), [markdown, paperTitle]);

  const [paletteKey, setPaletteKey] = useState<PaletteKey>("sapphire");
  const [collapsedIds, setCollapsedIds] = useState<Record<string, boolean>>({});
  const [selectedId, setSelectedId] = useState<string | null>("root");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState("");
  const [fullscreen, setFullscreen] = useState(false);

  const wrapRef = useRef<HTMLDivElement>(null);
  const svgRef = useRef<SVGSVGElement>(null);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 16, y: 16 });
  const dragRef = useRef<{ sx: number; sy: number; ox: number; oy: number } | null>(null);

  const { layoutRoot, width, height } = useMemo(
    () => computeTreeLayout(tree, collapsedIds),
    [tree, collapsedIds]
  );

  const fitCanvas = () => {
    const el = wrapRef.current;
    if (!el) return;
    const cw = el.clientWidth;
    const ch = el.clientHeight;
    if (cw <= 0 || ch <= 0) return;
    const s = Math.max(0.4, Math.min(1.15, Math.min((cw - 24) / width, (ch - 24) / height)));
    setZoom(Number(s.toFixed(2)));
    setPan({
      x: Math.max(12, Math.round((cw - width * s) / 2)),
      y: Math.max(12, Math.round((ch - height * s) / 2)),
    });
  };

  useEffect(() => {
    const t = window.setTimeout(fitCanvas, 50);
    return () => window.clearTimeout(t);
  }, [tree.text, tree.children.length, fullscreen]);

  const cloneTree = (n: MindNode): MindNode => ({
    ...n,
    children: n.children.map(cloneTree),
  });

  const commitTree = (nextRoot: MindNode) => {
    onChangeMarkdown(mindTreeToMarkdown(nextRoot));
  };

  const addChildNode = (parentId: string) => {
    const copy = cloneTree(tree);
    const walk = (n: MindNode): boolean => {
      if (n.id === parentId) {
        n.children.push({ id: `new_${Date.now()}`, text: "新分支要点", children: [] });
        return true;
      }
      return n.children.some(walk);
    };
    if (walk(copy)) {
      setCollapsedIds((c) => ({ ...c, [parentId]: false }));
      commitTree(copy);
    }
  };

  const deleteNodeById = (targetId: string) => {
    if (targetId === "root") return;
    const copy = cloneTree(tree);
    const walk = (n: MindNode): boolean => {
      const idx = n.children.findIndex((c) => c.id === targetId);
      if (idx !== -1) {
        n.children.splice(idx, 1);
        return true;
      }
      return n.children.some(walk);
    };
    if (walk(copy)) {
      setSelectedId("root");
      commitTree(copy);
    }
  };

  const updateNodeText = (targetId: string, newText: string) => {
    const trimmed = newText.trim();
    if (!trimmed) return;
    const copy = cloneTree(tree);
    const walk = (n: MindNode): boolean => {
      if (n.id === targetId) {
        n.text = trimmed;
        return true;
      }
      return n.children.some(walk);
    };
    if (walk(copy)) {
      commitTree(copy);
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && fullscreen) {
        setFullscreen(false);
        return;
      }
      if (editingId || !selectedId) return;
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (e.key === "Tab") {
        e.preventDefault();
        addChildNode(selectedId);
      } else if (e.key === "Delete") {
        if (selectedId !== "root") {
          e.preventDefault();
          deleteNodeById(selectedId);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedId, editingId, tree, fullscreen]);

  const handleExportSvg = async () => {
    if (!svgRef.current) return;
    const safe = (paperTitle || "mindmap").replace(/[\\/:*?"<>|]/g, "_").slice(0, 50);
    const dest = await ipc.pickSaveFileDialog(`${safe}_思维导图.svg`, "SVG 矢量图", ["svg"]);
    if (!dest) return;
    const clone = svgRef.current.cloneNode(true) as SVGSVGElement;
    clone.setAttribute("xmlns", "http://www.w3.org/2000/svg");
    clone.setAttribute("width", String(width));
    clone.setAttribute("height", String(height));
    clone.setAttribute("viewBox", `0 0 ${width} ${height}`);
    const g = clone.querySelector("g[data-viewport]");
    if (g) g.setAttribute("transform", "translate(0,0) scale(1)");
    await ipc.exportTextFile(new XMLSerializer().serializeToString(clone), dest);
  };

  const collapseToLevel1 = () => {
    const map: Record<string, boolean> = {};
    for (const ch of tree.children) {
      if (ch.children.length > 0) map[ch.id] = true;
    }
    setCollapsedIds(map);
  };

  const palette = BRANCH_PALETTES[paletteKey];

  const edges: { key: string; d: string; color: string }[] = [];
  const flatNodes: LayoutNode[] = [];
  const traverse = (ln: LayoutNode) => {
    flatNodes.push(ln);
    for (const ch of ln.children) {
      const col = palette[ch.branchIndex % palette.length].line;
      const x1 = ln.x + ln.w;
      const y1 = ln.y + ln.h / 2;
      const x2 = ch.x;
      const y2 = ch.y + ch.h / 2;
      const midX = (x1 + x2) / 2;
      edges.push({
        key: `${ln.node.id}->${ch.node.id}`,
        d: `M ${x1} ${y1} C ${midX} ${y1}, ${midX} ${y2}, ${x2} ${y2}`,
        color: col,
      });
      traverse(ch);
    }
  };
  traverse(layoutRoot);

  const innerContent = (
    <div
      className={`flex flex-col bg-slate-50 dark:bg-slate-950 select-none ${
        fullscreen
          ? "fixed inset-4 z-50 rounded-2xl border border-slate-300 dark:border-slate-700 shadow-2xl overflow-hidden"
          : "w-full h-full"
      }`}
    >
      {/* Mindmap Toolbar */}
      <div className="px-2.5 py-1.5 border-b border-slate-200 dark:border-slate-800 bg-white dark:bg-slate-900 flex items-center justify-between gap-1.5 flex-wrap text-[11px] shrink-0">
        <div className="flex items-center gap-1">
          {onAiGenerateMindmap && (
            <button
              disabled={generatingAi}
              onClick={onAiGenerateMindmap}
              className="h-6 px-2 rounded-md bg-indigo-600 hover:bg-indigo-700 disabled:opacity-50 text-white font-medium flex items-center gap-1"
            >
              <Sparkles className={`w-3 h-3 ${generatingAi ? "animate-spin" : ""}`} />
              {generatingAi ? "生成中..." : "AI 一键生成导图"}
            </button>
          )}
          <button
            onClick={() => selectedId && addChildNode(selectedId)}
            title="给选中节点添加子节点 (Tab)"
            className="h-6 px-1.5 rounded border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800 flex items-center gap-0.5"
          >
            <Plus className="w-3 h-3" /> 子节点
          </button>
          {selectedId && selectedId !== "root" && (
            <button
              onClick={() => deleteNodeById(selectedId)}
              title="删除选中节点 (Delete)"
              className="h-6 px-1.5 rounded border border-red-200 dark:border-red-900 text-red-600 hover:bg-red-50 flex items-center gap-0.5"
            >
              <Trash2 className="w-3 h-3" />
            </button>
          )}
        </div>

        <div className="flex items-center gap-1">
          <select
            value={paletteKey}
            onChange={(e) => setPaletteKey(e.target.value as PaletteKey)}
            className="h-6 px-1 rounded border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800 text-[11px]"
          >
            <option value="sapphire">靛蓝科研</option>
            <option value="ocean">深海蓝紫</option>
            <option value="minimal">极简灰白</option>
          </select>
          <button
            onClick={() => setCollapsedIds({})}
            title="展开全部节点"
            className="h-6 px-1.5 rounded border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            展开
          </button>
          <button
            onClick={collapseToLevel1}
            title="折叠到一级分支"
            className="h-6 px-1.5 rounded border border-slate-200 dark:border-slate-700 hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            <Minimize2 className="w-3 h-3" />
          </button>
          <button
            onClick={() => setZoom((z) => Math.max(0.3, Number((z - 0.12).toFixed(2))))}
            className="p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            <ZoomOut className="w-3.5 h-3.5" />
          </button>
          <span className="font-mono w-9 text-center text-[10px]">{Math.round(zoom * 100)}%</span>
          <button
            onClick={() => setZoom((z) => Math.min(2.2, Number((z + 0.12).toFixed(2))))}
            className="p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            <ZoomIn className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={fitCanvas}
            title="适配居中"
            className="p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            <Maximize2 className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={handleExportSvg}
            title="导出高清矢量 SVG"
            className="p-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            <Download className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => setFullscreen((v) => !v)}
            title={fullscreen ? "退出全屏导图 (ESC)" : "全屏展开思维导图"}
            className="h-6 px-1.5 rounded border border-indigo-200 dark:border-indigo-800 bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 flex items-center gap-0.5"
          >
            {fullscreen ? <X className="w-3.5 h-3.5" /> : <Expand className="w-3 h-3" />}
            <span>{fullscreen ? "退出" : "全屏"}</span>
          </button>
        </div>
      </div>

      {/* Interactive Pan/Zoom Mindmap Canvas */}
      <div
        ref={wrapRef}
        onWheel={(e) => {
          e.preventDefault();
          const delta = e.deltaY < 0 ? 0.08 : -0.08;
          setZoom((z) => Math.max(0.3, Math.min(2.2, Number((z + delta).toFixed(2)))));
        }}
        onMouseDown={(e) => {
          if (e.button !== 0) return;
          dragRef.current = { sx: e.clientX, sy: e.clientY, ox: pan.x, oy: pan.y };
        }}
        onMouseMove={(e) => {
          if (!dragRef.current) return;
          setPan({
            x: dragRef.current.ox + (e.clientX - dragRef.current.sx),
            y: dragRef.current.oy + (e.clientY - dragRef.current.sy),
          });
        }}
        onMouseUp={() => {
          dragRef.current = null;
        }}
        onMouseLeave={() => {
          dragRef.current = null;
        }}
        className="flex-1 overflow-hidden relative cursor-grab active:cursor-grabbing"
        style={{
          backgroundImage:
            "radial-gradient(circle, rgba(148,163,184,0.28) 1px, transparent 1px)",
          backgroundSize: "20px 20px",
        }}
      >
        <svg ref={svgRef} className="w-full h-full">
          <g data-viewport transform={`translate(${pan.x}, ${pan.y}) scale(${zoom})`}>
            {edges.map((ed) => (
              <path
                key={ed.key}
                d={ed.d}
                fill="none"
                stroke={ed.color}
                strokeWidth={2}
                strokeOpacity={0.78}
              />
            ))}

            {flatNodes.map((ln) => {
              const isRoot = ln.depth === 0;
              const isLevel1 = ln.depth === 1;
              const style = palette[ln.branchIndex % palette.length];
              const isSelected = selectedId === ln.node.id;
              const isEditing = editingId === ln.node.id;
              const hasKids = ln.node.children.length > 0;

              const fill = isRoot ? "#4338ca" : isLevel1 ? style.bg : "#ffffff";
              const stroke = isSelected
                ? "#0f172a"
                : isRoot
                  ? "#3730a3"
                  : isLevel1
                    ? style.border
                    : "#cbd5e1";
              const textColor = isRoot ? "#ffffff" : isLevel1 ? style.text : "#1e293b";
              const fontSize = isRoot ? 13.5 : isLevel1 ? 12.2 : 11.2;
              const lineH = isRoot ? 20 : isLevel1 ? 18.5 : 17;

              return (
                <g
                  key={ln.node.id}
                  transform={`translate(${ln.x}, ${ln.y})`}
                  onMouseDown={(e) => e.stopPropagation()}
                  onClick={() => setSelectedId(ln.node.id)}
                  onDoubleClick={() => {
                    setEditingId(ln.node.id);
                    setEditDraft(ln.node.text);
                  }}
                  className="cursor-pointer"
                >
                  <rect
                    width={ln.w}
                    height={ln.h}
                    rx={isRoot ? 12 : isLevel1 ? 10 : 7}
                    fill={fill}
                    stroke={stroke}
                    strokeWidth={isSelected ? 2.4 : isRoot || isLevel1 ? 1.6 : 1.1}
                  />
                  {ln.depth >= 2 && (
                    <rect x={0} y={0} width={4} height={ln.h} rx={2} fill={style.border} />
                  )}

                  {isEditing ? (
                    <foreignObject x={6} y={4} width={ln.w - 12} height={ln.h - 8}>
                      <input
                        autoFocus
                        value={editDraft}
                        onChange={(e) => setEditDraft(e.target.value)}
                        onBlur={() => {
                          updateNodeText(ln.node.id, editDraft);
                          setEditingId(null);
                        }}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            updateNodeText(ln.node.id, editDraft);
                            setEditingId(null);
                          } else if (e.key === "Escape") {
                            setEditingId(null);
                          }
                        }}
                        className="w-full h-full px-1.5 text-xs rounded bg-white text-slate-900 border border-indigo-500 focus:outline-none"
                      />
                    </foreignObject>
                  ) : (
                    <>
                      {ln.lines.map((lineText, idx) => (
                        <text
                          key={idx}
                          x={ln.depth >= 2 ? 12 : 14}
                          y={
                            (ln.h - ln.lines.length * lineH) / 2 +
                            idx * lineH +
                            fontSize * 0.92
                          }
                          fill={textColor}
                          fontSize={fontSize}
                          fontWeight={isRoot || isLevel1 ? 600 : 400}
                          fontFamily='"Microsoft YaHei UI", "Segoe UI", sans-serif'
                        >
                          {lineText}
                        </text>
                      ))}

                      {ln.node.jump && (
                        <g
                          transform={`translate(${ln.w - 44}, ${Math.max(4, ln.h / 2 - 9)})`}
                          onClick={(e) => {
                            e.stopPropagation();
                            onJumpToPdf(ln.node.jump!.page, ln.node.jump!.annoId);
                            setFullscreen(false);
                          }}
                          className="cursor-pointer"
                        >
                          <rect
                            width={38}
                            height={18}
                            rx={9}
                            fill={isRoot ? "#ffffff" : "#e0e7ff"}
                            stroke="#4f46e5"
                            strokeWidth={0.8}
                          />
                          <text
                            x={19}
                            y={12.5}
                            textAnchor="middle"
                            fontSize={10}
                            fontWeight={600}
                            fill="#3730a3"
                          >
                            P.{ln.node.jump.page}
                          </text>
                        </g>
                      )}
                    </>
                  )}

                  {hasKids && (
                    <g
                      transform={`translate(${ln.w + 8}, ${ln.h / 2})`}
                      onClick={(e) => {
                        e.stopPropagation();
                        setCollapsedIds((prev) => ({
                          ...prev,
                          [ln.node.id]: !prev[ln.node.id],
                        }));
                      }}
                      className="cursor-pointer"
                    >
                      <circle
                        r={9}
                        fill={ln.collapsed ? style.border : "#ffffff"}
                        stroke={style.border}
                        strokeWidth={1.5}
                      />
                      <text
                        y={3.5}
                        textAnchor="middle"
                        fontSize={10}
                        fontWeight={700}
                        fill={ln.collapsed ? "#ffffff" : style.border}
                      >
                        {ln.collapsed ? `+${ln.hiddenChildCount}` : "−"}
                      </text>
                    </g>
                  )}
                </g>
              );
            })}
          </g>
        </svg>

        <div className="absolute bottom-2 left-3 text-[10px] text-slate-400 pointer-events-none">
          滚轮缩放 · 拖拽画布平移 · 双击节点改字 · Tab 加子节点 · 点「全屏」看全景导图
        </div>
      </div>
    </div>
  );

  if (fullscreen) {
    return (
      <>
        <div
          onClick={() => setFullscreen(false)}
          className="fixed inset-0 bg-black/45 backdrop-blur-[1px] z-40"
        />
        {innerContent}
      </>
    );
  }
  return innerContent;
};
