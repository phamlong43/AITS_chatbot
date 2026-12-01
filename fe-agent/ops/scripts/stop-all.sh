#!/usr/bin/env bash
# Stop the services started by start-all.sh.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
PIDS="$HERE/.pids"
if [[ ! -f "$PIDS" ]]; then
  echo "No .pids file - stopping by process name."
  pkill -x fe-agent; pkill -x realtime; pkill -x api-core; pkill -x ai-core-server
  exit 0
fi
while IFS='=' read -r name pid; do
  if kill "$pid" 2>/dev/null; then echo "[stop] $name (pid $pid)"; else echo "[skip] $name (pid $pid) not running"; fi
done <"$PIDS"
rm -f "$PIDS"
