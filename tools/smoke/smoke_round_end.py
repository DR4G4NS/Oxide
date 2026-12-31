#!/usr/bin/env python3
"""Exercise the same two end-of-round paths with a desktop client and a pending ArcNet peer."""
import argparse
import os
import socket
from pathlib import Path

from client_smoke import ROOT, prepare_clients, running, target_from_file, verify_current_jar, wait_ready


def check_pending(port, send):
    address = ("127.0.0.1", port)
    with socket.create_connection(address, timeout=10) as pending, socket.socket(
            socket.AF_INET, socket.SOCK_DGRAM) as udp:
        registration = pending.recv(8, socket.MSG_WAITALL)
        if len(registration) != 8 or registration[:4] != bytes([0, 6, 254, 4]):
            raise AssertionError("missing RegisterTCP")
        udp.sendto(bytes([254, 3]) + registration[4:], address)
        if pending.recv(8, socket.MSG_WAITALL) != bytes([0, 6, 254, 3, 0, 0, 0, 0]):
            raise AssertionError("missing RegisterUDP")
        send("gameover")
        frame = pending.recv(7, socket.MSG_WAITALL)
        if frame != bytes([0, 5, 66, 0, 1, 0, 4]) or pending.recv(1):
            raise AssertionError(f"expected gameover and EOF, received {frame.hex()}")


def match(binary, trial, java, jar, build, port, reference=None):
    host = "server" if reference else "oxide"
    folder = trial / f"{host}-{build}"
    folder.mkdir()
    server_log, client_log = folder / "server.log", folder / "client.log"
    initial = ["shuffle none", "config roundExtraTime 1", "host Glacier pvp", "nextmap Veins"]
    if reference:
        args = ["java", "-jar", reference, ",".join([f"config port {port}", *initial])]
    else:
        args = [binary, "--port", str(port), "--bind", "127.0.0.1", "--no-tui",
                "--campaign-jar", jar, "--simulation-version", build, "--save-file", folder / "world.json"]
    with running(args, server_log, console=True) as server:
        def send(line):
            server.stdin.write((line + "\n").encode())
            server.stdin.flush()

        if reference:
            wait_ready(server, server_log, "Next map set to", timeout=45)
        else:
            wait_ready(server, server_log, "Headless Console Ready")
            send("\n".join(initial))
            wait_ready(server, server_log, "Queued next map: veins")
        with running([*java[:3], "SmokeVotes", str(port), "rounds"], client_log) as client:
            wait_ready(client, client_log, "ROUND joined")
            send("gameover")
            wait_ready(client, client_log, "ROUND reloaded")
            check_pending(port, send)
            expected = f"OK rounds client={build} maps=2 winner=2 kick=4"
            result = client.wait(timeout=20)
            transcript = client_log.read_text()
            if result or expected not in transcript or transcript.count("DIAG ") != 7:
                raise RuntimeError(transcript[-1200:])
        send("status")
        wait_ready(server, server_log, "server closed" if reference else "Status: STOPPED")
        send("exit")
        if server.wait(timeout=20):
            raise RuntimeError(server_log.read_text()[-800:])
    print(f"SMOKE_OK rounds host={host} client={build} maps=2 winner=2 kick=4 pending=4 pings=7 tcp=7 udp=7", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", type=int, nargs="?", default=6645)
    parser.add_argument("--official", action="store_true", help="also start both pinned server JARs")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("round-end", args.port)
    for section, (java, _, build) in clients.items():
        env = "MINDUSTRY_PREVIOUS_JAR" if section == "previous" else "MINDUSTRY_CURRENT_JAR"
        jar = Path(os.environ.get(env, ROOT / ".cache/mindustry" / f"{build}.jar")).resolve()
        if args.official:
            target = target_from_file(ROOT / "compat/current.toml", section, server=True)
            server = ROOT / ".cache/mindustry" / target.jar_filename
            verify_current_jar(server, target)
            match(binary, trial, java, jar, build, args.port, server)
        match(binary, trial, java, jar, build, args.port)


if __name__ == "__main__":
    main()
