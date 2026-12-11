import concurrent.futures
import hashlib
import json
import os
import re
import shutil
import threading
import time
from pathlib import Path
from typing import Any, Callable

import httpx
import pymupdf

BROWSER_UA = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)

MATH_FONT_RE = re.compile(
    r"(?:cmmi|cmsy|cmex|msam|msbm|stix[\w-]*math|cambria\s*math|symbol|mt\s*extra|euclid[\w-]*math|mathjax|lmmath|latinmodernmath)",
    re.IGNORECASE,
)

# Chinese punctuation that must NOT start a line
NO_LINE_START_CHARS = set("，。；：、！？）】》」』”’.,;:!?)]}%·—…")
# Opening punctuation that should NOT be stranded alone at line end
NO_LINE_END_CHARS = set("（【《「『“‘([{")


def _find_cjk_fonts(data_dir: Path | None = None) -> tuple[Path | None, Path | None]:
    """Locate bundled SourceHanSerifCN Regular & Bold (fallback to SourceHanSansCN or Windows fonts)."""
    regular_candidates: list[Path] = []
    bold_candidates: list[Path] = []

    if data_dir:
        bd_fonts = data_dir / "babeldoc_home" / ".cache" / "babeldoc" / "fonts"
        regular_candidates.extend(
            [
                bd_fonts / "SourceHanSerifCN-Regular.ttf",
                bd_fonts / "SourceHanSansCN-Regular.ttf",
                bd_fonts / "LXGWWenKaiGB-Regular.1.520.ttf",
            ]
        )
        bold_candidates.extend(
            [
                bd_fonts / "SourceHanSerifCN-Bold.ttf",
                bd_fonts / "SourceHanSansCN-Bold.ttf",
            ]
        )

    win_fonts = Path(os.environ.get("WINDIR", r"C:\Windows")) / "Fonts"
    regular_candidates.extend([win_fonts / "simsun.ttc", win_fonts / "msyh.ttc"])
    bold_candidates.extend([win_fonts / "msyhbd.ttc", win_fonts / "simhei.ttf"])

    reg = next((p for p in regular_candidates if p.exists()), None)
    bold = next((p for p in bold_candidates if p.exists()), None) or reg
    return reg, bold


def _tokenize_mixed_cjk(text: str) -> list[str]:
    """Split text into atomic layout tokens: ASCII words/numbers stay intact, CJK chars are single tokens."""
    return re.findall(r"[A-Za-z0-9_./:-]+(?:\s+)?|\s+|.", text)


def _wrap_text_to_width(
    text: str,
    font: pymupdf.Font,
    fontsize: float,
    max_width: float,
) -> list[str]:
    """CJK + English mixed line wrapper with Kinsoku punctuation rules."""
    tokens = _tokenize_mixed_cjk(text)
    lines: list[str] = []
    cur = ""
    cur_w = 0.0

    for tok in tokens:
        if tok == "\n":
            lines.append(cur.rstrip())
            cur = ""
            cur_w = 0.0
            continue
        tok_w = font.text_length(tok, fontsize=fontsize)
        if not cur:
            # Strip leading whitespace on a fresh line
            t_clean = tok.lstrip()
            if not t_clean:
                continue
            cur = t_clean
            cur_w = font.text_length(cur, fontsize=fontsize)
            continue

        if cur_w + tok_w <= max_width:
            cur += tok
            cur_w += tok_w
        else:
            # Avoid starting next line with forbidden punctuation by pulling it onto current line (small hang)
            if len(tok) == 1 and tok in NO_LINE_START_CHARS and cur_w + tok_w <= max_width + fontsize * 0.8:
                cur += tok
                lines.append(cur.rstrip())
                cur = ""
                cur_w = 0.0
                continue

            # Avoid leaving an opening bracket stranded at the end of current line
            carry = ""
            if cur and cur[-1] in NO_LINE_END_CHARS:
                carry = cur[-1]
                cur = cur[:-1]

            lines.append(cur.rstrip())
            next_tok = (carry + tok).lstrip()
            cur = next_tok
            cur_w = font.text_length(cur, fontsize=fontsize) if cur else 0.0

    if cur.strip():
        lines.append(cur.rstrip())
    return lines


