#!/usr/bin/env bash
# Share one Linux runner between releases. Each gate still compiles against
# its own desktop JAR and checks its own server, fixtures and readbacks.
set -euo pipefail
cd "$(dirname "$0")/.."
shard="${1:?expected a JAR shard}"
runner="$(realpath "${OXIDE_FIXTURE_RUNNER:?expected the libtest executable}")"
test -x "$runner"

# Some tests write to relative target/ paths. Keep both source trees
# independent, including compiled classes and the manifest inspector.
pair="$(mktemp -d)"
trap 'rm -rf -- "$pair"' EXIT
git ls-files -z | tar --null -T - -cf - | tar -C "$pair" -xf -
export OXIDE_FIXTURE_RUNNER="$runner" OXIDE_FIXTURE_LOCK="$pair/libtest.lock"
# This directory lives only for this job. Never restore simulation
# outputs from another run, even when the pinned JAR cache is warm.
export OXIDE_PAIRED_EXPORTS="$pair/paired-exports"
mkdir "$OXIDE_PAIRED_EXPORTS"
export PYTHONUNBUFFERED=1
# Every fixture still runs its own JVM. HotSpot can map class metadata
# prepared by the first comparison of this release and edition.
export OXIDE_PROBE_CDS="${OXIDE_PROBE_CDS:-1}"
case "$shard" in
    maps|terrain|sectors) ;;  # Long probes benefit from full JIT compilation.
    *) export JAVA_TOOL_OPTIONS="${JAVA_TOOL_OPTIONS:-} -XX:TieredStopAtLevel=1" ;;
esac

compare() (
    profile="$1"
    flags=()
    if [[ "$profile" == previous ]]; then flags+=(--previous); fi
    desktop="$(python3 tools/fetch_current_mindustry.py "${flags[@]}" --output-dir "$PWD/.cache/mindustry" --quiet)"
    server="$(python3 tools/fetch_current_mindustry.py "${flags[@]}" --output-dir "$PWD/.cache/mindustry" --quiet --server)"
    unset MINDUSTRY_GITHUB_TOKEN
    export "MINDUSTRY_${profile^^}_JAR=$desktop"
    cd "$2"
    bash tools/compat_jar_gate.sh "${flags[@]}" --server-jar "$server" --shard "$shard"
)

compare current "$PWD" > >(sed -u 's/^/[current] /') 2>&1 &
current=$!
compare previous "$pair" > >(sed -u 's/^/[previous] /') 2>&1 &
previous=$!
# Never hide the first exit code or abandon the other profile on failure.
status=0
wait "$current" || { echo "Current JAR gate failed" >&2; status=1; }
wait "$previous" || { echo "Previous JAR gate failed" >&2; status=1; }
exit "$status"
