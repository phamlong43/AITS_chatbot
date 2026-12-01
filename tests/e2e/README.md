# tests/e2e/ — Kiểm thử đầu-cuối giao diện

> **Trạng thái:** ⬜ khung.

Dự kiến dùng Playwright (chạy trên CI có Node, không cần trên máy dev) với stack đã khởi động:

1. Đăng nhập admin → thấy sidebar, đăng xuất về `/signin`.
2. Chat: gửi câu hỏi mẫu → có chữ stream, có chip `[D1]`, mở panel nguồn, nút Dừng hoạt động.
3. Phòng ban: tạo phòng, upload file, trạng thái index chuyển DONE.
4. Rò rỉ: user OTP ngoài phòng không thấy tài liệu (liên kết `api-core/tests/leakage.rs`).
5. CSRF: request ghi thiếu `x-requested-with` ⇒ 403.
