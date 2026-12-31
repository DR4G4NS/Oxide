#!/usr/bin/env python3
"""Exercise name checks, admission caps and voting over real player connections."""
import argparse
import re
import sys

from client_smoke import ROOT, prepare_clients, running, target_from_file, verify_current_jar, wait_ready


def match(binary, trial, port, java, build, reference=None):
    host = "server" if reference else "oxide"
    folder = trial / f"{host}-{build}"
    folder.mkdir()
    server_log, log = folder / "server.log", folder / "client.log"
    moderation = folder / "moderation.log"
    if reference:
        command = ["java", "-jar", reference, f"config port {port},config strict true,host Maze survival"]
    else:
        command = [binary, "--port", str(port), "--bind", "127.0.0.1", "--no-tui",
                   "--save-file", folder / "world.json", "--simulation-version", build]
    try:
        with running(command, server_log, console=True) as server:
            wait_ready(server, server_log, "Opened a server" if reference else "Headless Console Ready", timeout=45)
            with running([*java[:3], "SmokeVotes", str(port), "policy"], log) as client:
                wait_ready(client, log, "VOTE_CAP_READY")
                # Lower the cap after ArcNet registers a fourth peer so the
                # ConnectPacket handler can return the typed rejection.
                server.stdin.write("playerlimit ３\nplayerlimit 0\nsay limit-applied\n".encode())
                server.stdin.flush()
                passed = f"OK votes client={build} players=3 vote=true recentKick=true departures=2"
                if (client.wait(timeout=35) or passed not in log.read_text() or
                        "OK limits nameInUse=true playerLimit=true pages=2 registeredEOF=true" not in log.read_text()):
                    raise RuntimeError("missing admission verdict, vote or rejoin cooldown")
            server.stdin.write(b"config strict false\nplayerlimit off\n")
            server.stdin.flush()
            wait_ready(server, server_log, "Player limit disabled")
            with running([*java[:3], "SmokeVotes", str(port), "moderation"], moderation) as client:
                for ready, action in [("ADMIN_KICK_READY", "kick Iris"), ("ADMIN_BAN_READY", "ban name ırİs")]:
                    wait_ready(client, moderation, ready)
                    server.stdin.write(("players\n" + action + "\n").encode())
                    server.stdin.flush()
                observed = f"OK moderation client={build} notices=7 departures=2 kicked=1 banned=1 rejections=2"
                if client.wait(timeout=30) or observed not in moderation.read_text():
                    raise RuntimeError("operator notices, departures or rejoin verdicts diverged")
                text = re.sub(r"\x1b\[[0-9;]*m", "", server_log.read_text())
                rows = re.findall(r"\[P\] (\S+) / ID: [^ ]+ / IP: 127\.0\.0\.(\d+)", text)
                initial = [("Sage", "12"), ("Iris", "14"), ("iris", "13"), ("IrIs", "15")]
                if rows != initial + [initial[0], initial[3], initial[2]]:
                    raise RuntimeError(f"unexpected player listing {rows}")
                print(f"{observed} host={host} listings=2", flush=True)
            server.stdin.write(b"exit\n")
            server.stdin.flush()
            if server.wait(timeout=20):
                raise RuntimeError("server exited with an error")
            print(f"{passed} host={host} nameInUse=true playerLimit=true pages=2 registeredEOF=true", flush=True)
    except Exception:
        for path in (server_log, log, moderation):
            if path.exists():
                print(path, path.read_text()[-3500:], file=sys.stderr)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6614)
    parser.add_argument("--official", action="store_true", help="also start both pinned headless JARs")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("votes", args.port)
    for section, (java, _, build) in clients.items():
        if args.official:
            target = target_from_file(ROOT / "compat/current.toml", section, server=True)
            server = ROOT / ".cache/mindustry" / target.jar_filename
            verify_current_jar(server, target)
            match(binary, trial, args.port, java, build, server)
        match(binary, trial, args.port, java, build)


if __name__ == "__main__":
    main()
