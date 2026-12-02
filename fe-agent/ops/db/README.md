# ops/db/ — Cơ sở dữ liệu trên DGX (timeline B1.2)

> Cập nhật 2026-12-01. Thay cho lưu trữ file JSON của các service (ADR 0002).

| Dịch vụ | Container | Cổng (DGX 10.10.4.33) | Dùng cho | Trạng thái |
|---------|-----------|------------------------|---------|-----------|
| PostgreSQL 16 | `aits-postgres` | 5432 | user, phòng ban, thành viên, metadata tài liệu, phiên chat + tin nhắn, manifest đồng bộ, ACL, bản đồng bộ AD | ✅ chạy |
| Qdrant 1.12.4 | `aits-qdrant` | 6333 (HTTP), 6334 (gRPC) | embedding BGE-M3 1024 chiều + payload lọc (tenant, đường dẫn, ACL) | ✅ chạy |
| MinIO RELEASE.2025-10-15T17-29-55Z | `aits-minio` | 9000 (S3), 9001 (console) | file upload | ✅ chạy (build từ mã nguồn) |

Dữ liệu: `~/aits/db/{pg,qdrant,minio}` trên DGX. Bí mật: `~/.aits/db.env` (quyền 600) — `POSTGRES_PASSWORD`,
`QDRANT_API_KEY`, `MINIO_ROOT_USER`, `MINIO_ROOT_PASSWORD`; không commit. Qdrant bắt buộc header `api-key`.

## Embedding vào Qdrant (chạy trên DGX)

```powershell
# trên PC: xuất các đoạn (chữ + ACL) rồi nén, chép lên DGX
.\target\release\aic.exe export-chunks --tenant thu-vien-so -o chunks.jsonl     # ~1,36 triệu đoạn, ~2 GB → gzip ~280 MB
```

```bash
# trên DGX: nhúng bằng BGE-M3 (localhost:8010) rồi ghi Qdrant (localhost:6333) — vector không đi qua VPN
nohup python3 embed_qdrant.py chunks.jsonl.gz > embed.log 2>&1 &
```

`embed_qdrant.py` (chỉ dùng thư viện chuẩn) tạo collection `chunks` nếu chưa có (float32 trên đĩa, int8 trong RAM,
HNSW m=32/ef_construct=256, chỉ mục payload `tenant_id`/`media_id`/`acl_mode`/`allow`/`deny`), ghi điểm với id = UUID
từ sha256(chunk_id) — trùng với ai-core. Chạy lại = tiếp từ dòng đã xong (`<input>.progress`). Tốc độ đo được ~158
đoạn/giây (GPU dùng chung) ⇒ ~2,4 giờ cho toàn kho.

## Mang image lên DGX (DGX không có Internet)

```powershell
# trên PC (có Internet, không cần Docker)
python fe-agent/ops/db/pull_image.py postgres:16-bookworm --arch arm64 -o postgres-16.tar
python fe-agent/ops/db/pull_image.py qdrant/qdrant:v1.12.4 --arch arm64 -o qdrant-1.12.4.tar
# chép *.tar + docker-compose.yml lên ~/aits/db/images/ của DGX, rồi trên DGX:
docker load -i images/postgres-16.tar && docker load -i images/qdrant-1.12.4.tar
```

## Chạy

```bash
cd ~/aits/db && cp images/docker-compose.yml . && mkdir -p pg qdrant s3 && chmod 755 . pg qdrant s3
docker compose --env-file ~/.aits/db.env up -d postgres qdrant
```

Qdrant cần `ulimits.nofile` 65535 (đã đặt trong compose): với mặc định 1024 file descriptor, sau ~30 nghìn điểm ghi
hàng loạt sẽ gặp `Too many open files`, RocksDB không flush được và tiến trình nhúng treo ở bước ghi.

Lưu ý: thư mục dữ liệu phải cho uid của container đi vào (Postgres chạy uid 999) — tạo với `umask 077` sẽ làm
Postgres lỗi `mkdir: Permission denied`.

## MinIO (build từ mã nguồn)

MinIO đã ngừng phát hành bản cộng đồng (image Docker Hub/quay.io trả 401, binary `dl.min.io` trả 410; GitHub chỉ còn mã
nguồn) ⇒ build từ bản phát hành chính thức `RELEASE.2025-10-15T17-29-55Z` (commit `9e49d5e`, AGPLv3 — dùng nội bộ):

```powershell
# trên PC: Go toolchain (go1.27.4, chỉ trong thư mục tạm), biên dịch chéo
git clone --depth 1 --branch RELEASE.2025-10-15T17-29-55Z https://github.com/minio/minio src; cd src
$env:GOOS="linux"; $env:GOARCH="arm64"; $env:CGO_ENABLED="0"
go build -trimpath -tags kqueue -ldflags "-s -w" -o minio .     # ~97 MB, ~2 phút
```

```bash
# trên DGX: chép minio + ops/db/minio/Dockerfile vào ~/aits/db/minio-build/
docker build -t aits/minio:RELEASE.2025-10-15T17-29-55Z ~/aits/db/minio-build
docker compose --env-file ~/.aits/db.env up -d minio
```

Image base là `nvidia/cuda:12.0.0-base-ubuntu22.04` (đã có sẵn trên DGX) nên build không cần Internet.
Phương án dự phòng: SeaweedFS (`chrislusf/seaweedfs:3.80`, API S3) — image vẫn nằm trong `~/aits/db/images/`.
