# infra/ — Hạ tầng (timeline B1.2)

> **Trạng thái:** ⬜ khung — service hiện chạy bằng lưu trữ file, chưa cần các thành phần dưới đây.

| Thành phần | Thay cho | Repo dùng |
|-----------|---------|-----------|
| Postgres | `api-core/data/db.json`, `realtime/data/chat.json` | api-core, realtime (+ memory ai-core) |
| Qdrant | `ai-core/data` (chunk + vector) | ai-core |
| Redis | trạng thái trong RAM (stream bus, rate limit, cache tenant) | realtime, ai-core |
| MinIO | file tài liệu gốc trên đĩa | api-core, ai-core (`aic-sync`) |

`dev/docker-compose.yml` dựng cả 4 cho máy có Docker. Các điểm thay thế trong code: `docs/architecture.md §5`.
