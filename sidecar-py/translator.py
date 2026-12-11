import hashlib
import json
import os
import re
import shutil
import tempfile
import threading
import time
from pathlib import Path
from typing import Any, Callable

import httpx
import numpy as np
import pymupdf

from assets_helper import ensure_offline_assets_ready, get_doclayout_model, get_rapidocr_engine

from babeldoc.format.pdf import high_level
from babeldoc.format.pdf.translation_config import TranslationConfig, WatermarkOutputMode
from babeldoc.glossary import Glossary, GlossaryEntry
from babeldoc.progress_monitor import ProgressMonitor
from babeldoc.translator.translator import BaseTranslator


def _normalize_openai_base_url(base_url: str) -> str:
    url = base_url.strip().rstrip("/")
    if not url:
        return "https://api.openai.com/v1"
    if url.endswith("/chat/completions"):
        return url[: -len("/chat/completions")]
    return url


def _normalize_gemini_base_url(base_url: str) -> str:
    url = base_url.strip().rstrip("/")
    if not url:
        return "https://generativelanguage.googleapis.com"
    if url.endswith("/v1beta"):
        url = url[: -len("/v1beta")]
    return url


def _normalize_anthropic_base_url(base_url: str) -> str:
    url = base_url.strip().rstrip("/")
    if not url:
        return "https://api.anthropic.com"
    if url.endswith("/v1/messages"):
        url = url[: -len("/v1/messages")]
    elif url.endswith("/v1"):
        url = url[: -len("/v1")]
    return url


class TranslationCancelledError(RuntimeError):
    pass


