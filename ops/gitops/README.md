# ops/gitops/ — Argo CD (timeline B13)

> **Trạng thái:** ⬜ khung.

Mỗi service tự giữ manifest ở `<repo>/deploy/k8s/overlays/<env>`; thư mục này chỉ khai báo
**Application** của Argo CD trỏ tới chúng (mô hình app-of-apps).

```text
gitops/
├── root-app.yaml        # app-of-apps: đọc apps/<env>/
└── apps/
    ├── dev/             # 4 Application, namespace aits-dev, theo nhánh main
    └── prod/            # 4 Application, namespace aits-prod, theo tag phát hành
```

ConfigMap/Secret `<service>-config` / `<service>-secrets` tạo ngoài Git (Sealed Secrets / Vault) —
key lấy từ `.env.example` của từng repo.
