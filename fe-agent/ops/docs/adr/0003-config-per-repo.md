# 0003 — Mỗi repo tự giữ cấu hình `.env`

- **Trạng thái:** Chấp nhận
- **Ngày:** 2026-12-01

## Bối cảnh
Đã thử gom mọi key vào một `.env` chung ở thư mục platform; yêu cầu là mỗi service độc lập.

## Quyết định
Mỗi repo có `.env.example` (commit) và `.env` (gitignore) chỉ chứa key của service đó.
Key phải trùng giữa các repo được liệt kê trong `fe-agent/ops/docs/getting-started.md`
(`JWT_SECRET`: api-core = realtime; `INTERNAL_API_KEY`: ai-core = api-core).

## Hệ quả
- Repo tách riêng chạy/deploy được; k8s dùng ConfigMap/Secret riêng mỗi service.
- Bí mật dùng chung phải đồng bộ thủ công (hoặc từ Vault khi lên môi trường thật).
