#!/usr/bin/env python3
"""Compare command targets or a possessed mech through two live client builds."""
import argparse
import json
import re
import sys
from contextlib import ExitStack

from client_smoke import ROOT, prepare_clients, processor_config, running, simulation_profile, wait_ready
from smoke_pilot import reference_command


# Block id, width and starting health of the rival core.
CORES = {"shard": (339, 3, 1100.), "bastion": (342, 4, 4500.),
         "citadel": (343, 5, 16000.), "acropolis": (344, 6, 30000.)}


def write_match(save, rival="shard", lift=False):
    world = json.loads((ROOT / "tools/smoke/smoke-unit-payload-world-1597.json").read_text())
    template = dict(world["tiles"][0], inventory=[], power_links=[], enabled=True)
    site = (45 << 16) | 100
    tiles = [dict(template, position=site, block=349, health=250., occupied=[site])]
    # All three guns hold fire. The second only receives an object command
    # after the first reports the requested point in tile coordinates.
    for x in (120, 134, 140):
        pos = (x << 16) | 54
        tiles.append(dict(template, position=pos, occupied=[pos], block=349, health=250.,
                          turret=dict(rotation=90., last_length=0., magazine=[[0, 20]])))
    source = b"""getblock building first 120 54
getblock building second 134 54
control shoot first 124.25 58.25 0 0
sensor x first @shootX
sensor y first @shootY
jump 0 notEqual x 124.25
jump 0 notEqual y 58.25
control shootp second first 0 0 0
end"""
    processor = (128 << 16) | 54
    tiles.append(dict(template, position=processor, occupied=[processor], block=443, health=10.,
                      config=processor_config(source)))
    # The third gun turns only after a processor observes reset, reuses
    # the same object and edits the second shot through the first reference.
    reuse = b"""getblock building gun 140 54
bullet old @dagger 0 125 51 0 @sharded null 12 0 1 2 3
setprop @bulletLifetime old 2
wait 0.25
sensor gone old @dead
sensor blank old @x
jump 1 notEqual gone 1
jump 1 notEqual blank 0
bullet next @dagger 0 140 50 0 @sharded null 14 0 1 2 3
op strictEqual same old next
jump 1 equal same 0
setprop @health old 23
sensor value next @health
jump 1 notEqual value 23
control shoot gun 140 50 0 0
wait 0.25
jump 14 always 0 0"""
    probe = (130 << 16) | 54
    tiles.append(dict(template, position=probe, occupied=[probe], block=443, health=10.,
                      config=processor_config(reuse)))
    cores = []
    for team, x, name in [(1, 40, "shard"), (5, 75, rival)]:
        block, size, hp = CORES[name]
        core = dict(team=team, position=(x << 16) | 100, block=block, health=hp)
        radius = (size - 1) // 2
        cells = [((x - radius + i) << 16) | (100 - radius + j)
                 for i in range(size) for j in range(size)]
        tiles.append(dict(template, **core, occupied=cells))
        cores.append(dict(core, max_health=core["health"]))
    if rival != "shard":
        cargo = (79 << 16) | 100
        tiles.append(dict(template, position=cargo, team=5, block=235, health=520., occupied=[cargo]))
        # Keep the natural wall at (83,100). Clear its neighbour for
        # the third drop so both servers start with a usable location.
        site = (84 << 16) | 100
        tiles.append(dict(template, position=site, team=0, block=0, health=0., occupied=[site]))
    # The same native save is used to start the JAR. Keep fire off so that
    # both pilots can observe the controller as long as necessary.
    unit = dict(world["enemies"][0], authority="Command")
    units = [unit]
    if lift:
        # Both clients can see the handoff once the pilot claims Nova.
        # Keep the miner clear of the pilot and within reach of the ore.
        pos = (47 << 16) | 100
        tiles.append(dict(template, position=pos, occupied=[pos], team=0, block=0, health=0.))
        units.append(dict(unit, id=3000001, unit_type=6, entity_class=19, x=376., health=320.,
                          move_speed=0.7, attack_range=65., attack_damage=14., attack_reload_time=36.))
        mining = b"""ubind @nova
sensor pilot @unit @controlled
jump 0 notEqual pilot 2
setblock floor @stone 47 100 0 0
setblock ore @ore-copper 47 100 0 0
ubind @pulsar
ucontrol mine 47 100 0 0 0
ucontrol flag 571 0 0 0 0
wait 1
ucontrol unbind 0 0 0 0 0
stop"""
        host = (47 << 16) | 103
        tiles.append(dict(template, position=host, occupied=[host], block=443, health=10.,
                          config=processor_config(mining)))
        unit.update(unit_type=5, entity_class=17, health=200., move_speed=0.55, attack_range=152.,
                    attack_damage=14., attack_reload_time=30.)
    rules = dict(pvp=True, waves=True, waveTimer=True, waveTeam=2, canGameOver=False)
    if rival != "shard":
        # The pickup lies inside sharded protection. The drop site is outside.
        rules["enemyCoreBuildRadius"] = 328.
    world.update(version=15, tiles=tiles, core_health=1100., core_team_order=[1, 5],
                 wave_time=10000., enemies=units, team_cores=cores, rules_json=json.dumps(rules),
                 unit_orders=[dict(unit_id=unit["id"], command=0, stances=1 << 1)])
    save.write_text(json.dumps(world))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6653)
    parser.add_argument("--simulation-version")
    parser.add_argument("--official", action="store_true")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--lift", action="store_true",
                        help="watch Nova change height and Pulsar keep mining after processor release")
    action.add_argument("--rival-core", choices=tuple(CORES), default="shard",
                        help="Erekir ships acquire and drop a payload during the trial")
    args = parser.parse_args()
    role = "lift" if args.lift else "orders"
    binary, trial, clients = prepare_clients(role, args.port)
    save = trial / "world.json"
    write_match(save, args.rival_core, args.lift)
    command = [binary, "--port", str(args.port), "--no-tui", "--mode", "survival", "--save-file", save]
    if args.simulation_version:
        command.extend(["--simulation-version", args.simulation_version])
    try:
        with ExitStack() as stack:
            log = trial / "server.log"
            profile = simulation_profile(clients, args.simulation_version)
            if args.official:
                # Use the same 50 ms sampling interval on both servers for the
                # short transition between the ground and full boost.
                command = reference_command(command, trial, profile, args.port, interval=50 if args.lift else None)
            server = stack.enter_context(running(command, log))
            wait_ready(server, log, "Opened a server" if args.official else "Headless Console Ready", timeout=45)
            peers = []
            # Vary the arrival order. PvP assignment breaks equal team counts randomly.
            order = sorted(clients, key=lambda side: side != profile) if args.lift else clients
            for side in order:
                java, log, build = clients[side]
                args_client = [*java, role + "-" + side, str(trial), args.rival_core]
                child = stack.enter_context(running(args_client, log))
                peers.append((child, log, build))
                # The official assigner counts confirmed players. Two
                # concurrent handshakes can both draw the first PvP team.
                wait_ready(child, log, role.upper() + " confirmed team=")
            observations = set()
            for process, log, build in peers:
                if process.wait(timeout=55):
                    raise RuntimeError(f"order client {build} failed")
                if args.lift:
                    result = re.search(
                        rf"SMOKE_OK lift client={re.escape(build)} team=(1|5) owner=(-?\d+) body=(\d+) "
                        r"cycles=3 ticks=(\d+) blocks=(\d+) air=(\d+) ground=(\d+) transit=(\d+) "
                        r"miner=(\d+) bound=(\d+) free=(\d+) copper=(\d+)", log.read_text()
                    )
                    if (not result or int(result[4]) <= 360 or int(result[5]) < 1
                            or min(int(result[6]), int(result[7])) < 9 or int(result[8]) < 1
                            or int(result[10]) < 2 or int(result[11]) < 10 or int(result[12]) < 10):
                        raise RuntimeError(f"short pilot trace for {build}")
                    observations.add((result[1], (result[2], result[3], result[9])))
                    print(result[0], flush=True)
                    continue
                result = re.search(
                    rf"SMOKE_OK orders client={re.escape(build)} team=(1|5) target=(\d+) "
                    rf"ticks=(\d+) blocks=(\d+) moved=(\d+) cleared=1 "
                    rf"core={args.rival_core} drops={0 if args.rival_core == 'shard' else 3} "
                    rf"point=([1-9]\d*) object=([1-9]\d*) reused=([1-9]\d*)", log.read_text()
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
