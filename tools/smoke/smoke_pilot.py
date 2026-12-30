#!/usr/bin/env python3
"""Verify building control, construction authorship and respawns with both clients."""
import argparse
import json
import re
import struct
import zlib
import sys
from contextlib import ExitStack

from client_smoke import ROOT, prepare_clients, running, simulation_profile, target_from_file, verify_current_jar, wait_ready


def reference_command(command, trial, profile, port, *, interval=None):
    """Give the pinned headless server an unplayed copy of the pilot scenario."""
    target = target_from_file(ROOT / "compat/current.toml", profile, server=True)
    jar = ROOT / ".cache/mindustry" / target.jar_filename
    verify_current_jar(jar, target)
    log = trial / "export.log"
    with running([*command, "--bind", "127.0.0.1", "--start-paused"], log, console=True) as oxide:
        wait_ready(oxide, log, "Game paused at startup.")
        wait_ready(oxide, log, "Headless Console Ready")
        oxide.stdin.write(b"save-msav pilot\n")
        oxide.stdin.flush()
        wait_ready(oxide, log, "Exported .msav world to ")
        oxide.stdin.write(b"exit\n")
        oxide.stdin.flush()
        if oxide.wait(timeout=15):
            raise RuntimeError("fixture export failed")

    saves = trial / "config/saves"
    saves.mkdir(parents=True, exist_ok=True)
    (trial / "world-pilot.msav").rename(saves / "pilot.msav")
    print(f"Running server.jar {target.build}", flush=True)
    sync = f"config snapshotInterval {interval}," if interval is not None else ""
    return ["java", "-jar", jar, f"config port {port},{sync}load pilot"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6616)
    parser.add_argument("--simulation-version")
    parser.add_argument("--official", action="store_true", help="run --core-loss on the pinned headless JAR")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--builder", action="store_true")
    mode.add_argument("--core-loss", action="store_true")
    mode.add_argument("--environment", action="store_true")
    mode.add_argument("--select", action="store_true")
    mode.add_argument("--dock", action="store_true")
    mode.add_argument("--editor", action="store_true")
    mode.add_argument("--rounds", action="store_true")
    args = parser.parse_args()
    if args.official and not args.core_loss:
        parser.error("--official currently requires --core-loss")
    binary, trial, clients = prepare_clients("pilot", args.port)
    save = trial / "world.json"
    seeds = ROOT / "tools/smoke"
    world = json.loads((seeds / "smoke-sandbox-build-world-1597.json").read_text())
    tower = json.loads((seeds / "smoke-unit-payload-world-1597.json").read_text())["tiles"][0]
    pos = (45 << 16) | 100
    tower.update(position=pos, occupied=[pos], block=349, health=250.0, team=1,
                 inventory=[], power_links=[], config=[0], enabled=True)
    world.update(tiles=[tower], version=15, wave_time=10000)
    if args.environment:
        # Only the Oct is inside this zone. Its own team is distinct from
        # the wave team, so both pilots should see its descent turn north.
        world["rules_json"] = json.dumps(dict(env=1, canGameOver=False, waves=True, waveTimer=True,
                                              waveTeam=5, dropZoneRadius=18))
        world["terrain"] = dict(floors=[[(49 << 16) | 100, 21]], overlays=[[(102 << 16) | 99, 1]])
        # Pause at startup so both world streams contain the same interrupted
        # descent. Check an Oct passenger whose force field is recharging.
        template = json.loads((seeds / "smoke-unit-payload-world-1597.json").read_text())["enemies"][0]
        quasar = dict(template, id=0, unit_type=7, team=2, shield=-84.25, x=820., y=800.)
        # A second pair starts overlapped away from the drop zone. Both
        # clients must see them separate before two same-tick impacts.
        pair = [dict(template, id=3005198+i, unit_type=23, team=3, x=500.+12.*i,
                     y=500., velocity_x=0., velocity_y=0., health=-11.5, elevation=.91)
                for i in range(2)]
        world["enemies"] = pair + [
            dict(template, id=3005208, unit_type=0, team=1, x=392., y=800., drown_progress=.4),
            dict(template, id=3005205, unit_type=15, team=1, x=670., y=800., velocity_x=.125,
                 health=-11.5, elevation=.79, items=[[3, 7]]),
            dict(template, id=3005207, unit_type=24, team=2, x=820., y=800., velocity_x=-.125,
                 health=-11.5, elevation=1., shield=4200., items=[[3, 7]], payloads=[quasar]),
        ]
        # The Flare resumed through MSAV, the Oct was already dead at checkpoint.
        world["falls"] = [dict(id=u["id"], drag=.01) for u in pair]
        world["falls"] += [dict(id=3005205, drag=.01, controller_active=True),
                          dict(id=3005207, drag=.01)]
    if args.editor:
        world["rules_json"] = json.dumps(dict(editor=True, canGameOver=False, waveTimer=True, waves=True,
                                              infiniteResources=True, instantBuild=True))
        # Existing buildings were active before editor was enabled.
        # The second line lacks its conveyor. A real peer will build it
        # inside the editor. It should accept input, then stay still.
        for x, block, radius in ((69, 412, 0), (71, 346, 1), (48, 412, 0), (51, 346, 1)):
            cells = [(i << 16) | j for i in range(x-radius, x+radius+1)
                     for j in range(100-radius, 101+radius)]
            world["tiles"].append(dict(tower, position=(x << 16) | 100, block=block, health=10.,
                                       occupied=cells, config=[5, 0, 0, 0] if block == 412 else [0]))
    if args.rounds:
        # The Java queue's initial capacity is smaller than this save.
        plans = [dict(x=80 + i % 131, y=40 + i // 131, rotation=i % 8, block=264,
                      config=[5, 0, 0, i % 22]) for i in range(1301)]
        world["team_build_plans"] = {"teams": [dict(team=1, plans=plans)]}
    if args.rounds or args.select:
        cores = []
        second = (1, 53, 339, 1100.0) if args.select else (5, 75, 343, 16000.0)
        for team, x, block, health in [(1, 40, 341, 6000.0), second]:
            core = dict(team=team, position=(x << 16) | 100, block=block, health=health)
            r = 1 if block == 339 else 2
            footprint = [(i << 16) | y for i in range(x-r, x+r+1) for y in range(100-r, 101+r)]
            world["tiles"].append(dict(tower, **core, occupied=footprint))
            cores.append(dict(core, max_health=health))
        world.update(core_health=6000.0, core_team_order=[1, 5] if args.rounds else [1], team_cores=cores)
    if args.dock:
        center = (40 << 16) | 100
        core = dict(team=1, position=center, block=343, health=16000.0)
        footprint = [(x << 16) | y for x in range(38, 43) for y in range(98, 103)]
        world["tiles"].append(dict(tower, **core, occupied=footprint))
        world.update(core_health=16000.0, core_team_order=[1], team_cores=[dict(core, max_health=16000.0)])
        # A damaged friendly turret is in plasma range. The clients should
        # observe an idle Oxynoe and the same HP after a full block sync.
        near = (69 << 16) | 100
        world["tiles"].append(dict(tower, position=near, occupied=[near], health=121.25))
        template = json.loads((seeds / "smoke-unit-payload-world-1597.json").read_text())["enemies"][0]
        world["enemies"] = [dict(template, id=3005700, unit_type=31, entity_class=20,
                                  x=520., y=800., health=560., move_speed=.83, attack_damage=23.,
                                  attack_reload_time=5., attack_range=57.2)]
        world["terrain"] = dict(floors=[[(x << 16) | y, 22] for x in range(62, 69)
                                        for y in range(97, 104)], overlays=[])
        # The Gamma's mining beam and offensive mounts are independent.
        # Place a single requested copper deposit close to the core.
        ore = (35 << 16) | 100
        world["terrain"]["floors"].insert(0, [ore, 33])
        world["terrain"]["overlays"].append([ore, 167])
        world["core_items"][0] = 0
        world["enemies"].append(dict(template, id=3005701, unit_type=37, entity_class=31,
                                     x=280., y=800., health=220., elevation=1.))
        # Sample a single rain front and an isolated fire. The fire
        # lasts through the first automatic block sync even on bare rock.
        world["weather"] = dict(random=[53, 87], free=0, queued=0, entries=[
            dict(entity_id=3005702, weather_id=1, intensity=1., remaining=36000., opacity=.5,
                 effect_time=0., wind=[.8, -.6], position=[0., 0.])])
        site = (90 << 16) | 60
        world["terrain"]["floors"].append([site, 33])
        world["tiles"].append(dict(tower, position=site, occupied=[site], block=0, team=0, health=0.))
        world["fires"] = [[site, dict(center=[720., 480.], time=0., lifetime=24000.,
                                     damage_timer=39., puddle_flammability=0., spread_timer=0.,
                                     fireball_timer=0., entity_id=3005703)]]
        world["enemies"].append(dict(template, id=3005704, x=720., y=480., shield=500.))
        # Carry a wall in the deconstructor's work slot. The two peers
        # first see it frozen, then the operator enables in-flight updates.
        def held(block, **extra):
            building = dict(tower, position=-1, occupied=[], block=block, **extra)
            return dict(tile=building, version=0, sync=[])

        # A blocked conveyor keeps its press running even while unit
        # cargo is frozen. Three batches consume all six coal.
        press = (85 << 16) | 100
        cells = [(x << 16) | y for x in range(84,87) for y in range(99,102)]
        world["tiles"].append(dict(tower, position=press, occupied=cells, block=398,
                                   payload=held(181, inventory=[[5, 6]])))

        # A disabled constructor still ticks its load. A disabled sandbox
        # source freezes the same press. An enabled one consumes all six coal.
        for x, block, enabled in [(94, 407, False), (101, 416, False), (108, 416, True)]:
            cells = [(i << 16) | j for i in range(x - 2, x + 3) for j in range(98, 103)]
            if block == 407:
                # The large constructor makes a three-tile multi-press.
                machine = held(182, inventory=[[5, 6]], power_stored=1., stored_liquid=0, liquid_amount=10.)
                config = [0]
            else:
                machine = held(181, inventory=[[5, 6]])
                config = [5, 1, 0, 181]
            world["tiles"].append(dict(tower, position=(x << 16) | 100, occupied=cells, config=config,
                                       block=block, enabled=enabled, payload=machine))

        # Wait for the Mender to prove the peers have joined and the
        # operator has enabled the cargo. Remove a different occupied
        # conveyor. Its passenger should leave with its checkpoint ID.
        exit_lane=(85<<16)|110
        cells=[(x<<16)|y for x in range(84,87) for y in range(109,112)]
        guest=dict(template, id=3005740, unit_type=15, entity_class=3, x=668., y=880.,
                   elevation=1., health=70., move_speed=2.7)
        world["tiles"].append(dict(tower, position=exit_lane, occupied=cells, block=398,
                                   enabled=False, payload=guest))
        release = b"""getblock building repair 131 120
sensor hp repair @health
jump 0 lessThanEq hp 100
setblock block @copper-wall 215 230 @blue 0
setblock block @copper-wall 210 225 @blue 0
setblock block @copper-wall 205 230 @blue 0
setblock block @copper-wall 210 235 @blue 0
setblock block @air 215 230 @derelict 0
setblock block @air 85 110 @derelict 0
setblock block @thorium-wall-large 164 230 @blue 0
stop"""
        config = zlib.compress(struct.pack(">Bi", 1, len(release)) + release + bytes(4))
        control = (88 << 16) | 110
        world["tiles"].append(dict(tower, block=443, position=control, occupied=[control], health=10.,
                                   config=list(struct.pack(">Bi",14,len(config))+config)))

        # The four walls use a separate team with no other buildings.
        # Removing the eastern wall moves the northern one into its slot.
        # The first gun lock must select it over the two other tied walls.
        sentinel = (210 << 16) | 230
        world["tiles"].append(dict(tower, position=sentinel, occupied=[sentinel],
                                   turret=dict(rotation=90., last_length=0., magazine=[[0, 20]])))
        for y in range(231, 235):
            lane = (210 << 16) | y
            world["tiles"].append(dict(tower, position=lane, occupied=[lane], block=0, team=0, health=0.))

        # A disabled Lancer starts loaded and aligned. It can finish
        # exactly one charge when the processor creates the distant wall.
        gun = (164 << 16) | 215
        cells = [(x << 16) | y for x in (164, 165) for y in (215, 216)]
        world["tiles"].append(dict(tower, position=gun, occupied=cells, block=354, health=1120.,
                                   enabled=False, production_progress=80.,
                                   turret=dict(rotation=90., last_length=0., magazine=[])))
        for y in range(217, 230):
            lane = (164 << 16) | y
            world["tiles"].append(dict(tower, position=lane, occupied=[lane], block=0, team=0, health=0.))

        # This loaded Duo was placed in the editor. It cannot fire until
        # the Incite takes it along and the operator unfreezes the holds.
        cargo_site = (48 << 16) | 100
        world["tiles"].append(dict(tower, position=cargo_site, occupied=[cargo_site],
                                   modifiers=dict(editor_placed=True),
                                   turret=dict(rotation=90., last_length=0., magazine=[[0, 20]])))
        # A ground factory finishes on the same grid. Only a single Dagger
        # should join the group, even while visible in the carried factory.
        # A carried Mender has one injured ally. The Lancer must complete
        # a delayed shot before the two clients read the target wall.
        near = (131 << 16) | 120
        world["tiles"].append(dict(tower, position=near, occupied=[near], health=100.))
        wall = (128 << 16) | 100
        cells = [(x << 16) | y for x in (128, 129) for y in (100, 101)]
        world["tiles"].append(dict(tower, position=wall, occupied=cells, block=223, team=2,
                                   health=3200.))
        for y in range(102, 118):
            lane = (128 << 16) | y
            world["tiles"].append(dict(tower, position=lane, occupied=[lane], block=0, team=0, health=0.))
        cargo = [held(404, payload=held(216), payload_accum=[0.]), held(410), held(245), held(354),
                 held(193, stored_liquid=1, liquid_amount=10.),
                 held(257, conveyor_items=[[0, .4], [0, 0.]], stored_item=0, stored_amount=2),
                 held(259, conveyor_items=[[0, 0.]] * 4, stored_item=0, stored_amount=4,
                      stack_link=cargo_site, stack_cooldown=.85),
                 held(377, config=[1, 0, 0, 0, 0], inventory=[[9, 10], [1, 10]], production_progress=896.)]
        world["terrain"]["floors"].extend([[(x << 16) | y, 33] for x in range(126, 134)
                                           for y in range(118, 123)])
        world["enemies"].append(dict(template, id=3005705, unit_type=24, entity_class=26,
                                     x=1024., y=960., health=24000., elevation=1., payloads=cargo))
        world["unit_orders"] = [dict(unit_id=3005701, command=4, stances=1 << 8)]
        wall = (35 << 16) | 110
        cells = [(x << 16) | y for x in (35, 36) for y in (110, 111)]
        world["tiles"].append(dict(tower, position=wall, occupied=cells, block=223, team=2,
                                   health=3200.))
    if args.builder:
        source = (43 << 16) | 100
        tower.update(block=252, occupied=[(x << 16) | y for x in range(44, 47) for y in range(99, 102)],
                     health=600.0, stored_liquid=9, liquid_amount=10.0, power_links=[source])
        power = dict(tower, block=410, position=source, occupied=[source], health=40.0, stored_liquid=-1,
                     liquid_amount=0.0, power_links=[pos], power_stored=1.0)
        world["tiles"].append(power)
    if args.core_loss:
        # Keep the coreless world running while the second player restores it.
        world["rules_json"] = json.dumps(dict(infiniteResources=True, waves=True, waveTimer=True,
                                                canGameOver=False, allowEditRules=True, coreCapture=True))
        # A vanilla world processor waits for confirmed possession before
        # pulling the last core. The observer controls the return gate.
        code = b"""getblock building tower 45 100
sensor pilot tower @controlled
jump 0 notEqual pilot 2
wait 0.5
setprop @health tower 171.25
setblock block @core-shard 60 100 @malis 0
wait 0.15
explosion @crux 60 100 1 20000 false true true false
setblock block @air 40 100 @derelict 0
getblock building gate 44 102
sensor on gate @enabled
jump 9 equal on 1
setblock block @core-nucleus 40 100 @sharded 0
stop"""
        payload = zlib.compress(struct.pack(">Bi", 1, len(code)) + code + bytes(4))
        processor = (48 << 16) | 102
        switch = (44 << 16) | 102
        world["tiles"].extend([
            dict(tower, block=443, position=processor, occupied=[processor], health=10.0,
                 config=list(struct.pack(">Bi", 14, len(payload)) + payload)),
            dict(tower, block=431, position=switch, occupied=[switch], health=10.0, config=[10, 1]),
        ])
    save.write_text(json.dumps(world))
    command = [binary, "--port", str(args.port), "--no-tui", "--mode", "survival" if (args.dock or args.editor or args.select or args.core_loss or args.environment) else "sandbox", "--save-file", save]
    if args.environment:
        command.append("--start-paused")
    pilot = simulation_profile(clients, args.simulation_version)
    if args.simulation_version:
        command += ["--simulation-version", args.simulation_version]
    try:
        with ExitStack() as stack:
            log = trial / "server.log"
            if args.official:
                command = reference_command(command, trial, pilot, args.port)
            server = stack.enter_context(running(command, log, console=args.rounds or args.environment or args.editor or args.dock))
            if args.environment:
                wait_ready(server, log, "Game paused at startup.")
            wait_ready(server, log, "Opened a server" if args.official else "Headless Console Ready", timeout=45)
            if args.rounds:
                server.stdin.write(b"save-msav teams\n")
                server.stdin.flush()
                wait_ready(server, log, "Exported .msav world to ")
            peers = []
            for side, (cmd, log, build) in clients.items():
                cmd.extend([f"pilot-{side}", str(trial), pilot])
                if args.environment:
                    cmd.append("environment")
                if args.rounds:
                    cmd.append("rounds")
                if args.editor:
                    cmd.append("editor")
                if args.dock or args.select:
                    cmd.append("dock" if args.dock else "select")
                if args.builder:
                    cmd.append("builder")
                if args.core_loss:
                    cmd.append("loss")
                peers.append((stack.enter_context(running(cmd, log)), log, build))
            if args.core_loss:
                owner, witness = sorted(peers, key=lambda v: v[1].stem != pilot)
                if owner[0].wait(timeout=40) or "SMOKE_OK core-lost " not in owner[1].read_text():
                    raise RuntimeError("pilot did not leave a controlled turret")
                wait_ready(witness[0], witness[1], "PILOT_LEFT")
                print(owner[1].read_text().strip(), flush=True)
                returning = trial / "return.log"
                cmd = clients[pilot][0][:-1] + ["return"]
                peers = [witness, (stack.enter_context(running(cmd, returning)), returning, owner[2])]
            if args.rounds:
                # Saved maps contain an explicit pvp=false which overrides a
                # preset. A server rule wins even on the sandbox preset.
                for step, line in enumerate(("rules add pvp true\nhost world-teams sandbox",
                                             "rules remove pvp\nhost maze survival")):
                    for client, output, build in peers:
                        wait_ready(client, output, f"ROUND_READY {step} {build}")
                    server.stdin.write(("pause on\n"+line+"\n").encode())
                    server.stdin.flush()
                    for client, output, _ in peers:
                        wait_ready(client, output, f"ROUND_WAITING {step+1} ")
                    server.stdin.write(b"pause off\n")
                    server.stdin.flush()
            if args.dock:
                for client, output, _ in peers:
                    wait_ready(client, output, "AIR_READY")
                server.stdin.write(b"rules add unitPayloadUpdate true\n")
                server.stdin.flush()
            if args.editor:
                for client, output, _ in peers:
                    wait_ready(client, output, "EDITOR_FROZEN")
                server.stdin.write(b"rules add editor false\n")
                server.stdin.flush()
            if args.environment:
                for client, output, _ in peers:
                    wait_ready(client, output, "FALL_INITIAL")
                server.stdin.write(b"pause off\n")
                server.stdin.flush()
                for stage, env in (("ENV_INITIAL", 0), ("ENV_WAITING", 1)):
                    for client, output, _ in peers:
                        wait_ready(client, output, stage)
                    server.stdin.write(f"rules add env {env}\n".encode())
                    server.stdin.flush()
            evidence = set()
            for client, log, build in peers:
                if client.wait(timeout=65):
                    raise RuntimeError(f"client {build} failed")
                text = log.read_text()
                if args.environment:
                    m = re.search(rf"SMOKE_OK environment client={re.escape(build)} old=(\[-?\d+, -?\d+\]) "
                                  r"new=(\[-?\d+, -?\d+\]) waiting=(\d+) ticks=(\d+) blocks=(\d+) "
                                  r"landings=3005205,3005207 descent=(\d+),(\d+) steered=(\d+) repelled=(\d+) drowned=3005208 samples=(\d+) "
                                  r"contact=3005198,3005199 separated=(\d+)", text)
                    if (not m or m[1] == m[2] or int(m[3]) < 10 or int(m[4]) <= 360 or not int(m[5])
                            or min(int(m[6]), int(m[7]), int(m[8]), int(m[9]), int(m[10]), int(m[11])) < 2):
                        raise RuntimeError(f"incomplete environment trace for {build}")
                    evidence.add((m[1], m[2]))
                    print(text.strip(), flush=True)
                    continue
                if args.core_loss:
                    m = re.search(rf"SMOKE_OK core-restored client={re.escape(build)} owner={pilot} "
                                  r"old=(-?\d+) new=(-?\d+) waiting=(\d+) spawn=1 "
                                  r"reclaimed=(\d+) released=(\d+) ticks=(\d+) blocks=(\d+) hp=171\.25 captured=2 rosters=(\d+)", text)
                    if (not m or m[1] == m[2] or int(m[3]) < 8 or int(m[4]) <= 10
                            or int(m[5]) < 8 or int(m[6]) <= 360 or not int(m[7]) or int(m[8]) < 35):
                        raise RuntimeError(f"missing core-loss trace for {build}")
                    evidence.add((m[1], m[2]))
                    print(text.strip(), flush=True)
                    continue
                if args.rounds:
                    m = re.search(rf"SMOKE_OK rounds client={re.escape(build)} pvp=(1|5) survival=1 resets=2 waiting=2", text)
                    queues = re.findall(r"ROUND_PLANS (\d+) (\d+)", text)
                    if (not m or text.count("SMOKE_OK load-world ") != 3
                            or (log.stem == pilot and text.count("phase=round-stream-") != 2)
                            or queues != [("0", "1301"), ("1", "1301"), ("2", "0")]):
                        raise RuntimeError(f"missing round trace for {build}")
                    evidence.add(int(m[1]))
                    print(text.strip(), flush=True)
                    continue
                if args.editor:
                    m = re.search(rf"SMOKE_OK editor client={re.escape(build)} pilot=(-?\d+) "
                                  r"team=5 forwards=(\d+) ticks=(\d+) blocks=(\d+) spawns=0 "
                                  r"frozen=(\d+) copper=(\d+) resumed=(\d+) late=0 belt=(-?\d+) edits=2 held=(\d+)", text)
                    if (not m or int(m[2]) != int(log.stem != pilot) or int(m[3]) <= 360 or int(m[4]) < 2
                            or not int(m[5]) or not int(m[6]) or int(m[7]) <= 360
                            or int(m[8]) != (-1 if log.stem == pilot else 3) or int(m[9]) <= 360):
                        raise RuntimeError(f"incomplete editor trace for {build}")
                    evidence.add(m[1])
                    print(text.strip(), flush=True)
                    continue
                if args.dock or args.select:
                    action, ship, spawns = ("dock", "incite", 0) if args.dock else ("select", "alpha", 1)
                    m = re.search(rf"SMOKE_OK {action} client={re.escape(build)} owner={pilot} "
                                  rf"old=(-?\d+) new=(-?\d+) {ship} ticks=(\d+) blocks=(\d+) spawns={spawns}", text)
                    if not m or m[1] == m[2] or int(m[3]) <= 360 or int(m[4]) == 0:
                        raise RuntimeError(f"incomplete {action} trace for {build}")
                    product = None
                    if args.dock:
                        paused = re.search(r"disabledLancer=3165\.0 after=(\d+) syncs=(\d+)", text)
                        if not paused or int(paused[1]) <= 360 or int(paused[2]) == 0:
                            raise RuntimeError(f"missing disabled Lancer on {build}")
                        payload = re.search(r"belt=2 stack=4 ammo=(\d+) active=(\d+) snapshots=(\d+)", text)
                        if not payload or int(payload[1]) >= 20 or int(payload[2]) <= 360 or not int(payload[3]):
                            raise RuntimeError(f"missing pilot gun or transport on {build}")
                        if "AIR_READY" not in text or "copper=6" not in text:
                            raise RuntimeError(f"missing airborne refund on {build}")
                        release = re.search(r"passenger=3005740 visible=(\d+)", text)
                        if not release or int(release[1]) <= 360:
                            raise RuntimeError(f"missing live passenger on {build}")
                        if "lineGraphite=3 producers=4/6/3" not in text:
                            raise RuntimeError(f"missing conveyor production on {build}")
                        if "separator=4" not in text:
                            raise RuntimeError(f"missing separator outputs on {build}")
                        if "mobileRepair=true mobileDamage=true" not in text:
                            raise RuntimeError(f"missing airborne defense on {build}")
                        result = re.search(r"factory=(\d+) outputs=1", text)
                        if not result:
                            raise RuntimeError(f"missing airborne product on {build}")
                        product = int(result[1])
                        match = re.search(r"plasma=(\d+) hp=121\.25", text)
                        if not match or int(match[1]) < 10:
                            raise RuntimeError(f"incomplete Oxynoe trace for {build}")
                        match = re.search(r"miningFire=(\d+) rain=(\d+) flames=(\d+) hits=(\d+)", text)
                        if not match or min(map(int, match.groups())) < 10:
                            raise RuntimeError(f"incomplete mining or weather trace for {build}")
                    evidence.add((m[1], m[2], product))
                    print(text.strip(), flush=True)
                    continue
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
            if args.editor:
                returning = trial / "terrain-return.log"
                cmd, _, build = clients[pilot]
                again = stack.enter_context(running(cmd[:-1] + ["terrain-return"], returning))
                if again.wait(timeout=40) or f"SMOKE_OK terrain-return client={build} layers=2" not in returning.read_text():
                    raise RuntimeError(f"terrain missing on rejoin for {build}")
                print(returning.read_text().strip(), flush=True)
            if args.rounds and evidence != {1, 5}:
                raise RuntimeError(f"PvP allocation {evidence}")
            if len(evidence) != (2 if args.rounds else 1) or server.poll() is not None:
                raise RuntimeError("server exited or clients disagreed about the replacement")
    except Exception:
        for path in trial.glob("*.log"):
            print(path, path.read_text()[-4200:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
