import http.server
import json
import os
import socketserver
import subprocess
import sys
import threading
from pathlib import Path

import pymupdf
import pytest
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent
PROJECT_ROOT = ROOT.parent


def _make_academic_two_col_pdf(path: Path) -> None:
    """Create a synthetic two-column academic PDF with figure, caption, formula, and references."""
    doc = pymupdf.open()
    # Page 1: Title, Authors, Abstract, Two Columns + embedded Figure + Caption
    p1 = doc.new_page(width=595, height=842)
    p1.insert_text(
        (55, 65),
        "Efficient Local Neural Translation for Scientific Papers",
        fontsize=16,
    )
    p1.insert_text((55, 88), "Alice Researcher, Bob Scientist", fontsize=10)
    p1.insert_text((55, 104), "arXiv:2501.01234v1", fontsize=9)
    p1.insert_textbox(
        pymupdf.Rect(55, 120, 540, 210),
        "Abstract: Reading dense two-column scientific documents across languages remains slow. "
        "We present PaperLoom, a pure-local system that preserves layout, equations, and figures "
        "using self-attention translation models and custom glossaries.",
        fontsize=10,
    )
    # Left column text
    p1.insert_textbox(
        pymupdf.Rect(55, 225, 285, 520),
        "1. Introduction\n"
        "Modern transformer architectures rely on multi-head self-attention mechanisms. "
        "When translating scientific literature, preserving mathematical equations such as "
        "E = mc^2 and visual charts is critical for accurate comprehension.",
        fontsize=10,
    )
    # Right column embedded figure + caption
    fig_img = Image.new("RGB", (400, 240), (245, 250, 248))
    draw = ImageDraw.Draw(fig_img)
    draw.rectangle([10, 10, 390, 230], outline=(16, 148, 108), width=4)
    draw.line([(40, 190), (350, 190)], fill=(30, 41, 59), width=3)
    draw.line([(40, 190), (40, 40)], fill=(30, 41, 59), width=3)
    draw.rectangle([80, 120, 130, 190], fill=(16, 185, 129))
    draw.rectangle([170, 80, 220, 190], fill=(5, 150, 105))
    draw.rectangle([260, 55, 310, 190], fill=(4, 120, 87))
    fig_path = path.parent / "_tmp_chart.png"
    fig_img.save(fig_path)
    p1.insert_image(pymupdf.Rect(305, 230, 540, 370), filename=str(fig_path))
    p1.insert_textbox(
        pymupdf.Rect(305, 376, 540, 425),
        "Figure 1: Translation accuracy comparison across three benchmarks.",
        fontsize=9,
    )
    # Page 2: References page (should be skippable when skip_references=True)
    p2 = doc.new_page(width=595, height=842)
    p2.insert_text((55, 65), "References", fontsize=14)
    p2.insert_textbox(
        pymupdf.Rect(55, 90, 540, 300),
        "[1] Vaswani et al. Attention Is All You Need. NeurIPS 2017.\n"
        "[2] PaperLoom Benchmark Suite. 2026.",
        fontsize=10,
    )
    doc.save(str(path))
    doc.close()
    fig_path.unlink(missing_ok=True)


def _make_scanned_pdf(path: Path) -> None:
    """Create an image-only scanned PDF with zero native text layer."""
    img = Image.new("RGB", (1200, 1600), (255, 255, 255))
    draw = ImageDraw.Draw(img)
    draw.text((100, 120), "Scanned Scientific Document", fill=(0, 0, 0))
    draw.text((100, 200), "This page contains only raster image pixels.", fill=(0, 0, 0))
    tmp_img = path.parent / "_tmp_scan.png"
    img.save(tmp_img)

    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)
    page.insert_image(page.rect, filename=str(tmp_img))
    doc.save(str(path))
    doc.close()
    tmp_img.unlink(missing_ok=True)


