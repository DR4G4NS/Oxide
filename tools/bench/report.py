"""Print an aggregate CSV from complete, paired bench.py runs."""
import argparse
import csv
import json
import math
from pathlib import Path
import sys


FLIGHT_FIELDS = ("ships", "completed", "samples", "corrections", "rms")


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
                or first.get("SITES") != second.get("SITES")):
            raise ValueError("different profile, loaded map or work sites")
        for entry in pair:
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
