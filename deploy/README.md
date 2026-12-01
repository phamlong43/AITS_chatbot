# deploy/ — Đóng gói & triển khai api-core (timeline B13)

> **Trạng thái:** ⬜ khung — chưa build/kiểm thử (máy dev không có Docker/k8s).

```text
deploy/
├── docker/Dockerfile          # multi-stage: cargo build --release → debian-slim, user không phải root
└── k8s/
    ├── base/                  # Deployment, Service, PVC (env từ ConfigMap/Secret `api-core-config` / `api-core-secrets`)
    └── overlays/
        ├── dev/               # namespace aits-dev, tag dev
        └── prod/              # namespace aits-prod, tag phiên bản
```

- Key cấu hình = các key trong `.env.example` của repo này; bí mật đưa vào Secret, phần còn lại vào ConfigMap.
- Argo CD (`fe-agent/ops/gitops/`) trỏ tới `deploy/k8s/overlays/<env>`.
- Dữ liệu đang là file trên PVC ⇒ chỉ chạy 1 replica cho tới khi chuyển sang Postgres/Qdrant (B1.2).
