import { describe, expect, it } from "vitest";
import { cleanPdfSelectionText, matchGlossaryTerms } from "./llmClient";
import {
  buildJumpUrl,
  htmlToMarkdown,
  markdownToHtml,
  parseJumpUrl,
  renderRichAcademicMarkdown,
} from "./markdownCodec";
import { inferDisableTemp, inferVisionModel } from "../types";
import { markdownToMindTree, mindTreeToMarkdown } from "../components/RightPanel/InteractiveMindmap";

describe("PaperLoom frontend core helpers", () => {
  it("cleans hyphenated line breaks and soft newlines from PDF text layer", () => {
    const raw = "self-atten-\ntion mech-\r\nanisms improve\ntranslation   quality.";
    expect(cleanPdfSelectionText(raw)).toBe(
      "self-attention mechanisms improve translation quality."
    );
  });

  it("matches glossary entries case-insensitively and returns only hit subset", () => {
    const glossary = [
      { id: 1, term: "Self-Attention", translation: "自注意力机制", domain: "NLP" },
      { id: 2, term: "Ablation Study", translation: "消融实验", domain: "ML" },
      { id: 3, term: "Diffusion", translation: "扩散模型", domain: "CV" },
    ];
    const hits = matchGlossaryTerms("We run an ablation study on self-attention layers.", glossary);
    expect(hits.map((h) => h.term)).toEqual(["Self-Attention", "Ablation Study"]);
  });

  it("round-trips pl:// bidirectional jump URLs cleanly", () => {
    const url = buildJumpUrl({ page: 4, annoId: 19, figId: "fig_2" });
    expect(url).toBe("pl://jump?page=4&anno=19&fig=fig_2");
    expect(parseJumpUrl(url)).toEqual({ page: 4, annoId: 19, figId: "fig_2" });
    expect(parseJumpUrl("https://example.com")).toBeNull();
  });

  it("converts Markdown <-> HTML preserving pl:// jump links", () => {
    const md = "## 核心方法\n\n- [P.3 批注](pl://jump?page=3&anno=7) 关键结论";
    const html = markdownToHtml(md);
    expect(html).toContain('href="pl://jump?page=3&anno=7"');
    const back = htmlToMarkdown(html);
    expect(back).toContain("[P.3 批注](pl://jump?page=3&anno=7)");
    expect(back).toContain("## 核心方法");
  });

  it("renders KaTeX equations and clickable [Page N] jump links", () => {
    const html = renderRichAcademicMarkdown("公式 $E=mc^2$ 详见 [Page 5]。");
    expect(html).toContain("katex");
    expect(html).toContain('href="pl://jump?page=5"');
  });

  it("infers vision and reasoning model flags accurately", () => {
    expect(inferVisionModel("gpt-4o-mini")).toBe(true);
    expect(inferVisionModel("gemini-2.5-flash")).toBe(true);
    expect(inferVisionModel("claude-3-7-sonnet")).toBe(true);
    expect(inferVisionModel("deepseek-chat")).toBe(false);
    expect(inferDisableTemp("o3-mini")).toBe(true);
    expect(inferDisableTemp("gpt-4o")).toBe(false);
  });

  it("parses Markdown into a real hierarchical mindmap tree and serializes back cleanly", () => {
    const md = [
      "# 磁化矢量反演论文",
      "## 研究背景",
      "- [P.1](pl://jump?page=1) 强剩磁导致传统方法失效",
      "  - 岩浆管道识别困难",
      "## 核心方法",
      "- 高斯径向基函数参数化",
    ].join("\n");
    const tree = markdownToMindTree(md, "Fallback");
    expect(tree.text).toBe("磁化矢量反演论文");
    expect(tree.children).toHaveLength(2);
    expect(tree.children[0].text).toBe("研究背景");
    expect(tree.children[0].children[0].jump?.page).toBe(1);
    expect(tree.children[0].children[0].children[0].text).toBe("岩浆管道识别困难");

    const back = mindTreeToMarkdown(tree);
    expect(back).toContain("# 磁化矢量反演论文");
    expect(back).toContain("## 研究背景");
    expect(back).toContain("[P.1](pl://jump?page=1)");
  });

  it("recovers flattened inline headings and splits long paragraphs into compact mindmap branches", () => {
    const flattened =
      "# 文献笔记\n- [AI 文献速读总结](pl://jump?page=1) ## 研究背景 - 象山地区以镁铁质岩体为主 - 强剩磁干扰传统解释 ## 核心痛点 - 反演非唯一性高 ## 提出方法 - 提出 GRBF 参数化方法";
    const tree = markdownToMindTree(flattened, "Fallback");
    expect(tree.children.length).toBeGreaterThanOrEqual(3);
    const titles = tree.children.map((c) => c.text);
    expect(titles).toContain("研究背景");
    expect(titles).toContain("核心痛点");
    expect(titles).toContain("提出方法");
  });

  it("does not create orphan ## nodes and converts raw LaTeX into readable card text", () => {
    const raw =
      "# 文献笔记\n- [P.6 fig_1](pl://jump?page=6) ## 1. 图表核心定位 这是一张原理图 ## 2. 视觉要素 - 基函数可写为 \\(\\phi(\\mathbf{r})=\\exp\\!\\left(-\\frac{\\|r-r_c\\|^2}{\\sigma^2}\\right)\\)";
    const tree = markdownToMindTree(raw, "Fallback");
    const allTexts: string[] = [];
    const walk = (n: typeof tree) => {
      allTexts.push(n.text);
      n.children.forEach(walk);
    };
    walk(tree);
    expect(allTexts.some((t) => /^#{1,6}$/.test(t))).toBe(false);
    expect(allTexts.join(" ")).toContain("φ(r)=exp");
    expect(allTexts.join(" ")).not.toContain("\\mathbf");
    expect(allTexts.join(" ")).not.toContain("\\left");
  });
});
