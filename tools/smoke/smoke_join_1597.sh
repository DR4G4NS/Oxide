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
class_dir="$(python3 tools/smoke/client_smoke.py "$desktop_jar" "$class_dir")"
run_dir="$(mktemp -d "$project_dir/target/smoke-join-160.XXXXXX")"
server_log="$run_dir/server.log"
save_file="$run_dir/world.json"
server_args=(--no-tui)
client_args=()
if [[ "${OXIDE_SMOKE_SCENARIO:-}" == cargo ]]; then
    client_args+=(cargo "$run_dir/cargo-sites")
    python3 - "$desktop_jar" "$run_dir/onset.msav" <<'PYTHON'
from pathlib import Path
from sys import argv
from zipfile import ZipFile
with ZipFile(argv[1]) as jar:
    Path(argv[2]).write_bytes(jar.read("maps/erekir/onset.msav"))
PYTHON
    server_args+=(--mode sandbox --map-file "$run_dir/onset.msav")
elif [[ "${OXIDE_SMOKE_SCENARIO:-}" == sync || "${OXIDE_SMOKE_SCENARIO:-}" == mining ]]; then
    client_args+=("$OXIDE_SMOKE_SCENARIO")
    if [[ "$OXIDE_SMOKE_SCENARIO" == sync ]]; then
        printf '%s\n' '{"hosting":{"motd":"Piloto Ω\nListo 🌋"}}' >"$run_dir/admin-data.json"
        server_args+=(--mode sandbox)
        cp "$project_dir/tools/smoke/smoke-sandbox-build-world-1597.json" "$save_file"
    else
        server_args+=(--mode survival)
        # An isolated vault supplies normal BlockSnapshot traffic during the flight.
        python3 - "$save_file" <<'PYTHON'
import json
from pathlib import Path
from sys import argv
seed = Path("tools/smoke")
world = json.loads((seed / "smoke-sandbox-build-world-1597.json").read_text())
tile = json.loads((seed / "smoke-unit-payload-world-1597.json").read_text())["tiles"][0]
world["rules_json"] = json.dumps(dict(waves=True, waveTimer=True))
cells = [(x << 16) | y for x in range(70, 73) for y in range(101, 104)]
world["tiles"].append(dict(tile, position=(71 << 16) | 102, block=346, occupied=cells,
                           inventory=[], power_links=[], enabled=True, health=10.0, config=[0]))
Path(argv[1]).write_text(json.dumps(world))
PYTHON
    fi
elif [[ "${OXIDE_SMOKE_SCENARIO:-}" == possession || "${OXIDE_SMOKE_SCENARIO:-}" == handoff ]]; then
    client_args+=("$OXIDE_SMOKE_SCENARIO")
    PYTHONPATH=tools/smoke python3 - "$save_file" <<'PYTHON'
import sys
from pathlib import Path
from client_smoke import write_dagger_world
write_dagger_world(Path(sys.argv[1]))
PYTHON
elif [[ -n "${OXIDE_SMOKE_MAP_FILE:-}" ]]; then
    server_args+=(--map-file "$(realpath "$OXIDE_SMOKE_MAP_FILE")" --mode "${OXIDE_SMOKE_MODE:-survival}")
    client_args+=(join-only)
else
    cp "$project_dir/tools/smoke/smoke-world-158.json" "$save_file"
    # The lifecycle probe needs a living respawn core. The historical fixture's
    # 240 HP core can lose the game before the Zenith reaches the test player.
    python3 - "$save_file" <<'PY'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
world = json.loads(path.read_text())
world["core_health"] = 6000
# Keep the original ground attacker and bomber. A Zenith can also
# hit the flying core ship, which the Horizon's bombs cannot target.
world["enemies"].append(dict(
    world["enemies"][1], id=3000002, unit_type=17, x=1280.0, y=800.0,
    rotation=180.0, health=700.0, move_speed=1.7, attack_damage=14.0,
    attack_reload_time=40.0, attack_range=140.0,
))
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

# Binding the sockets precedes map and checkpoint restoration. Start the
# discovery timer only after the listener has installed the live world.
for ((attempt=0; attempt<450; ++attempt)); do
    if grep -q 'Headless Console Ready' "$server_log"; then break; fi
    if ! kill -0 "$server_pid" 2>/dev/null; then break; fi
    sleep 0.1
done
if ! grep -q 'Headless Console Ready' "$server_log"; then
    tail -30 "$server_log" >&2
    echo "Server failed to start. Log: $server_log" >&2
    exit 1
fi
link=()
if [[ "${OXIDE_SMOKE_SCENARIO:-}" == handoff ]]; then
    link=(python3 tools/smoke/smoke_link.py "$smoke_port")
fi
"${link[@]}" java -cp "$desktop_jar:$class_dir" SmokeJoin1597 "$smoke_port" "${client_args[@]}"
join_args=(join-only)
if [[ "${OXIDE_SMOKE_SCENARIO:-}" == cargo ]]; then
    read -r source_pos target_pos < "$run_dir/cargo-sites"
    join_args=(cargo-join "$source_pos" "$target_pos")
fi
java -cp "$desktop_jar:$class_dir" SmokeJoin1597 "$smoke_port" "${join_args[@]}"

if ! grep -q "finished loading the world" "$server_log"; then
    echo "Server did not confirm the joined state. Log: $server_log" >&2
    exit 1
fi
echo "$desktop_jar join smoke passed."
