# 0001 — Viết 4 service bằng Rust

- **Trạng thái:** Chấp nhận
- **Ngày:** 2026-11-30

## Bối cảnh
Bản gốc (`AI_noi_bo`) gồm ai_core (Python), api_core và grpc (NestJS), fe_agent (Next.js). Yêu cầu: ưu tiên Rust.

## Quyết định
- ai-core, api-core, realtime, fe-agent (BFF) viết bằng Rust (axum, tonic). Giao diện web là HTML/JS tĩnh do BFF phục vụ.
- Giữ nguyên giao thức: gRPC `aits.inference.v1` giữa realtime ⇄ ai-core, AI SDK UI Message Stream ra trình duyệt.
- Máy dev không có MSVC ⇒ toolchain GNU; tránh crate cần biên dịch C (ring, bundled sqlite).

## Hệ quả
- Một ngôn ngữ cho toàn bộ backend, binary đơn, bộ nhớ thấp.
- Thư viện AI/RAG ít hơn Python ⇒ tự viết BM25, chunker, agent loop.
- Có thể thay UI bằng Next.js `useChat` mà không đổi backend.
