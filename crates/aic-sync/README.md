# aic-sync — Đồng bộ thư viện số & OCR (timeline B3)

> **Trạng thái:** ⬜ khung (scaffold) — interface + bản mặc định an toàn, chưa nối vào luồng chạy.

## Phạm vi
1. Quét thư mục chia sẻ (SMB) của thư viện số → phát hiện file mới/sửa/xoá (etag = size+mtime hoặc hash).
2. Sao chép lên object store (MinIO) → ingest với `path` (breadcrumb `ISO › Mua hàng › …`).
3. File scan/ảnh ⇒ OCR (Tesseract/PaddleOCR trên DGX) trước khi chunk.
4. Màn admin đồng bộ (B12.12) đọc trạng thái job từ đây.

## Cấu trúc
```text
src/
├── lib.rs      # re-export
├── source.rs   # RemoteFile, trait SourceConnector
├── smb.rs      # SmbConnector — chưa triển khai
├── ocr.rs      # trait OcrEngine, NoOcr
└── plan.rs     # SyncPlan::diff — đã có logic + unit test
```

## Điểm nối
Job định kỳ (sẽ thêm lệnh `aic sync`) hoặc binary riêng; ingest qua `POST /v1/ingest` sẵn có.
