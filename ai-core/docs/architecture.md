# ai-core — Kiến trúc

## 1. Ingest (B2)

```text
bytes ─▶ loaders::extract ──▶ Markdown nhẹ (#heading, | bảng |, \f giữa trang PDF)
      ─▶ chunker::chunk_document ──▶ Chunk{section breadcrumb, page, ordinal, chunker_version}
      ─▶ EmbeddingClient (BGE-M3, nếu bật) ──▶ vector L2-normalised
      ─▶ KnowledgeStore::upsert (xoá theo media_id rồi chèn ⇒ idempotent) ──▶ rebuild BM25
```

- **Loader** thuần Rust (không cần C toolchain): `zip` + `quick-xml` cho Office, `pdf-extract` cho PDF có lớp chữ
  (PDF scan báo lỗi rõ "needs OCR" — OCR thuộc B3.14). Parser PDF được cô lập bằng `catch_unwind`.
- **Chunker**: nhận diện heading Markdown, `Chương/Phần` (L1), `Mục` (L2), `Điều` (L3), tiêu đề đánh số `1.2.`;
  bảng giữ nguyên khối (bảng quá lớn tách theo dòng, lặp header); đoạn dài cắt theo câu với overlap.
- **Indexer** bỏ qua tài liệu có cùng sha256 + chunker_version (chạy lại không sinh trùng).
- Embedding lỗi ⇒ vẫn index BM25 (cảnh báo log), không chặn ingest.

## 2. Truy xuất (B5, B8.1)

`Retriever::retrieve(query, tenants, k)`:

1. `tenants` rỗng ⇒ `TenantRequired` (không bao giờ tìm toàn kho).
2. BM25 lấy `3k` ứng viên (token gấp dấu + bigram, `aic_core::text::terms`).
3. Nếu bật hybrid và có vector: embed câu hỏi, cosine top `3k`; gộp **RRF** (k = 60).
4. Trả `k` chunk tốt nhất.

Văn bản được index = `file_name + section + text` ⇒ hỏi theo tên văn bản hay "Điều 5" đều trúng.

## 3. Agent (B6, B9)

```text
TurnInput{conversation_id, user_id, text, tenants, mode}
 │
 ├─ load Conversation (thuộc đúng user, nếu không ⇒ PermissionDenied)
 ├─ contextualize (LLM, temperature 0) nếu có lịch sử ─────────────── Status "Đang hiểu ngữ cảnh…"
 ├─ prefetch search_knowledge(câu hỏi độc lập) ───────────────────── ToolCall/ToolResult
 ├─ [React] lặp ≤ AGENT_MAX_STEPS:
 │     LLM trả JSON {thought, plan?, action, input}   ─────────────── ReasoningDelta, Plan
 │     action = answer ⇒ dừng; gọi lặp cùng tham số ⇒ nhắc, 2 lần ⇒ dừng
 │     tool (timeout 30 s, lỗi trả về cho model tự sửa) ────────────── ToolCall/ToolResult
 ├─ stream câu trả lời (system prompt + tóm tắt + lịch sử gần + context nhóm theo tài liệu)
 │     ThinkSplitter tách <think> ─────────────────────────────────── ReasoningDelta / TextDelta
 ├─ Sources (chỉ nguồn được trích) · Verification (trích dẫn bịa) · Usage · Finish
 └─ lưu hội thoại; vượt ngưỡng ⇒ compaction chạy nền
```

**Công cụ** (`aic-agent/src/tools.rs`) — tất cả nhận danh sách tenant của người hỏi:

| Tool | Dùng khi | Nguồn dữ liệu |
|------|----------|---------------|
| `search_knowledge {query,k?}` | câu hỏi nội dung | Retriever hybrid |
| `find_documents {name}` | tìm file theo tên/đường dẫn, hỗ trợ `*`/`?` | metadata tài liệu |
| `grep_documents {pattern,regex?}` | mã số, ký hiệu ("QT-07", "Điều 5") | text + breadcrumb, không dấu |
| `read_document {media_id,section?}` | cần trọn một quy trình/mục | các chunk theo thứ tự gốc |
| `browse_folder {folder?}` | số lượng / danh sách / cấu trúc ("bao nhiêu tài liệu", "thư mục a/b/c có gì", "bao nhiêu file pdf trong X") | đếm theo cây thư mục từ đường dẫn tài liệu (khớp tên gần đúng, không dấu, nhiều cấp; bỏ dần phần đầu không khớp), thư mục con + số lượng, theo loại file, file trực tiếp, trạng thái đồng bộ — **đã lọc ACL** |

**Tìm kiếm gộp nhiều tín hiệu (`Retriever::retrieve`, Weighted RRF, k = 60):**

