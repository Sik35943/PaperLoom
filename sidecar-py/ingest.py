import re
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

import httpx
import numpy as np
import pymupdf

from assets_helper import ensure_offline_assets_ready, get_doclayout_model, get_rapidocr_engine

DOI_RE = re.compile(r"\b(10\.\d{4,9}/[-._;()/:A-Za-z0-9]+)\b")
ARXIV_RE = re.compile(
    r"(?:arXiv\s*:\s*|arxiv\.org/(?:abs|pdf)/)(\d{4}\.\d{4,5}(?:v\d+)?)",
    re.IGNORECASE,
)


def _clean_doi(raw: str) -> str:
    return raw.rstrip(".,;)]}>\"'")


def _fetch_crossref(doi: str) -> dict[str, Any] | None:
    try:
        url = f"https://api.crossref.org/works/{doi}"
        with httpx.Client(timeout=8.0, follow_redirects=True) as client:
            r = client.get(url, headers={"User-Agent": "PaperLoom/1.0 (https://github.com/Sik35943/PaperLoom)"})
            if r.status_code != 200:
                return None
            msg = r.json().get("message", {})
            titles = msg.get("title") or []
            title = titles[0].strip() if titles else ""
            authors = []
            for a in msg.get("author") or []:
                given = (a.get("given") or "").strip()
                family = (a.get("family") or "").strip()
                full = f"{given} {family}".strip()
                if full:
                    authors.append(full)
            journals = msg.get("container-title") or []
            journal = journals[0].strip() if journals else ""
            year = None
            for key in ("published-print", "published-online", "issued", "created"):
                parts = ((msg.get(key) or {}).get("date-parts") or [[]])[0]
                if parts and isinstance(parts[0], int):
                    year = parts[0]
                    break
            abstract = msg.get("abstract") or ""
            abstract = re.sub(r"<[^>]+>", " ", abstract)
            abstract = re.sub(r"\s+", " ", abstract).strip()
            return {
                "title": title,
                "authors": authors,
                "journal": journal,
                "year": year,
                "doi": doi,
                "abstract": abstract,
            }
    except Exception:
        return None


def _fetch_arxiv(arxiv_id: str) -> dict[str, Any] | None:
    try:
        url = f"https://export.arxiv.org/api/query?id_list={arxiv_id}"
        with httpx.Client(timeout=8.0, follow_redirects=True) as client:
            r = client.get(url)
            if r.status_code != 200:
                return None
            root = ET.fromstring(r.text)
            ns = {"atom": "http://www.w3.org/2005/Atom"}
            entry = root.find("atom:entry", ns)
            if entry is None:
                return None
            title_el = entry.find("atom:title", ns)
            title = re.sub(r"\s+", " ", (title_el.text or "")).strip() if title_el is not None else ""
            if not title or title.lower() == "error":
                return None
            authors = []
            for a in entry.findall("atom:author", ns):
                name_el = a.find("atom:name", ns)
                if name_el is not None and name_el.text:
                    authors.append(name_el.text.strip())
            summary_el = entry.find("atom:summary", ns)
            abstract = re.sub(r"\s+", " ", (summary_el.text or "")).strip() if summary_el is not None else ""
            pub_el = entry.find("atom:published", ns)
            year = None
            if pub_el is not None and pub_el.text and len(pub_el.text) >= 4:
                try:
                    year = int(pub_el.text[:4])
                except ValueError:
                    year = None
            return {
                "title": title,
                "authors": authors,
                "journal": "arXiv",
                "year": year,
                "arxiv_id": arxiv_id,
                "abstract": abstract,
            }
    except Exception:
        return None