class UniversalAPITranslator(BaseTranslator):
    """Unified OpenAI / Gemini / Anthropic translator for BabelDOC with isolated cache buckets."""

    # BaseTranslator.name must be <= 20 chars for peewee CharField(max_length=20)
    name = "pl_universal"

    def __init__(
        self,
        api_config: dict[str, Any],
        glossary_list: list[dict[str, str]] | None = None,
        ignore_cache: bool = False,
        cancel_event: threading.Event | None = None,
    ):
        self.fmt = str(api_config.get("format", "openai")).lower().strip()
        self.name = f"pl_{self.fmt}"[:20]
        self.base_url = str(api_config.get("base_url", "")).strip()
        self.api_key = str(api_config.get("api_key", "")).strip()
        self.model = str(api_config.get("model", "")).strip()
        self.disable_temp = bool(api_config.get("disable_temp", False))
        self.cancel_event = cancel_event or threading.Event()
        self.glossary_list = glossary_list or []

        super().__init__(lang_in="en", lang_out="zh", ignore_cache=ignore_cache)

        # Isolate BabelDOC translation cache per provider/model/glossary fingerprint
        glossary_sig = hashlib.sha256(
            json.dumps(
                sorted((g.get("term", ""), g.get("translation", "")) for g in self.glossary_list),
                ensure_ascii=False,
            ).encode("utf-8")
        ).hexdigest()[:16]
        self.add_cache_impact_parameters("format", self.fmt)
        self.add_cache_impact_parameters("base_url", self.base_url)
        self.add_cache_impact_parameters("model", self.model)
        self.add_cache_impact_parameters("glossary_sig", glossary_sig)
        self.add_cache_impact_parameters("disable_temp", self.disable_temp)

        self.client = httpx.Client(
            timeout=httpx.Timeout(180.0, connect=30.0),
            limits=httpx.Limits(max_connections=32, max_keepalive_connections=16),
            follow_redirects=True,
        )

    def _match_glossary_hint(self, text: str) -> str:
        if not self.glossary_list or not text:
            return ""
        lower = text.lower()
        hits = []
        for g in self.glossary_list:
            term = (g.get("term") or "").strip()
            trans = (g.get("translation") or "").strip()
            if term and trans and term.lower() in lower:
                hits.append(f"{term} -> {trans}")
        if not hits:
            return ""
        return "必须严格遵守以下术语译名：\n" + "\n".join(hits[:40])

    def _check_cancelled(self) -> None:
        if self.cancel_event.is_set():
            raise TranslationCancelledError("Translation cancelled by user")

    def _call_fast_free(self, text: str) -> str:
        """Ultra-fast free translation (Google GTX -> MyMemory fallback), preserving placeholders."""
        clean = text.strip()
        if not clean:
            return ""
        # Protect BabelDOC inline placeholders like <b0>, </b0>, {v0}
        placeholders: list[str] = []

        def _stash(m: re.Match) -> str:
            idx = len(placeholders)
            placeholders.append(m.group(0))
            return f" XPLH{idx}X "

        protected = re.sub(r"</?b\d+>|\{v\d+\}", _stash, clean)
        headers = {
            "User-Agent": (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
                "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
            )
        }
        translated = ""
        try:
            r = self.client.get(
                "https://translate.googleapis.com/translate_a/single",
                params={
                    "client": "gtx",
                    "sl": "en",
                    "tl": "zh-CN",
                    "dt": "t",
                    "q": protected,
                },
                headers=headers,
                timeout=15.0,
            )
            r.raise_for_status()
            data = r.json()
            if isinstance(data, list) and data and isinstance(data[0], list):
                translated = "".join(seg[0] for seg in data[0] if isinstance(seg, list) and seg[0])
        except Exception:
            translated = ""

        if not translated:
            r2 = self.client.get(
                "https://api.mymemory.translated.net/get",
                params={"q": protected[:500], "langpair": "en|zh-CN"},
                headers=headers,
                timeout=15.0,
            )
            r2.raise_for_status()
            translated = (r2.json().get("responseData") or {}).get("translatedText") or protected

        for idx, orig in enumerate(placeholders):
            translated = re.sub(rf"\s*XPLH{idx}X\s*", orig, translated, flags=re.IGNORECASE)
        return translated.strip()

    def _call_llm_with_retry(self, system_prompt: str | None, user_prompt: str) -> str:
        last_err: Exception | None = None
        for attempt in range(6):
            self._check_cancelled()
            try:
                if self.fmt == "fast_free":
                    return self._call_fast_free(user_prompt)
                elif self.fmt == "openai":
                    return self._call_openai(system_prompt, user_prompt)
                elif self.fmt == "gemini":
                    return self._call_gemini(system_prompt, user_prompt)
                elif self.fmt == "anthropic":
                    return self._call_anthropic(system_prompt, user_prompt)
                else:
                    raise ValueError(f"Unsupported API format: {self.fmt}")
            except TranslationCancelledError:
                raise
            except httpx.HTTPStatusError as e:
                status = e.response.status_code
                last_err = RuntimeError(f"HTTP {status}: {e.response.text[:400]}")
                if status in (429, 500, 502, 503, 504) and attempt < 5:
                    delay = min(20.0, (2 ** attempt) * 1.2)
                    if self.cancel_event.wait(delay):
                        raise TranslationCancelledError("Translation cancelled by user")
                    continue
                raise last_err
            except Exception as e:
                last_err = e
                if attempt < 4:
                    delay = min(15.0, (2 ** attempt) * 1.0)
                    if self.cancel_event.wait(delay):
                        raise TranslationCancelledError("Translation cancelled by user")
                    continue
                raise
        raise last_err or RuntimeError("LLM call failed")

    def _call_openai(self, system_prompt: str | None, user_prompt: str) -> str:
        base = _normalize_openai_base_url(self.base_url)
        url = f"{base}/chat/completions"
        messages = []
        if system_prompt:
            messages.append({"role": "system", "content": system_prompt})
        messages.append({"role": "user", "content": user_prompt})
        payload: dict[str, Any] = {
            "model": self.model,
            "messages": messages,
        }
        if not self.disable_temp:
            payload["temperature"] = 0
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
        }
        r = self.client.post(url, headers=headers, json=payload)
        if r.status_code == 400 and not self.disable_temp and "temperature" in r.text.lower():
            # Auto-retry without temperature for reasoning models
            payload.pop("temperature", None)
            self.disable_temp = True
            r = self.client.post(url, headers=headers, json=payload)
        r.raise_for_status()
        data = r.json()
        return (data["choices"][0]["message"]["content"] or "").strip()

    def _call_gemini(self, system_prompt: str | None, user_prompt: str) -> str:
        base = _normalize_gemini_base_url(self.base_url)
        model_id = self.model[len("models/") :] if self.model.startswith("models/") else self.model
        url = f"{base}/v1beta/models/{model_id}:generateContent"
        payload: dict[str, Any] = {
            "contents": [{"role": "user", "parts": [{"text": user_prompt}]}],
        }
        if system_prompt:
            payload["systemInstruction"] = {"parts": [{"text": system_prompt}]}
        if not self.disable_temp:
            payload["generationConfig"] = {"temperature": 0}
        r = self.client.post(
            url,
            params={"key": self.api_key},
            headers={"Content-Type": "application/json"},
            json=payload,
        )
        r.raise_for_status()
        data = r.json()
        candidates = data.get("candidates") or []
        if not candidates:
            return ""
        parts = (candidates[0].get("content") or {}).get("parts") or []
        return "".join(p.get("text", "") for p in parts).strip()

    def _call_anthropic(self, system_prompt: str | None, user_prompt: str) -> str:
        base = _normalize_anthropic_base_url(self.base_url)
        url = f"{base}/v1/messages"
        payload: dict[str, Any] = {
            "model": self.model,
            "max_tokens": 4096,
            "messages": [{"role": "user", "content": user_prompt}],
        }
        if system_prompt:
            payload["system"] = system_prompt
        if not self.disable_temp:
            payload["temperature"] = 0
        headers = {
            "x-api-key": self.api_key,
            "anthropic-version": "2023-06-01",
            "Content-Type": "application/json",
        }
        r = self.client.post(url, headers=headers, json=payload)
        r.raise_for_status()
        data = r.json()
        blocks = data.get("content") or []
        return "".join(b.get("text", "") for b in blocks if b.get("type") == "text").strip()

    def do_llm_translate(self, text, rate_limit_params: dict | None = None):
        if text is None:
            return None
        hint = self._match_glossary_hint(text)
        prompt = f"{text}\n\n{hint}" if hint and "必须严格遵守以下术语译名" not in text else text
        return self._call_llm_with_retry(None, prompt)

    def do_translate(self, text, rate_limit_params: dict | None = None) -> str:
        if not text:
            return ""
        hint = self._match_glossary_hint(text)
        sys_prompt = (
            "You are a professional academic English-to-Simplified-Chinese translation engine. "
            "Preserve all inline formula/rich-text placeholders such as <b0>, </b0>, {v0} exactly as-is. "
            "Output ONLY the Chinese translation with no explanations."
        )
        if hint:
            sys_prompt += "\n" + hint
        return self._call_llm_with_retry(sys_prompt, text)


