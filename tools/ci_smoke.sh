#!/usr/bin/env bash
# Run one of the three independent client groups from the repository root.
set -euo pipefail
cd "$(dirname "$0")/.."
current="$(python3 tools/fetch_current_mindustry.py --quiet)"
previous="$(python3 tools/fetch_current_mindustry.py --previous --quiet)"
unset MINDUSTRY_GITHUB_TOKEN
export MINDUSTRY_CURRENT_JAR="$current" MINDUSTRY_PREVIOUS_JAR="$previous"
export OXIDE_SMOKE_PROFILE=debug

# Compile the observation clients once per JAR, scoped to this invocation.
classes="$(mktemp -d)"
trap 'rm -rf -- "$classes"' EXIT
export OXIDE_SMOKE_CLASSES="$classes"

case "${1:-}" in
    shared)
        OXIDE_SMOKE_MAP_FILE=third_party/mindustry-maps/frontier.msav \
            bash tools/smoke/smoke_join_1597.sh 6600
        python3 tools/smoke/smoke_rules.py
        python3 tools/smoke/smoke_fog.py 6636
        python3 tools/smoke/smoke_fog.py 6637 --simulation-version 160.5
        python3 tools/smoke/smoke_votes.py 6615
        python3 tools/smoke/smoke_orders.py 6653
        python3 tools/smoke/smoke_orders.py 6654 --simulation-version 160.5
        python3 tools/smoke/smoke_orders.py 6657 --lift
        python3 tools/smoke/smoke_orders.py 6658 --lift --simulation-version 160.5
        python3 tools/smoke/smoke_assist.py 6655
        python3 tools/smoke/smoke_assist.py 6656 --simulation-version 160.5 --pilot previous
        python3 tools/smoke/smoke_shutdown.py
        python3 tools/smoke/smoke_rotation.py
        python3 tools/smoke/smoke_round_end.py 6645
        OXIDE_SMOKE_SCENARIO=survival-cycle bash tools/smoke/smoke_unit_payload_1597.sh 6599
        exit 0
        ;;
    current)
        client="$current"
        simulation=()
        ;;
    previous)
        client="$previous"
        simulation=(--simulation-version 160.5)
        ;;
    *)
        echo "Usage: $0 current|previous|shared" >&2
        exit 2
        ;;
esac

# The previous client must also be able to join the default simulation.
port=6597
for scenario in "" sync mining cargo possession handoff; do
    OXIDE_SMOKE_SCENARIO="$scenario" MINDUSTRY_CURRENT_JAR="$client" \
        bash tools/smoke/smoke_join_1597.sh "$port"
    port=$((port + 1))
done

# Each scenario below connects both client builds to one server.
python3 tools/smoke/smoke_endpoints.py 6639 "${simulation[@]}"
python3 tools/smoke/smoke_reconnect.py 6630 "${simulation[@]}"
python3 tools/smoke/smoke_contest.py 6614 "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6616 "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6622 --core-loss "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6626 --editor "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6624 --dock "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6627 --select "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6628 --environment "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6625 --rounds "${simulation[@]}"
python3 tools/smoke/smoke_campaign.py 6637 "${simulation[@]}"
python3 tools/smoke/smoke_pilot.py 6620 --builder "${simulation[@]}"
python3 tools/smoke/smoke_resume.py 6618 "${simulation[@]}"
python3 tools/smoke/smoke_mixed_clients.py 6605 --mode sandbox "${simulation[@]}"
python3 tools/smoke/smoke_mixed_clients.py 6607 --mode survival "${simulation[@]}"