| Tín hiệu | Nguồn | Trọng số | Khi nào |
|---------|------|---------|--------|
| Từ khoá | BM25 tiếng Việt | 1,0 | luôn |
| Ngữ nghĩa | BGE-M3 dense, chấm lại float32 | 1,0 | khi có vector |
| Chính xác | grep mã số / ký hiệu / cụm trong ngoặc kép (`exact_signals`: `QT-07`, `15/QĐ-AITS`, `BM-07-01`, `ISO 9001`) | 1,5 | khi câu hỏi có |
| Tên file / đường dẫn | `find_documents` (glob, điểm ≥ 3) → đoạn BM25 tốt nhất của mỗi file khớp | 0,8 | khi tên khớp |

Mọi tín hiệu lọc tenant + ACL trước khi xếp hạng; pool mỗi tín hiệu = max(4k, 20). Đo trên kho thật (31 nghìn tài
liệu, 1,3 triệu đoạn): ~0,5 s/truy vấn gồm cả nhúng câu hỏi qua VPN. Agent vẫn có thể gọi riêng `grep_documents` /
`find_documents` / `browse_folder` để đào sâu.

**Vector (BGE-M3, 1024 chiều) lưu int8:** mỗi đoạn một `QVector {scale, data: [i8; 1024]}` (1 KiB thay vì 4 KiB
float32), ghi trong `chunks.jsonl` dạng `"qv": "<scale>:<base64>"`; truy vấn được lượng tử hoá giống vậy và chấm
bằng tích vô hướng số nguyên (sai lệch cosine < 0,01). ~1 triệu đoạn ≈ 1 GiB RAM. Tìm dense áp tenant + ACL trước khi
xếp hạng, gộp với BM25 bằng RRF. Vector float cũ trong file vẫn đọc được (tự lượng tử hoá khi nạp).
`aic embed` bổ sung vector cho đoạn còn thiếu mà không trích chữ lại.

**Dữ liệu thư mục tới bước viết câu trả lời:** kết quả `browse_folder` / `find_documents` được giữ trong
`SourceRegistry::facts` và đưa vào prompt trả lời thành mục "DỮ LIỆU THƯ MỤC" ngay trước câu hỏi (bước viết chỉ thấy
các đoạn `[Dn]` ⇒ trước đây model tự đếm số nguồn trích dẫn và trả lời sai số lượng). Quy tắc 7 của `ANSWER_SYSTEM`:
số lượng/danh sách lấy từ mục này, không gắn `[Dn]`. Kết quả "không tìm thấy thư mục" chỉ báo cho bước lập kế hoạch,
không vào mục dữ liệu.

**Context cho câu trả lời** (`SourceRegistry::render_context`): nguồn được nhóm theo tài liệu và sắp theo
thứ tự gốc, mỗi đoạn mang heading lá (`### Điều 5…`) ⇒ model liên kết được "số hiệu ở đầu văn bản" với
"Điều 5" bên dưới (bài học từ baseline: thiếu cái này model từ chối sai).

## 4. Server

- **gRPC** (`grpc.rs`): validate → idempotency replay → trần RPC (`MAX_CONCURRENT_RPC`, vượt ⇒ `RESOURCE_EXHAUSTED`)
  → `AccessResolver` (fail-closed) → khoá 1 lượt/hội thoại (`ABORTED`) → chạy agent trong task riêng; client ngắt
  kết nối thì agent vẫn chạy hết để lưu lịch sử. `CancelInfer` huỷ qua `CancellationToken` (< 2 s).
- **HTTP nội bộ** (`http.rs`): ingest, trạng thái, liệt kê/xoá/đọc tài liệu, ask (debug), reload index.
- **Ingest worker** (`ingest.rs`): hàng đợi tokio, 3 lần thử (lỗi định dạng ⇒ FAILED ngay), trạng thái lưu
  `data/ingest_status.json`; job dở dang khi restart ⇒ FAILED kèm hướng dẫn thử lại.
- Vòng đời: warm-up (load index, start worker) → serve → Ctrl-C ⇒ huỷ lượt đang chạy, chờ worker ≤ 10 s.

## 5. Ánh xạ sự kiện → gRPC

| AgentEvent | InferChunk |
|-----------|-----------|
| `TextDelta` | `text_delta` |
| `ReasoningDelta` | `reasoning_delta` |
| `Status` | `data{name:"status", transient:true}` |
| `Plan` | `data{name:"plan"}` |
| `ToolCall` / `ToolResult` | `tool_input` / `tool_output` |
| `Sources` | `document_source` × n |
| `Verification` | `data{name:"verification"}` |
| `Usage` / `Finish` / `Error` | `usage` / `finish` / `error` |
