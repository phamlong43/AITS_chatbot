# deploy/ — Đóng gói & triển khai fe-agent (timeline B13)

> **Trạng thái:** ⬜ khung — chưa build/kiểm thử (máy dev không có Docker/k8s).

```text
deploy/
├── docker/Dockerfile          # multi-stage: cargo build --release → debian-slim, user không phải root
└── k8s/
    ├── base/                  # Deployment, Service (env từ ConfigMap/Secret `fe-agent-config` / `fe-agent-secrets`)
    └── overlays/
        ├── dev/               # namespace aits-dev, tag dev
        └── prod/              # namespace aits-prod, tag phiên bản
```

- Key cấu hình = các key trong `.env.example` của repo này; bí mật đưa vào Secret, phần còn lại vào ConfigMap.
- Argo CD (`fe-agent/ops/gitops/`) trỏ tới `deploy/k8s/overlays/<env>`.
- Không giữ trạng thái ⇒ scale ngang được.
