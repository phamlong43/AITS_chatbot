# ops/thuvienso/ — Script đồng bộ thư viện số (chạy trên DGX)

Công cụ dữ liệu, **không** phải service: chạy bằng Python trên DGX để kéo file và ACL từ `\\thuvienso`
(cùng LAN, nhanh) về `~/aits/`. Thiết kế tổng: [`../docs/thu-vien-so.md`](../docs/thu-vien-so.md).

| Script | Việc | Kết quả |
|--------|-----|--------|
| `mirror.py` | Chép tài liệu (`pdf docx xlsx pptx doc xls msg`) của các share trong `SHARES`, giữ cây thư mục. Tăng dần: bỏ qua file cùng kích thước + thời gian sửa. Mỗi luồng một kết nối SMB | `~/aits/thuvienso/<share>/…`, log `~/aits/sync-logs/mirror.log`, lỗi `mirror-failures.log` |
| `acl_scan.py` | Đọc ACL NTFS của từng file đã chép (chỉ `READ_CONTROL`) | `~/aits/thuvienso-acl/acl.jsonl`: `{"path","owner","allow":[SID],"deny":[SID]}` |
| `ocr_vlm.py` | OCR tài liệu scan (PDF không có lớp chữ, DOCX chỉ có ảnh) bằng **Qwen3.5-9B VLM** (`localhost:8110`): trang PDF → ảnh **300 DPI** (pdfium), DOCX → ảnh nhúng; prompt chép nguyên văn **thành Markdown có cấu trúc** (tiêu đề cho Chương/Mục/Điều và đề mục đánh số, mỗi đoạn một khối, danh sách, bảng Markdown, bỏ header/footer lặp lại), `temperature 0`; 10 trang song song (KV 3 GiB đủ ~10 trang 300 DPI; ở 16 trang KV đầy, request phải chờ rồi timeout và chậm hơn). Đo thực tế khi chạy chung GPU với embedding BGE-M3 và LLM 30B: ~2,3 trang/phút; file nhỏ trước; bỏ qua file đã xong | `~/aits/thuvienso-ocr/<đường dẫn>.md` (các trang ngăn bằng `\f`), log `ocr.log`, lỗi `ocr-failures.log`, trang bị cắt cụt (chạm `OCR_MAX_TOKENS`) `ocr-qc.log` |

`mirror.py` và `acl_scan.py` chỉ đọc siêu dữ liệu / byte file, không phân tích hay in nội dung tài liệu.
`ocr_vlm.py` cần thêm `pypdfium2` + `pillow` (wheel aarch64 cài offline vào `venv-sync`); danh sách cần OCR
(`todo.txt`) lấy từ manifest của `aic sync` (các file `failed` với lỗi "no extractable text").

## Cài đặt một lần trên DGX (không cần Internet, không cần sudo)

```bash
# trên máy có Internet: tải wheel thuần Python
python -m pip download smbprotocol pyspnego --no-deps --only-binary=:all: -d wheels
# chép wheels/ và 2 script lên DGX, rồi trên DGX:
python3 -m venv --system-site-packages ~/aits/venv-sync     # dùng cryptography có sẵn của hệ thống
~/aits/venv-sync/bin/pip install --no-index --find-links wheels smbprotocol pyspnego
mkdir -p ~/aits/bin && cp mirror.py acl_scan.py ~/aits/bin/

# tài khoản SMB (bắt buộc có tiền tố domain AITS\)
umask 077; mkdir -p ~/.aits
printf 'SMB_SERVER=thuvienso.aits.vn\nSMB_USER=AITS\\<user>\nSMB_PASS=<mật khẩu>\n' > ~/.aits/smb.env
```

`dgx_exec.py` (chạy trên **PC**, không phải DGX): thay cho `ssh <host> <lệnh>` khi chưa có khoá SSH — mật khẩu lấy
từ biến môi trường `DGX_PASS`, stdin/stdout chuyển nguyên byte. Dùng làm `--transport` của `aic sync ssh://…`.

## Chạy

```bash
cd ~/aits
nohup ./venv-sync/bin/python bin/mirror.py   > sync-logs/mirror.out 2>&1 < /dev/null &
# sau khi mirror xong:
nohup ./venv-sync/bin/python bin/acl_scan.py > sync-logs/acl.out    2>&1 < /dev/null &
tail -f sync-logs/mirror.log
```

Lưu ý:
- Sai mật khẩu nhiều lần có thể khoá tài khoản domain ⇒ kiểm tra `smb.env` trước khi chạy lại.
- Khi dừng tiến trình, không dùng `pkill -f mirror.py` trong một lệnh SSH mà chính nó chứa chữ `mirror.py`
  (sẽ tự giết shell); dùng `pgrep -f 'bin/[m]irror.py'` để lấy pid.
- Đổi danh sách share: sửa `SHARES` trong `mirror.py`. Tài khoản chỉ chép được share nó có quyền đọc.
