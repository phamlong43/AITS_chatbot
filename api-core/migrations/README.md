# migrations/ — Lược đồ Postgres (timeline B1.2)

> **Trạng thái:** ⬜ bản nháp — chưa dùng. Hiện api-core lưu file `data/db.json` qua `src/infra/store.rs`.

Khi chuyển sang Postgres: thêm `sqlx` (feature `postgres`, `runtime-tokio`, TLS `native-tls`), viết
`src/infra/pg_store.rs` cùng API với `store.rs`, chạy `sqlx migrate run`. Script chuyển dữ liệu từ
`db.json` đặt trong `migrations/tools/`.