def _extract_figures(
    doc: pymupdf.Document,
    output_dir: Path,
    max_pages_for_figures: int = 80,
) -> list[dict[str, Any]]:
    figures_dir = output_dir / "figures"
    figures_dir.mkdir(parents=True, exist_ok=True)
    figures: list[dict[str, Any]] = []

    try:
        model = get_doclayout_model()
    except Exception:
        return figures

    fig_idx = 0
    tab_idx = 0
    page_limit = min(len(doc), max_pages_for_figures)

    for page_index in range(page_limit):
        page = doc[page_index]
        page_rect = page.rect
        if page_rect.width <= 0 or page_rect.height <= 0:
            continue

        # Render at 150 DPI for layout detection
        det_dpi = 150
        pix = page.get_pixmap(dpi=det_dpi, colorspace=pymupdf.csRGB)
        img = np.frombuffer(pix.samples, dtype=np.uint8).reshape(pix.height, pix.width, 3)
        scale_x = page_rect.width / float(pix.width)
        scale_y = page_rect.height / float(pix.height)

        try:
            lock = getattr(model, "lock", None)
            if lock is not None:
                with lock:
                    yolo_results = model.predict(img)
            else:
                yolo_results = model.predict(img)
        except Exception:
            continue
        if not yolo_results:
            continue

        res = yolo_results[0]
        names = getattr(res, "names", {}) or {}
        boxes = getattr(res, "boxes", None)
        if not boxes:
            continue

        # Collect visual boxes and caption boxes in PDF point coordinates
        visuals: list[dict[str, Any]] = []
        captions: list[dict[str, Any]] = []
        for box in boxes:
            xyxy = getattr(box, "xyxy", None)
            if xyxy is None or len(xyxy) < 4:
                continue
            x0, y0, x1, y1 = float(xyxy[0]), float(xyxy[1]), float(xyxy[2]), float(xyxy[3])
            conf = float(getattr(box, "conf", 0.0))
            cls_id = int(getattr(box, "cls", -1))
            if conf < 0.35:
                continue
            cls_name = str(names.get(cls_id, "")).lower()
            rect = pymupdf.Rect(
                max(0.0, x0 * scale_x),
                max(0.0, y0 * scale_y),
                min(page_rect.width, x1 * scale_x),
                min(page_rect.height, y1 * scale_y),
            )
            if rect.width < 30 or rect.height < 25:
                continue

            if cls_name in ("figure", "table"):
                visuals.append({"kind": cls_name, "rect": rect, "conf": conf})
            elif cls_name in ("figure_caption", "table_caption", "caption"):
                cap_text = re.sub(r"\s+", " ", page.get_text("text", clip=rect)).strip()
                if cap_text:
                    captions.append({"kind": cls_name, "rect": rect, "text": cap_text})

        # Sort visuals top-to-bottom, left-to-right
        visuals.sort(key=lambda item: (round(item["rect"].y0 / 40.0), item["rect"].x0))

        for item in visuals:
            kind = item["kind"]
            rect: pymupdf.Rect = item["rect"]

            # Associate nearest compatible caption
            best_caption = ""
            best_dist = 1e9
            for cap in captions:
                cap_rect: pymupdf.Rect = cap["rect"]
                if kind == "figure" and cap["kind"] == "table_caption":
                    continue
                if kind == "table" and cap["kind"] == "figure_caption":
                    continue
                # Horizontal overlap check
                horiz_overlap = min(rect.x1, cap_rect.x1) - max(rect.x0, cap_rect.x0)
                if horiz_overlap < -40:
                    continue
                # Vertical distance between edges
                if cap_rect.y0 >= rect.y1:
                    dist = cap_rect.y0 - rect.y1
                elif rect.y0 >= cap_rect.y1:
                    dist = rect.y0 - cap_rect.y1
                else:
                    dist = 0.0
                if dist < best_dist and dist < 120:
                    best_dist = dist
                    best_caption = cap["text"]

            # High-DPI crop with slight padding
            pad = 4.0
            crop_rect = pymupdf.Rect(
                max(0.0, rect.x0 - pad),
                max(0.0, rect.y0 - pad),
                min(page_rect.width, rect.x1 + pad),
                min(page_rect.height, rect.y1 + pad),
            )
            if kind == "figure":
                fig_idx += 1
                item_id = f"fig_{fig_idx}"
            else:
                tab_idx += 1
                item_id = f"tab_{tab_idx}"

            rel_path = f"figures/{item_id}.png"
            out_file = output_dir / rel_path
            try:
                crop_pix = page.get_pixmap(clip=crop_rect, dpi=220, colorspace=pymupdf.csRGB)
                crop_pix.save(str(out_file))
            except Exception:
                continue

            figures.append(
                {
                    "id": item_id,
                    "page": page_index + 1,
                    "type": kind,
                    "caption": best_caption,
                    "caption_zh": "",
                    "img_path": rel_path,
                    "bbox": {
                        "x": round(rect.x0 / page_rect.width, 5),
                        "y": round(rect.y0 / page_rect.height, 5),
                        "w": round(rect.width / page_rect.width, 5),
                        "h": round(rect.height / page_rect.height, 5),
                    },
                    "ai_analysis": "",
                }
            )

    return figures