class FastFreeTranslator(BaseTranslator):
    """Non-LLM ultra-fast free machine translator (Google GTX + MyMemory fallback).
    Deliberately does NOT override do_llm_translate so BabelDOC sends raw paragraph text."""

    name = "pl_fast_free"

    def __init__(
        self,
        ignore_cache: bool = False,
        cancel_event: threading.Event | None = None,
    ):
        self.cancel_event = cancel_event or threading.Event()
        super().__init__(lang_in="en", lang_out="zh", ignore_cache=ignore_cache)
        self.add_cache_impact_parameters("engine", "google_gtx_v1")
        self.client = httpx.Client(
            timeout=httpx.Timeout(20.0, connect=10.0),
            limits=httpx.Limits(max_connections=32, max_keepalive_connections=16),
            follow_redirects=True,
        )

    def do_translate(self, text, rate_limit_params: dict | None = None) -> str:
        if self.cancel_event.is_set():
            raise TranslationCancelledError("Translation cancelled by user")
        clean = (text or "").strip()
        if not clean:
            return ""
        placeholders: list[str] = []

        def _stash(m: re.Match) -> str:
            idx = len(placeholders)
            placeholders.append(m.group(0))
            return f" XPLH{idx}X "

        protected = re.sub(r"</?b\d+>|\{v\d+\}", _stash, clean)
        headers = {
            "User-Agent": (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
                "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
            )
        }
        translated = ""
        for attempt in range(3):
            if self.cancel_event.is_set():
                raise TranslationCancelledError("Translation cancelled by user")
            try:
                r = self.client.get(
                    "https://translate.googleapis.com/translate_a/single",
                    params={
                        "client": "gtx",
                        "sl": "en",
                        "tl": "zh-CN",
                        "dt": "t",
                        "q": protected,
                    },
                    headers=headers,
                )
                r.raise_for_status()
                data = r.json()
                if isinstance(data, list) and data and isinstance(data[0], list):
                    translated = "".join(
                        seg[0] for seg in data[0] if isinstance(seg, list) and seg[0]
                    )
                if translated:
                    break
            except Exception:
                if self.cancel_event.wait(0.8 * (attempt + 1)):
                    raise TranslationCancelledError("Translation cancelled by user")

        if not translated:
            r2 = self.client.get(
                "https://api.mymemory.translated.net/get",
                params={"q": protected[:500], "langpair": "en|zh-CN"},
                headers=headers,
            )
            r2.raise_for_status()
            translated = (r2.json().get("responseData") or {}).get("translatedText") or protected

        for idx, orig in enumerate(placeholders):
            translated = re.sub(rf"\s*XPLH{idx}X\s*", orig, translated, flags=re.IGNORECASE)
        return translated.strip()

    def do_llm_translate(self, text, rate_limit_params: dict | None = None):
        raise NotImplementedError


