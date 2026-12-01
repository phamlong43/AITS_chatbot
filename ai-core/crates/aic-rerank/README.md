# aic-rerank — Rerank & grade/refine (timeline B8.2–B8.3)

> **Trạng thái:** ⬜ khung (scaffold) — interface + bản mặc định an toàn, chưa nối vào luồng chạy.

## Phạm vi
- **Rerank:** lấy top-N (vd 30) ứng viên từ `aic_rag::Retriever` → cross-encoder chấm lại → giữ top-k (vd 6).
  Endpoint dự kiến: BGE-reranker-v2-m3 trên DGX (API kiểu TEI `POST /rerank`).
- **Grade/refine:** chấm mức liên quan của ngữ cảnh; yếu ⇒ viết lại truy vấn và tìm lại (tối đa 1–2 vòng).

## Cấu trúc
```text
src/
├── lib.rs     # Candidate, Ranked, trait Reranker, PassThrough (mặc định khi chưa có endpoint)
├── http.rs    # HttpReranker (TEI /rerank) — chưa triển khai
└── grade.rs   # Grade, trait Grader
```

## Điểm nối
`aic-rag/src/retriever.rs` sau bước RRF. Cấu hình (đã để sẵn, đang comment trong `.env.example`):
`RERANK_ENABLED`, `RERANK_BASE_URL`, `RERANK_MODEL`, `RERANK_CANDIDATES`.

## Xong khi
`aic eval` (bộ câu hỏi thật trên thư viện số) cho recall@6 và faithfulness ≥ baseline; độ trễ p95 tăng < 300 ms.
