# syntax=docker/dockerfile:1
# Status: scaffold — not yet built (no Docker on the dev machine).
# Build from the repo root:  docker build -f deploy/docker/Dockerfile -t aits/realtime .

# ---- build ----
FROM rust:1-slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --bin realtime

# ---- runtime ----
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 \
    && rm -rf /var/lib/apt/lists/* && useradd --system --uid 10001 aits
COPY --from=build /src/target/release/realtime /usr/local/bin/
WORKDIR /app
ENV HTTP_ADDR=0.0.0.0:8083 DATA_DIR=/data
VOLUME ["/data"]
EXPOSE 8083
USER aits
ENTRYPOINT ["realtime"]
