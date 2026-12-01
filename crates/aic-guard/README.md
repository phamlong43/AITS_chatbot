# aic-guard — Guardrail (timeline B13)

> **Trạng thái:** ⬜ khung (scaffold) — interface + bản mặc định an toàn, chưa nối vào luồng chạy.

## Phạm vi
| Chiều | Kiểm tra |
|------|---------|
| Đầu vào | prompt injection / jailbreak; PII (CCCD, số tài khoản…) trước khi gửi ra công cụ web |
| Đầu ra | rò rỉ ngoài tenant, nội dung vi phạm chính sách (kiểm tra trích dẫn bịa `[Dn]` đã có trong agent) |

## Cấu trúc
```text
src/
├── lib.rs         # Verdict, Direction, trait Guard, AllowAll
├── pii.rs         # PiiRedactor — chưa triển khai
├── injection.rs   # InjectionDetector — chưa triển khai
└── policy.rs      # ContentPolicy — chưa triển khai
```

## Điểm nối
`aic-server/src/grpc.rs`: guard đầu vào trước agent, guard đầu ra trước khi stream `finish`.
