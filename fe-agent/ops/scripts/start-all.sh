#!/usr/bin/env bash
# Start the 4 AITS AI Platform services on Linux (e.g. the DGX), detached, in dependency order.
#   fe-agent/ops/scripts/start-all.sh            # start (builds release binaries if missing)
#   fe-agent/ops/scripts/start-all.sh --build    # force `cargo build --release` first
# Each repo reads its own .env (created from .env.example on first run).
# Logs: <repo>/logs/service.log  PIDs: fe-agent/ops/scripts/.pids
# Offline build (no internet): export CARGO_VENDOR_ROOT=/path/with/vendor-<repo> dirs.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
PIDS="$HERE/.pids"
export PATH="$HOME/.local/rust/bin:$HOME/.cargo/bin:$PATH"

BUILD=0
[[ "${1:-}" == "--build" ]] && BUILD=1

# name dir binary health-url
SERVICES=(
  "ai-core ai-core ai-core-server http://127.0.0.1:${AI_CORE_PORT:-8081}/health"
  "api-core api-core api-core http://127.0.0.1:${API_CORE_PORT:-8082}/health"
  "realtime realtime realtime http://127.0.0.1:${REALTIME_PORT:-8083}/health"
  "fe-agent fe-agent fe-agent http://127.0.0.1:${FE_AGENT_PORT:-3000}/healthz"
)

if [[ -f "$PIDS" ]]; then
  echo "Services seem to be running already ($PIDS exists). Run stop-all.sh first." >&2
  exit 1
fi

build() {
  local dir="$1"
  local args=(build --release)
  if [[ -n "${CARGO_VENDOR_ROOT:-}" ]]; then
    args+=(--offline --config "source.crates-io.replace-with=\"vendored-sources\""
           --config "source.vendored-sources.directory=\"$CARGO_VENDOR_ROOT/vendor-$dir\"")
  fi
  (cd "$ROOT/$dir" && cargo "${args[@]}")
}

for s in "${SERVICES[@]}"; do
  read -r name dir bin _ <<<"$s"
  if [[ $BUILD -eq 1 || ! -x "$ROOT/$dir/target/release/$bin" ]]; then
    echo "[build] $name"
    build "$dir"
  fi
  if [[ ! -f "$ROOT/$dir/.env" && -f "$ROOT/$dir/.env.example" ]]; then
    cp "$ROOT/$dir/.env.example" "$ROOT/$dir/.env"
    echo "[config] created $dir/.env from .env.example"
  fi
done

: >"$PIDS"
for s in "${SERVICES[@]}"; do
  read -r name dir bin health <<<"$s"
  mkdir -p "$ROOT/$dir/logs"
  (cd "$ROOT/$dir" && nohup "./target/release/$bin" >>"logs/service.log" 2>&1 & echo "$name=$!" >>"$PIDS")
  pid="$(grep "^$name=" "$PIDS" | cut -d= -f2)"
  printf '[start] %-9s pid %-7s %s\n' "$name" "$pid" "$health"
  ok=0
  for _ in $(seq 1 40); do
    sleep 0.5
    if curl -fsS -m 2 "$health" >/dev/null 2>&1; then ok=1; break; fi
  done
  [[ $ok -eq 1 ]] || echo "  ! $name did not become healthy - see $dir/logs/service.log" >&2
done

echo
echo "AITS AI Platform is up -> http://$(hostname -I | awk '{print $1}'):${FE_AGENT_PORT:-3000}"
echo "Stop: $HERE/stop-all.sh"
