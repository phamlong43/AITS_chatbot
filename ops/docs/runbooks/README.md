# Runbooks — Vận hành (timeline B13)

> **Trạng thái:** ⬜ khung. Mỗi runbook: triệu chứng → kiểm tra → xử lý → khi nào báo ai.

| Runbook (sẽ viết) | Khi nào |
|-------------------|--------|
| `llm-down.md` | `LlmErrorRateHigh`, chat trả lỗi "llm error" |
| `embedding-down.md` | Ingest FAILED, `embeddings: false` trên `/health` |
| `ingest-stuck.md` | Tài liệu kẹt PENDING/PROCESSING |
| `ldap-down.md` | Đăng nhập Windows trả 503 |
| `rotate-secrets.md` | Đổi `JWT_SECRET` / `INTERNAL_API_KEY` (đồng bộ các repo) |
| `restore-data.md` | Khôi phục `data/` từ backup |
