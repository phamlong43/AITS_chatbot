# realtime — API

> **Swagger UI:** http://localhost:8083/swagger · spec: `/openapi.yaml` (nguồn: `docs/openapi.yaml`).

Base `http://localhost:8083/api/v1`, header `Authorization: Bearer <access_token của api-core>`.

## Chat stream

`POST /chat`

```json
{ "sessionId": "optional", "departmentId": "optional", "agentEnabled": true,
  "message": { "role": "user", "parts": [{ "type": "text", "text": "QT-07 gồm những bước nào?" }] } }
```

Response `text/event-stream`, header `x-vercel-ai-ui-message-stream: v1`. Thứ tự chunk điển hình:

| `type` | Ý nghĩa |
|--------|--------|
| `start` | `{messageId}` |
| `data-session` (transient) | `{sessionId}` — id phiên (mới tạo nếu không gửi) |
| `start-step` | |
| `data-status` (transient) | `{phase, label}` — "Đang tìm tài liệu…", "Đang viết câu trả lời" |
| `tool-input-available` / `tool-output-available` / `tool-output-error` | công cụ agent đã gọi |
| `data-plan` | `{steps:[…]}` |
| `reasoning-start/delta/end` | suy luận (thu gọn trên UI) |
| `text-start/delta/end` | câu trả lời markdown, có `[D1]…` |
| `source-document` | `{sourceId:"D1", title, filename, providerMetadata.aits:{mediaId, tenantId, section, page, snippet, score}}` |
| `data-verification` | `{invalid_citations:[…]}` nếu có trích dẫn bịa |
| `data-title` (transient) | tiêu đề phiên (lượt đầu) |
| `error` | `{errorText}` |
| `finish-step`, `finish` | `messageMetadata:{usage, finishReason, error}` |
| `[DONE]` | kết thúc |

`POST /chat/{sessionId}/stop` → `{accepted}` (gọi `CancelInfer`).

## Phiên chat

| Method & path | Mô tả |
|---------------|------|
| `GET /chat-sessions?page=&limit=&archived=` | phân trang, mới nhất trước |
| `POST /chat-sessions` | `{title?, departmentId?}` |
| `GET /chat-sessions/{id}` | |
| `PATCH /chat-sessions/{id}` | `{title?, archived?}` |
| `DELETE /chat-sessions/{id}` | xoá mềm |
| `GET /chat-sessions/{id}/messages` | `UIMessage[]` (`parts` gồm text, reasoning, tool-*, source-document, data-plan) |

## Thử bằng curl

```bash
TOKEN=$(curl -s localhost:8082/api/v1/auth/login -H 'content-type: application/json' \
  -d '{"username":"admin","password":"Admin@123"}' | jq -r .access_token)
curl -N localhost:8083/api/v1/chat -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"message":{"role":"user","parts":[{"type":"text","text":"Phụ cấp lưu trú là bao nhiêu?"}]}}'
```
