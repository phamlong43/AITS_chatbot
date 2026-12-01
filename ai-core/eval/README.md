# eval/ — Bộ câu hỏi chuẩn (timeline B4)

> Bộ câu hỏi mẫu và kết quả baseline trên tài liệu mẫu tự sinh đã được **xoá** (2026-12-01) cùng tài liệu mẫu.
> Cần bộ câu hỏi nghiệp vụ thật (30–50 câu) trên thư viện số trước khi đo baseline.

## Định dạng `golden.jsonl`

Mỗi dòng một câu hỏi:

```json
{"id": "ISO01", "category": "ten-rieng", "question": "…", "expected_files": ["mã hoặc tên file chứa câu trả lời"]}
{"id": "OUT01", "category": "ngoai-pham-vi", "question": "…", "expected_files": [], "should_refuse": true}
```

| Trường | Ý nghĩa |
|--------|--------|
| `category` | nhóm câu hỏi (vd `ten-rieng`, `nhieu-buoc`, `bang-bieu`, `ngoai-pham-vi`) |
| `expected_files` | chuỗi phải xuất hiện trong tên file của ít nhất một nguồn tìm được (tính recall@k) |
| `should_refuse` | `true` ⇒ chatbot phải từ chối vì không có trong tài liệu |

## Chạy

```bash
./target/release/aic eval eval/golden.jsonl --tenant thu-vien-so [--judge]
```

Kết quả ghi vào `eval/results/<thời điểm>.json` (recall@k, tỉ lệ trích dẫn, từ chối đúng, faithfulness khi có `--judge`).
Mọi thay đổi ảnh hưởng chất lượng (chunker, retriever, prompt, rerank) phải so với kết quả gần nhất.
