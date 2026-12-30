#!/usr/bin/env python3
"""Paired local Mindustry/Oxide benchmarks. Linux, Python 3, JDK 17 and Rust."""
from __future__ import annotations

import argparse
import contextlib
import csv
import errno
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import queue
import socket
import statistics
import subprocess
import sys
import threading
import time
import zipfile
import zlib

if __package__:
    from .report import ARENAS, WAVE_FIELDS, WAVE_GROUPS, validate_arena, validate_flight, validate_waves
else:
    from report import ARENAS, WAVE_FIELDS, WAVE_GROUPS, validate_arena, validate_flight, validate_waves

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT / "tools"))

from compatlib.current import load_current  # noqa: E402
from compatlib.release_jar import CurrentTarget, verify_current_jar  # noqa: E402

OXIDE = ROOT / "target/release/oxide"
CLOCK_TICKS = os.sysconf("SC_CLK_TCK")


EXTRA_SOURCES = {
    "origin": "maps/erekir/origin.msav",
    "sector242": "maps/serpulo/hidden/242.msav",
    "sector27": "maps/serpulo/hidden/27.msav",
    "cruxscape": "maps/serpulo/cruxscape.msav",
}


def fixed_map(payload):
    """Keep the pinned MSAV world body and suppress random spawn-time filters.

    Default maps use versions 4, 5 and 7, sectors use 13. Preserve modified UTF-8 tag
    bytes verbatim, including localized names, except the two selected tags.
    """
    raw = zlib.decompress(payload)
    if raw[:4] != b"MSAV" or int.from_bytes(raw[4:8]) not in (4, 5, 7, 13):
        raise ValueError("unexpected benchmark map format")
    end = 12 + int.from_bytes(raw[8:12])
    pos = 14

    def string():
        nonlocal pos
        length = int.from_bytes(raw[pos:pos+2])
        pos += 2 + length
        if pos > end or end > len(raw):
            raise ValueError("truncated MSAV metadata")
        return raw[pos-length:pos]

    tags = {string(): string() for _ in range(int.from_bytes(raw[12:14]))}
    if pos != end:
        raise ValueError("invalid MSAV metadata")
    tags[b"name"] = b"BenchArena"
    tags[b"genfilters"] = b"[]"
    meta = bytearray(len(tags).to_bytes(2))
    for pair in tags.items():
        for field in pair:
            meta.extend(len(field).to_bytes(2))
            meta.extend(field)
    return zlib.compress(raw[:8] + len(meta).to_bytes(4) + meta + raw[end:])


def local_port():
    # A free ephemeral TCP port can already belong to an unrelated UDP socket.
    for _ in range(16):
        with socket.socket() as tcp, socket.socket(type=socket.SOCK_DGRAM) as udp:
            tcp.bind(("127.0.0.1", 0))
            port = tcp.getsockname()[1]
            try:
                udp.bind(("127.0.0.1", port))
            except OSError as error:
                if error.errno != errno.EADDRINUSE:
                    raise
                continue
            return port
    raise OSError(errno.EADDRINUSE, "no shared TCP/UDP port available on loopback")


def distribution(samples, scale=1):
    if not samples:
        raise ValueError("empty sample")
    values = sorted(v / scale for v in samples)
    return dict(n=len(samples), mean=statistics.mean(values), min=values[0], max=values[-1],
                **{f"p{p}": values[math.ceil(len(values) * p / 100) - 1] for p in (5, 50, 95, 99)})


def sample(pid):
    proc = Path("/proc") / str(pid)
    # comm may contain spaces. The first field after ')' is #3 (process state).
    fields = (proc / "stat").read_text().rsplit(")", 1)[1].split()
    cpu = (int(fields[11]) + int(fields[12])) / CLOCK_TICKS
    return time.monotonic(), cpu, int(fields[21]) * os.sysconf("SC_PAGE_SIZE") / 2**20


def resources(samples):
    start, cpu, _ = samples[0]
    end, final, _ = samples[-1]
    memory = [s[2] for s in samples]
    return dict(cpu_pct=100 * (final - cpu) / (end - start), measured_sec=end-start,
                rss_mib=distribution(memory), first_mib=memory[0], last_mib=memory[-1])


TRAFFIC = ("entity", "state", "block", "preview", "other")


