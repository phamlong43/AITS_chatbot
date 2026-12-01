# syntax=docker/dockerfile:1
# Status: scaffold — not yet built (no Docker on the dev machine).
# Build from the repo root:  docker build -f deploy/docker/Dockerfile -t aits/ai-core .

# ---- build ----
FROM rust:1-slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --bin ai-core-server --bin aic

# ---- runtime ----
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 \
    && rm -rf /var/lib/apt/lists/* && useradd --system --uid 10001 aits
COPY --from=build /src/target/release/ai-core-server /src/target/release/aic /usr/local/bin/
WORKDIR /app
ENV HTTP_ADDR=0.0.0.0:8081 GRPC_ADDR=0.0.0.0:50051 DATA_DIR=/data
VOLUME ["/data"]
EXPOSE 8081 50051
USER aits
ENTRYPOINT ["ai-core-server"]