def _draw_fitted_cjk_block(
    page: pymupdf.Page,
    rect: pymupdf.Rect,
    text: str,
    font_obj: pymupdf.Font,
    fontname: str,
    base_fontsize: float,
    color: tuple[float, float, float] = (0.07, 0.09, 0.12),
) -> None:
    """Auto-fit and render CJK paragraph inside original bbox with crisp line spacing & zero overflow."""
    max_w = max(12.0, rect.width + 1.5)
    max_h = max(10.0, rect.height + 3.0)

    chosen_sz = max(6.5, min(20.0, base_fontsize * 0.94))
    line_height_ratio = 1.32
    lines: list[str] = []

    # Shrink step-by-step if Chinese text needs slightly more vertical height than original English bbox
    for _ in range(14):
        lines = _wrap_text_to_width(text, font_obj, chosen_sz, max_w)
        needed_h = len(lines) * chosen_sz * line_height_ratio
        if needed_h <= max_h or chosen_sz <= 5.8:
            break
        if needed_h > max_h * 1.15 and line_height_ratio > 1.16:
            line_height_ratio = max(1.16, line_height_ratio - 0.04)
        chosen_sz = max(5.6, chosen_sz - 0.45)

    line_step = chosen_sz * line_height_ratio
    y = rect.y0 + chosen_sz * 0.92
    max_y = min(page.rect.height - 4.0, rect.y1 + chosen_sz * 0.65)
    for ln in lines:
        if y > max_y and len(lines) > 1:
            break
        page.insert_text(
            pymupdf.Point(rect.x0, y),
            ln,
            fontsize=chosen_sz,
            fontname=fontname,
            color=color,
        )
        y += line_step


def _is_math_or_protected_block(
    block: dict[str, Any],
    page_rect: pymupdf.Rect,
    image_rects: list[pymupdf.Rect],
) -> bool:
    """Detect rotated watermarks, formulas, tiny labels, page numbers, and in-figure text."""
    bbox = pymupdf.Rect(block["bbox"])
    if bbox.width < 12 or bbox.height < 6:
        return True

    lines = block.get("lines") or []
    if not lines:
        return True

    # Skip rotated text (e.g. vertical side-margin download stamps)
    for ln in lines:
        d = ln.get("dir", (1.0, 0.0))
        if abs(d[0]) < 0.85 or abs(d[1]) > 0.35:
            return True

    # Skip text embedded inside raster figures
    area = max(1.0, bbox.width * bbox.height)
    for ir in image_rects:
        inter = bbox & ir
        if not inter.is_empty and (inter.width * inter.height) / area > 0.55:
            return True

    # Gather text & font statistics
    total_chars = 0
    math_chars = 0
    alpha_chars = 0
    texts: list[str] = []
    for ln in lines:
        for sp in ln.get("spans") or []:
            t = sp.get("text") or ""
            if not t.strip():
                continue
            texts.append(t)
            n = len(t.strip())
            total_chars += n
            font = str(sp.get("font") or "")
            if MATH_FONT_RE.search(font):
                math_chars += n
            alpha_chars += sum(1 for ch in t if ch.isalpha())

    joined = " ".join(texts).strip()
    if total_chars < 4:
        return True

    # Pure numbers / equation tags like "(12)"
    if re.fullmatch(r"[\d\s.,()\[\]\-–—+=*/<>±×÷°%]+", joined):
        return True

    # Protect equation / matrix blocks:
    # Real English prose/headings contain at least one >=4-letter non-all-caps word
    # (matrix entries like "Gx11 Gx12 ... Gy11 ... mx my mz L o o" have zero real prose words!).
    words = re.findall(r"[A-Za-z]+", joined)
    long_prose_words = [w for w in words if len(w) >= 4 and not w.isupper()]
    if len(words) == 0:
        return True
    if len(long_prose_words) == 0:
        # Allow short uppercase section headings like "SUMMARY", "INTRODUCTION", "METHODS", "RESULTS"
        if not (total_chars < 60 and re.fullmatch(r"(?:\d+\.?\s*)?[A-Z][A-Z\s&-]{3,45}", joined)):
            return True

    # If a block sits inside a narrow box (< 35% of page width) with mostly 1-3 char variable tokens -> matrix/formula
    if bbox.width < page_rect.width * 0.35 and len(long_prose_words) < 2:
        return True

    # Math-heavy block (standalone equations)
    if total_chars > 0 and (math_chars / total_chars) > 0.30:
        return True
    if total_chars < 65 and alpha_chars / max(1, total_chars) < 0.45:
        return True

    # Running header/footer at extreme top/bottom edge (single tiny line)
    if len(lines) == 1 and total_chars < 45:
        if bbox.y0 < page_rect.height * 0.055 or bbox.y1 > page_rect.height * 0.955:
            max_sz = max(
                (float(sp.get("size", 0)) for ln in lines for sp in (ln.get("spans") or [])),
                default=0.0,
            )
            if max_sz < 13.0:
                return True

    return False


