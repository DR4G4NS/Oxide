#!/usr/bin/env bash
set -euo pipefail

# Current-target sandbox build/break smoke. Asserts streamed Rules (inflate + UTF-8,
# not NetworkIO.readWorld) and that BeginPlace/ConstructFinish plus
# BeginBreak/DeconstructFinish all arrive.

project_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
desktop_jar="${MINDUSTRY_CURRENT_JAR:-$project_dir/.cache/mindustry/160.9.jar}"
smoke_port="${1:-6598}"
class_dir="$project_dir/target/protocol-160-classes"

if [[ ! -f "$desktop_jar" ]]; then
    echo "current-target JAR not found at $desktop_jar (set MINDUSTRY_CURRENT_JAR)" >&2
    exit 1
fi

cd "$project_dir"
case "${OXIDE_SMOKE_PROFILE:-release}" in
    release) cargo build --release; oxide_binary=target/release/oxide ;;
    debug) cargo build; oxide_binary=target/debug/oxide ;;
    *) echo "OXIDE_SMOKE_PROFILE must be release or debug" >&2; exit 2 ;;
esac
mkdir -p "$class_dir"
javac -d "$class_dir" -cp "$desktop_jar" tools/smoke/SpawnReference.java tools/smoke/SmokeSandboxBuild1597.java
run_dir="$(mktemp -d "$project_dir/target/smoke-sandbox-build-160.XXXXXX")"
server_log="$run_dir/server.log"
client_log="$run_dir/client.log"
save_file="$run_dir/world.json"
cp "$project_dir/tools/smoke/smoke-sandbox-build-world-1597.json" "$save_file"

(cd "$run_dir" && exec "$project_dir/$oxide_binary" \
    --port "$smoke_port" \
    --no-tui \
    --mode sandbox \
    --save-file "$save_file" \
    >"$server_log" 2>&1) &
server_pid=$!

cleanup() {
    if kill -0 "$server_pid" 2>/dev/null; then
        kill "$server_pid"
        wait "$server_pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT

sleep 0.5
java -cp "$desktop_jar:$class_dir" SmokeSandboxBuild1597 "$smoke_port" | tee "$client_log"

if ! grep -q "finished loading the world" "$server_log"; then
    echo "Server did not confirm the joined state. Log: $server_log" >&2
    exit 1
fi
if ! grep -q "SMOKE_OK sandbox-build" "$client_log"; then
    echo "Sandbox build smoke did not assert success. Artifacts: $run_dir" >&2
    exit 1
fi
echo "$desktop_jar sandbox build smoke passed. Artifacts: $run_dir"
