#!/usr/bin/env python3
"""Verify building control, construction authorship and respawns with both clients."""
import argparse
import json
import re
import sys
from contextlib import ExitStack

from client_smoke import ROOT, prepare_clients, running, wait_ready


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6616)
    parser.add_argument("--simulation-version")
    parser.add_argument("--builder", action="store_true")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("pilot", args.port)
    save = trial / "world.json"
    seeds = ROOT / "tools/smoke"
    world = json.loads((seeds / "smoke-sandbox-build-world-1597.json").read_text())
    tower = json.loads((seeds / "smoke-unit-payload-world-1597.json").read_text())["tiles"][0]
    pos = (45 << 16) | 100
    tower.update(position=pos, occupied=[pos], block=349, health=250.0, team=1,
                 inventory=[], power_links=[], config=[0], enabled=True)
    world.update(tiles=[tower], version=15, wave_time=10000)
    if args.builder:
        source = (43 << 16) | 100
        tower.update(block=252, occupied=[(x << 16) | y for x in range(44, 47) for y in range(99, 102)],
                     health=600.0, stored_liquid=9, liquid_amount=10.0, power_links=[source])
        power = dict(tower, block=410, position=source, occupied=[source], health=40.0, stored_liquid=-1,
                     liquid_amount=0.0, power_links=[pos], power_stored=1.0)
        world["tiles"].append(power)
    save.write_text(json.dumps(world))
    command = [binary, "--port", str(args.port), "--no-tui", "--mode", "sandbox", "--save-file", save]
    pilot = "previous" if args.simulation_version else "target"
    if args.simulation_version:
        command += ["--simulation-version", args.simulation_version]
    try:
        with ExitStack() as stack:
            log = trial / "server.log"
            server = stack.enter_context(running(command, log))
            wait_ready(server, log, "Headless Console Ready")
            peers = []
            for side, (cmd, log, build) in clients.items():
                cmd.extend([f"pilot-{side}", str(trial), pilot])
                if args.builder:
                    cmd.append("builder")
                peers.append((stack.enter_context(running(cmd, log)), log, build))
            evidence = set()
            for client, log, build in peers:
                if client.wait(timeout=65):
                    raise RuntimeError(f"client {build} failed")
                text = log.read_text()
                if args.builder:
                    expected = (f"SMOKE_OK builder client={build} owner={pilot} tower={pos} "
                                "placed=1 removed=1 spawns=0")
                    if expected not in text:
                        raise RuntimeError(f"missing construction evidence for {build}")
                    evidence.add(pos)
                    print(text.strip(), flush=True)
                    continue
                m = re.search(
                    rf"SMOKE_OK pilot client={re.escape(build)} owner={pilot} "
                    r"old=(-?\d+) new=(-?\d+) tower=duo waiting=(\d+) spawn=1 rebuilt=true stale=true", text
                )
                if not m or m[1] == m[2] or int(m[3]) == 0:
                    raise RuntimeError(f"incomplete pilot trace for {build}")
                evidence.add((m[1], m[2]))
                print(text.strip(), flush=True)
            if len(evidence) != 1 or server.poll() is not None:
                raise RuntimeError("server exited or clients disagreed about the replacement")
    except Exception:
        for path in trial.glob("*.log"):
            print(path, path.read_text()[-4200:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
