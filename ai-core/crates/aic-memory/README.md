# aic-memory — Bộ nhớ dài hạn (timeline B9.2x)

> **Trạng thái:** ⬜ khung (scaffold) — interface + bản mặc định an toàn, chưa nối vào luồng chạy.

## Phạm vi
- Ghi nhớ sở thích/ngữ cảnh **của từng user** qua nhiều phiên (vd "tôi thuộc phòng Kế toán", "trả lời ngắn").
- Trích ký ức sau mỗi lượt (LLM nhanh), truy hồi top-k khi bắt đầu lượt mới; user xem/xoá được.
- **Không** lưu nội dung tài liệu mật vào memory; phạm vi luôn theo `user_id`.

## Cấu trúc
```text
src/
├── lib.rs       # MemoryItem, MemoryScope, trait MemoryStore, Disabled
└── extract.rs   # trait MemoryExtractor
```

## Điểm nối
`aic-agent/src/conversation.rs` (nạp ký ức vào system prompt); API xem/xoá ở api-core.
Lưu trữ dự kiến: Postgres (`user_memories`) + vector để truy hồi.