class _MockOpenAIHandler(http.server.BaseHTTPRequestHandler):
    seen_prompts: list[str] = []

    def log_message(self, format, *args):
        return

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length).decode("utf-8")
        body = json.loads(raw)
        messages = body.get("messages") or []
        user_text = messages[-1]["content"] if messages else ""
        self.__class__.seen_prompts.append(user_text)

        # If prompt is a JSON dict batch (fast_inplace LLM mode), return matching JSON dict;
        # otherwise preserve BabelDOC inline placeholders like <b0>...</b0>
        translated = "这是用于自动化验收测试的高质量学术中文译文。"
        try:
            parsed_in = json.loads(user_text)
            if isinstance(parsed_in, dict):
                translated = json.dumps(
                    {k: f"译文_{k}：高质量学术中文翻译。" for k in parsed_in.keys()},
                    ensure_ascii=False,
                )
        except Exception:
            if "<b" in user_text:
                import re

                tags = re.findall(r"</?b\d+>", user_text)
                translated = "".join(tags) + translated

        resp = {
            "id": "chatcmpl-mock",
            "object": "chat.completions",
            "choices": [
                {
                    "index": 0,
                    "message": {"role": "assistant", "content": translated},
                    "finish_reason": "stop",
                }
            ],
            "usage": {"prompt_tokens": 10, "completion_tokens": 10, "total_tokens": 20},
        }
        payload = json.dumps(resp).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def test_sidecar_rpc_ingest_and_inplace_translate(tmp_path: Path):
    pdf_path = tmp_path / "academic.pdf"
    scan_path = tmp_path / "scanned.pdf"
    out_dir = tmp_path / "paper_out"
    translated_pdf = out_dir / "translated.pdf"
    _make_academic_two_col_pdf(pdf_path)
    _make_scanned_pdf(scan_path)

    # Start local mock OpenAI server (threaded so concurrent BabelDOC workers don't block)
    _MockOpenAIHandler.seen_prompts.clear()
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _MockOpenAIHandler)
    port = server.server_address[1]
    srv_thread = threading.Thread(target=server.serve_forever, daemon=True)
    srv_thread.start()

    env = os.environ.copy()
    env["PAPERLOOM_DATA_DIR"] = str(tmp_path / "pl_data")
    env["PAPERLOOM_OFFLINE_ASSETS_DIR"] = str(ROOT / "offline_assets")
    env["PYTHONUNBUFFERED"] = "1"
    env["PYTHONUTF8"] = "1"

    stderr_log = tmp_path / "sidecar_stderr.log"
    stderr_fh = open(stderr_log, "w", encoding="utf-8")
    proc = subprocess.Popen(
        [sys.executable, "-u", str(ROOT / "main.py")],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=stderr_fh,
        env=env,
        text=True,
        encoding="utf-8",
    )

    def rpc(req_id: str, method: str, params: dict) -> tuple[dict, list[dict]]:
        assert proc.stdin and proc.stdout
        proc.stdin.write(json.dumps({"id": req_id, "method": method, "params": params}) + "\n")
        proc.stdin.flush()
        progress_events = []
        for line in proc.stdout:
            line = line.strip()
            if not line:
                continue
            assert line.startswith("__PL_RPC__:"), f"Unclean stdout: {line!r}"
            msg = json.loads(line[len("__PL_RPC__:") :])
            if msg.get("event") == "progress":
                progress_events.append(msg)
                continue
            if msg.get("id") == req_id:
                return msg, progress_events
        raise AssertionError(f"EOF before response for {method}")

    try:
        # 1. Health check (restores offline assets locally)
        print("[test] step 1: health_check", flush=True)
        hc, _ = rpc("r1", "health_check", {})
        assert "error" not in hc, hc
        assert hc["result"]["ready"] is True
        assert hc["result"]["rapidocr_ready"] is True

        # 2. Ingest academic PDF (pages + metadata + figure extraction)
        print("[test] step 2: ingest academic", flush=True)
        ing, _ = rpc(
            "r2",
            "ingest_paper",
            {"paper_id": 1, "pdf_path": str(pdf_path), "output_dir": str(out_dir)},
        )
        assert "error" not in ing, ing
        res = ing["result"]
        assert res["page_count"] == 2
        assert res["arxiv_id"] == "2501.01234v1"
        assert res["is_scanned"] is False
        assert len(res["pages"]) == 2
        assert "self-attention" in res["full_text"].lower()

        # 3. Ingest scanned PDF detects is_scanned=True
        print("[test] step 3: ingest scanned", flush=True)
        ing_scan, _ = rpc(
            "r3",
            "ingest_paper",
            {"paper_id": 2, "pdf_path": str(scan_path), "output_dir": str(tmp_path / "scan_out")},
        )
        assert "error" not in ing_scan, ing_scan
        assert ing_scan["result"]["is_scanned"] is True

        # 4. In-place BabelDOC translation with glossary & skip_references=True
        print("[test] step 4: translate_pdf_inplace", flush=True)
        tr, events = rpc(
            "r4",
            "translate_pdf_inplace",
            {
                "task_id": "t1",
                "paper_id": 1,
                "pdf_path": str(pdf_path),
                "output_pdf_path": str(translated_pdf),
                "api_config": {
                    "format": "openai",
                    "base_url": f"http://127.0.0.1:{port}/v1",
                    "api_key": "sk-test",
                    "model": "mock-gpt",
                },
                "glossary_list": [{"term": "self-attention", "translation": "自注意力", "domain": "NLP"}],
                "options": {
                    "skip_references": True,
                    "concurrency": 2,
                    "ocr_scanned": True,
                    "ignore_cache": True,
                },
            },
        )
        assert "error" not in tr, tr
        assert tr["result"]["cancelled"] is False
        assert translated_pdf.exists() and translated_pdf.stat().st_size > 1000
        assert len(events) >= 2
        assert events[-1]["percent"] == 100
        assert len(_MockOpenAIHandler.seen_prompts) >= 1

        # Verify translated PDF has same page count as original (1:1 alignment!)
        orig_doc = pymupdf.open(str(pdf_path))
        trans_doc = pymupdf.open(str(translated_pdf))
        assert len(trans_doc) == len(orig_doc)
        p1_text = trans_doc[0].get_text("text")
        assert "中文" in p1_text or "译文" in p1_text
        orig_doc.close()
        trans_doc.close()

        # 5. Shutdown cleanly
        print("[test] step 5: shutdown", flush=True)
        sd, _ = rpc("r5", "shutdown", {})
        assert sd["result"]["ok"] is True
        proc.wait(timeout=10)
    finally:
        server.shutdown()
        if proc.poll() is None:
            proc.kill()
        stderr_fh.close()
