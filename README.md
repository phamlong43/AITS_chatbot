# realtime

Dịch vụ hội thoại thời gian thực (Rust/axum + tonic): sở hữu **phiên chat, tin nhắn** và **cầu nối stream**
trình duyệt ⇄ ai-core (timeline Bước 11). Không gọi LLM.

```text
FE ──POST /api/v1/chat (JWT)──▶ realtime ──gRPC InferChat (server-stream)──▶ ai-core
FE ◀── SSE: AI SDK UI Message Stream v1 (data:{json} … data:[DONE]) ── realtime ◀── InferChunk
```

## Cấu trúc

```text
realtime/
├── proto/aits/inference/v1/inference.proto   # bản vendored từ ai-core (nguồn chuẩn ở ai-core)
├── build.rs                                   # tonic-build (client) + protoc vendored
└── src/
    ├── main.rs / config.rs / error.rs / state.rs
    ├── auth.rs        # verify JWT HS256 của api-core
    ├── store.rs       # chat_sessions + messages (UIMessage shape)
    ├── ai_core.rs     # gRPC client lazy-connect
    ├── ui_stream.rs   # InferChunk → UI Message chunks + tích luỹ tin assistant
    └── http/          # chat.rs (stream, stop), sessions.rs (sidebar)
```

## Chạy

```bash
# cấu hình chung: ../.env — JWT_SECRET khai báo 1 lần, dùng chung với api-core
cargo run --release       # :8083 (ai-core có thể khởi động sau — kết nối lazy)
```

## Hành vi chính

- Nhận body gọn `{sessionId?, departmentId?, agentEnabled?, message}` **hoặc** body `useChat` của AI SDK `{id, messages}`.
- Phiên của người khác ⇒ `404`. Id phiên do client sinh cho chat mới được chấp nhận.
- Stream được tiêu thụ bởi task tách rời: trình duyệt đóng tab giữa chừng thì câu trả lời vẫn được lưu.
- Lượt đầu: gọi `GenerateTitle` song song, gửi `data-title` trước `finish`.
- Lỗi upstream được dịch sang thông báo tiếng Việt trong chunk `error` (ai-core sập, hội thoại bận, không có quyền, quá tải).

Chi tiết: [docs/api.md](docs/api.md)