def parse_clients(raw, args, count):
    data, bots, traffic = {}, [], {}
    for line in raw.splitlines():
        name, _, value = line.partition(" ")
        if name in ("RTT_US", "TPS", "JOIN_US"):
            data[name] = json.loads(value)
        if name in ("SITES", "MAP", "BASE"):
            if name in data:
                raise ValueError(f"duplicate {name}")
            data[name] = value.split()
        if name == "RX":
            group, *fields = value.split()
            packets, size, plain, compressed = map(int, fields)
            # Small LZ4 blocks may expand. The uncompressed counter includes
            # the same four-byte envelope as the actual on-wire total.
            if (group not in TRAFFIC or group in traffic or not 0 <= compressed <= packets
                    or not packets <= size <= packets * 25000
                    or not packets <= plain <= packets * (32767 + 4)
                    or compressed == 0 and size != plain):
                raise ValueError(f"invalid traffic sample {value}")
            traffic[group] = {"packets": packets, "bytes": size,
                              "decoded_bytes": plain, "lz4_packets": compressed}
        if name == "WAVES":
            if args.workload != "waves" or "waves" in data:
                raise ValueError(f"unexpected wave trace {value}")
            phases, spawns, units, disabled, *counts = value.split()
            fields = (phases, int(spawns), units, disabled, *map(int, counts))
            data["waves"] = dict(zip(WAVE_FIELDS, fields, strict=True))
        if name == "FLIGHT":
            assigned, complete, samples, corrections, rms = value.split()
            if args.workload != "flight" or "flight" in data:
                raise ValueError(f"unexpected flight {value}")
            data["flight"] = dict(ships=int(assigned), completed=int(complete), samples=int(samples),
                                  corrections=int(corrections), rms=float(rms))
        if name == "WEAPONS":
            observed, unexpected, fireballs = value.split()
            if ("firing" in data or observed not in ("true", "false") or int(unexpected) != 0
                    or int(fireballs) < 0 or (observed == "true") != (args.workload == "build")):
                raise ValueError(f"unexpected shooting or duplicate projectile calls {value}")
            data.update(firing=observed == "true", duplicate_calls=0, fireballs=int(fireballs))
        if name == "RESULT":
            up, down, late, enemies = map(int, value.split())
            data.update(upload_kib_s=up/args.duration/1024, download_kib_s=down/args.duration/1024,
                        worst_batch_ms=late/1000, enemies=enemies)
        if name == "BOT":
            fields = value.split()
            if len(fields) != 12 or fields[-1] != "true":
                raise ValueError(f"failed client {value}")
            bots.append(list(map(int, fields[:-1])))
    if not {"MAP", "BASE", "JOIN_US", "RTT_US", "TPS", "worst_batch_ms", "firing"}.issubset(data):
        raise ValueError("incomplete client report")
    if len(traffic) != len(TRAFFIC) or sum(v["bytes"] for v in traffic.values()) != down:
        raise ValueError("missing traffic class or inconsistent download total")
    data["traffic"] = traffic
    validate_arena(data, args.map, args.workload, count)
    if (len(bots) != count or len(data["JOIN_US"]) != count
            or any(bot[0] != i or bot[1] != args.duration * args.hz or bot[3] != args.duration
                   or not all(bot[4:7]) for i, bot in enumerate(bots))):
        raise ValueError("incomplete map, join, snapshot or latency samples")
    if args.workload == "waves":
        validate_waves(data.get("waves"), args.map, data["enemies"])
    if args.workload == "flight":
        validate_flight(data.get("flight"), count)
    if args.workload == "build" and any(not all((b[2], b[8], b[9])) for b in bots):
        raise ValueError("missing shooting or construction/demolition acknowledgements")
    if sum(bot[4] for bot in bots) != len(data["RTT_US"]) or len(data["TPS"]) != bots[0][5]:
        raise ValueError("missing RTT samples")
    if data["worst_batch_ms"] >= 1000:
        raise ValueError("load generator fell behind by at least one second")
    data["rtt_ms"] = distribution(data.pop("RTT_US"), 1000)
    data["join_ms"] = distribution(data.pop("JOIN_US"), 1000)
    data["tps"] = distribution(data.pop("TPS"))
    data["max_state_gap_ms"] = max(b[10] for b in bots) / 1000
    data["min_states"] = min(b[5] for b in bots)
    data["min_blocks"] = min(b[7] for b in bots)
    return dict(data, clients=len(bots), pings=sum(b[3] for b in bots), replies=sum(b[4] for b in bots),
                entity_packets=sum(b[6] for b in bots), block_packets=sum(b[7] for b in bots),
                state_packets=sum(b[5] for b in bots), places=bots[0][8], breaks=bots[0][9],
                min_places=min(b[8] for b in bots), min_breaks=min(b[9] for b in bots))


