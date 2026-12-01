# ai-core — Cấu hình

Đọc từ biến môi trường hoặc file `.env` (xem `.env.example`). Giá trị không hợp lệ ⇒ service dừng khi khởi động.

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
| `EMBEDDING_BASE_URL` | — (tắt) | Endpoint BGE-M3 trên DGX: `http://10.10.4.33:8010/v1` (container `llm-bge-m3-min`) |
| `EMBEDDING_MODEL` | `BAAI/bge-m3` | Tên model embedding — với container trên DGX là `bge-m3` (served-model-name) |
| `EMBEDDING_BATCH_SIZE` / `EMBEDDING_MAX_CONCURRENCY` | `32` / `8` | |
| `RAG_TOP_K` | `6` | Số chunk đưa vào câu trả lời |
| `RAG_CHUNK_SIZE` / `RAG_CHUNK_OVERLAP` | `1200` / `150` | Ký tự; overlap < size |
| `RAG_HYBRID_ENABLED` | `true` | BM25 ⊕ dense (chỉ hiệu lực khi có embedding) |
| `RAG_MAX_CONTEXT_CHARS` | `12000` | Ngân sách context nguồn |
| `RAG_MAX_CHUNKS_PER_DOC` | `300` | Trần số đoạn giữ lại cho một tài liệu; phần dư bị bỏ (bảng tính dài / dữ liệu xuất khẩu có thể sinh hàng nghìn đoạn). Đổi trần không tự đánh chỉ mục lại tài liệu cũ |
| `KNOWLEDGE_URL` | — (local) | Tuỳ chọn: truy vấn chỉ mục của **một ai-core khác** qua `POST /v1/knowledge/{retrieve,find,grep,read}` thay vì `DATA_DIR`. Bố trí hiện tại để trống (chỉ mục ở PC) |
| `KNOWLEDGE_API_KEY` | = `INTERNAL_API_KEY` | `x-internal-key` gửi tới `KNOWLEDGE_URL` |
| `KNOWLEDGE_TIMEOUT_S` | `30` | Timeout mỗi truy vấn tới `KNOWLEDGE_URL` |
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