def _detect_non_reference_page_spec(pdf_path: Path) -> str | None:
    """If trailing pages are purely References/Bibliography, return a page range skipping them."""
    doc = pymupdf.open(str(pdf_path))
    try:
        n = len(doc)
        if n <= 2:
            return None
        # Search last 55% of pages for a standalone References heading
        start_search = max(1, int(n * 0.45))
        ref_start_page: int | None = None
        heading_re = re.compile(r"^\s*(?:\d+\.?\s*)?(?:references|bibliography)\s*$", re.IGNORECASE)
        for idx in range(start_search, n):
            text = doc[idx].get_text("text") or ""
            lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
            for line_i, ln in enumerate(lines):
                if heading_re.match(ln):
                    # If References starts very near top of page (first 3 lines), skip from this page;
                    # otherwise keep this page (contains Conclusion) and skip strictly subsequent pages.
                    ref_start_page = (idx + 1) if line_i <= 2 else (idx + 2)
                    break
            if ref_start_page is not None:
                break
        if ref_start_page is not None and ref_start_page <= n:
            end_page = ref_start_page - 1
            if end_page >= 1:
                return f"1-{end_page}"
        return None
    finally:
        doc.close()


def _preprocess_scanned_pages_with_rapidocr(
    pdf_path: Path,
    work_dir: Path,
    cancel_event: threading.Event,
    progress_cb: Callable[[str, int, str], None],
) -> tuple[Path, bool]:
    """For image-only pages, embed an invisible RapidOCR text layer so BabelDOC can translate in-place."""
    doc = pymupdf.open(str(pdf_path))
    try:
        scanned_indices = []
        for idx in range(len(doc)):
            page = doc[idx]
            txt = (page.get_text("text") or "").strip()
            if len(txt) < 20 and len(page.get_images(full=False)) > 0:
                scanned_indices.append(idx)

        if not scanned_indices:
            return pdf_path, False

        ocr = get_rapidocr_engine()
        total = len(scanned_indices)
        for i, idx in enumerate(scanned_indices):
            if cancel_event.is_set():
                raise TranslationCancelledError("Translation cancelled by user")
            progress_cb("OCR 识别扫描页", int((i / max(1, total)) * 15), f"正在 OCR 第 {idx + 1} 页")
            page = doc[idx]
            rect = page.rect
            dpi = 200
            pix = page.get_pixmap(dpi=dpi, colorspace=pymupdf.csRGB)
            img = np.frombuffer(pix.samples, dtype=np.uint8).reshape(pix.height, pix.width, 3)
            sx = rect.width / float(pix.width)
            sy = rect.height / float(pix.height)
            ocr_res, _ = ocr(img)
            if not ocr_res:
                continue
            for box, text, _score in ocr_res:
                if not text or not text.strip():
                    continue
                xs = [pt[0] * sx for pt in box]
                ys = [pt[1] * sy for pt in box]
                x0, y0, x1, y1 = min(xs), min(ys), max(xs), max(ys)
                h = max(6.0, y1 - y0)
                fontsize = max(6.0, min(28.0, h * 0.8))
                try:
                    page.insert_text(
                        pymupdf.Point(x0, y1 - h * 0.15),
                        text.strip(),
                        fontsize=fontsize,
                        render_mode=3,  # Invisible OCR text layer
                    )
                except Exception:
                    pass

        ocr_pdf = work_dir / "ocr_preprocessed.pdf"
        doc.save(str(ocr_pdf))
        return ocr_pdf, True
    finally:
        doc.close()


