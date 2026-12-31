"""Print an aggregate CSV from complete, paired bench.py runs."""
import argparse
import csv
import hashlib
import json
import math
import re
from pathlib import Path
import sys


FLIGHT_FIELDS = ("ships", "completed", "samples", "corrections", "rms")


ARENAS = {
    "archipelago": (500, 500, "core-nucleus", "copper-wall"),
    "maze": (256, 256, "core-shard", "copper-wall"),
    "domain": (494, 494, "core-bastion", "beryllium-wall"),
    "origin": (600, 600, "core-acropolis", "beryllium-wall"),
    "sector242": (600, 600, "core-nucleus", "copper-wall"),
    "sector27": (600, 600, "core-nucleus", "copper-wall"),
    "cruxscape": (414, 414, "core-nucleus", "copper-wall"),
}


# Counts from the first NetworkIO load, before any pilot receives a build order.
BASE_FIELDS = ("structures", "friendly", "hostile", "updating", "synchronized")
BASES = {
    "archipelago": (90, 90, 0, 80, 13),
    "domain": (1, 1, 0, 1, 0),
    "maze": (1, 1, 0, 1, 0),
    "origin": (18018, 584, 17434, 16351, 768),
    "sector242": (29553, 1, 29552, 16508, 3424),
    "sector27": (44812, 1869, 42943, 14833, 4241),
    "cruxscape": (11807, 401, 11406, 5467, 1391),
}


def validate_arena(data, arena, workload, count):
    # Archived default-map runs predate the BASE line.
    if ("BASE" in data or arena not in WAVE_GROUPS) and data.get("BASE") != list(map(str, BASES[arena])):
        raise ValueError("unexpected building counts on the starting map")
    fields = data.get("MAP", [])
    if len(fields) != 8 or fields[7] != "true" or not re.fullmatch("[0-9a-f]{64}", fields[4]):
        raise ValueError("missing map evidence or infinite resources")
    width, height, x, y = map(int, fields[:4])
    if ((width, height, *fields[5:7]) != ARENAS[arena] or not 0 <= x < width or not 0 <= y < height):
        raise ValueError(f"unexpected map dimensions, spawn, core or wall in {arena}")
    if workload == "build":
        sites = data.get("SITES", [])
        if len(sites) != count or len(set(sites)) != count:
            raise ValueError("missing or duplicate work sites")
        for site in sites:
            sx, sy = map(int, site.split(","))
            if not 0 <= sx < width or not 0 <= sy < height or site != f"{sx},{sy}":
                raise ValueError("invalid work site")


# Expected non-campaign sandbox populations for waves one through eight.
# A Dagger on Domain receives UnitEnvDeath and UnitDestroy on its first turn.
WAVE_GROUPS = {
    "archipelago": ("risso=13", "-", 13, 0),
    "maze": ("crawler=11,dagger=20,mace=1", "-", 32, 0),
    "domain": ("avert=9,merui=16,stell=20", "dagger=12", 45, 12),
}
WAVE_FIELDS = ("phases", "spawns", "units", "disabled", "rejections", "transient", "seen", "moved", "samples")


def validate_waves(trace, arena, peak):
    if not isinstance(trace, dict) or set(trace) != set(WAVE_FIELDS):
        raise ValueError("missing wave trace")
    units, disabled, count, rejected = WAVE_GROUPS[arena]
    if (trace["phases"] != "1,2,3,4,5,6,7,8,9" or trace["spawns"] != 1
            or trace["units"] != units or trace["disabled"] != disabled
            or trace["seen"] != count or trace["rejections"] != rejected
            or any(type(trace[key]) is not int for key in ("spawns", *WAVE_FIELDS[4:]))
            or not 0 <= trace["transient"] <= rejected or not 0 < trace["moved"] <= count
            or trace["samples"] < count + trace["moved"]
            or type(peak) is not int or not 0 < peak <= count + rejected):
        raise ValueError("unexpected wave, movement or environmental death evidence")


def validate_flight(metrics, count):
    if (not isinstance(metrics, dict)
            or not all(type(metrics.get(key)) is int for key in FLIGHT_FIELDS[:-1])
            or metrics["ships"] != count or metrics["completed"] != count
            or metrics["samples"] < 4 * count or metrics["corrections"] < 0
            or type(metrics.get("rms")) not in (int, float)
            or not math.isfinite(metrics["rms"]) or metrics["rms"] < 0):
        raise ValueError(f"incomplete flight {metrics}")


