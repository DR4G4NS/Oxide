#!/usr/bin/env bash
set -euo pipefail

project_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
desktop_jar="${MINDUSTRY_DESKTOP_JAR:-/home/ubuntu/Mindustry/desktop.jar}"
smoke_port="${1:-6584}"
class_dir="$project_dir/target/protocol-158-classes"
# Optional server-generation override: SMOKE_BUILD=159 recompiles the
# client against the same jar announcing Version.build = 159.
[[ "${SMOKE_BUILD:-}" =~ ^[0-9]+$ ]] && class_dir="$project_dir/target/protocol-smoke-$SMOKE_BUILD-classes"

cd "$project_dir"
cargo build --release
mkdir -p "$class_dir"
javac -d "$class_dir" -cp "$desktop_jar" tools/smoke/SpawnReference.java tools/smoke/SmokeItemTransfer158.java
run_dir="$(mktemp -d "$project_dir/target/smoke-item-transfer-158.XXXXXX")"
server_log="$run_dir/server.log"
save_file="$run_dir/world.json"
cp "$project_dir/tools/smoke/smoke-item-transfer-world-158.json" "$save_file"

target/release/oxide \
    --port "$smoke_port" \
    --save-file "$save_file" \
    >"$server_log" 2>&1 &
server_pid=$!

cleanup() {
    if kill -0 "$server_pid" 2>/dev/null; then
        kill "$server_pid"
        wait "$server_pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT

sleep 0.5
java ${SMOKE_BUILD:+-Doxide.smoke.build=$SMOKE_BUILD} -cp "$desktop_jar:$class_dir" SmokeItemTransfer158 "$smoke_port"

if ! grep -q "finished loading the world" "$server_log" \
        || ! grep -F -A2 '"core_items": [' "$save_file" | grep -q '100'; then
    echo "Server did not complete and persist the item round trip. Artifacts: $run_dir" >&2
    exit 1
fi

echo "Server confirmed exact item withdrawal/deposit round trip. Artifacts: $run_dir"
