# ai-core

Lõi Agent RAG của AITS AI Platform (Rust). Nạp tài liệu → chunk theo cấu trúc → truy xuất
hybrid (BM25 tiếng Việt ⊕ BGE-M3) → agent ReAct với công cụ → trả lời **có trích dẫn**,
stream qua gRPC cho `realtime`.

- LLM: `qwen3-30b-a3b-instruct` tại `http://10.10.4.33:8020/v1` (vLLM, OpenAI-compatible)
- Embedding: BGE-M3 trên DGX (tuỳ chọn — không cấu hình thì chạy BM25 thuần)

## Cấu trúc

```text
ai-core/
├── Cargo.toml                  # workspace
├── proto/aits/inference/v1/    # hợp đồng gRPC (nguồn chuẩn)
├── crates/
│   ├── aic-core/               # config, domain model, lỗi, xử lý văn bản tiếng Việt
│   ├── aic-llm/                # client chat/embedding: stream SSE, retry, semaphore, tách <think>
│   ├── aic-ingest/             # loader pdf/docx/xlsx/pptx/html/md/txt/csv + chunker theo heading/Điều
│   ├── aic-rag/                # KnowledgeStore, BM25, retriever hybrid (RRF), indexer, prompt, pipeline MVP
│   ├── aic-agent/              # Agent ReAct: contextualize, tools, stream answer, self-check, compaction
│   ├── aic-server/             # binary `ai-core-server`: gRPC + HTTP nội bộ + ingest worker
│   └── aic-cli/                # binary `aic`: ingest / ask / chat / eval / stats / delete
├── eval/golden.jsonl           # bộ câu hỏi chuẩn (B4) — kết quả ở eval/results/
├── samples/kb/                 # tài liệu mẫu (đánh dấu TÀI LIỆU MẪU)
└── docs/                       # architecture, api, configuration, development
```

Quan hệ phụ thuộc (một chiều): `core ← llm ← ingest ← rag ← agent ← server/cli`.

## Chạy

```bash
cp .env.example .env                       # sửa LLM_BASE_URL / EMBEDDING_BASE_URL nếu cần
cargo build --release
./target/release/aic ingest samples/kb --tenant general
./target/release/aic ask "QT-07 gồm những bước nào?"
./target/release/ai-core-server            # gRPC :50051, HTTP :8081
```

Trên Windows nạp toolchain trước: `. scripts/rust-env.sh` (Git Bash).

## CLI `aic`

| Lệnh | Mô tả |
|------|-------|
| `aic ingest <dir|file> --tenant <id>` | Nạp đệ quy, idempotent (media_id tất định, bỏ qua file không đổi) |
| `aic ask "<câu hỏi>" [--tenant t] [--agent]` | Hỏi 1 câu: pipeline RAG cố định hoặc agent ReAct |
| `aic chat [--tenant t]` | Hội thoại nhiều lượt với agent |
| `aic eval [file] [--judge]` | Chấm recall@k, tỉ lệ trích dẫn, từ chối đúng, faithfulness (LLM-judge) |
| `aic stats` / `aic delete <media_id>` | Thống kê / xoá tài liệu |
| `aic sync <nguồn> --tenant <id> [--label] [--acl] [--transport] [--limit N] [--max-mb 100] [--concurrency 4] [--timeout-s 180] [--retry-failed] [--dry-run]` | Đồng bộ cả một cây thư mục (thư viện số). Nguồn: thư mục / UNC, hoặc `ssh://user@host/abs/path` (một lệnh `find` để liệt kê + **một** luồng `tar` để kéo file, hợp với VPN chậm). Đường dẫn tài liệu = `<label> › thư mục › … › file`; tăng dần theo manifest `DATA_DIR/sync/<tenant>.json` (file mới/đổi, gỡ file đã xoá, cập nhật ACL thay đổi mà không trích chữ lại); ACL nguồn từ `acl.jsonl` (mặc định `<root>-acl/acl.jsonl` với nguồn ssh) lưu vào từng tài liệu; ghi chỉ mục theo lô, checkpoint mỗi 2000 file / 10 phút; chỉ in số liệu, lỗi ghi `DATA_DIR/sync/<tenant>-failures.log`. Xem `fe-agent/ops/docs/thu-vien-so.md` |

Baseline v0 trên KB mẫu: recall@6 **100%**, citation **100%**, refusal **100%**, faithfulness **0.94**.

## Tài liệu

- [docs/architecture.md](docs/architecture.md) — pipeline, agent loop, sự kiện stream
- [docs/api.md](docs/api.md) — gRPC + HTTP nội bộ
- [docs/configuration.md](docs/configuration.md) — toàn bộ biến môi trường
- [docs/development.md](docs/development.md) — build, test, quy ước, thêm tool/loader
