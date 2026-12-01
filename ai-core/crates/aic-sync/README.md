# aic-sync — Đồng bộ thư viện số & OCR (timeline B3)

> **Trạng thái:** 🟡 quét cây thư mục (local/UNC và SSH), manifest, diff, ACL nguồn đã chạy (dùng bởi `aic sync`); OCR chưa làm.
> Thiết kế tổng: `fe-agent/ops/docs/thu-vien-so.md`.

## Phạm vi
1. Quét cây thư mục (thư mục cục bộ hoặc UNC `\\thuvienso.aits.vn\<share>`) → phát hiện file mới/sửa/xoá (etag = size + mtime).
2. Đánh chỉ mục với đường dẫn tài liệu = cây thư mục (`<label> › thư mục › … › file`).
3. Nguồn SSH (`ssh://user@host/path`): liệt kê bằng `find -printf`, kéo file bằng một luồng `tar` qua transport
   (`ssh …` hoặc `fe-agent/ops/thuvienso/dgx_exec.py`).
4. ACL nguồn (`acl.jsonl` của `acl_scan.py`): SID allow/deny gắn vào `DocumentMeta.acl`; dấu vân tay ACL lưu trong
   manifest để cập nhật riêng khi chỉ quyền thay đổi.
5. File scan/ảnh ⇒ OCR trước khi chunk (chưa làm).

## Cấu trúc
```text
src/
├── lib.rs        # re-export
├── source.rs     # RemoteFile, trait SourceConnector
├── smb.rs        # SmbConnector: duyệt cây thư mục/UNC (std::fs), Listing{files, unreadable, directories} — có test
├── ssh.rs        # SshSource: find -printf (liệt kê) + một luồng tar (kéo file) qua transport — có test
├── acl.rs        # parse_acl_jsonl, acl_fingerprint — có test
├── manifest.rs   # SyncManifest: DATA_DIR/sync/<tenant>.json — phiên bản file + ACL đã áp dụng, ghi nguyên tử
├── plan.rs       # SyncPlan::diff(previous, current) → added / changed / removed — có test
└── ocr.rs        # trait OcrEngine, NoOcr (chưa có OCR)
```

## Dùng ở đâu
`aic-cli/src/sync.rs` (lệnh `aic sync`): duyệt → lọc loại file hỗ trợ + giới hạn kích thước → diff với manifest →
xoá tài liệu đã mất → đánh chỉ mục song song (timeout mỗi file) ở chế độ ghi theo lô của `KnowledgeStore`
(`begin_batch` / `flush` mỗi 200 file / `end_batch`) → lưu manifest → báo server nạp lại chỉ mục.
