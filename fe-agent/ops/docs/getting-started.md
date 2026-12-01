# Bắt đầu

## 1. Yêu cầu

| Thành phần | Ghi chú |
|-----------|---------|
| Rust stable (≥ 1.80) | Trên Windows dùng toolchain **GNU** (`x86_64-pc-windows-gnu`) — không cần Visual Studio |
| mingw-w64 (WinLibs) | Cung cấp `dlltool`/`as` cho crate `windows-sys` khi build bằng GNU toolchain |
| Truy cập `http://10.10.4.33:8020/v1` | vLLM phục vụ `qwen3-30b-a3b-instruct` |
| (tuỳ chọn) endpoint BGE-M3 trên DGX | OpenAI-compatible `/v1/embeddings`; không có ⇒ chạy BM25 thuần |

Không cần Docker, Postgres, Qdrant hay protoc cho môi trường dev: lưu trữ là file
(JSON/JSONL, ghi nguyên tử) và `protoc` được vendored qua crate `protoc-bin-vendored`.

### Cài toolchain (một lần)

```powershell
# Rust (GNU host)
Invoke-WebRequest https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe -OutFile $env:TEMP\rustup-init.exe
& $env:TEMP\rustup-init.exe -y --profile minimal --default-host x86_64-pc-windows-gnu
# mingw-w64
winget install --id BrechtSanders.WinLibs.POSIX.UCRT -e
```

Trong Git Bash, nạp PATH bằng: `. <repo>/scripts/rust-env.sh`. Các script `.ps1` tự đặt PATH.

## 2. Chạy toàn bộ

**Cấu hình:** mỗi repo có `.env` riêng chỉ chứa key của service đó (mẫu: `<repo>/.env.example`;
script tự tạo `.env` ở lần chạy đầu). Key phải **trùng nhau** giữa các repo:

| Key | Repo phải trùng |
|-----|-----------------|
| `JWT_SECRET` | `api-core/.env` = `realtime/.env` |
| `INTERNAL_API_KEY` | `ai-core/.env` = `api-core/.env` |

```powershell
# từ thư mục gốc chứa 4 repo
.\fe-agent\ops\scripts\start-all.ps1
```

Script sẽ: build release (nếu chưa có) → chạy ai-core, api-core, realtime, fe-agent (ẩn cửa sổ, log ở
`<repo>\logs\`) → chờ health. Tài liệu: thư viện số nạp bằng `aic sync` (xem `thu-vien-so.md`), tài liệu phòng ban
upload trên giao diện.

Mở **http://localhost:3000**:

- Tab *Tài khoản*: `admin` / `Admin@123` (tài khoản quản trị dự phòng, tạo ở lần chạy đầu).
- Tab *Email OTP*: nhập email bất kỳ → mã 6 số hiện ngay trên màn hình (chế độ dev `OTP_DEV_ECHO=true`).

## 3. Kiểm thử nhanh

| Việc | Cách làm | Kỳ vọng |
|------|----------|---------|
| Hỏi có trích dẫn | Chat một câu về nội dung có trong thư viện số | Trả lời kèm `[D1]…`, bấm chip mở panel nguồn (đường dẫn = cây thư mục) |
| Hội thoại nhiều lượt | Hỏi tiếp một câu nối ("còn … thì sao?") | Hiểu đúng ngữ cảnh (contextualize) |
| Agent nhiều công cụ | Bật *Agent*, hỏi theo mã số / tên văn bản cụ thể | Thấy chip công cụ, kế hoạch, suy luận thu gọn |
| Ngoài phạm vi | "Giá cổ phiếu công ty hôm nay?" | Từ chối, không bịa |
| Dừng giữa chừng | Bấm nút ■ khi đang stream | Dừng < 2 s, tin nhắn vẫn được lưu |
| Phân quyền | Tạo phòng ban, upload file; đăng nhập user OTP khác | User khác không thấy/không hỏi được tài liệu phòng đó |

CLI (không cần server):

```bash
cd ai-core
./target/release/aic stats
./target/release/aic ask "<câu hỏi>" --tenant thu-vien-so
./target/release/aic ask --agent "<câu hỏi>" --tenant thu-vien-so
./target/release/aic chat --tenant thu-vien-so
./target/release/aic eval eval/golden.jsonl --tenant thu-vien-so --judge   # khi đã có bộ câu hỏi thật (eval/README.md)
```

## 4. Bật embedding BGE-M3 (DGX)

Trong `ai-core/.env`:

```env
EMBEDDING_BASE_URL=http://<dgx-host>:<port>/v1
EMBEDDING_MODEL=BAAI/bge-m3
```

Sau đó index lại (`aic ingest … ` hoặc nút *Thử lại* trên UI) để sinh vector; retriever tự
chuyển sang hybrid BM25 ⊕ dense (RRF). Chạy `aic eval` trước/sau để so sánh với baseline.