def _parse_page_indices_1based(pages_spec: str, total_pages: int) -> set[int]:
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


def _merge_partial_translation(
    original_pdf: Path,
    existing_translated_pdf: Path,
    newly_translated_pdf: Path,
    pages_spec: str,
    final_output_pdf: Path,
) -> None:
    """Keep previously translated pages intact and replace only the retranslated page range."""
    orig_doc = pymupdf.open(str(original_pdf))
    new_doc = pymupdf.open(str(newly_translated_pdf))
    base_doc = (
        pymupdf.open(str(existing_translated_pdf))
        if existing_translated_pdf.exists()
        else pymupdf.open(str(original_pdf))
    )
    try:
        total = len(orig_doc)
        if len(base_doc) != total or len(new_doc) != total:
            shutil.copy2(newly_translated_pdf, final_output_pdf)
            return
        replaced_pages = _parse_page_indices_1based(pages_spec, total)
        out_doc = pymupdf.open()
        try:
            for p_num in range(1, total + 1):
                idx = p_num - 1
                src = new_doc if p_num in replaced_pages else base_doc
                out_doc.insert_pdf(src, from_page=idx, to_page=idx)
            tmp_out = final_output_pdf.with_suffix(".merged.tmp.pdf")
            out_doc.save(str(tmp_out), garbage=3, deflate=True)
            shutil.move(str(tmp_out), str(final_output_pdf))
        finally:
            out_doc.close()
    finally:
        orig_doc.close()
        new_doc.close()
        base_doc.close()


