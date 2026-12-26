#!/usr/bin/env bash
# tools/compat_jar_gate.sh — JAR-backed compatibility checks (layer B).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

exec python3 tools/compat_jar_probes.py --check-manifest "$@"