@contextlib.contextmanager
def child(command, cwd, output, cpus, console=False):
    """Stop only the process we started, even if loading or collecting metrics fails."""
    args = ["taskset", "-c", ",".join(map(str, cpus)), *map(str, command)]
    with open(cwd / output, "w") as log:
        with subprocess.Popen(args, cwd=cwd, env={**os.environ, "RUST_LOG": "info"},
                              stdin=subprocess.PIPE if console else subprocess.DEVNULL,
                              stdout=log if console else subprocess.PIPE, stderr=subprocess.STDOUT,
                              text=True) as proc:
            try:
                yield proc, log
            finally:
                if console and proc.poll() is None:
                    with contextlib.suppress(BrokenPipeError, subprocess.TimeoutExpired):
                        proc.stdin.write("exit\n")
                        proc.stdin.flush()
                        proc.wait(10)
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(3)
                    except subprocess.TimeoutExpired:
                        proc.kill()


def wait_log(proc, path, text):
    end = time.monotonic() + 45
    while time.monotonic() < end and proc.poll() is None:
        if text in path.read_text(errors="replace"):
            return
        time.sleep(.05)
    raise RuntimeError(f"missing {text!r} in {path}")


def capture(server, clients, log, count, args, folder):
    signals = queue.Queue()

    def stream():
        try:
            for line in clients.stdout:
                if line.strip() in ("BENCH_START", "BENCH_END"):
                    signals.put((line.strip(), sample(server.pid)))
                log.write(line)
                log.flush()
        finally:
            signals.put(("EOF", None))

    reader = threading.Thread(target=stream, daemon=True)
    reader.start()
    start, first = signals.get(timeout=90 + args.warmup + count * (args.ramp_ms / 1000 + .25))
    if start != "BENCH_START":
        raise RuntimeError(f"clients failed to start, see {log.name}")
    samples = [first]
    # Space eight console waves evenly between the start and end signals.
    # Keep the one-second CPU/RSS sampling clock independent of those writes.
    sent = 0
    while True:
        if server.poll() is not None or time.monotonic() > first[0] + args.duration + 20:
            raise RuntimeError(f"server died or window stalled, see {folder}")
        sample_at = samples[-1][0] + 1
        wave_at = first[0] + args.duration * (sent + 1) / 9 if args.workload == "waves" and sent < 8 else math.inf
        try:
            name, last = signals.get(timeout=max(0, min(sample_at, wave_at) - time.monotonic()))
        except queue.Empty:
            if wave_at <= sample_at:
                server.stdin.write("runwave\n")
                server.stdin.flush()
                sent += 1
            else:
                samples.append(sample(server.pid))
            continue
        if name != "BENCH_END":
            raise RuntimeError(f"clients failed during measurement, see {log.name}")
        samples.append(last)
        break
    reader.join(15)
    if reader.is_alive() or clients.wait(3):
        raise RuntimeError(f"clients did not finish, see {log.name}")
    with (folder / "samples.csv").open("w") as out:
        writer = csv.writer(out)
        writer.writerow(("monotonic_sec", "cpu_sec", "rss_mib"))
        writer.writerows(samples)
    return resources(samples) | parse_clients(Path(log.name).read_text(), args, count)


