"""Runs ON the DGX (data tooling): OCR scanned documents of the digital-library mirror with the Qwen3.5-9B VLM.

  ~/aits/venv-sync/bin/python ocr_vlm.py ~/aits/thuvienso-ocr/todo.txt

* todo.txt: one path per line, relative to ~/aits/thuvienso (scanned PDFs / image-only DOCX that had no text).
* PDF pages are rendered with pdfium (pypdfium2) at OCR_DPI; DOCX: the embedded images (word/media) are OCR'd.
* Each page/image → VLM (OpenAI-compatible chat, image as data URL, temperature 0) with a verbatim-transcription
  prompt that returns **structured Markdown** (headings for Chương/Mục/Điều and numbered sections, one paragraph
  per block, lists, Markdown tables, repeated headers/footers dropped). Output: ~/aits/thuvienso-ocr/<path>.md, pages
  separated by form-feed (\\f) so the indexer keeps page numbers. Files already done are skipped (resumable). Smallest files first.
* Progress -> ~/aits/sync-logs/ocr.log, failures -> ~/aits/sync-logs/ocr-failures.log
Env: VLM_URL (http://127.0.0.1:8110/v1/chat/completions), VLM_MODEL (qwen3.5-9b), OCR_DPI (300 — ~11k image
tokens per A4 page),
OCR_WORKERS (10 - a 300 DPI page holds ~5-9% of the 3 GiB KV cache; at 16 the cache fills, requests queue
and time out, and throughput drops), OCR_MAX_TOKENS (4096). Truncated pages -> ~/aits/sync-logs/ocr-qc.log.
"""
import base64
import io
import json
import os
import sys
import threading
import time
import urllib.request
import zipfile
from concurrent.futures import ThreadPoolExecutor

import pypdfium2 as pdfium
from PIL import Image

HOME = os.path.expanduser("~")
SRC = os.path.join(HOME, "aits", "thuvienso")
DST = os.path.join(HOME, "aits", "thuvienso-ocr")
LOGDIR = os.path.join(HOME, "aits", "sync-logs")
VLM_URL = os.environ.get("VLM_URL", "http://127.0.0.1:8110/v1/chat/completions")
VLM_MODEL = os.environ.get("VLM_MODEL", "qwen3.5-9b")
DPI = int(os.environ.get("OCR_DPI", "300"))
WORKERS = int(os.environ.get("OCR_WORKERS", "10"))
MAX_TOKENS = int(os.environ.get("OCR_MAX_TOKENS", "4096"))
PROMPT = """Chuyển ảnh trang tài liệu này thành Markdown, chép NGUYÊN VĂN toàn bộ chữ (tiếng Việt có dấu), đúng thứ tự đọc.
Giữ cấu trúc để phục vụ tìm kiếm:
- Tên văn bản / tiêu đề lớn: "# ". Đề mục cấp tiếp theo: "## ", "### ".
- "Chương …", "Phần …" → "## Chương …"; "Mục …" → "### Mục …"; "Điều …" → "#### Điều …" (giữ nguyên chữ sau đó).
- Đề mục đánh số (1., 1.1., I., II., a)…) là tiêu đề thì dùng "#### " kèm nguyên số và tên đề mục.
- Mỗi đoạn văn là một khối, các khối cách nhau đúng MỘT dòng trống; nối các dòng bị xuống dòng giữa câu thành một đoạn.
- Danh sách: "- " hoặc "1. ". Bảng: bảng Markdown đầy đủ có hàng tiêu đề (| ô | ô |), giữ nguyên số liệu.
  Tiêu đề bảng có ô gộp nhiều cột/nhiều tầng: gộp thành MỘT hàng tiêu đề, mỗi cột ghi "Nhóm - Cột con"; mọi hàng
  phải có đúng cùng số cột với hàng tiêu đề.
- Chú ý chữ "Đ" (có gạch ngang) trong từ viết tắt, kể cả ở cuối: HĐ, PLHĐ, ĐBHĐ, QĐ, NĐ, BĐH… — không đổi thành "D".
- Giữ nguyên số hiệu, ngày tháng, con số, ký hiệu, tên riêng. Chữ ký / con dấu: ghi "[Chữ ký]" / "[Con dấu]" kèm tên nếu đọc được.
- BỎ phần đầu trang / chân trang lặp lại và số trang.
Chỉ trả về Markdown của trang, không giải thích, không dịch, không tóm tắt, không bọc trong ```. Trang không có chữ: trả về rỗng."""

