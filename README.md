# api-core

Core API của AITS AI Platform (Rust/axum): **danh tính, token, phòng ban, tài liệu và kiểm quyền**
(timeline Bước 10). Phòng ban = tenant của kho RAG trong ai-core.

## Cấu trúc

```text
api-core/
├── src/
│   ├── main.rs            # entrypoint, graceful shutdown
│   ├── config.rs          # Settings từ env
│   ├── error.rs           # ApiError → JSON {error,status}
│   ├── state.rs           # AppState + seed (phòng ban "general", admin dự phòng)
│   ├── domain/            # entity + quy tắc thuần (chuẩn hoá username/email, slug)
│   ├── auth/              # jwt (HS256 thuần Rust), password (Argon2id), otp, ldap adapter, extractor AuthUser
│   ├── infra/             # store (JSON, ghi nguyên tử), ai_core (HTTP client nội bộ)
│   └── http/              # handler theo tài nguyên: auth, users, departments, documents, internal, access
└── docs/                  # api.md, architecture.md
```

## Chạy

```bash
# cấu hình chung: ../.env (copy từ ../.env.example ở thư mục platform)
cargo run --release        # :8082
curl -s localhost:8082/health
```

Lần chạy đầu tạo: phòng ban `general` ("Toàn công ty") và tài khoản `admin` / `Admin@123` (đổi `ADMIN_USERNAME`/`ADMIN_PASSWORD` trong `.env` chung).

## Điểm chính

- **Đăng nhập**: tài khoản nội bộ (Argon2id), Email OTP (dev trả mã trong response khi `OTP_DEV_ECHO=true`),
  LDAP/AD qua adapter `auth/ldap.rs` (chưa cấu hình ⇒ `503`, đúng đặc tả B10.2). Username chuẩn hoá
  `AITS\nam`, `nam@aits.vn` → `nam`.
- **Token**: access 1 h + refresh 14 ngày, **rotation** (refresh cũ bị thu hồi), logout thu hồi refresh.
- **Phân quyền**: owner/member; không phải thành viên ⇒ `404` (không lộ tồn tại). Owner upload ⇒ publish ngay;
  member upload ⇒ chờ duyệt. Publish ⇒ gửi ai-core ingest.
- **API nội bộ cho ai-core** `GET /internal/v1/users/{id}/tenants` (header `x-internal-key`) — ai-core coi mọi lỗi là từ chối.

Chi tiết: [docs/api.md](docs/api.md) · [docs/architecture.md](docs/architecture.md)
