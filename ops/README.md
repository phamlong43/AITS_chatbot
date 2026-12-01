# AITS AI Platform — vận hành chung (`fe-agent/ops/`)

> Thư mục gốc chỉ chứa 4 repo. Phần dùng chung cho cả hệ thống (script chạy/dừng, tài liệu tổng, ADR,
> hạ tầng dev, GitOps, giám sát) đặt ở đây vì fe-agent là điểm vào của người dùng.

Bộ 4 repo Rust xây Trợ lý AI hỏi đáp tài liệu nội bộ có trích dẫn, theo
`timelineChatbot_RAG.xlsx` (v3, 14 bước). Mỗi thư mục là **một repo độc lập**
(git riêng, build riêng, deploy riêng), nối với nhau qua hợp đồng HTTP/gRPC rõ ràng.

| Repo | Vai trò | Cổng | Bước timeline |
|------|---------|------|---------------|
| [`ai-core/`](../../ai-core/README.md) | Lõi agent: ingest → chunk → BM25/BGE-M3 hybrid → ReAct agent → trả lời có trích dẫn, stream qua gRPC | gRPC `50051`, HTTP `8081` | B1–B9 |
| [`api-core/`](../../api-core/README.md) | Đăng nhập (local / OTP / LDAP), JWT, phòng ban, tài liệu, API kiểm quyền nội bộ (fail-closed) | `8082` | B10 |
| [`realtime/`](../../realtime/README.md) | Phiên chat + tin nhắn, cầu nối SSE (AI SDK UI Message Stream) ⇄ gRPC ai-core, dừng, tự đặt tiêu đề | `8083` | B11 |
| [`fe-agent/`](../README.md) | BFF Rust (cookie HttpOnly, refresh token, proxy SSE, CSRF) + giao diện web | `3000` | B12 |

```text
 Trình duyệt ──▶ fe-agent (BFF :3000) ──/bff/api──▶ api-core (:8082) ──HTTP nội bộ──▶ ai-core HTTP (:8081)
                     │                                   ▲  (kiểm quyền tenant, fail-closed)   │
                     └──/bff/rt (SSE)──▶ realtime (:8083) ──gRPC InferChat──▶ ai-core gRPC (:50051)
                                                                                 │
                                       LLM: Qwen3-30B-A3B @ http://10.10.4.33:8020/v1 (vLLM)
                                       Embedding: BGE-M3 @ DGX (tuỳ chọn → hybrid BM25 ⊕ dense)
```

## Chạy nhanh (Windows)

Chạy từ thư mục gốc (chứa 4 repo):

```powershell
# 1 lần: cài toolchain (xem docs/getting-started.md)
.\fe-agent\ops\scripts\start-all.ps1 -SeedKb     # build release nếu thiếu, nạp KB mẫu, chạy 4 service
# mở http://localhost:3000  — đăng nhập admin / Admin@123  hoặc Email OTP (mã dev hiện trên màn hình)
.\fe-agent\ops\scripts\stop-all.ps1
```

Chạy riêng một service: `<repo>\scripts
un.ps1` (đọc `<repo>\.env`).

## Tài liệu

- [docs/getting-started.md](docs/getting-started.md) — cài đặt, chạy, kiểm thử end-to-end
- [docs/architecture.md](docs/architecture.md) — kiến trúc tổng, luồng dữ liệu, bảo mật, hợp đồng giữa các repo
- [docs/timeline-mapping.md](docs/timeline-mapping.md) — đối chiếu từng task timeline ↔ code, trạng thái
- [docs/adr/](docs/adr/README.md) — các quyết định kiến trúc · [docs/runbooks/](docs/runbooks/README.md) · [docs/pilot/](docs/pilot/README.md)
- Mỗi repo có `README.md` + `docs/` riêng (kiến trúc, API, cấu hình, phát triển).

## Cấu trúc `ops/`

```text
ops/
├── scripts/      # start-all.ps1, stop-all.ps1 (cả hệ thống)
├── docs/         # getting-started, architecture, timeline-mapping, adr/, runbooks/, pilot/
├── infra/        # docker-compose dev: Postgres, Qdrant, Redis, MinIO (B1.2, khung)
├── gitops/       # Argo CD Application trỏ tới <repo>/deploy/k8s/overlays/<env> (B13, khung)
└── monitoring/   # Prometheus + cảnh báo + Grafana (B13, khung)
```

## Nguyên tắc (theo timeline)

1. **Đo trước, tối ưu sau** — `aic eval` chạy bộ câu hỏi chuẩn; baseline v0 được lưu ở `ai-core/eval/results/`.
2. **Phân quyền fail-closed** — mọi đường lấy tài liệu đều lọc theo tenant; lỗi/timeout khi kiểm quyền ⇒ từ chối.
3. **Tính năng nặng bật/tắt bằng cờ** — hybrid, agent mode, compaction… cấu hình qua `.env`.
4. **Một agent chính (ReAct)** điều phối; không làm hệ đa agent ngang hàng.
