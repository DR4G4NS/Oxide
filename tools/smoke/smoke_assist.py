#!/usr/bin/env python3
"""Use two official clients to follow an Alpha and a Poly sharing a wall."""
import argparse
import json
import re
import sys
from contextlib import ExitStack

from client_smoke import ROOT, prepare_clients, running, simulation_profile, wait_ready
from smoke_pilot import reference_command


def write_match(save):
    seed = ROOT / "tools/smoke"
    world = json.loads((seed / "smoke-sandbox-build-world-1597.json").read_text())
    source = json.loads((seed / "smoke-unit-payload-world-1597.json").read_text())
    unit = dict(source["enemies"][0], unit_type=21, entity_class=18, health=400., x=388., y=788.,
                move_speed=2.6, elevation=1., authority="Command")
    # Maze normally spawns Gamma from a nucleus. Both servers must start
    # with a shard so an unassisted Alpha takes more than 1,100 ticks.
    core = dict(team=1, position=(40 << 16) | 100, block=339, health=1100.)
    area = [(x << 16) | y for x in range(39, 42) for y in range(99, 102)]
    shard = dict(source["tiles"][0], **core, inventory=[], power_links=[], enabled=True, occupied=area)
    # Keep each phase long enough for a normal six-second block update.
    rules = dict(canGameOver=False, waveTimer=True, waves=True, buildSpeedMultiplier=.125,
                 enemyCoreBuildRadius=0., infiniteResources=False)
    world.update(version=15, tiles=[shard], core_team_order=[1], team_cores=[dict(core, max_health=1100.)],
                 core_items=[500] * 22, core_health=1100., wave_time=10000.,
                 rules_json=json.dumps(rules), enemies=[unit],
                 unit_orders=[dict(unit_id=unit["id"], command=0)])
    save.write_text(json.dumps(world))


def observation(log, build, owner):
    text = log.read_text()
    match = re.search(rf"SMOKE_OK assist client={re.escape(build)} owner={str(owner).lower()} "
                      r"pilot=(-?\d+) helper=(-?\d+) finishes=2\b", text)
    phases = re.findall(r"ASSIST_STAGE (\d+) ticks=(\d+) frames=(\d+) blocks=(\d+) copper=(\d+)", text)
    if not match or [(r[0], r[4]) for r in phases] != [("1", "476"), ("2", "488")]:
        raise RuntimeError(f"incomplete construction on {build}")
    for stage, ticks, frames, blocks, copper in phases:
        if not 360 < int(ticks) < 850 or int(frames) < 40 or int(blocks) < 1:
            raise RuntimeError(f"short construction trace {stage} on {build}")
        print(f"{build} stage={stage} ticks={ticks} frames={frames} blocks={blocks} copper={copper}", flush=True)
    print(match[0], flush=True)
    return match[1], match[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6655)
    parser.add_argument("--simulation-version")
    parser.add_argument("--official", action="store_true")
    parser.add_argument("--pilot", choices=("target", "previous"), default="target")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("assist", args.port)
    save = trial / "world.json"
    write_match(save)
    command = [binary, "--port", str(args.port), "--no-tui", "--mode", "survival", "--save-file", save]
    if args.simulation_version:
        command.extend(["--simulation-version", args.simulation_version])
    try:
        with ExitStack() as stack:
            log = trial / "server.log"
            if args.official:
                command = reference_command(command, trial, simulation_profile(clients, args.simulation_version),
                                            args.port)
            server = stack.enter_context(running(command, log))
            wait_ready(server, log, "Opened a server" if args.official else "Headless Console Ready", timeout=45)
            peers = []
            for side, (java, log, build) in clients.items():
                child = stack.enter_context(running([*java, "assist-" + side, str(trial), args.pilot], log))
                peers.append((child, log, build, side == args.pilot))
            identities = set()
            for child, log, build, owner in peers:
                if child.wait(timeout=85):
                    raise RuntimeError(f"client {build} exited during assistance")
                identities.add(observation(log, build, owner))
            if len(peers) != 2 or len(identities) != 1 or server.poll() is not None:
                raise RuntimeError("peers did not complete the same match")
    except Exception:
        for log in trial.glob("*.log"):
            print(log, log.read_text()[-3000:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
