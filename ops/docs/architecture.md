# Kiến trúc tổng

## 1. Thành phần & trách nhiệm

| Repo | Sở hữu | Không làm |
|------|--------|-----------|
| **ai-core** | Index tài liệu, truy xuất, agent, prompt, gọi LLM/embedding, hội thoại phía agent (memory + compaction) | Không xác thực người dùng; tin `user_id` từ realtime, hỏi quyền từ api-core |
| **api-core** | Danh tính, token, phòng ban (= tenant), thành viên, vòng đời tài liệu (upload → duyệt → publish), quyền đọc | Không gọi LLM |
| **realtime** | Phiên chat, lịch sử tin nhắn hiển thị, giao thức stream tới trình duyệt | Không gọi LLM, không đọc tài liệu |
| **fe-agent** | Giao diện, phiên trình duyệt (cookie), proxy | Không giữ dữ liệu nghiệp vụ |

## 2. Luồng một câu hỏi

```text
1. Browser  POST /bff/rt/chat {message, departmentId?, agentEnabled}
2. fe-agent  đọc cookie aits_at → Authorization: Bearer → realtime /api/v1/chat
             (401 → refresh 1 lần, single-flight → set cookie mới)
3. realtime  verify JWT (HS256, JWT_SECRET chung) → tạo/lấy session (chủ sở hữu) → lưu tin user
             → gRPC InferChat{conversation_id, user_id, department_id, message, agent_state}
4. ai-core   kiểm tra trần RPC + khoá 1 lượt/hội thoại
             → AccessResolver: GET api-core /internal/v1/users/{id}/tenants (x-internal-key)
               lỗi/timeout ⇒ PERMISSION_DENIED (fail-closed)
             → Agent: contextualize → prefetch search → ReAct (search/find/grep/read) → stream answer
             → InferChunk: status / plan / tool / reasoning / text / document_source / usage / finish
5. realtime  dịch sang AI SDK UI Message Stream (SSE) → trình duyệt; lưu tin assistant khi xong;
             lượt đầu → GenerateTitle song song
6. Browser   render markdown + chip [Dn] → panel nguồn → "Xem toàn văn" (api-core kiểm quyền → ai-core)
```

## 3. Hợp đồng giữa các repo

| Giao diện | Định nghĩa | Bên gọi → bên nhận |
|-----------|-----------|--------------------|
| gRPC `aits.inference.v1.InferenceService` | `ai-core/proto/aits/inference/v1/inference.proto` (nguồn chuẩn; realtime vendored bản sao) | realtime → ai-core |
| HTTP nội bộ ai-core | `ai-core/docs/api.md` (`/v1/ingest`, `/v1/documents…`, header `x-internal-key`) | api-core → ai-core |
| HTTP kiểm quyền | `GET /internal/v1/users/{id}/tenants` (`x-internal-key`) | ai-core → api-core |
| REST công khai | `api-core/docs/api.md`, `realtime/docs/api.md` (JWT Bearer) | fe-agent → api-core / realtime |
| JWT | HS256, claims `sub,email,name,role,typ,iat,exp,jti`; `typ=access|refresh` | api-core cấp; realtime & api-core verify |

Quy tắc proto: chỉ **thêm** field với số mới; không đổi số/kiểu.

## 4. Bảo mật

- **Fail-closed**: mọi API đọc của `KnowledgeStore` bắt buộc danh sách tenant không rỗng
  (`AicError::TenantRequired`). ai-core không tự suy quyền — lỗi kiểm quyền ⇒ từ chối.
- **Không lộ sự tồn tại**: tài liệu/phiên/phòng ban không có quyền ⇒ `404`, không phải `403`.
- **Token không chạm JavaScript**: BFF giữ access/refresh trong cookie `HttpOnly; SameSite=Lax`
  (refresh chỉ gửi trên `/bff`). Request ghi bắt buộc header `x-requested-with: aits-fe` (CSRF).
- **Refresh rotation**: mỗi lần refresh thu hồi `jti` cũ; logout thu hồi refresh token.
- Mật khẩu Argon2id; OTP băm SHA-256, TTL 5 phút, tối đa 5 lần nhập, chờ 60 s giữa các lần gửi.
- Nội dung tài liệu trong prompt agent được đánh dấu là *dữ liệu, không phải chỉ dẫn* (chống prompt injection).

## 5. Lưu trữ (dev) và đường nâng cấp

| Hiện tại (dev, không cần hạ tầng) | Production (theo timeline B1.2) | Điểm thay thế |
|----------------------------------|----------------------------------|---------------|
| ai-core `data/index/*.json(l)` + BM25 in-memory | Qdrant (dense + sparse, payload index tenant_id/media_id) | `aic_rag::store::KnowledgeStore` |
| ai-core `data/conversations/*.json` | Postgres checkpointer | `aic_agent::ConversationStore` |
| api-core `data/db.json`, `data/files/` | Postgres + MinIO | `api_core::infra::store::Store` |
| realtime `data/chat.json` | Postgres (`chat_sessions`, `messages`) | `realtime::store::Store` |
| khoá 1 lượt/hội thoại in-memory | Redis lock | `aic_server::state::AppState::begin_turn` |

Mỗi điểm thay thế là một module duy nhất; handler/agent không phụ thuộc chi tiết lưu trữ.
