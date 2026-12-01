# Đối chiếu timeline ↔ code

Nguồn: `C:\aits\timelineChatbot_RAG.xlsx` (v3). Ký hiệu: ✅ đã có và chạy được · 🟡 có khung/bản rút gọn ·
⬜ chưa làm (đúng lịch timeline, để các sprint sau).

## GĐ1 — RAG tối thiểu

| Task | Nội dung | Trạng thái | Code |
|------|----------|-----------|------|
| B1.1 | Khung service, vòng đời, config từ .env | ✅ | `ai-core/crates/aic-server/src/main.rs`, `aic-core/src/config.rs` |
| B1.2 | Hạ tầng dev Qdrant/Postgres/Redis/MinIO | 🟡 | Dev chạy không cần hạ tầng (file store); điểm thay thế: `docs/architecture.md §5` |
| B1.3 | Kết nối LLM + embedding, giới hạn đồng thời, retry 429 | ✅ | `aic-llm/src/chat.rs`, `embedding.rs` |
| B1.4 | CI lint + test, quy ước code | 🟡 | `cargo test`/`clippy` mỗi repo; pipeline GitLab chưa thêm |
| B2.1 | Đọc pdf/docx/xlsx/pptx/csv/html/md/txt | ✅ | `aic-ingest/src/loaders.rs` |
| B2.2 | Chunk theo heading/điều khoản, bảng nguyên khối, metadata | ✅ | `aic-ingest/src/chunker.rs` |
| B2.3 | Embedding + ghi kho, index theo tenant/media | ✅ | `aic-rag/src/indexer.rs`, `store.rs` |
| B2.4 | Ingest worker PENDING/DONE/FAILED + retry | ✅ | `aic-server/src/ingest.rs` |
| B2.5 | Sửa/xoá tài liệu → xoá point cũ | ✅ | `KnowledgeStore::upsert/delete` |
| B2.6 | Nạp hàng loạt, idempotent | ✅ | `aic ingest` (media_id tất định + sha256) |
| B3.x | Đồng bộ thư viện số, ACL, OCR | 🟡 | Tài liệu 6 share đã chép lên DGX (`ops/thuvienso/mirror.py`), quét ACL (`acl_scan.py`), lệnh `aic sync` (cây thư mục → đường dẫn, tăng dần). Còn: nguồn SSH cho PC, ACL vào chỉ mục, OCR. Chi tiết: `docs/thu-vien-so.md` |
| B4.1 | Bộ câu hỏi chuẩn | ⬜ | Bộ 15 câu trên tài liệu mẫu tự sinh đã xoá (2026-12-01); cần nghiệp vụ soạn 30–50 câu trên thư viện số — định dạng `ai-core/eval/README.md` |
| B4.2 | Script chấm recall@k / faithfulness / citation / refusal | ✅ | `aic eval [--judge]` → `eval/results/*.json` |
| B5.1 | Tìm top-k BẮT BUỘC lọc tenant | ✅ | `Retriever::retrieve`, `AicError::TenantRequired` |
| B5.2 | Prompt bám tài liệu, trích [Dn], không biết thì nói | ✅ | `aic-rag/src/prompts.rs`, `sources.rs` |
| B5.3 | Pipeline CLI | ✅ | `aic ask` |
| B5.4 | Baseline v0 | ⬜ | Baseline cũ đo trên tài liệu mẫu tự sinh đã xoá; đo lại khi có bộ câu hỏi thật (B4.1) |

## GĐ2 — Agent hội thoại

