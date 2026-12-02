# Đồng bộ thư viện số cho chatbot (timeline B3, B10.2, B10.8)

> Cập nhật: 2026-12-01. Trạng thái từng bước ở [§5](#5-tiến-độ).

## 1. Nguồn dữ liệu

| | |
|---|---|
| Máy chủ | `\\thuvienso.aits.vn` (10.10.6.88), domain `AITS` (`aits.com.vn`) |
| Thư mục chia sẻ | 10 share nội dung. Tài khoản đồng bộ hiện tại `AITS\longld` đọc được **1, 2, 3, 4, 7, 10**; 5, 6, 8, 9 trả `ACCESS_DENIED` |
| Quy mô (3 share đầu, thống kê 2026-12-01) | ~57 nghìn file, ~355 GB; ~82% là ảnh/video (không dùng cho hỏi đáp) |
| Phần đồng bộ | Chỉ tài liệu: `pdf docx xlsx pptx doc xls msg` — giữ nguyên cây thư mục |

## 2. Kiến trúc

```text
 \\thuvienso (10.10.6.88) ──SMB, cùng LAN, ~50 MB/s──▶ DGX 10.10.4.33
                                                      ~/aits/thuvienso/<share>/<cây thư mục>   (bản sao file)
                                                      ~/aits/thuvienso-acl/acl.jsonl             (ACL từng file)
                                                              │
                                                              │ SSH, qua VPN (~2 MB/s)
                                                              ▼
 PC: ai-core (aic sync) ── trích chữ, chia đoạn, chỉ mục BM25 (+BGE-M3 khi có) ── lọc theo ACL ── agent
     api-core (đăng nhập AD/LDAP → SID user + nhóm) · realtime · fe-agent
```

- **Trên DGX chỉ có dữ liệu** (bản sao file + ACL) và bộ script đồng bộ trong `fe-agent/ops/thuvienso/`
  (chạy bằng một virtualenv Python). Không đặt repo, build hay service nào của 4 repo trên DGX.
- **Cả 4 service chạy trên PC.** Đánh chỉ mục và truy vấn chạy trong ai-core trên PC; LLM gọi DGX `:8020`.
- Đọc SMB từ PC phải qua VPN (~1,5–2 MB/s), từ DGX đi thẳng trong LAN (~50 MB/s) ⇒ việc kéo file nặng
  làm trên DGX; PC chỉ kéo phần cần đánh chỉ mục, một lần, sau đó là phần thay đổi.

## 3. Phân quyền theo tài khoản

Mục tiêu: chatbot chỉ dùng những file mà người hỏi được phép mở trên `\\thuvienso`.

1. **Đồng bộ ACL** — `acl_scan.py` đọc security descriptor NTFS của từng file (chỉ quyền `READ_CONTROL`, không đọc nội dung)
   và ghi danh sách SID được đọc (`allow`) / bị cấm đọc (`deny`). DACL của file đã gồm các ACE kế thừa ⇒ mỗi dòng là ACL hiệu lực của file đó.
2. **Đăng nhập AD (LDAP)** — api-core bind với tài khoản AITS, lấy `objectSid` và `tokenGroups` (SID các nhóm, kể cả nhóm lồng nhau).
3. **Lọc khi tìm** — ai-core chỉ dùng đoạn văn của tài liệu có `allow` chứa SID của user/nhóm và không có SID nào trong `deny`.
   Không xác định được quyền ⇒ từ chối (fail-closed).
4. **Quét lại ACL định kỳ** — đổi quyền thư mục không đổi ngày sửa file, nên ACL được quét lại theo lịch riêng (ví dụ hằng đêm).

### Kết quả quét ACL (2026-12-01)

52.296 file: **23.683 (45%) cho Everyone (`S-1-1-0`) đọc**, 28.613 file chỉ cho danh sách user/nhóm cụ thể (4–89 SID)
⇒ lọc theo ACL NTFS có tác dụng thật với hơn nửa kho.

Ngoài NTFS còn **quyền cấp share (share permission)** — vd tài khoản không vào được share 5, 6, 8, 9 dù NTFS bên trong
có thể cho Everyone. Quyền hiệu lực = share permission ∩ NTFS ACL. Đọc share permission
(RPC `NetShareGetInfo` mức 502) thường cần quyền quản trị trên máy chủ ⇒ cần IT cung cấp danh sách quyền của từng share
hoặc một tài khoản đọc được thông tin này. Khi có, ACL của share được ghép vào ACL từng file trước khi lọc.

## 4. Vận hành

Hướng dẫn chạy script: [`../thuvienso/README.md`](../thuvienso/README.md).

| Việc | Ở đâu | Lệnh / file |
|------|------|-------------|
| Chép file mới/đổi | DGX | `~/aits/venv-sync/bin/python ~/aits/bin/mirror.py` → log `~/aits/sync-logs/mirror.log` |
| Quét ACL | DGX | `~/aits/venv-sync/bin/python ~/aits/bin/acl_scan.py` → `~/aits/thuvienso-acl/acl.jsonl` |
| Đánh chỉ mục | PC | lệnh bên dưới (chạy lại = chỉ phần thay đổi; ACL đổi ⇒ chỉ cập nhật quyền) |

```powershell
# trên PC, trong ai-core\ ; DGX_PASS chỉ đặt trong phiên, không lưu
$env:DGX_PASS = '<mật khẩu aiadmin>'
.\target\release\aic.exe sync "ssh://aiadmin@10.10.4.33/home/aiadmin/aits/thuvienso" --tenant thu-vien-so `
    --label "Thư viện số" --transport "python C:\AI-platform\fe-agent\ops\thuvienso\dgx_exec.py"
Remove-Item Env:DGX_PASS
```

- Tenant `thu-vien-so` = phòng ban "Thư viện số" trong api-core (admin là owner). Cho tới khi bật lọc ACL (§3 bước 3),
  chỉ thành viên phòng này truy vấn được kho — mặc định đóng.
- Khi có khoá SSH cho PC, bỏ `--transport` (mặc định `ssh -o BatchMode=yes aiadmin@10.10.4.33`).
  Việc tự cài khoá lên DGX đã bị chặn bởi quy tắc quyền; cần người quản trị DGX thêm khoá công khai nếu muốn dùng.

### Kết quả chạy thử 500 file (2026-12-01)

| | |
|---|---|
| Tốc độ | ~2,5 file/giây qua VPN (≈ 4 giờ cho ~36 nghìn tài liệu) |
| Đoạn / tài liệu | trung bình 55 (trần `RAG_MAX_CHUNKS_PER_DOC=300`; bảng tính xlsx dài sinh tới >1.300 đoạn nếu không có trần) |
| RAM cao nhất | 1,7 GB |
| Lỗi | 17% — gần như toàn bộ là PDF dạng scan (không có lớp chữ) ⇒ cần OCR |
| Không hỗ trợ | `doc`, `xls`, `msg` (định dạng cũ) — đã chép lên DGX nhưng chưa trích chữ |

## 5. Tiến độ

| Bước | Trạng thái | Ghi chú |
|------|-----------|--------|
| Thống kê thư viện số | ✅ | §1 |
| Chép tài liệu lên DGX (6 share) | ✅ lần đầu xong | 52.301 file, 83 GB (88 GB trên đĩa), 29 phút; 57 lỗi (52 thư mục không đọc được, 5 file) ở `mirror-failures.log` |
| Quét ACL NTFS | ✅ | 52.296 file, 0 lỗi, 4 phút; còn thiếu share permission (§3) |
| Lệnh `aic sync` (cây thư mục → đường dẫn, manifest tăng dần, ghi theo lô, trần đoạn/tài liệu) | ✅ | |
| Nguồn SSH từ DGX + ACL vào chỉ mục (`DocumentMeta.acl`) | ✅ | lượt đầu đang chạy nền trên PC (`ai-core/logs/sync-full.out`), ~1 file/s qua VPN ⇒ 10–13 giờ; bắt đầu trước khi có ACL ⇒ chạy lại một lần để gắn ACL |
| LDAP trong api-core | 🟡 code + test xong, ⛔ chờ mạng | Bind TLS `AITS\user` (không cần tài khoản dịch vụ), `objectSid` + `tokenGroups`, nhiều DC dự phòng, SID làm mới mỗi lần đăng nhập. **Từ PC qua VPN không cổng nào của DC thông** (xem §6) |
| Lọc theo ACL khi truy vấn | ✅ | `ReadScope` (tenant + SID) trong mọi đường lấy tài liệu; admin ứng dụng = `acl_bypass`; user local/OTP chỉ thấy tài liệu không có ACL; chưa có tài liệu nào mang ACL cho tới lượt sync có ACL |

## 6. LDAP — kiểm tra kết nối (2026-12-01)

| DC | IP | Từ PC (VPN) | Từ LAN (DGX) |
|----|----|-------------|--------------|
| han-cdc01.aits.com.vn | 10.10.20.21 | 389/636/3268/3269 đều đóng | 389 mở, 636 đóng, 3268 mở, 3269 mở |
| han-cdc02.aits.com.vn | 10.10.20.22 | đều đóng | 389 mở, 636 đóng, 3268 mở, 3269 mở |
| hcm-cdc01.aits.com.vn | 10.97.9.124 | đều đóng | đều đóng (khác mạng) |

- LDAP **không** mở ra Internet: không có bản ghi DNS công khai cho các DC / `ldap.*`. (Truy vấn DNS công khai cho
  `aits.com.vn` trả IP nội bộ 10.10.20.21 — có thể do DNS của VPN; không truy cập được từ ngoài.)
- LDAPS 636 chưa bật trên DC; GC qua TLS 3269 có; 389 nâng TLS bằng StartTLS ⇒ cấu hình đề xuất
  `LDAP_URL=ldap://han-cdc01.aits.com.vn:389,ldap://han-cdc02.aits.com.vn:389`, `LDAP_STARTTLS=true`.
- **Cần IT:** mở VPN cho máy chạy api-core tới 10.10.20.21 và 10.10.20.22 cổng 389 (hoặc 3269). Khi mở xong:
  điền `LDAP_URL` trong `api-core/.env`, khởi động lại api-core, đăng nhập bằng tài khoản AITS ⇒ kiểm tra
  `/internal/v1/users/{id}/tenants` có `principals`.
| Vector BGE-M3 (tìm kết hợp) | 🟡 | `llm-bge-m3-min` trên DGX (cổng 8010, `--gpu-memory-utilization 0.02`, 8192 token, 1024 chiều, dùng thực ~1,7 GiB); `aic embed` chạy sau khi sync xong |
| PDF dạng scan (OCR) | 🔄 | `ocr_vlm.py` trên DGX: trang → ảnh 300 DPI → Qwen3.5-9B VLM (`llm-qwen35-9b-kv3g`, cổng 8110, KV 3 GiB, 10 trang song song) → Markdown có cấu trúc `~/aits/thuvienso-ocr/<đường dẫn>.md`. Kiểm tra bằng mắt 5 trang/3 tài liệu: chữ, số hiệu, ngày, bảng đúng; lỗi còn lại là chữ "Đ" cuối từ viết tắt (đã thêm vào prompt) và chân trang lặp. Nạp: `aic sync ssh://… --ocr <thư mục>` (mặc định `<root>-ocr`) — file scan được đánh chỉ mục từ file `.md`, giữ tên, đường dẫn, media id, ACL và số trang của file gốc; manifest lưu phiên bản file OCR (`ocr`) nên OCR lại ⇒ đánh chỉ mục lại |

## 7. Model trên DGX (2026-12-01)

| Container | Cổng | Cấu hình | GPU (thực) |
|-----------|------|---------|-----------|
| `llm-qwen3-instruct-awq` (LLM 30B chatbot) | 8020 | KV fp8 **6,25 GiB** (136.528 token, đủ 1 ngữ cảnh 131.072), `restart=no` | ~23 GiB |
| `llm-qwen35-9b-kv3g` (VLM OCR 9B) | 8110, 8000 | KV **3 GiB**, `gpu-memory-utilization 0.15`, 4 ảnh/request | ~12 GiB |
| `llm-bge-m3-min` (embedding) | 8010 | `gpu-memory-utilization 0.02`, `--enforce-eager`, 8192 token, 64 seq | ~1,7 GiB |

Container cũ giữ lại (đang dừng) để quay về: `llm-qwen3-instruct-awq-kv8g` (KV 8 GiB), `llm-qwen35-9b` (KV 6 GiB),
`llm-bge-m3` (`0.10`). Thử KV 6 GiB cho LLM 30B thất bại (thiếu 16 token cho `max-model-len 131072`).
GPU còn dùng chung với job huấn luyện YOLOE (~37,7 GiB) của người khác.
