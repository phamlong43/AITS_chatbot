# aic-web — Công cụ web cho agent (timeline B9.10–B9.11)

> **Trạng thái:** ⬜ khung (scaffold) — interface + bản mặc định an toàn, chưa nối vào luồng chạy.

## Phạm vi
- `web_search`: tra cứu qua search API được duyệt (SearXNG tự host hoặc nhà cung cấp có hợp đồng).
- `web_fetch`: tải trang → trích văn bản sạch → trả cho agent (giới hạn kích thước, timeout).
- Chính sách domain (allow/deny) và nhãn nguồn `[Wn]` tách biệt `[Dn]` tài liệu nội bộ.

## Cấu trúc
```text
src/
├── lib.rs      # re-export
├── search.rs   # trait WebSearch, SearchResult, Disabled
├── fetch.rs    # trait WebFetch, FetchedPage
└── policy.rs   # DomainPolicy — đã có logic + unit test
```

## Điểm nối
Đăng ký tool trong `aic-agent/src/tools.rs`; bật bằng `WEB_TOOLS_ENABLED` (mặc định tắt). Truy vấn ra
ngoài phải qua `aic-guard` (lọc PII) trước.
