# api-core — API

Base: `http://localhost:8082`.

> **Swagger UI:** http://localhost:8082/swagger · spec: `/openapi.yaml` (nguồn: `docs/openapi.yaml`, nhúng lúc build). Route công khai dưới `/api/v1` (trừ auth) cần `Authorization: Bearer <access_token>`.
Lỗi luôn có dạng `{"error": "...", "status": <code>}`.

## Auth

| Method & path | Body | Trả về |
|---------------|------|--------|
| `POST /api/v1/auth/login` | `{username, password, provider?: "local"|"ldap"}` | `TokenPair` · `401` sai thông tin · `503` LDAP chưa sẵn sàng |
| `POST /api/v1/auth/otp/request` | `{email}` | `{sent, expires_in, resend_after, dev_code?}` · `429` gửi lại quá sớm |
| `POST /api/v1/auth/otp/verify` | `{email, code}` | `TokenPair` (tự tạo user + vào phòng `general`) · `401`/`429` |
| `POST /api/v1/auth/refresh` | `{refresh_token}` | `TokenPair` mới (refresh cũ bị thu hồi) |
| `POST /api/v1/auth/logout` | `{refresh_token}` | `{ok}` |

`TokenPair = {access_token, refresh_token, token_type:"Bearer", expires_in, user}`

## Người dùng

| `GET /api/v1/users/me` | `{user, departments:[{id,name,role}], readable_tenants:[…]}` |
|---|---|

## Phòng ban

| Method & path | Quyền | Mô tả |
|---------------|-------|-------|
| `GET /api/v1/departments` | đăng nhập | Phòng ban của tôi (admin: tất cả) + số thành viên/tài liệu/chờ duyệt |
| `POST /api/v1/departments` | đăng nhập | `{name, description?}` — người tạo là owner; id = slug |
| `GET /api/v1/departments/{id}` | member | `{department, my_role}` |
| `GET /api/v1/departments/{id}/members` | member | danh sách thành viên |
| `POST /api/v1/departments/{id}/members` | owner | `{email, role?: owner|member}` — email chưa có ⇒ tạo tài khoản OTP chờ |
| `DELETE /api/v1/departments/{id}/members/{user_id}` | owner | phải còn ≥ 1 owner |

## Tài liệu

| Method & path | Quyền | Mô tả |
|---------------|-------|-------|
| `GET /api/v1/departments/{id}/documents` | member | Danh sách + `index_state` (PENDING/PROCESSING/DONE/FAILED từ ai-core) + tài liệu nạp ngoài (CLI/sync, `external:true`) |
| `POST /api/v1/departments/{id}/documents` | member | multipart field `file` (nhiều file); owner ⇒ publish + ingest, member ⇒ `PENDING_APPROVAL` |
| `POST /api/v1/documents/{id}/publish` | owner | duyệt ⇒ ingest |
| `POST /api/v1/documents/{id}/reject` | owner | `{reason}` |
| `POST /api/v1/documents/{id}/reindex` | owner | index lại |
| `DELETE /api/v1/documents/{id}` | owner hoặc người tải | gỡ khỏi kho RAG + xoá file |
| `GET /api/v1/documents/{media_id}/content` | đọc được tenant | toàn văn cho panel trích dẫn; không có quyền ⇒ `404` |

## Nội bộ (ai-core → api-core)

| `GET /internal/v1/users/{user_id}/tenants` | header `x-internal-key` | `{user_id, tenants:[…], principals:[SID…], acl_bypass}` · user không tồn tại/khoá ⇒ `404` |

`principals` = SID AD của user (lấy lúc đăng nhập LDAP: `objectSid` + `tokenGroups`) + `S-1-1-0` (Everyone) +
`S-1-5-11` (Authenticated Users); user local/OTP ⇒ `[]` (chỉ thấy tài liệu không có ACL nguồn).
`acl_bypass = true` chỉ với admin của ứng dụng. ai-core dùng hai trường này để lọc theo ACL của thư viện số;
thiếu trường ⇒ ai-core coi như `principals=[]`, `acl_bypass=false` (fail-closed).

## Đăng nhập AD (LDAP)

`POST /api/v1/auth/login` với `provider: "ldap"` (hoặc tài khoản không phải local): bind bằng `AITS\<username>`
qua TLS (StartTLS / LDAPS), đọc `sAMAccountName`, `mail`, `displayName`, `objectSid`, `tokenGroups`; tạo user
`provider=ldap` nếu chưa có và làm mới SID mỗi lần đăng nhập. Sai mật khẩu ⇒ `401`; DC không tới được ⇒ `503`
(admin local vẫn đăng nhập được). Cấu hình: `LDAP_URL`, `LDAP_DOMAIN`, `LDAP_BASE_DN`, `LDAP_STARTTLS`,
`LDAP_TIMEOUT_SECS` (xem `.env.example`).

Danh sách tài liệu nạp ngoài (`external`) và xem toàn văn cũng lọc theo `principals` của người xem.
|---|---|---|

## Ví dụ

```bash
TOKEN=$(curl -s localhost:8082/api/v1/auth/login -H 'content-type: application/json' \
  -d '{"username":"admin","password":"Admin@123"}' | jq -r .access_token)
curl -s localhost:8082/api/v1/users/me -H "Authorization: Bearer $TOKEN"
curl -s -F file=@quy-trinh.pdf localhost:8082/api/v1/departments/general/documents -H "Authorization: Bearer $TOKEN"
```
