# api-core — Kiến trúc

## Lớp

```text
http (axum handlers)  ──▶  auth (extractor, jwt, password, otp, ldap)
        │                         │
        ▼                         ▼
     domain (entity, quy tắc thuần, không I/O)
        │
        ▼
     infra (Store JSON | AiCoreClient HTTP)
```

- Handler chỉ điều phối: kiểm quyền (`http/access.rs`) → đọc/ghi qua `Store` → gọi ai-core khi cần.
- `Store::write` giữ khoá ghi, áp thay đổi, ghi file tạm rồi `rename` (nguyên tử). Thay bằng Postgres/sqlx
  chỉ cần giữ hai hàm `read`/`write` hoặc chuyển sang repository theo bảng.

## Mô hình dữ liệu

| Entity | Khoá | Ghi chú |
|--------|------|--------|
| `User` | `id` (uuid) | `username` (local/LDAP), `email`, `role: admin|user`, `provider: local|otp|ldap|google`, `active` |
| `credentials` | `user_id → argon2 hash` | tách khỏi `User` để không bao giờ serialise ra API |
| `Department` | `id` = slug = **tenant_id** | `general` tạo sẵn, mọi user tự là thành viên |
| `Membership` | `(department_id, user_id)` | `role: owner|member` |
| `Document` | `id` = **media_id** ở ai-core | `status: PENDING_APPROVAL|PUBLISHED|REJECTED`; file gốc ở `data/files/{id}` |
| `OtpChallenge` | `email` | hash, hạn, số lần thử, lần gửi cuối |
| `refresh_tokens` | `jti` | tập refresh còn hiệu lực (rotation/logout) |

## Quyền đọc (tenant)

`readable_tenants(user)` = các phòng ban user là thành viên (+ `general`); admin = tất cả. Đây là nguồn
duy nhất ai-core dùng để lọc truy xuất (`/internal/v1/users/{id}/tenants`).

## Việc tiếp theo (theo timeline)

- B10.1 Google OAuth; B10.2 bind LDAP thật (crate `ldap3`, UPN `user@aits.vn`) thay `UnconfiguredDirectory`.
- B10.7 ánh xạ quyền thư viện số theo cây thư mục/nhóm AD.
- B10.9 bộ test rò rỉ tự động (2 user × 2 phòng ban × mọi đường truy xuất).
- Gửi OTP qua SMTP (hiện log + echo ở dev).
