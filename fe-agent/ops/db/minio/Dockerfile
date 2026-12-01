# MinIO built from the official source release (community binaries/images are no longer published).
# Build the binary on any machine with Go:
#   git clone --depth 1 --branch RELEASE.2025-10-15T17-29-55Z https://github.com/minio/minio && cd minio
#   CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -trimpath -tags kqueue -ldflags "-s -w" -o minio .
# then on the DGX (offline; the base image is already present there):
#   docker build -t aits/minio:RELEASE.2025-10-15T17-29-55Z .
FROM nvidia/cuda:12.0.0-base-ubuntu22.04
COPY minio /usr/bin/minio
RUN chmod 755 /usr/bin/minio && mkdir -p /data
EXPOSE 9000 9001
ENTRYPOINT ["/usr/bin/minio"]
CMD ["server", "/data", "--console-address", ":9001"]
