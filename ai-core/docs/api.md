# ai-core — API

## gRPC `aits.inference.v1.InferenceService` (:50051)

Định nghĩa: `proto/aits/inference/v1/inference.proto`.

| RPC | Mô tả | Lỗi |
|-----|------|-----|
| `InferChat(InferRequest) → stream InferChunk` | Chạy một lượt chat | `INVALID_ARGUMENT` (thiếu text/conversation_id), `PERMISSION_DENIED` (không có tenant đọc được / api-core lỗi), `ABORTED` (hội thoại đang có lượt chạy), `RESOURCE_EXHAUSTED` (vượt trần RPC) |
| `GenerateTitle` | Tiêu đề ngắn cho tin đầu | `INVALID_ARGUMENT` |
| `CancelInfer` | Dừng lượt đang chạy; `accepted=false` nếu không có gì để dừng | — |

Trường quan trọng của `InferRequest`: `conversation_id` (= session id realtime), `user_id` (đã xác thực),
`department_id` (giới hạn phạm vi; rỗng = mọi tenant user đọc được), `message.parts_json` (UIMessage parts),
`agent_state.is_agent_enabled` (true = ReAct, false = RAG 1 bước), `idempotency_key`.

## HTTP nội bộ (:8081)

> **Swagger UI:** http://localhost:8081/swagger · spec: `/openapi.yaml` (nguồn: `docs/openapi.yaml`).

Mọi route trừ `/health` yêu cầu header `x-internal-key: $INTERNAL_API_KEY`.

| Method & path | Body / query | Trả về |
|---------------|-------------|--------|
| `GET /health` | — | `{status, llm_model, embeddings, documents, chunks}` |
| `GET /v1/stats` | — | số tài liệu/chunk/vector, danh sách tenant |
| `POST /v1/ingest` | `{media_id?, tenant_id, file_name, path?, content_base64}` | `202 IngestStatus` (PENDING) |
| `GET /v1/ingest/{media_id}` | — | `IngestStatus{state: PENDING|PROCESSING|DONE|FAILED, error, chunk_count}` |
| `POST /v1/ingest/status` | `{media_ids:[…]}` | map `media_id → IngestStatus` |
| `GET /v1/documents?tenants=a,b[&principals=S-…,S-…\|&acl=off]` | tenant bắt buộc | `DocumentMeta[]` (gồm `acl` nếu có) |
| `DELETE /v1/documents/{media_id}` | — | `{deleted}` |
| `GET /v1/documents/{media_id}/content?tenants=a,b[&principals=…\|&acl=off][&section=]` | tenant bắt buộc; không đọc được ⇒ 404 | `{document, chunk_count, text}` |
| `POST /v1/ask` | `{question, tenants, principals?, k?}` | trả lời không stream (debug) |
| `POST /v1/knowledge/{retrieve,find,grep,read,browse}` | `{…, tenants, principals?}` | truy vấn chỉ mục cho một ai-core khác (`KNOWLEDGE_URL`); `browse {folder?, file_limit?}` → `FolderInfo` (đếm theo cây thư mục) |

**Phạm vi đọc (`ReadScope`)** — mọi đường lấy tài liệu đều lọc theo **tenant** và **ACL nguồn** (SID allow/deny của
thư viện số, lưu ở `DocumentMeta.acl`): tài liệu đọc được khi không có ACL, hoặc một SID của người đọc nằm trong
`allow` và không SID nào nằm trong `deny`. Với `GET /v1/documents*`: không truyền `principals` ⇒ coi như rỗng
(chỉ tài liệu không có ACL — fail-closed); `acl=off` chỉ dùng cho admin (api-core quyết định). Với body JSON:
`principals` vắng/`null` ⇒ không áp ACL (chỉ ai-core tin cậy gọi bằng `x-internal-key`). Kênh gRPC lấy
`principals`/`acl_bypass` từ api-core (`/internal/v1/users/{id}/tenants`).
| `POST /v1/admin/reload` | — | nạp lại index từ đĩa (sau khi CLI ingest) |

Ví dụ:

```bash
curl -s localhost:8081/health
curl -s -H "x-internal-key: dev-internal-key-change-me" -H 'content-type: application/json' \
  -d '{"question":"Phụ cấp lưu trú là bao nhiêu?","tenants":["general"]}' localhost:8081/v1/ask
```
