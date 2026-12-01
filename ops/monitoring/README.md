# monitoring/ — Giám sát (timeline B13)

> **Trạng thái:** ⬜ khung — service **chưa** có endpoint `/metrics`; hiện chỉ có `/health` và log `tracing`.

```text
monitoring/
├── prometheus/
│   ├── prometheus.yml          # scrape 4 service
│   └── rules/aits-alerts.yml   # cảnh báo: service down, LLM lỗi, độ trễ, ingest thất bại
└── grafana/dashboards/         # dashboard JSON (sẽ thêm)
```

Việc cần làm ở service: thêm `/metrics` (crate `metrics` + `metrics-exporter-prometheus`) với các chỉ số
đặt tên trong `prometheus/rules/aits-alerts.yml`; log JSON có `request_id`/`conversation_id` để tra vết.
