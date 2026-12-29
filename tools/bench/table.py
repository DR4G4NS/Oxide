"""Render one scenario from a paired result CSV without pooling its percentiles."""
import argparse
import csv
import math
from pathlib import Path
from statistics import fmean


# Every row in a table must share these conditions. Within a profile and
# population also require the very same terrain, spawn equipment and sites.
RUN = ("revision", "binary_sha256", "map", "workload", "warmup_s", "duration_s",
       "interval_ms", "input_hz")
ARENA = ("original_sha256", "loaded_sha256", "core", "wall", "sites_sha256")
METRICS = (
    ("CPU %", "cpu_pct"), ("RSS MiB", "rss_mean_mib"), ("TPS", "tps_mean"),
    ("RTT p95 ms", "rtt_p95_ms"), ("Up", "up_kib_s"), ("Down", "down_kib_s"),
    ("States/s", "states_s_client"),
)


def value(row, key):
    number = float(row[key])
    if not math.isfinite(number) or number < 0:
        raise ValueError(f"invalid {key} in {row['case']}")
    return number


def table(rows):
    """Input may be one CSV export or the dictionaries produced by report.rows."""
    conditions = None
    arenas = {}
    groups = {}
    for row in rows:
        run = {key: row[key] for key in RUN}
        if conditions is not None and conditions != run:
            raise ValueError("different benchmark conditions")
        conditions = run
        profile, players = row["profile"], int(row["clients"])
        # The original exporter stored only the digest of the prepared map.
        arena = (row["map_sha256"], *(row.get(key, "") for key in ARENA))
        if arenas.setdefault((profile, players), arena) != arena:
            raise ValueError("different terrain or work sites in repeated trials")
        key = profile, players, row["server"]
        trial = int(row["trial"])
        group = groups.setdefault(key, {})
        if trial in group or key[2] not in ("oxide", "java"):
            raise ValueError(f"duplicate or unexpected server in trial {trial}")
        group[trial] = row
    if not groups:
        raise ValueError("missing measurements")

    trials = range(1, len(next(iter(groups.values()))) + 1)
    if len(groups) != 2 * len(arenas) or any(set(g) != set(trials) for g in groups.values()):
        raise ValueError("unpaired or missing trial")

    metrics = METRICS
    if conditions["workload"] == "flight":
        metrics += (("RMS", "flight_rms"),)
    labels = ["Build", "Players", "Server", *(name for name, _ in metrics), "Max gap ms"]
    lines = ["| " + " | ".join(labels) + " |", "|---|---:|---|" + "---:|" * (len(labels) - 3)]
    for profile, count, server in sorted(groups, key=lambda k: (k[0], -k[1], k[2]), reverse=True):
        samples = groups[profile, count, server].values()
        cells = [profile, str(count), "Oxide" if server == "oxide" else "Java"]
        for _, metric in metrics:
            cells.append(f"{fmean(value(row, metric) for row in samples):.2f}")
        cells.append(f"{max(value(row, 'max_state_gap_ms') for row in samples):.2f}")
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path, help="single-scenario CSV from report.py")
    args = parser.parse_args()
    with args.csv.open(encoding="utf-8", newline="") as source:
        print(table(csv.DictReader(source)))


if __name__ == "__main__":
    main()