def rows(report):
    """Check pairing even when a measurement process exited partway through."""
    config = report["options"]
    inputs = config["players"] * config["trials"]
    trials = report["runs"]
    if len(trials) != len(inputs) * 2 or not inputs:
        raise ValueError("incomplete benchmark")
    for index, count in enumerate(inputs):
        pair = trials[2*index:2*index+2]
        first, second = pair
        if {entry["server"] for entry in pair} != {"java", "oxide"}:
            raise ValueError("missing server")
        if (first["profile"] != second["profile"] or first["MAP"] != second["MAP"]
                or first.get("BASE") != second.get("BASE") or first.get("SITES") != second.get("SITES")):
            raise ValueError("different profile, loaded map or work sites")
        for entry in pair:
            arena = entry["MAP"]
            # Earlier reports lack core and wall names, some also lack a terrain hash.
            if len(arena) not in (5, 6) or config["map"] not in WAVE_GROUPS:
                validate_arena(entry, config["map"], config["workload"], count)
            sites = entry.get("SITES") if config["workload"] == "build" else None
            if config["workload"] == "waves":
                validate_waves(entry.get("waves"), config["map"], entry.get("enemies"))
            elif "waves" in entry:
                raise ValueError("unexpected wave evidence")
            if config["workload"] == "flight":
                validate_flight(entry.get("flight"), count)
            elif "flight" in entry:
                raise ValueError("unexpected flight evidence")
            weapon_data = ("firing", "duplicate_calls", "fireballs")
            if any(key in entry for key in weapon_data) and (
                    entry.get("firing") is not (config["workload"] == "build")
                    or entry.get("duplicate_calls") != 0 or entry.get("fireballs", -1) < 0):
                raise ValueError("incomplete shooting evidence or unexpected projectile calls")
            if (entry["clients"] != count or entry["players"] != count
                    or entry["pings"] != config["duration"] * count
                    or not 0 < entry["replies"] <= entry["pings"]
                    or entry["replies"] != entry["rtt_ms"]["n"]):
                raise ValueError("inconsistent population or latency samples")
            traffic = entry.get("traffic", {})
            decoded = bool(traffic) and all("decoded_bytes" in frame for frame in traffic.values())
            yield {
                "revision": report["revision"], "binary_sha256": report["binary_sha256"],
                "profile": entry["profile"], "map": config["map"], "map_sha256": report["map_sha256"],
                "original_sha256": report.get("original_sha256", ""),
                "loaded_sha256": arena[4] if len(arena) >= 6 else "",
                "core": arena[5] if len(arena) == 8 else "", "wall": arena[6] if len(arena) == 8 else "",
                **dict(zip(BASE_FIELDS, entry.get("BASE", [""] * len(BASE_FIELDS)), strict=True)),
                "sites_sha256": hashlib.sha256(" ".join(sites).encode()).hexdigest() if sites else "",
                "trial": index // len(config["players"]) + 1, "case": entry["case"],
                "server": entry["server"], "clients": count, "workload": config["workload"],
                "warmup_s": config["warmup"], "duration_s": config["duration"], "input_hz": config["hz"],
                "interval_ms": config["interval"], "wall_s": round(entry["measured_sec"], 3),
                "cpu_pct": round(entry["cpu_pct"], 3), "rss_mean_mib": round(entry["rss_mib"]["mean"], 3),
                "rss_peak_mib": round(entry["rss_mib"]["max"], 3),
                "rss_first_mib": round(entry["first_mib"], 3), "rss_final_mib": round(entry["last_mib"], 3),
                "tps_mean": round(entry["tps"]["mean"], 3), "tps_min": entry["tps"]["min"],
                "tps_p05": entry["tps"]["p5"], "rtt_p50_ms": entry["rtt_ms"]["p50"],
                "rtt_p95_ms": entry["rtt_ms"]["p95"], "rtt_p99_ms": entry["rtt_ms"]["p99"],
                "join_p95_ms": entry["join_ms"]["p95"],
                "up_kib_s": round(entry["upload_kib_s"], 3), "down_kib_s": round(entry["download_kib_s"], 3),
                **{name + "_kib_s": round(entry["traffic"][name]["bytes"]/config["duration"]/1024, 3)
                   if "traffic" in entry else "" for name in ("entity", "state", "block", "preview", "other")},
                "decoded_kib_s": (round(sum(frame["decoded_bytes"] for frame in traffic.values())
                                          /config["duration"]/1024, 3) if decoded else ""),
                "entity_decoded_kib_s": (round(traffic["entity"]["decoded_bytes"]/config["duration"]/1024, 3)
                                          if decoded else ""),
                "entity_lz4_packets": traffic.get("entity", {}).get("lz4_packets", ""),
                **{name: entry.get(name, "") for name in weapon_data},
                **{f"flight_{key}": entry.get("flight", {}).get(key, "") for key in FLIGHT_FIELDS},
                **{f"wave_{key}": entry.get("waves", {}).get(key, "") for key in WAVE_FIELDS},
                "peak_enemies": entry.get("enemies", ""),
                "preview_packets": entry.get("traffic", {}).get("preview", {}).get("packets", ""),
                "states_s_client": round(entry["state_packets"] / count / config["duration"], 3),
                **{key: entry[key] for key in ("pings", "replies", "min_states", "min_blocks", "max_state_gap_ms",
                                               "places", "breaks", "min_places", "min_breaks", "worst_batch_ms",
                                               "state_packets", "entity_packets", "block_packets")},
            }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+", help="comparison.json or its directory")
    args = parser.parse_args()
    results = []
    for path in args.reports:
        if path.is_dir():
            path = path / "comparison.json"
        results.extend(rows(json.loads(path.read_text(encoding="utf-8"))))
    writer = csv.DictWriter(sys.stdout, fieldnames=results[0].keys(), lineterminator="\n")
    writer.writeheader()
    writer.writerows(results)


if __name__ == "__main__":
    main()
