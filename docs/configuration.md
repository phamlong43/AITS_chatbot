# ai-core — Cấu hình

Đọc từ biến môi trường hoặc file `.env`. Trong bộ platform, mọi key nằm ở **một file duy nhất** `C:\AI-platform\.env` (mẫu: `.env.example` ở thư mục gốc) — service tự tìm `.env` từ thư mục chạy ngược lên; có thể chỉ định bằng `AITS_ENV_FILE`. Cổng/thư mục dùng key có tiền tố `AI_CORE_` (`AI_CORE_HTTP_ADDR`, `AI_CORE_GRPC_ADDR`, `AI_CORE_DATA_DIR`), fallback về `HTTP_ADDR`/`GRPC_ADDR`/`DATA_DIR` khi deploy riêng. Giá trị không hợp lệ ⇒ service dừng khi khởi động.

| Biến | Mặc định | Ý nghĩa |
|------|---------|---------|
| `DATA_DIR` | `./data` | Thư mục index, hội thoại, trạng thái ingest |
| `GRPC_ADDR` / `HTTP_ADDR` | `0.0.0.0:50051` / `0.0.0.0:8081` | Địa chỉ lắng nghe |
| `MAX_CONCURRENT_RPC` | `100` | Trần lượt InferChat đồng thời |
| `LLM_BASE_URL` | `http://10.10.4.33:8020/v1` | Server OpenAI-compatible |
| `LLM_MODEL` | `qwen3-30b-a3b-instruct` | Model trả lời |
| `LLM_FAST_MODEL` | = `LLM_MODEL` | Model cho viết lại câu hỏi / tiêu đề |
| `LLM_API_KEY` | — | Bearer key (nếu server yêu cầu) |
| `LLM_TEMPERATURE` / `LLM_TOP_P` | `0.7` / `0.8` | Mặc định sampling (câu trả lời RAG dùng 0.2–0.3) |
| `LLM_MAX_TOKENS` | `4096` | Trần token đầu ra |
| `LLM_MAX_CONCURRENCY` | `16` | Semaphore gọi LLM |
| `LLM_MAX_RETRIES` / `LLM_TIMEOUT_S` | `3` / `300` | Retry (429/5xx/mạng) với backoff mũ; timeout mỗi request |
| `EMBEDDING_BASE_URL` | — (tắt) | Endpoint BGE-M3 trên DGX, ví dụ `http://dgx:8000/v1` |
| `EMBEDDING_MODEL` | `BAAI/bge-m3` | Tên model embedding |
| `EMBEDDING_BATCH_SIZE` / `EMBEDDING_MAX_CONCURRENCY` | `32` / `8` | |
| `RAG_TOP_K` | `6` | Số chunk đưa vào câu trả lời |
| `RAG_CHUNK_SIZE` / `RAG_CHUNK_OVERLAP` | `1200` / `150` | Ký tự; overlap < size |
| `RAG_HYBRID_ENABLED` | `true` | BM25 ⊕ dense (chỉ hiệu lực khi có embedding) |
| `RAG_MAX_CONTEXT_CHARS` | `12000` | Ngân sách context nguồn |
| `AGENT_MODE` | `react` | `react` (ReAct + tools) hoặc `rag` (1 bước); realtime có thể ghi đè mỗi request |
| `AGENT_MAX_STEPS` | `4` | Số vòng quyết định tối đa sau prefetch |
| `AGENT_HISTORY_WINDOW` | `8` | Số tin gần nhất giữ nguyên văn |
| `AGENT_COMPACTION_THRESHOLD` | `20` | Vượt số tin chưa tóm tắt ⇒ compaction |
| `API_CORE_URL` | — | Bật kiểm quyền qua api-core. Rỗng = **dev mode** (tenant của request + `PUBLIC_TENANT`) |
| `INTERNAL_API_KEY` | `dev-internal-key-change-me` | Khoá service-to-service (phải trùng api-core) |
| `ACCESS_CHECK_TIMEOUT_MS` | `3000` | Quá hạn ⇒ từ chối |
| `PUBLIC_TENANT` | `general` | Kho chung mọi nhân viên đọc được |
| `RUST_LOG` | `info,aic=debug` | Mức log (`aic_rag=debug` in prompt RAG) |

> Production: đổi `INTERNAL_API_KEY`, đặt `API_CORE_URL`, không để dev mode.
