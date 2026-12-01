# ai-core — Phát triển

## Build & test

```bash
. ../scripts/rust-env.sh        # Windows/Git Bash: Rust GNU + mingw trên PATH
cargo build                     # debug
cargo test                      # unit test toàn workspace
cargo clippy --all-targets      # lint
cargo build --release
```

Unit test hiện có: chuẩn hoá/gấp dấu tiếng Việt, giữ mã số (`QT-07`, `123/QĐ-AITS`), BM25 xếp hạng & lọc tenant,
chunker (breadcrumb, bảng nguyên khối, cắt đoạn dài, số trang PDF), tách `<think>` qua nhiều delta, parse quyết định
agent (code fence, alias, input hỏng).

## Quy tắc vàng

1. **Mọi thay đổi ảnh hưởng chất lượng phải chạy `aic eval`** và so với file gần nhất trong `eval/results/`.
   Điểm không được tụt (timeline nguyên tắc #1).
2. API đọc dữ liệu mới **phải nhận `tenants: &[String]`** và gọi `require_tenants` — không ngoại lệ.
3. Tính năng nặng thêm vào sau một cờ trong `aic_core::config` (mặc định tắt cho tới khi số đo chứng minh).
4. Prompt là hằng số (`prompts.rs`), phần cố định đặt đầu để tận dụng prefix cache của vLLM.

## Thêm một tool cho agent

1. Thêm biến thể vào `ToolCall` (`aic-agent/src/tools.rs`) + `name()`, `signature()`, `status_label()`.
2. Cài đặt nhánh trong `execute()` — nhận `ctx.tenants`, đăng ký chunk vào `ctx.registry` để có mã `[Dn]`.
3. Mô tả tool (kèm ví dụ đúng/sai) trong `AGENT_SYSTEM` (`aic-agent/src/prompts.rs`).
4. Thêm alias trong `parse_decision` nếu model hay gọi tên khác; viết test.
5. Thêm câu vào `eval/golden.jsonl` cho nhóm câu hỏi tool đó.

## Thêm một loader

Thêm nhánh trong `aic-ingest/src/loaders.rs::extract` và đuôi file vào `SUPPORTED_EXTENSIONS`. Output nên là
Markdown nhẹ (`#` heading, `|` bảng, `\x0c` giữa trang) để chunker giữ cấu trúc.

## Đổi kho lưu trữ (Qdrant/Postgres)

`KnowledgeStore` là điểm thay thế duy nhất: giữ nguyên chữ ký công khai (`upsert`, `delete`, `search_bm25`,
`search_dense`, `find_documents`, `grep`, `read_document`, `list_documents`, `stats`) — retriever, agent và server
không cần sửa.
