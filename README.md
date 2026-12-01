# fe-agent

Front-end của AITS AI Platform: **BFF viết bằng Rust** (axum) + **giao diện web** tĩnh (HTML/CSS/JS thuần,
không cần Node hay bước build) — timeline Bước 12.

```text
browser ── /bff/auth/*  ──▶ api-core /api/v1/auth/*   (BFF đặt cookie HttpOnly, trả về user)
        ── /bff/session ──▶ api-core /api/v1/users/me
        ── /bff/api/*   ──▶ api-core /api/v1/*        (+ Bearer từ cookie, refresh khi 401)
        ── /bff/rt/*    ──▶ realtime /api/v1/*        (+ Bearer, SSE stream xuyên qua)
        ── /*           ──▶ web/ (SPA, fallback index.html)
```

## Cấu trúc

```text
fe-agent/
├── src/
│   ├── main.rs      # router, header bảo mật, phục vụ web/
│   ├── config.rs
│   ├── cookies.rs   # aits_at (Path=/), aits_rt (Path=/bff), HttpOnly, SameSite=Lax
│   └── bff.rs       # auth → cookie, proxy streaming, refresh single-flight, kiểm CSRF
└── web/
    ├── index.html
    └── assets/
        ├── styles.css    # design token sáng/tối, responsive (mobile: sidebar trượt)
        ├── markdown.js   # renderer markdown an toàn (escape trước) + chip [Dn]
        └── app.js        # SPA: đăng nhập, khung app, chat, phòng ban/tài liệu/thành viên
```

## Chạy

```bash
# cấu hình chung: ../.env (copy từ ../.env.example ở thư mục platform)
cargo run --release       # http://localhost:3000
```

Sửa giao diện: chỉ cần sửa file trong `web/` và tải lại trình duyệt (BFF phục vụ trực tiếp từ đĩa).

## Màn hình (theo layout timeline)

| Layout | Chức năng |
|--------|----------|
| L1 Đăng nhập | Tài khoản nội bộ / Windows (LDAP), Email OTP có đếm ngược gửi lại, nút Google (chưa cấu hình) |
| L2 Khung app | Sidebar (chat mới, điều hướng, lịch sử: đổi tên/xoá), thu gọn nhớ trạng thái, sáng/tối, footer user + đăng xuất |
| L3 Chat | Zero state + gợi ý, stream từng chữ, nút Gửi ↔ Dừng, trạng thái công cụ, kế hoạch, suy luận thu gọn, chip `[Dn]` + panel nguồn + xem toàn văn, chọn phạm vi phòng ban, bật/tắt Agent |
| L4 Phòng ban | Danh sách + tạo; tab Tài liệu (kéo thả nhiều file, trạng thái index tự cập nhật, publish/từ chối/thử lại/xoá, xem), Thành viên (mời/xoá), Tổng quan |

## Bảo mật

- JWT không bao giờ tới JavaScript; cookie `HttpOnly; SameSite=Lax` (`COOKIE_SECURE=true` khi chạy HTTPS).
- Request ghi bắt buộc header `x-requested-with: aits-fe` (CSRF), proxy chặn path chứa `..`.
- 401 ⇒ refresh 1 lần (single-flight, cache 30 s chống rotation trùng) ⇒ vẫn 401 thì xoá cookie, UI về `/signin`.
- Header `X-Content-Type-Options`, `X-Frame-Options: DENY`, `Referrer-Policy`.

> Timeline gốc dùng Next.js; bản này giữ ưu tiên Rust bằng mô hình BFF + SPA tĩnh. Giao thức stream là
> AI SDK UI Message Stream nên có thể thay UI bằng Next.js `useChat` mà không đổi backend.
