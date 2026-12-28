#!/usr/bin/env bash
set -euo pipefail
SCALES="${PLAYERS:-8}" WORKLOAD="${WORKLOAD:-idle}" \
  exec bash "$(dirname "$0")/bench_workload_suite.sh" "$@"
