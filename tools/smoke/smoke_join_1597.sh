#!/usr/bin/env bash
set -euo pipefail

# Real-socket join smoke against the official current-target desktop JAR.
# Uses the same battle-tested client flow as smoke_join_158.sh, compiled
# against the selected JAR so every packet is produced by the official
# serializer, and announces Version.build = 160 like a real 160.x client.

project_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
desktop_jar="${MINDUSTRY_CURRENT_JAR:-$project_dir/.cache/mindustry/160.9.jar}"
smoke_port="${1:-6597}"
class_dir="$project_dir/target/protocol-160-classes"

cd "$project_dir"
case "${OXIDE_SMOKE_PROFILE:-release}" in
    release) cargo build --release; oxide_binary=target/release/oxide ;;
    debug) cargo build; oxide_binary=target/debug/oxide ;;
    *) echo "OXIDE_SMOKE_PROFILE must be release or debug" >&2; exit 2 ;;
esac
mkdir -p "$class_dir"
javac -d "$class_dir" -cp "$desktop_jar" tools/smoke/SmokeJoin1597.java
run_dir="$(mktemp -d "$project_dir/target/smoke-join-160.XXXXXX")"
server_log="$run_dir/server.log"
save_file="$run_dir/world.json"
server_args=(--no-tui)
client_args=()
if [[ "${OXIDE_SMOKE_SCENARIO:-}" == sync || "${OXIDE_SMOKE_SCENARIO:-}" == mining ]]; then
    client_args+=("$OXIDE_SMOKE_SCENARIO")
    server_args+=(--mode sandbox)
    cp "$project_dir/tools/smoke/smoke-sandbox-build-world-1597.json" "$save_file"
elif [[ "${OXIDE_SMOKE_SCENARIO:-}" == possession || "${OXIDE_SMOKE_SCENARIO:-}" == handoff ]]; then
    client_args+=("$OXIDE_SMOKE_SCENARIO")
    python3 - "$project_dir/tools/smoke/smoke-unit-payload-world-1597.json" "$save_file" <<'PYTHON'
import json, struct, sys, zlib
from pathlib import Path
world = json.loads(Path(sys.argv[1]).read_text())
processor = world["tiles"][0]
pos = (45 << 16) | 100
source = b"ubind @dagger\nucontrol flag 37 0 0 0 0\nucontrol idle 0 0 0 0 0\nend"
code = zlib.compress(struct.pack(">Bi", 1, len(source)) + source + bytes(4))
processor.update(block=432, position=pos, occupied=[pos], enabled=True, inventory=[],
                 config=list(struct.pack(">Bi", 14, len(code)) + code), health=40.0, power_links=[])
world.update(version=15, tiles=[processor], core_health=6000, wave_time=10000)
# Simulate an interrupted session that had been driving this unit.
world["enemies"][0].update(items=[[1, 3]], flag=0.0, authority={"Player": {"player_id": 777}})
Path(sys.argv[2]).write_text(json.dumps(world))
PYTHON
elif [[ -n "${OXIDE_SMOKE_MAP_FILE:-}" ]]; then
    server_args+=(--map-file "$(realpath "$OXIDE_SMOKE_MAP_FILE")" --mode "${OXIDE_SMOKE_MODE:-survival}")
    client_args+=(join-only)
else
    cp "$project_dir/tools/smoke/smoke-world-158.json" "$save_file"
    # The lifecycle probe needs a living respawn core. The historical fixture's
    # 240 HP core can lose the game before the Horizon kills the test player.
    python3 - "$save_file" <<'PY'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
world = json.loads(path.read_text())
world["core_health"] = 6000
path.write_text(json.dumps(world))
PY
fi

(cd "$run_dir" && exec "$project_dir/$oxide_binary" \
    --port "$smoke_port" \
    --save-file "$save_file" \
    "${server_args[@]}" \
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
link=()
if [[ "${OXIDE_SMOKE_SCENARIO:-}" == handoff ]]; then
    link=(python3 tools/smoke/smoke_link.py "$smoke_port")
fi
"${link[@]}" java -cp "$desktop_jar:$class_dir" SmokeJoin1597 "$smoke_port" "${client_args[@]}"
java -cp "$desktop_jar:$class_dir" SmokeJoin1597 "$smoke_port" join-only

if ! grep -q "finished loading the world" "$server_log"; then
    echo "Server did not confirm the joined state. Log: $server_log" >&2
    exit 1
fi
echo "$desktop_jar join smoke passed."
