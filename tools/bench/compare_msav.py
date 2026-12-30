#!/usr/bin/env python3
"""Compare two release builds of examples/bench_msav.rs, one process at a time."""
from __future__ import annotations

import argparse
from collections import defaultdict
from contextlib import ExitStack
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from compatlib.current import load_current  # noqa: E402
from compatlib.release_jar import CurrentTarget, verify_current_jar  # noqa: E402

SECTIONS = ("target", "previous")


def run(exe, path, count, builds):
    result = subprocess.run([exe, path, str(count)], check=True, text=True,
                            env=dict(os.environ, RAYON_NUM_THREADS="1"), stdout=subprocess.PIPE)
    records = []
    for line in result.stdout.splitlines():
        prefix = f"map={path} "
        if line.startswith(prefix):
            row = dict(field.split("=", 1) for field in line[len(prefix):].split())
            if int(row["count"]) != count:
                raise ValueError(f"iteration count changed for {exe} on {path}")
            records.append(row)
    if [row["build"] for row in records] != builds:
        raise ValueError(f"missing or unexpected profiles for {exe} on {path}")
    return records


def compare(exes, path, builds, count, schedule):
    expected = {}
    samples = defaultdict(list)
    for i in schedule:
        for row in run(exes[i], path, count, builds):
            key = row["build"]
            saved = tuple(row[field] for field in ("size", "bytes", "sha256"))
            if expected.setdefault(key, saved) != saved:
                raise ValueError(f"save changed for {path} {key} {expected[key]} -> {saved}")
            read, write = (float(row[field]) for field in ("read_ms", "write_ms"))
            samples[key, i].append((read, write, read + write))
    return expected, samples


def catalog(exes, builds, current, cache):
    with ExitStack() as stack:
        archives = []
        for section in SECTIONS:
            for server in (False, True):
                target = CurrentTarget.from_current(current, section, server=server)
                path = cache / target.jar_filename
                verify_current_jar(path, target)
                archives.append(stack.enter_context(zipfile.ZipFile(path)))
        maps = [sorted(n for n in z.namelist() if n.startswith("maps/") and n.endswith(".msav"))
                for z in archives]
        if len(maps[0]) != 114 or any(m != maps[0] for m in maps[1:]):
            raise ValueError("the four JARs must contain the same 114 maps")
        directory = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        for i, name in enumerate(maps[0]):
            original = archives[0].read(name)
            if any(z.read(name) != original for z in archives[1:]):
                raise ValueError(f"input map differs between JARs for {name}")
            path = directory / f"map-{i}.msav"
            path.write_bytes(original)
            try:
                compare(exes, path, builds, 1, [i % 2, 1 - i % 2])
            except (ValueError, subprocess.CalledProcessError) as err:
                raise RuntimeError(f"comparison failed for {name}") from err
        print(f"OK {len(maps[0])} identical inputs in {len(archives)} JARs, "
              f"{len(builds) * len(maps[0])} matching saves")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--catalog", action="store_true", help="verify all official maps instead of timing")
    parser.add_argument("--cache", type=Path, default=ROOT / ".cache/mindustry")
    parser.add_argument("--count", type=int, default=64, help="round trips per profile and trial")
    args = parser.parse_args()
    if args.count < 1 or args.before.samefile(args.after):
        parser.error("use a positive count and two distinct executables")
    current = load_current()
    builds = [current[section]["build"] for section in SECTIONS]
    exes = args.before.resolve(), args.after.resolve()
    if args.catalog:
        catalog(exes, builds, current, args.cache)
        return
    maps = sorted((ROOT / "third_party/mindustry-maps").glob("*.msav"))
    if not maps:
        parser.error("no maps available to benchmark")
    print("map profile binary trials read_ms write_ms total_ms size bytes sha256")
    for path in maps:
        digest, samples = compare(exes, path, builds, args.count, [0, 1, 1, 0] * 3)
        for key in builds:
            for i, label in enumerate(("before", "after")):
                trials = samples[key, i]
                times = [f"{statistics.median(values):.4f}" for values in zip(*trials)]
                print(path.stem, key, label, len(trials), *times, *digest[key], flush=True)


if __name__ == "__main__":
    main()
