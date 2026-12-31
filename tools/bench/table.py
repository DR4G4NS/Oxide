"""Render one scenario from a paired result CSV without pooling its percentiles."""
import argparse
import csv
import math
from pathlib import Path
from statistics import fmean

if __package__:
    from .report import BASE_FIELDS
else:
    from report import BASE_FIELDS


# Every row in a table must share these conditions. Within a profile and
# population also require the very same terrain, spawn equipment and sites.
RUN = ("revision", "binary_sha256", "map", "workload", "warmup_s", "duration_s",
       "interval_ms", "input_hz")
ARENA = ("original_sha256", "loaded_sha256", "core", "wall", "sites_sha256", *BASE_FIELDS)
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


def paired(rows):
    """Require matching trials for every server, population and simulation."""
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
            raise ValueError("different terrain, starting buildings or work sites in repeated trials")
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

    ordered = sorted(groups, key=lambda k: (k[0], -k[1], k[2]), reverse=True)
    return conditions, [(key, groups[key]) for key in ordered]


def stability(rows):
    """Preserve the first and last samples and the tails of each individual trial."""
    _, groups = paired(rows)
    lines = [
        "| Build | Players | Server | Trial | RSS first | Peak | Final | TPS p05 | RTT p99 | States | Blocks |",
        "|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for (profile, count, server), trials in groups:
        for trial, row in sorted(trials.items()):
            cells = [profile, str(count), "Oxide" if server == "oxide" else "Java", str(trial)]
            first, peak, last = (value(row, f"rss_{key}_mib") for key in ("first", "peak", "final"))
            if peak < max(first, last):
                raise ValueError(f"inconsistent resident memory in {row['case']}")
            for number in (first, peak, last, value(row, "tps_p05"), value(row, "rtt_p99_ms")):
                cells.append(f"{number:.2f}")
            for key in ("min_states", "min_blocks"):
                number = value(row, key)
                if not number.is_integer():
                    raise ValueError(f"fractional {key} in {row['case']}")
                cells.append(str(int(number)))
            lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines)


def table(rows):
    """Input may be one CSV export or the dictionaries produced by report.rows."""
    conditions, groups = paired(rows)
    metrics = METRICS
    if conditions["workload"] == "flight":
        metrics += (("RMS", "flight_rms"),)
    labels = ["Build", "Players", "Server", *(name for name, _ in metrics), "Max gap ms"]
    lines = ["| " + " | ".join(labels) + " |", "|---|---:|---|" + "---:|" * (len(labels) - 3)]
    for (profile, count, server), trials in groups:
        samples = trials.values()
        cells = [profile, str(count), "Oxide" if server == "oxide" else "Java"]
        for _, metric in metrics:
            cells.append(f"{fmean(value(row, metric) for row in samples):.2f}")
        cells.append(f"{max(value(row, 'max_state_gap_ms') for row in samples):.2f}")
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path, help="single-scenario CSV from report.py")
    parser.add_argument("--stability", action="store_true", help="show per-trial memory, tail latencies and packet minima")
    args = parser.parse_args()
    with args.csv.open(encoding="utf-8", newline="") as source:
        render = stability if args.stability else table
        print(render(csv.DictReader(source)))


if __name__ == "__main__":
    main()
