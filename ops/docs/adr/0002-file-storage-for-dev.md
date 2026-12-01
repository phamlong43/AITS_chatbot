# 0002 — Lưu trữ file cho giai đoạn đầu

- **Trạng thái:** Chấp nhận
- **Ngày:** 2026-11-30

## Bối cảnh
Timeline B1.2 dự kiến Qdrant/Postgres/Redis/MinIO, nhưng máy dev không có Docker.

## Quyết định
Mỗi service lưu JSON/JSONL ghi nguyên tử trong `data/`; mỗi kho là một module duy nhất để thay thế sau.

## Hệ quả
- Chạy được ngay, không cần hạ tầng.
- Chỉ 1 replica mỗi service; không phù hợp tải lớn ⇒ chuyển sang Postgres/Qdrant/Redis/MinIO trước pilot (B14).