def run(args, count, name, folder, jars, cpu, build, classes, source):
    folder.mkdir()
    cpus, clients = cpu
    port = local_port()
    desktop, headless = jars
    if name == "java":
        maps = folder / "config/maps"
        maps.mkdir(parents=True)
        (maps / "BenchArena.msav").write_bytes(source.read_bytes())
        cmd = ["java", f"-XX:ActiveProcessorCount={len(cpus)}", "-jar", headless]
    else:
        cmd = [OXIDE, "--no-tui", "--port", port, "--max-players", count+1,
               "--mode", "sandbox", "--map-file", source, "--map-name", "BenchArena",
               "--simulation-version", build]
    load = ["java", f"-XX:ActiveProcessorCount={len(clients)}", "-cp", f"{desktop}:{classes}",
            "BenchLoadN", port, count, args.hz, args.warmup, args.duration, args.ramp_ms, args.workload]
    (folder / "argv.json").write_text(json.dumps([list(map(str, c)) for c in (cmd, load)], indent=2))
    with child(cmd, folder, "server.log", cpus, True) as (server, _):
        path = folder / "server.log"
        if name == "java":
            wait_log(server, path, "Server loaded")
            server.stdin.write(f"config port {port}\nplayerlimit {count+1}\n"
                               f"config uuidChangeLimit 0\nconfig snapshotInterval {args.interval}\n"
                               "host BenchArena sandbox\n")
            server.stdin.flush()
            wait_log(server, path, "Opened a server")
        else:
            wait_log(server, path, "ArcNet TCP/UDP server listening")
            server.stdin.write(f"config uuidChangeLimit 0\nconfig snapshotInterval {args.interval}\n")
            server.stdin.flush()
            wait_log(server, path, f"snapshotInterval set to {args.interval}.")
        with child(load, folder, "clients.log", clients) as (bots, log):
            stats = capture(server, bots, log, count, args, folder)
    if server.returncode:
        raise RuntimeError(f"unclean server exit {server.returncode}, see {path}")
    stats.update(server=name, profile=build, players=count, case=folder.name)
    print(f"{folder.name} {stats['cpu_pct']:.1f}% cpu {stats['rss_mib']['mean']:.1f} MiB "
          f"{stats['tps']['mean']:.1f} TPS {stats['rtt_ms']['p95']:.2f} ms p95 "
          f"{stats['places']}/{stats['breaks']} built/broken", flush=True)
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", action="store_true")
    parser.add_argument("--players", type=int, nargs="+", default=[8, 32])
    parser.add_argument("--map", choices=sorted(ARENAS), default="maze")
    parser.add_argument("--workload", choices=["build", "idle", "flight", "waves"], default="build")
    parser.add_argument("--duration", type=int, default=60)
    parser.add_argument("--warmup", type=int, default=10)
    parser.add_argument("--hz", type=int, default=10)
    parser.add_argument("--interval", type=int, default=50, choices=[50, 200], help="state interval (ms)")
    parser.add_argument("--ramp-ms", type=int, default=40)
    parser.add_argument("--trials", type=int, default=1)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()
    if not (1 <= min(args.players) <= max(args.players) <= 500 and 8 <= args.duration <= 86400
            and 1 <= args.hz <= 40 and 0 <= args.ramp_ms <= 1000 and args.warmup >= 1 and args.trials >= 1):
        parser.error("use 1–500 clients, 8–86400 s, 1–40 Hz, 0–1000 ms ramp, positive warmup/trials")
    if args.workload == "waves" and args.map not in WAVE_GROUPS:
        parser.error("manual waves require a default map with a known wave roster")
    if args.workload == "waves" and args.duration < 18:
        parser.error("eight manual waves require at least 18 seconds")
    cpus = sorted(os.sched_getaffinity(0))
    if len(cpus) < 2:
        parser.error("requires at least two available CPUs")
    n = min(2, len(cpus)//2)
    affinity = [cpus[:n], cpus[-n:]]
    section = "previous" if args.previous else "target"
    jars = []
    for key, server in (("MINDUSTRY_DESKTOP_JAR", False), ("MINDUSTRY_SERVER_JAR", True)):
        target = CurrentTarget.from_current(load_current(), section, server=server)
        path = Path(os.environ.get(key, ROOT / ".cache/mindustry" / target.jar_filename)).resolve()
        verify_current_jar(path, target)
        jars.append(path)
    build = target.build
    out = (args.out or ROOT / "target" / f"bench-{build}-{time.time_ns()}").resolve()
    out.mkdir(parents=True, exist_ok=False)
    print(f"Writing {out}", flush=True)
    classes = out / "classes"
    if not args.no_build:
        subprocess.run(["cargo", "build", "--locked", "--release", "--bin", "oxide"], cwd=ROOT, check=True)
    subprocess.run(["javac", "-cp", jars[0], "-d", classes, HERE / "BenchLoadN.java",
                    HERE / "BenchFlight.java", HERE / "BenchWaves.java"], check=True)
    source = out / f"{args.map}.msav"
    entry = EXTRA_SOURCES.get(args.map, f"maps/default/{source.name}")
    with zipfile.ZipFile(jars[1]) as headless, zipfile.ZipFile(jars[0]) as client:
        payload = headless.read(entry)
        if payload != client.read(entry):
            raise ValueError("different map bytes in desktop and headless")
        source.write_bytes(fixed_map(payload))
    report = dict(options=vars(args), host=platform.platform(), server_cpus=affinity[0],
                  client_cpus=affinity[1], original_sha256=hashlib.sha256(payload).hexdigest(),
                  map_sha256=hashlib.sha256(source.read_bytes()).hexdigest(),
                  binary_sha256=hashlib.sha256(OXIDE.read_bytes()).hexdigest(),
                  java=subprocess.check_output(["java", "-version"], stderr=subprocess.STDOUT, text=True),
                  revision=subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
                  runs=[])
    for trial in range(args.trials):
        for index, count in enumerate(args.players):
            order = ["oxide", "java"]
            if (trial + index) % 2:
                order.reverse()
            pair = []
            for name in order:
                folder = out / f"{trial + 1}-{index + 1}-{count}-{name}"
                result = run(args, count, name, folder, jars, affinity, build, classes, source)
                pair.append(result)
                report["runs"].append(result)
                (out / "comparison.json").write_text(json.dumps(report, default=str, indent=2) + "\n")
            if any(pair[0].get(field) != pair[1].get(field) for field in ("MAP", "BASE", "SITES")):
                raise ValueError("map, spawn or work sites differ between servers")


if __name__ == "__main__":
    main()
