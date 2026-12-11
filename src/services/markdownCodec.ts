import katex from "katex";
import { marked } from "marked";
import TurndownService from "turndown";

marked.setOptions({
  gfm: true,
  breaks: true,
});

const turndown = new TurndownService({
  headingStyle: "atx",
  bulletListMarker: "-",
  codeBlockStyle: "fenced",
  emDelimiter: "*",
});

// Preserve pl:// bidirectional jump links cleanly
turndown.addRule("plJumpLink", {
  filter: (node) =>
    node.nodeName === "A" && Boolean((node as HTMLAnchorElement).getAttribute("href")?.startsWith("pl://")),
  replacement: (content, node) => {
    const href = (node as HTMLAnchorElement).getAttribute("href") ?? "";
    return `[${content}](${href})`;
  },
});

// Preserve task list items cleanly
turndown.addRule("taskListItem", {
  filter: (node) =>
    node.nodeName === "LI" && (node as HTMLElement).getAttribute("data-type") === "taskItem",
  replacement: (content, node) => {
    const checked = (node as HTMLElement).getAttribute("data-checked") === "true";
    const cleaned = content.trim().replace(/\n+/g, "\n  ");
    return `- [${checked ? "x" : " "}] ${cleaned}\n`;
  },
});

export function markdownToHtml(md: string): string {
  if (!md || !md.trim()) return "<p></p>";
  return marked.parse(md, { async: false }) as string;
}

export function htmlToMarkdown(html: string): string {
  if (!html || html === "<p></p>") return "";
  return turndown.turndown(html).trim();
}

export function buildJumpUrl(params: { page: number; annoId?: number; figId?: string }): string {
  const qs = new URLSearchParams();
  qs.set("page", String(params.page));
  if (params.annoId !== undefined) qs.set("anno", String(params.annoId));
  if (params.figId) qs.set("fig", params.figId);
  return `pl://jump?${qs.toString()}`;
}

export function parseJumpUrl(href: string): { page: number; annoId?: number; figId?: string } | null {
  if (!href.startsWith("pl://jump")) return null;
  try {
    const u = new URL(href.replace("pl://", "https://paperloom.local/"));
    const page = Number(u.searchParams.get("page") || "1");
    if (!Number.isFinite(page) || page < 1) return null;
    const annoRaw = u.searchParams.get("anno");
    const annoId = annoRaw ? Number(annoRaw) : undefined;
    const figId = u.searchParams.get("fig") || undefined;
    return { page, annoId: Number.isFinite(annoId) ? annoId : undefined, figId };
  } catch {
    return null;
  }
}

/**
 * Render Markdown containing LaTeX ($...$, $$...$$, \[...\], \(...\)) and clickable [Page N] pills into safe HTML.
 */
export function renderRichAcademicMarkdown(md: string): string {
  if (!md) return "";
  const placeholders: string[] = [];
  const stash = (html: string) => {
    const idx = placeholders.length;
    placeholders.push(html);
    return `@@PL_MATH_${idx}@@`;
  };

  let text = md;
  text = text.replace(/\$\$([\s\S]+?)\$\$/g, (_, expr: string) => {
    try {
      return stash(
        `<div class="my-2 overflow-x-auto">${katex.renderToString(expr.trim(), {
          displayMode: true,
          throwOnError: false,
        })}</div>`
      );
    } catch {
      return stash(`<pre>${expr}</pre>`);
    }
  });
  text = text.replace(/\\\[([\s\S]+?)\\\]/g, (_, expr: string) => {
    try {
      return stash(
        `<div class="my-2 overflow-x-auto">${katex.renderToString(expr.trim(), {
          displayMode: true,
          throwOnError: false,
        })}</div>`
      );
    } catch {
      return stash(`<pre>${expr}</pre>`);
    }
  });

  text = text.replace(/\\\((.+?)\\\)/g, (_, expr: string) => {
    try {
      return stash(katex.renderToString(expr.trim(), { displayMode: false, throwOnError: false }));
    } catch {
      return stash(`<code>${expr}</code>`);
    }
  });
  text = text.replace(/(?<!\$)\$(?!\$)([^$\n]+?)(?<!\$)\$(?!\$)/g, (_, expr: string) => {
    try {
      return stash(katex.renderToString(expr.trim(), { displayMode: false, throwOnError: false }));
    } catch {
      return stash(`<code>${expr}</code>`);
    }
  });

  // Turn [Page N] / [P.N] into clickable pl://jump links
  text = text.replace(
    /\[(?:Page|P\.?)\s*(\d+)\]/gi,
    (_, p: string) => `[P.${p}](pl://jump?page=${p})`
  );

  let html = marked.parse(text, { async: false }) as string;
  html = html.replace(/@@PL_MATH_(\d+)@@/g, (_, idx: string) => placeholders[Number(idx)] ?? "");
  return html;
}
