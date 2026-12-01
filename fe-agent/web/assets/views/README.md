# web/assets/views/ — Tách màn hình khỏi app.js

> **Trạng thái:** ⬜ khung — hiện mọi màn hình nằm trong `../app.js`.

Khi UI lớn thêm, mỗi màn hình thành một ES module (`<script type="module">`, không cần bước build):

| File dự kiến | Màn hình | Timeline |
|-------------|---------|---------|
| `signin.js` | Đăng nhập (local / LDAP / OTP / Google) | B12, B10.1 |
| `chat.js` | Chat, panel nguồn, xem toàn văn | B12 |
| `departments.js` | Phòng ban / tài liệu / thành viên | B12 |
| `admin-sync.js` | Admin đồng bộ thư viện số | B12.12 (phụ thuộc B3) |
| `memory.js` | Xem/xoá bộ nhớ dài hạn của tôi | B9.2x |