def ingest_paper(pdf_path: str, output_dir: str, paper_id: int | None = None) -> dict[str, Any]:
    ensure_offline_assets_ready()
    pdf_file = Path(pdf_path)
    out_dir = Path(output_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    doc = pymupdf.open(str(pdf_file))
    try:
        page_count = len(doc)
        pages: list[dict[str, Any]] = []
        total_chars = 0
        image_only_pages = 0

        for idx in range(page_count):
            page = doc[idx]
            text = page.get_text("text", sort=True) or ""
            cleaned = text.strip()
            total_chars += len(cleaned)
            if len(cleaned) < 25 and len(page.get_images(full=False)) > 0:
                image_only_pages += 1
            pages.append({"page_no": idx + 1, "text": cleaned})

        is_scanned = page_count > 0 and (
            (total_chars / max(1, page_count) < 40) or (image_only_pages / max(1, page_count) >= 0.5)
        )

        # If scanned, run RapidOCR on first 2 pages so search & metadata still work
        if is_scanned:
            try:
                ocr = get_rapidocr_engine()
                for idx in range(min(2, page_count)):
                    if len(pages[idx]["text"]) < 25:
                        pix = doc[idx].get_pixmap(dpi=180, colorspace=pymupdf.csRGB)
                        img = np.frombuffer(pix.samples, dtype=np.uint8).reshape(
                            pix.height, pix.width, 3
                        )
                        ocr_res, _ = ocr(img)
                        if ocr_res:
                            pages[idx]["text"] = "\n".join(line[1] for line in ocr_res if line[1])
            except Exception:
                pass

        full_text = "\n\n".join(f"[Page {p['page_no']}]\n{p['text']}" for p in pages if p["text"])
        first_two_pages = "\n\n".join(p["text"] for p in pages[:2] if p["text"])[:8000]

        # Waterfall metadata extraction: DOI -> arXiv -> PDF metadata -> LLM fallback hint
        meta: dict[str, Any] = {
            "title": "",
            "authors": [],
            "journal": "",
            "year": None,
            "doi": "",
            "arxiv_id": "",
            "abstract": "",
        }
        needs_llm_metadata = True

        doi_match = DOI_RE.search(first_two_pages)
        arxiv_match = ARXIV_RE.search(first_two_pages)
        if doi_match:
            doi = _clean_doi(doi_match.group(1))
            meta["doi"] = doi
            cr = _fetch_crossref(doi)
            if cr and cr.get("title"):
                meta.update({k: v for k, v in cr.items() if v})
                needs_llm_metadata = not bool(meta.get("abstract"))

        if arxiv_match:
            ax_id = arxiv_match.group(1)
            meta["arxiv_id"] = ax_id
            if not meta.get("title") or not meta.get("abstract"):
                ax = _fetch_arxiv(ax_id)
                if ax and ax.get("title"):
                    for k, v in ax.items():
                        if v and not meta.get(k):
                            meta[k] = v
                    needs_llm_metadata = not bool(meta.get("title") and meta.get("authors"))

        # Fallback to embedded PDF metadata
        pdf_meta = doc.metadata or {}
        if not meta["title"] and pdf_meta.get("title"):
            t = str(pdf_meta["title"]).strip()
            if len(t) > 4 and not t.lower().endswith(".pdf"):
                meta["title"] = t
        if not meta["authors"] and pdf_meta.get("author"):
            raw_authors = re.split(r"[,;]+|\band\b", str(pdf_meta["author"]))
            meta["authors"] = [a.strip() for a in raw_authors if a.strip()]

        # Heuristic first-line title / abstract extraction when offline
        if not meta["abstract"] and first_two_pages:
            abs_match = re.search(
                r"(?:^|\n)\s*Abstract\s*[:.\-\n]\s*(.+?)(?:\n\s*(?:1\s*\.?\s*Introduction|Keywords|Index Terms)\b)",
                first_two_pages,
                re.IGNORECASE | re.DOTALL,
            )
            if abs_match:
                meta["abstract"] = re.sub(r"\s+", " ", abs_match.group(1)).strip()[:2500]

        figures = _extract_figures(doc, out_dir)

        return {
            "paper_id": paper_id,
            "title": meta["title"],
            "authors": meta["authors"],
            "journal": meta["journal"],
            "year": meta["year"],
            "doi": meta["doi"],
            "arxiv_id": meta["arxiv_id"],
            "abstract": meta["abstract"],
            "full_text": full_text,
            "page_count": page_count,
            "pages": pages,
            "figures": figures,
            "is_scanned": is_scanned,
            "needs_llm_metadata": needs_llm_metadata,
            "first_two_pages": first_two_pages,
        }
    finally:
        doc.close()
