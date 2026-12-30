#!/usr/bin/env python3
"""Move a wall, export the resulting MSAV, and move it back as a map building."""
import argparse
import os
from zipfile import ZipFile

from client_smoke import prepare_clients, running, simulation_profile, wait_ready


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("port", type=int, nargs="?", default=6631)
    parser.add_argument("--simulation-version")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("relocation", args.port)
    host = simulation_profile(clients, args.simulation_version)
    guest = "target" if host == "previous" else "previous"
    with ZipFile(clients[host][0][2].split(os.pathsep)[0]) as jar:
        raw = trial / "onset.msav"
        raw.write_bytes(jar.read("maps/erekir/onset.msav"))

    def command(mode, source, save):
        cmd = [binary, "--port", str(args.port), "--no-tui", "--mode", mode,
               "--map-file", source, "--save-file", trial / save]
        if args.simulation_version:
            cmd.extend(["--simulation-version", args.simulation_version])
        return cmd

    def visit(section, role, *params):
        java, _, version = clients[section]
        output = trial / (role + ".log")
        with running([*java, role, *params], output) as client:
            if client.wait(timeout=70):
                raise RuntimeError(f"{version} {role} failed in {output}")
        text = output.read_text()
        for line in text.splitlines():
            if line.startswith("SMOKE_OK cargo") or line.startswith("SMOKE_OK relocation"):
                print(line)
        return text

    sites = trial / "sites"
    msav = trial / "home-native.msav"
    log = trial / "sandbox.log"
    with running(command("sandbox", raw, "home.json"), log, console=True) as server:
        wait_ready(server, log, "Headless Console Ready")
        visit(guest, "cargo-export", sites)
        server.stdin.write(b"save-msav native\n")
        server.stdin.flush()
        wait_ready(server, log, f"Exported .msav world to {msav}")

    original, moved, turret = sites.read_text().split()
    log = trial / "survival.log"
    # A fresh map host would reroll Onset's boulder filter on the empty
    # footprint. Resume the saved native slot to test exactly that terrain.
    with running(command("survival", raw, "home.json"), log, console=True) as server:
        wait_ready(server, log, "Headless Console Ready")
        server.stdin.write(b"load-msav native\n")
        server.stdin.flush()
        wait_ready(server, log, "Resumed .msav slot 'native'")
        # Onset starts with a stopped wave clock. Use its existing long wave
        # interval to measure simulation ticks independently of wall time.
        server.stdin.write(b"rules add waveTimer true\n")
        server.stdin.flush()
        wait_ready(server, log, "Updated global rule 'waveTimer'")
        text = visit(host, "cargo-import", original, moved, turret)
        if "predicted=true" not in text or "replay=verified" not in text:
            raise RuntimeError("missing native pickup, periodic snapshot or replay")
        if "SMOKE_OK cargo reconnect" not in visit(guest, "cargo-join", moved, original):
            raise RuntimeError("missing independent join after drop")


if __name__ == "__main__":
    main()