| Task | Nội dung | Trạng thái | Code |
|------|----------|-----------|------|
| B6.1–B6.2 | State hội thoại + lưu lịch sử (thread = conversation) | ✅ | `aic-agent/src/conversation.rs` |
| B6.3 | Viết lại câu hỏi theo ngữ cảnh | ✅ | `Agent::contextualize` |
| B6.4 | RAG trong luồng agent | ✅ | `Agent::gather` (AgentMode::Rag) |
| B6.5 | Nén lịch sử (compaction) | ✅ | `Agent::compact` (nền, tóm tắt cuốn chiếu) |
| B7.1 | Hợp đồng proto InferChat/CancelInfer/GenerateTitle | ✅ | `ai-core/proto/aits/inference/v1/inference.proto` |
| B7.2 | gRPC server + validate | ✅ | `aic-server/src/grpc.rs` |
| B7.3 | Stream TextDelta/Reasoning/Source/Finish, tách `<think>` | ✅ | `grpc.rs::map_event`, `aic-llm/src/think.rs` |
| B7.4 | Trần 100 RPC, khoá 1 lượt/hội thoại, idempotency, cancel | ✅ | `AppState::{rpc_sem, begin_turn, idem_*}` (in-memory thay Redis) |
| B8.1 | Hybrid BM25 + dense, RRF | ✅ | `retriever.rs`; BGE-M3 trên DGX (`llm-bge-m3-min`, cổng 8010, GPU 0,02 ≈ 1,7 GiB); vector int8; `aic embed` nhúng phần còn thiếu |
| B8.2–B8.3 | Rerank, grade/refine | ⬜ | Sau khi có endpoint rerank; cờ config sẽ thêm |
| B9.1–B9.2 | Chọn luồng + vòng lặp ReAct | ✅ | `Agent::gather`, `tools::parse_decision` |
| B9.3 | Context engineering (system prompt, mô tả tool đúng/sai) | ✅ | `aic-agent/src/prompts.rs` |
| B9.4 | Ngân sách context kết quả tool | ✅ | `budget_observations` |
| B9.5 | Timeout/lỗi tool trả thông báo cho model tự sửa | ✅ | `Agent::call_tool` |
| B9.6–B9.9 | Tool search_knowledge / find_documents / grep_documents / read_document | ✅ | `aic-agent/src/tools.rs`, `KnowledgeStore::{find_documents,grep,read_document}` |
| B9.10–B9.11 | web_search / web_fetch | ⬜ | |
| B9.12 | Kế hoạch (todo) gửi lên FE | ✅ | `AgentEvent::Plan` → `data-plan` |
| B9.13 | Tự kiểm tra trích dẫn | ✅ | `SourceRegistry::invalid_citations` → `data-verification` |
| B9.15 | Budget vòng, chống gọi lặp, sửa tool-call méo | ✅ | `seen` signatures, `parse_decision` aliases |
| B9.16 | Prompt caching (prefix ổn định) | ✅ | prompt hằng số đặt đầu |
| B9.14, B9.17–B9.30 | Hỏi lại khi mơ hồ, skill, subagent, memory dài hạn | ⬜ | |

## GĐ3 — Lên hệ thống thật

| Task | Nội dung | Trạng thái | Code |
|------|----------|-----------|------|
| B10.1 | Đăng nhập OTP (+ Google), refresh/logout | ✅ OTP · ⬜ Google | `api-core/src/http/auth.rs` |
| B10.2 | Đăng nhập LDAP/AD, chuẩn hoá tên, admin dự phòng, 503 khi LDAP sập | 🟡 | `auth/ldap.rs`: bind TLS `AITS\user`, `objectSid` + `tokenGroups`, nhiều DC dự phòng — code + test xong; **chưa chạy thật vì PC (VPN) không tới được DC** |
| B10.3 | `/users/me`, truyền user_id đã xác thực sang ai-core | ✅ | `http/users.rs`, realtime → `InferRequest.user_id` |
| B10.4 | Phòng ban + thành viên + vai trò | ✅ | `http/departments.rs` |
| B10.5 | Upload → duyệt/publish → ingest | ✅ | `http/documents.rs` |
| B10.6 | API access-check cho ai-core, lỗi ⇒ deny | ✅ | `http/internal.rs` + `aic-server/src/access.rs` |
| B10.8 | Lọc quyền mọi đường lấy tài liệu | ✅ | mọi API `KnowledgeStore` nhận `ReadScope` (tenant + SID); ACL nguồn của thư viện số lọc ngay trong BM25/dense/grep/find/read/list (test `store::tests::source_acl_filters_every_read_path`) |
| B10.9 | Bộ test rò rỉ | 🟡 | kiểm thử thủ công trong `getting-started.md`; cần tự động hoá |
| B11.1 | Bảng chat_sessions/messages | ✅ | `realtime/src/store.rs` |
| B11.2 | gRPC → SSE (AI SDK UI Message), lưu tin | ✅ | `realtime/src/http/chat.rs`, `ui_stream.rs` |
| B11.3 | Stop + tự sinh tiêu đề | ✅ | `chat::stop`, `GenerateTitle` |
| B11.4 | List/đổi tên/xoá mềm/lưu trữ | ✅ | `realtime/src/http/sessions.rs` |
| B12.1 | Khung app 3 vùng, sáng/tối, mobile | ✅ | `fe-agent/web/assets/*` |
| B12.2–B12.3 | Đăng nhập, refresh single-flight, CSRF, 401 → signin | ✅ | `fe-agent/src/bff.rs`, `app.js` |
| B12.4–B12.6 | Chat: zero state, markdown, stream, Stop, reasoning, trạng thái tool, plan, chip [Dn] + panel nguồn | ✅ | `app.js` (L3) |
| B12.7–B12.11 | Phòng ban: danh sách, tạo, tài liệu (upload/kéo thả/trạng thái/duyệt), thành viên, tổng quan | ✅ (rút gọn) | `app.js` (L4) |
| B12.12 | Admin đồng bộ thư viện số | ⬜ | phụ thuộc B3 |
| B13 | Giám sát, guardrail, CI/CD GitOps | ⬜ | |
| B14 | Pilot | ⬜ | |