def translate_pdf_inplace(
    task_id: str,
    paper_id: int | None,
    pdf_path: str,
    output_pdf_path: str,
    api_config: dict[str, Any],
    glossary_list: list[dict[str, str]] | None,
    options: dict[str, Any] | None,
    cancel_event: threading.Event,
    emit_progress: Callable[[str, int, str], None],
) -> dict[str, Any]:
    ensure_offline_assets_ready()
    opts = options or {}
    pages_spec: str | None = opts.get("pages")
    if isinstance(pages_spec, str) and not pages_spec.strip():
        pages_spec = None
    skip_references = bool(opts.get("skip_references", True))
    concurrency = max(1, min(12, int(opts.get("concurrency", 3))))
    ocr_scanned = bool(opts.get("ocr_scanned", True))
    ignore_cache = bool(opts.get("ignore_cache", False))

    src_pdf = Path(pdf_path)
    out_pdf = Path(output_pdf_path)
    out_pdf.parent.mkdir(parents=True, exist_ok=True)

    user_specified_pages = pages_spec is not None
    effective_pages = pages_spec
    if effective_pages is None and skip_references:
        effective_pages = _detect_non_reference_page_spec(src_pdf)

    work_dir = Path(tempfile.mkdtemp(prefix="pl_trans_"))
    try:
        emit_progress("初始化引擎", 2, "加载本地版面检测模型")
        doc_layout_model = get_doclayout_model()

        input_for_babeldoc = src_pdf
        used_rapidocr = False
        if ocr_scanned:
            try:
                input_for_babeldoc, used_rapidocr = _preprocess_scanned_pages_with_rapidocr(
                    src_pdf, work_dir, cancel_event, emit_progress
                )
            except TranslationCancelledError:
                return {"cancelled": True, "output_pdf_path": str(out_pdf)}
            except Exception:
                input_for_babeldoc = src_pdf

        if cancel_event.is_set():
            return {"cancelled": True, "output_pdf_path": str(out_pdf)}

        fmt_choice = str(api_config.get("format", "openai")).lower().strip()
        if fmt_choice == "fast_free":
            translator: BaseTranslator = FastFreeTranslator(
                ignore_cache=ignore_cache,
                cancel_event=cancel_event,
            )
        else:
            translator = UniversalAPITranslator(
                api_config=api_config,
                glossary_list=glossary_list,
                ignore_cache=ignore_cache,
                cancel_event=cancel_event,
            )

        babel_glossaries = []
        if glossary_list:
            entries = [
                GlossaryEntry(g["term"].strip(), g["translation"].strip())
                for g in glossary_list
                if g.get("term", "").strip() and g.get("translation", "").strip()
            ]
            if entries:
                babel_glossaries.append(Glossary(name="user_glossary", entries=entries))

        babel_out_dir = work_dir / "out"
        babel_out_dir.mkdir(parents=True, exist_ok=True)

        config = TranslationConfig(
            translator=translator,
            input_file=input_for_babeldoc,
            lang_in="en",
            lang_out="zh",
            doc_layout_model=doc_layout_model,
            pages=effective_pages,
            output_dir=babel_out_dir,
            working_dir=work_dir / "work",
            no_dual=True,
            no_mono=False,
            qps=concurrency,
            pool_max_workers=concurrency,
            use_rich_pbar=False,
            watermark_output_mode=WatermarkOutputMode.NoWatermark,
            glossaries=babel_glossaries or None,
            auto_extract_glossary=False,
            save_auto_extracted_glossary=False,
            ocr_mode="auto" if (ocr_scanned and not used_rapidocr) else "off",
            auto_enable_ocr_workaround=bool(ocr_scanned and not used_rapidocr),
            report_interval=0.25,
        )

        last_percent = [15 if used_rapidocr else 5]
        last_emitted = [("", -1)]

        def on_progress(**kwargs):
            ev_type = kwargs.get("type", "")
            stage = str(kwargs.get("stage") or "翻译处理中")
            overall = kwargs.get("overall_progress")
            if overall is not None:
                base = 15 if used_rapidocr else 5
                pct = int(base + float(overall) * ((98 - base) / 100.0))
                pct = max(last_percent[0], min(99, pct))
                last_percent[0] = pct
                if (stage, pct) != last_emitted[0]:
                    last_emitted[0] = (stage, pct)
                    emit_progress(stage, pct, f"{stage} ({pct}%)")
            elif ev_type == "progress_start":
                if (stage, last_percent[0]) != last_emitted[0]:
                    last_emitted[0] = (stage, last_percent[0])
                    emit_progress(stage, last_percent[0], f"开始阶段: {stage}")

        # BabelDOC's ProgressMonitor.on_finish() always calls pm.cancel_event.set()
        # even on successful completion, so keep a separate internal event for ProgressMonitor
        # and bridge user cancellation into it.
        pm_cancel_event = threading.Event()
        stop_bridge = threading.Event()

        def _bridge_cancel():
            while not stop_bridge.is_set():
                if cancel_event.wait(0.1):
                    pm_cancel_event.set()
                    return

        bridge_thread = threading.Thread(target=_bridge_cancel, daemon=True)
        bridge_thread.start()

        stages = high_level.get_translation_stage(config)
        try:
            with ProgressMonitor(
                stages,
                progress_change_callback=on_progress,
                finish_callback=lambda **kwargs: None,
                cancel_event=pm_cancel_event,
                report_interval=0.25,
            ) as pm:
                result = high_level.do_translate(pm, config)
        finally:
            stop_bridge.set()
            bridge_thread.join(timeout=1.0)

        if cancel_event.is_set():
            return {"cancelled": True, "output_pdf_path": str(out_pdf)}

        produced_pdf = result.no_watermark_mono_pdf_path or result.mono_pdf_path
        if not produced_pdf or not Path(produced_pdf).exists():
            raise RuntimeError("BabelDOC completed without producing a translated PDF")

        if user_specified_pages and out_pdf.exists():
            _merge_partial_translation(
                src_pdf, out_pdf, Path(produced_pdf), effective_pages or "", out_pdf
            )
        else:
            tmp_dest = out_pdf.with_suffix(".tmp.pdf")
            shutil.copy2(produced_pdf, tmp_dest)
            shutil.move(str(tmp_dest), str(out_pdf))

        emit_progress("翻译完成", 100, "原位译文 PDF 已生成")
        return {
            "cancelled": False,
            "output_pdf_path": str(out_pdf),
            "total_seconds": getattr(result, "total_seconds", None),
            "used_rapidocr": used_rapidocr,
            "effective_pages": effective_pages,
        }
    except TranslationCancelledError:
        return {"cancelled": True, "output_pdf_path": str(out_pdf)}
    finally:
        shutil.rmtree(work_dir, ignore_errors=True)
