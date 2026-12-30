#!/usr/bin/env python3
"""Track a moving enemy pilot through a direct order and a duplicate queued order."""
import argparse
import json
import re
import sys
from contextlib import ExitStack

from client_smoke import ROOT, prepare_clients, running, wait_ready
from smoke_pilot import reference_command


def write_match(save):
    world = json.loads((ROOT / "tools/smoke/smoke-unit-payload-world-1597.json").read_text())
    template = dict(world["tiles"][0], inventory=[], power_links=[], enabled=True)
    site = (45 << 16) | 100
    tiles = [dict(template, position=site, block=349, health=250., occupied=[site])]
    cores = []
    for team, x in [(1, 40), (5, 75)]:
        core = dict(team=team, position=(x << 16) | 100, block=339, health=1100.)
        cells = [(i << 16) | j for i in range(x-1, x+2) for j in range(99, 102)]
        tiles.append(dict(template, **core, occupied=cells))
        cores.append(dict(core, max_health=core["health"]))
    # The same native save is used to start the JAR. Keep fire off so that
    # both pilots can observe the controller as long as necessary.
    unit = dict(world["enemies"][0], authority="Command")
    rules = dict(pvp=True, waves=True, waveTimer=True, waveTeam=2, canGameOver=False)
    world.update(version=15, tiles=tiles, core_health=1100., core_team_order=[1, 5],
                 wave_time=10000., enemies=[unit], team_cores=cores, rules_json=json.dumps(rules),
                 unit_orders=[dict(unit_id=unit["id"], command=0, stances=1 << 1)])
    save.write_text(json.dumps(world))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6653)
    parser.add_argument("--simulation-version")
    parser.add_argument("--official", action="store_true")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("orders", args.port)
    save = trial / "world.json"
    write_match(save)
    command = [binary, "--port", str(args.port), "--no-tui", "--mode", "survival", "--save-file", save]
    if args.simulation_version:
        command.extend(["--simulation-version", args.simulation_version])
    try:
        with ExitStack() as stack:
            log = trial / "server.log"
            if args.official:
                profile = "previous" if args.simulation_version else "target"
                command = reference_command(command, trial, profile, args.port)
            server = stack.enter_context(running(command, log))
            wait_ready(server, log, "Opened a server" if args.official else "Headless Console Ready", timeout=45)
            peers = []
            for side, (java, log, build) in clients.items():
                args_client = [*java, "orders-" + side, str(trial)]
                child = stack.enter_context(running(args_client, log))
                peers.append((child, log, build))
                # The official assigner counts confirmed players. Two
                # concurrent handshakes can both draw the first PvP team.
                wait_ready(child, log, "ORDERS confirmed team=")
            observations = set()
            for process, log, build in peers:
                if process.wait(timeout=55):
                    raise RuntimeError(f"order client {build} failed")
                result = re.search(
                    rf"SMOKE_OK orders client={re.escape(build)} team=(1|5) target=(\d+) "
                    rf"ticks=(\d+) blocks=(\d+) moved=(\d+) cleared=1", log.read_text()
                )
                if not result or int(result[3]) <= 360 or int(result[4]) < 1 or int(result[5]) < 3:
                    raise RuntimeError(f"short command trace for {build}")
                observations.add((result[1], result[2]))
                print(result[0], flush=True)
            if len({team for team, _ in observations}) != 2 or len({unit for _, unit in observations}) != 1:
                raise RuntimeError("clients disagreed on the target or shared a team")
            if server.poll() is not None:
                raise RuntimeError("host stopped while tracking a pilot")
    except Exception:
        for log in trial.glob("*.log"):
            print(log, log.read_text()[-3000:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