os.makedirs(LOGDIR, exist_ok=True)
lock = threading.Lock()
stats = {"docs": 0, "pages": 0, "failed": 0, "skipped": 0}


def log(msg, file="ocr.log"):
    with lock, open(os.path.join(LOGDIR, file), "a", encoding="utf-8") as f:
        f.write(time.strftime("%H:%M:%S ") + msg + "\n")


def ocr_image(img: Image.Image, ctx: str = "") -> str:
    buf = io.BytesIO()
    img.convert("RGB").save(buf, format="JPEG", quality=92)
    url = "data:image/jpeg;base64," + base64.b64encode(buf.getvalue()).decode()
    body = {
        "model": VLM_MODEL,
        "temperature": 0,
        "max_tokens": MAX_TOKENS,
        "messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": url}},
            {"type": "text", "text": PROMPT},
        ]}],
    }
    for attempt in range(4):
        try:
            req = urllib.request.Request(VLM_URL, json.dumps(body).encode(), {"content-type": "application/json"})
            with urllib.request.urlopen(req, timeout=900) as r:
                choice = json.loads(r.read())["choices"][0]
            text = (choice["message"]["content"] or "").strip()
            if choice.get("finish_reason") == "length":
                # page hit OCR_MAX_TOKENS (very dense page or a repetition loop) -> list it for a re-run
                log(f"{ctx}\ttruncated at {MAX_TOKENS} tokens", "ocr-qc.log")
            # models sometimes wrap the page in a code fence despite the instruction
            if text.startswith("```"):
                text = text.split("\n", 1)[1] if "\n" in text else ""
                text = text.rsplit("```", 1)[0].strip()
            return text
        except Exception:
            if attempt == 3:
                raise
            time.sleep(5 * (attempt + 1))


def pdf_pages(path):
    pdf = pdfium.PdfDocument(path)
    try:
        for i in range(len(pdf)):
            page = pdf[i]
            yield page.render(scale=DPI / 72).to_pil()
            page.close()
    finally:
        pdf.close()


def docx_images(path):
    with zipfile.ZipFile(path) as z:
        for name in sorted(n for n in z.namelist() if n.startswith("word/media/")):
            if name.lower().endswith((".png", ".jpg", ".jpeg", ".bmp", ".tif", ".tiff", ".gif")):
                try:
                    yield Image.open(io.BytesIO(z.read(name)))
                except Exception:
                    continue


def do_one(rel):
    src = os.path.join(SRC, *rel.split("/"))
    dst = os.path.join(DST, *rel.split("/")) + ".md"
    if os.path.exists(dst):
        with lock:
            stats["skipped"] += 1
        return
    try:
        images = pdf_pages(src) if rel.lower().endswith(".pdf") else docx_images(src)
        pages = []
        for n, img in enumerate(images, 1):
            pages.append(ocr_image(img, f"{rel}#p{n}"))
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        tmp = dst + ".part"
        with open(tmp, "w", encoding="utf-8") as f:
            f.write("\f".join(pages))
        os.replace(tmp, dst)
        with lock:
            stats["docs"] += 1
            stats["pages"] += len(pages)
    except Exception as e:
        with lock:
            stats["failed"] += 1
        log(f"{rel}\t{type(e).__name__}: {str(e)[:150]}", "ocr-failures.log")


def main():
    todo = [l.strip() for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
    todo = [r for r in todo if os.path.exists(os.path.join(SRC, *r.split("/")))]
    todo.sort(key=lambda r: os.path.getsize(os.path.join(SRC, *r.split("/"))))
    t0 = time.time()
    log(f"start: {len(todo)} files, dpi {DPI}, workers {WORKERS}")

    def reporter():
        while True:
            time.sleep(60)
            with lock:
                s = dict(stats)
            el = time.time() - t0
            log(f"docs {s['docs']} pages {s['pages']} failed {s['failed']} skipped {s['skipped']} / {len(todo)} "
                f"— {s['pages'] / max(el, 1) * 60:.1f} pages/min, {el / 60:.0f} min")

    threading.Thread(target=reporter, daemon=True).start()
    with ThreadPoolExecutor(WORKERS) as pool:
        list(pool.map(do_one, todo))
    s = stats
    log(f"DONE docs {s['docs']} pages {s['pages']} failed {s['failed']} skipped {s['skipped']} in {(time.time() - t0) / 60:.0f} min")


if __name__ == "__main__":
    main()
