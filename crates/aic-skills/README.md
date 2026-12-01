# aic-skills — Skill, subagent, hỏi lại khi mơ hồ (timeline B9.14, B9.17–B9.30)

> **Trạng thái:** ⬜ khung (scaffold) — interface + bản mặc định an toàn, chưa nối vào luồng chạy.

## Phạm vi
- **Skill:** gói hướng dẫn + công cụ cho một loại việc (vd "tra quy trình ISO", "tính công tác phí"),
  khai báo ở `skills/<tên>/SKILL.md` (gốc repo); agent chọn skill theo mô tả.
- **Subagent:** agent con có ngữ cảnh riêng (vd so sánh 2 văn bản dài), trả kết quả tóm tắt; không bao giờ
  mở rộng quyền đọc so với lượt cha.
- **Clarify:** câu hỏi mơ hồ ⇒ hỏi lại thay vì đoán.

## Cấu trúc
```text
src/
├── lib.rs        # re-export
├── skill.rs      # SkillManifest, trait SkillRegistry
├── subagent.rs   # trait Subagent, SubagentTask, SubagentReport
└── clarify.rs    # ClarifyDecision
../../skills/     # thư mục skill — mẫu: skills/_template/SKILL.md
```