def _extract_block_text_and_style(block: dict[str, Any]) -> tuple[str, float, bool]:
    lines = block.get("lines") or []
    parts: list[str] = []
    sizes: list[float] = []
    bold_chars = 0
    total_chars = 0
    for ln in lines:
        ln_txt = "".join((sp.get("text") or "") for sp in (ln.get("spans") or [])).strip()
        if ln_txt:
            parts.append(ln_txt)
        for sp in ln.get("spans") or []:
            t = (sp.get("text") or "").strip()
            if not t:
                continue
            n = len(t)
            total_chars += n
            sizes.append(float(sp.get("size", 9.5)))
            flags = int(sp.get("flags", 0))
            font = str(sp.get("font") or "").lower()
            if (flags & 16) or "bold" in font or "black" in font:
                bold_chars += n

    joined = "\n".join(parts)
    joined = re.sub(r"([A-Za-z])-\s*\n\s*([A-Za-z])", r"\1\2", joined)
    joined = re.sub(r"\s*\n\s*", " ", joined)
    joined = re.sub(r"\s{2,}", " ", joined).strip()

    sizes.sort()
    median_size = sizes[len(sizes) // 2] if sizes else 9.5
    is_bold = total_chars > 0 and (bold_chars / total_chars) > 0.6
    return joined, median_size, is_bold


def _detect_reference_start_page(doc: pymupdf.Document) -> int | None:
    n = len(doc)
    if n <= 2:
        return None
    start_search = max(1, int(n * 0.45))
    heading_re = re.compile(r"^\s*(?:\d+\.?\s*)?(?:references|bibliography)\s*$", re.IGNORECASE)
    for idx in range(start_search, n):
        text = doc[idx].get_text("text") or ""
        lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
        for line_i, ln in enumerate(lines):
            if heading_re.match(ln):
                return (idx + 1) if line_i <= 2 else (idx + 2)
    return None


def _parse_pages_set(
    pages_spec: str | None,
    total_pages: int,
    skip_references: bool,
    doc: pymupdf.Document,
) -> set[int]:
    if pages_spec and pages_spec.strip():
        chosen: set[int] = set()
        for part in pages_spec.split(","):
            part = part.strip()
            if not part:
                continue
            if "-" in part:
                lo_s, hi_s = part.split("-", 1)
                lo = int(lo_s.strip()) if lo_s.strip() else 1
                hi = int(hi_s.strip()) if hi_s.strip() else total_pages
                for p in range(max(1, lo), min(total_pages, hi) + 1):
                    chosen.add(p)
            else:
                p = int(part)
                if 1 <= p <= total_pages:
                    chosen.add(p)
        return chosen

    ref_start = _detect_reference_start_page(doc) if skip_references else None
    end_p = (ref_start - 1) if (ref_start and ref_start > 1) else total_pages
    return set(range(1, end_p + 1))


def _translate_batch_fast_free(
    client: httpx.Client,
    texts: list[str],
    cancel_event: threading.Event,
) -> list[str]:
    if not texts:
        return []
    if cancel_event.is_set():
        raise RuntimeError("CANCELLED")

    sep = "\n\n<<<PL_SEP>>>\n\n"
    joined = sep.join(texts)

    def _call_single_google(q: str) -> str:
        for attempt in range(3):
            if cancel_event.is_set():
                raise RuntimeError("CANCELLED")
            try:
                r = client.post(
                    "https://translate.googleapis.com/translate_a/single",
                    params={"client": "gtx", "sl": "en", "tl": "zh-CN", "dt": "t"},
                    data={"q": q},
                    headers={"User-Agent": BROWSER_UA},
                )
                r.raise_for_status()
                data = r.json()
                if isinstance(data, list) and data and isinstance(data[0], list):
                    out = "".join(seg[0] for seg in data[0] if isinstance(seg, list) and seg[0])
                    if out.strip():
                        return out.strip()
            except Exception:
                if cancel_event.wait(0.5 * (attempt + 1)):
                    raise RuntimeError("CANCELLED")
        return ""

    if len(texts) == 1:
        res = _call_single_google(texts[0])
        return [res or texts[0]]

    raw_batch = _call_single_google(joined)
    if raw_batch:
        parts = re.split(r"\s*<<<\s*PL_SEP\s*>>>\s*", raw_batch)
        if len(parts) == len(texts):
            return [p.strip() or orig for p, orig in zip(parts, texts)]

    return [_call_single_google(t) or t for t in texts]


def _translate_batch_llm(
    client: httpx.Client,
    api_config: dict[str, Any],
    glossary_list: list[dict[str, str]],
    texts: list[str],
    cancel_event: threading.Event,
) -> list[str]:
    if not texts:
        return []
    if cancel_event.is_set():
        raise RuntimeError("CANCELLED")

    fmt = str(api_config.get("format", "openai")).lower().strip()
    base_url = str(api_config.get("base_url", "")).strip().rstrip("/")
    api_key = str(api_config.get("api_key", "")).strip()
    model = str(api_config.get("model", "")).strip()
    disable_temp = bool(api_config.get("disable_temp", False))

    joined_lower = " ".join(texts).lower()
    hits = [
        f"{g['term']} -> {g['translation']}"
        for g in glossary_list
        if g.get("term", "").strip()
        and g.get("translation", "").strip()
        and g["term"].strip().lower() in joined_lower
    ]
    gloss_hint = ("\n必须严格遵守以下术语译名：\n" + "\n".join(hits[:40])) if hits else ""

    numbered = {str(i): t for i, t in enumerate(texts)}
    sys_prompt = (
        "你是顶级学术英文论文翻译专家。请将用户提供的 JSON 对象中的每一条英文学术段落精准翻译为流畅自然的简体中文。\n"
        "严格要求：\n"
        "1. 保留公式变量、缩写、参考文献引用格式（如 Author et al., 2024）和数字；\n"
        "2. 严格只输出一个合法 JSON 对象，键名与输入完全一致（\"0\", \"1\", ...），不要输出 Markdown 代码块或任何额外说明。"
        + gloss_hint
    )
    user_prompt = json.dumps(numbered, ensure_ascii=False)

    def _request_once() -> str:
        if fmt == "openai":
            url = base_url if base_url.endswith("/chat/completions") else f"{base_url}/chat/completions"
            payload: dict[str, Any] = {
                "model": model,
                "messages": [
                    {"role": "system", "content": sys_prompt},
                    {"role": "user", "content": user_prompt},
                ],
            }
            if not disable_temp:
                payload["temperature"] = 0.1
            r = client.post(
                url,
                headers={"Authorization": f"Bearer {api_key}", "Content-Type": "application/json"},
                json=payload,
            )
            if r.status_code == 400 and "temperature" in r.text.lower():
                payload.pop("temperature", None)
                r = client.post(
                    url,
                    headers={"Authorization": f"Bearer {api_key}", "Content-Type": "application/json"},
                    json=payload,
                )
            r.raise_for_status()
            return (r.json()["choices"][0]["message"]["content"] or "").strip()

        if fmt == "gemini":
            base = base_url.replace("/v1beta", "") or "https://generativelanguage.googleapis.com"
            mid = model[len("models/") :] if model.startswith("models/") else model
            url = f"{base}/v1beta/models/{mid}:generateContent"
            payload = {
                "systemInstruction": {"parts": [{"text": sys_prompt}]},
                "contents": [{"role": "user", "parts": [{"text": user_prompt}]}],
            }
            if not disable_temp:
                payload["generationConfig"] = {"temperature": 0.1}
            r = client.post(url, params={"key": api_key}, json=payload)
            r.raise_for_status()
            parts = ((r.json().get("candidates") or [{}])[0].get("content") or {}).get("parts") or []
            return "".join(p.get("text", "") for p in parts).strip()

        base = base_url.replace("/v1/messages", "").replace("/v1", "") or "https://api.anthropic.com"
        payload = {
            "model": model,
            "max_tokens": 4096,
            "system": sys_prompt,
            "messages": [{"role": "user", "content": user_prompt}],
        }
        if not disable_temp:
            payload["temperature"] = 0.1
        r = client.post(
            f"{base}/v1/messages",
            headers={
                "x-api-key": api_key,
                "anthropic-version": "2023-06-01",
                "Content-Type": "application/json",
            },
            json=payload,
        )
        r.raise_for_status()
        blocks = r.json().get("content") or []
        return "".join(b.get("text", "") for b in blocks if b.get("type") == "text").strip()

    for attempt in range(4):
        if cancel_event.is_set():
            raise RuntimeError("CANCELLED")
        try:
            raw = _request_once()
            cleaned = re.sub(r"^```(?:json)?\s*", "", raw, flags=re.IGNORECASE)
            cleaned = re.sub(r"\s*```$", "", cleaned).strip()
            parsed = json.loads(cleaned)
            if isinstance(parsed, dict):
                return [str(parsed.get(str(i), texts[i])).strip() or texts[i] for i in range(len(texts))]
        except Exception:
            if attempt < 3:
                if cancel_event.wait(1.5 * (attempt + 1)):
                    raise RuntimeError("CANCELLED")
                continue
            raise
    return texts


def translate_pdf_fast_inplace(
    pdf_path: str,
    output_pdf_path: str,
    api_config: dict[str, Any],
    glossary_list: list[dict[str, str]] | None,
    options: dict[str, Any] | None,
    cancel_event: threading.Event,
    emit_progress: Callable[[str, int, str], None],
) -> dict[str, Any]:
    """
    High-speed pure-local in-place PDF layout translator:
    - 0.2s PyMuPDF block/column/formula/image analysis
    - 3~10s batched concurrent translation (both Free Fast & Custom AI!)
    - ~1.0s shared-font CJK refill + subset_fonts() + compact PDF output
    - Generates blocks_map.json for 1:1 cross-pane synchronized selection highlighting!
    """
    t_start = time.time()
    opts = options or {}
    pages_spec = opts.get("pages")
    skip_references = bool(opts.get("skip_references", True))
    fmt = str(api_config.get("format", "fast_free")).lower().strip()
    concurrency = max(2, min(10, int(opts.get("concurrency", 8 if fmt == "fast_free" else 3))))
    ignore_cache = bool(opts.get("ignore_cache", False))

    src_pdf = Path(pdf_path)
    out_pdf = Path(output_pdf_path)
    out_pdf.parent.mkdir(parents=True, exist_ok=True)
    blocks_map_path = out_pdf.parent / "blocks_map.json"

    data_dir_env = os.environ.get("PAPERLOOM_DATA_DIR")
    data_dir = Path(data_dir_env) if data_dir_env else out_pdf.parent.parent.parent
    cache_dir = data_dir / "fast_trans_cache"
    cache_dir.mkdir(parents=True, exist_ok=True)

    gloss = glossary_list or []
    bucket_sig = hashlib.sha256(
        json.dumps(
            {
                "fmt": fmt,
                "url": api_config.get("base_url", ""),
                "model": api_config.get("model", ""),
                "gloss": sorted((g.get("term", ""), g.get("translation", "")) for g in gloss),
            },
            ensure_ascii=False,
        ).encode("utf-8")
    ).hexdigest()[:16]
    cache_file = cache_dir / f"cache_{bucket_sig}.json"
    trans_cache: dict[str, str] = {}
    if not ignore_cache and cache_file.exists():
        try:
            trans_cache = json.loads(cache_file.read_text(encoding="utf-8"))
        except Exception:
            trans_cache = {}

    emit_progress("极速版面分析", 5, "正在分析段落与公式/图表保护区...")
    doc = pymupdf.open(str(src_pdf))
    try:
        total_pages = len(doc)
        target_pages = _parse_pages_set(pages_spec, total_pages, skip_references, doc)

        extracted_blocks: list[dict[str, Any]] = []
        block_seq = 0
        for p_idx in range(total_pages):
            p_no = p_idx + 1
            if p_no not in target_pages:
                continue
            page = doc[p_idx]
            page_rect = page.rect
            img_rects: list[pymupdf.Rect] = []
            for img_info in page.get_image_info(xrefs=False):
                b = img_info.get("bbox")
                if b:
                    img_rects.append(pymupdf.Rect(b))

            text_dict = page.get_text("dict", sort=True)
            for blk in text_dict.get("blocks") or []:
                if blk.get("type") != 0:
                    continue
                if _is_math_or_protected_block(blk, page_rect, img_rects):
                    continue
                text, font_size, is_bold = _extract_block_text_and_style(blk)
                if len(text) < 4:
                    continue
                bbox = pymupdf.Rect(blk["bbox"])
                block_seq += 1
                extracted_blocks.append(
                    {
                        "id": f"b_{p_no}_{block_seq}",
                        "page": p_no,
                        "bbox": [bbox.x0, bbox.y0, bbox.x1, bbox.y1],
                        "norm_rect": {
                            "x": round(max(0.0, bbox.x0 / max(1.0, page_rect.width)), 5),
                            "y": round(max(0.0, bbox.y0 / max(1.0, page_rect.height)), 5),
                            "w": round(min(1.0, bbox.width / max(1.0, page_rect.width)), 5),
                            "h": round(min(1.0, bbox.height / max(1.0, page_rect.height)), 5),
                        },
                        "en": text,
                        "zh": "",
                        "font_size": font_size,
                        "is_bold": is_bold,
                    }
                )

        if cancel_event.is_set():
            return {"cancelled": True, "output_pdf_path": str(out_pdf)}

        # Separate cached vs uncached blocks
        uncached_indices: list[int] = []
        for idx, blk in enumerate(extracted_blocks):
            key = hashlib.md5(blk["en"].encode("utf-8")).hexdigest()
            if not ignore_cache and key in trans_cache:
                blk["zh"] = trans_cache[key]
            else:
                uncached_indices.append(idx)

        batches: list[list[int]] = []
        cur_batch: list[int] = []
        cur_chars = 0
        max_batch_chars = 2600 if fmt == "fast_free" else 2200
        max_batch_items = 14 if fmt == "fast_free" else 8
        for idx in uncached_indices:
            t_len = len(extracted_blocks[idx]["en"])
            if cur_batch and (cur_chars + t_len > max_batch_chars or len(cur_batch) >= max_batch_items):
                batches.append(cur_batch)
                cur_batch = []
                cur_chars = 0
            cur_batch.append(idx)
            cur_chars += t_len
        if cur_batch:
            batches.append(cur_batch)

        emit_progress(
            "并发批量翻译",
            15,
            f"共 {len(extracted_blocks)} 段，分 {len(batches)} 批并发翻译...",
        )

        if batches:
            done_batches = 0
            lock = threading.Lock()
            client = httpx.Client(
                timeout=httpx.Timeout(90.0 if fmt != "fast_free" else 20.0, connect=12.0),
                limits=httpx.Limits(max_connections=32, max_keepalive_connections=16),
                follow_redirects=True,
            )
            try:
                def _run_batch(idxs: list[int]) -> list[tuple[int, str]]:
                    texts = [extracted_blocks[i]["en"] for i in idxs]
                    if fmt == "fast_free":
                        results = _translate_batch_fast_free(client, texts, cancel_event)
                    else:
                        results = _translate_batch_llm(client, api_config, gloss, texts, cancel_event)
                    return list(zip(idxs, results))

                with concurrent.futures.ThreadPoolExecutor(max_workers=concurrency) as pool:
                    futures = [pool.submit(_run_batch, b) for b in batches]
                    for fut in concurrent.futures.as_completed(futures):
                        if cancel_event.is_set():
                            return {"cancelled": True, "output_pdf_path": str(out_pdf)}
                        pairs = fut.result()
                        with lock:
                            for idx, zh in pairs:
                                extracted_blocks[idx]["zh"] = zh
                                k = hashlib.md5(extracted_blocks[idx]["en"].encode("utf-8")).hexdigest()
                                trans_cache[k] = zh
                            done_batches += 1
                            pct = 15 + int((done_batches / max(1, len(batches))) * 70)
                            emit_progress(
                                "并发批量翻译",
                                min(85, pct),
                                f"已完成 {done_batches}/{len(batches)} 批 ({pct}%)",
                            )
            finally:
                client.close()

            try:
                cache_file.write_text(json.dumps(trans_cache, ensure_ascii=False), encoding="utf-8")
            except Exception:
                pass

        if cancel_event.is_set():
            return {"cancelled": True, "output_pdf_path": str(out_pdf)}

        # Step 3: Lightning-fast single-shared-font CJK refill + subset_fonts (~0.8s for 24 pages!)
        emit_progress("原位排版回填", 88, "正在原位回填中文字体...")
        reg_path, bold_path = _find_cjk_fonts(data_dir)
        reg_font = pymupdf.Font(fontfile=str(reg_path)) if reg_path else pymupdf.Font("china-s")
        bold_font = pymupdf.Font(fontfile=str(bold_path)) if bold_path else reg_font
        use_custom_reg = reg_path is not None
        use_custom_bold = bold_path is not None and bold_path != reg_path

        by_page: dict[int, list[dict[str, Any]]] = {}
        for blk in extracted_blocks:
            by_page.setdefault(blk["page"], []).append(blk)

        if pages_spec and pages_spec.strip() and out_pdf.exists():
            work_doc = pymupdf.open(str(out_pdf))
            if len(work_doc) != total_pages:
                work_doc.close()
                work_doc = pymupdf.open(str(src_pdf))
            else:
                for p_no in sorted(target_pages):
                    idx = p_no - 1
                    work_doc.delete_page(idx)
                    work_doc.insert_pdf(doc, from_page=idx, to_page=idx, start_at=idx)
        else:
            work_doc = pymupdf.open(str(src_pdf))

        try:
            for p_no, p_blocks in by_page.items():
                page = work_doc[p_no - 1]
                # 1. Text-only redaction: wipes English text cleanly while preserving images & vector art!
                for blk in p_blocks:
                    r = pymupdf.Rect(blk["bbox"])
                    page.add_redact_annot(
                        pymupdf.Rect(r.x0 - 0.5, r.y0 - 0.5, r.x1 + 0.5, r.y1 + 0.5),
                        fill=(1, 1, 1),
                    )
                page.apply_redactions(
                    images=pymupdf.PDF_REDACT_IMAGE_NONE,
                    graphics=pymupdf.PDF_REDACT_LINE_ART_NONE,
                )

                # 2. Register shared font buffers AFTER apply_redactions() (redaction rewrites page resources)
                reg_name = "pl_cjk_reg" if use_custom_reg else "china-s"
                bold_name = "pl_cjk_bold" if use_custom_bold else reg_name
                if use_custom_reg:
                    page.insert_font(fontname=reg_name, fontbuffer=reg_font.buffer)
                if use_custom_bold:
                    page.insert_font(fontname=bold_name, fontbuffer=bold_font.buffer)

                # Crisp CJK refill
                for blk in p_blocks:
                    zh = blk.get("zh") or blk["en"]
                    r = pymupdf.Rect(blk["bbox"])
                    f_obj = bold_font if blk["is_bold"] else reg_font
                    f_name = bold_name if blk["is_bold"] else reg_name
                    _draw_fitted_cjk_block(page, r, zh, f_obj, f_name, float(blk["font_size"]))

            emit_progress("字体压缩保存", 95, "正在嵌入中文字体子集并保存...")
            try:
                work_doc.subset_fonts()
            except Exception:
                pass

            tmp_out = out_pdf.with_suffix(".fast.tmp.pdf")
            work_doc.save(str(tmp_out), garbage=3, deflate=True)
            shutil.move(str(tmp_out), str(out_pdf))
        finally:
            work_doc.close()

        # Persist 1:1 paragraph alignment map for cross-pane linked selection highlighting
        existing_map: list[dict[str, Any]] = []
        if pages_spec and pages_spec.strip() and blocks_map_path.exists():
            try:
                old_items = json.loads(blocks_map_path.read_text(encoding="utf-8"))
                if isinstance(old_items, list):
                    existing_map = [it for it in old_items if it.get("page") not in target_pages]
            except Exception:
                existing_map = []

        new_map_items = [
            {
                "id": b["id"],
                "page": b["page"],
                "rect": b["norm_rect"],
                "en": b["en"],
                "zh": b["zh"],
            }
            for b in extracted_blocks
        ]
        merged_map = existing_map + new_map_items
        merged_map.sort(key=lambda it: (it["page"], it["rect"]["y"], it["rect"]["x"]))
        blocks_map_path.write_text(json.dumps(merged_map, ensure_ascii=False), encoding="utf-8")

        elapsed = round(time.time() - t_start, 2)
        emit_progress("翻译完成", 100, f"极速原位翻译完成（耗时 {elapsed}s）")
        return {
            "cancelled": False,
            "output_pdf_path": str(out_pdf),
            "total_seconds": elapsed,
            "blocks_count": len(extracted_blocks),
            "engine": f"fast_inplace_{fmt}",
        }
    except RuntimeError as e:
        if str(e) == "CANCELLED":
            return {"cancelled": True, "output_pdf_path": str(out_pdf)}
        raise
    finally:
        doc.close()
