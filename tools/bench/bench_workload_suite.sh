#!/usr/bin/env bash
set -euo pipefail
read -ra players <<< "${SCALES:-8 32}"
opts=()
if [[ -n "${OUT_DIR:-}" ]]; then opts+=(--out "$OUT_DIR"); fi
exec python3 "$(dirname "$0")/bench.py" --players "${players[@]}" \
  --duration "${DURATION_SEC:-60}" --warmup "${WARMUP_SEC:-10}" \
  --hz "${SNAPSHOT_HZ:-10}" --workload "${WORKLOAD:-build}" "${opts[@]}" "$@"
