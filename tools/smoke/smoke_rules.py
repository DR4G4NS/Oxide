#!/usr/bin/env python3
"""Match Map.applyRules to real world joins and every live SetRules RPC."""
import argparse
import json
import os
import random
import re
import sys
import time
from contextlib import ExitStack
from zipfile import ZipFile

from client_smoke import prepare_clients, running, wait_ready


def check_clients(server, clients, run_dir, start, actions):
    stages = [start] + [state for _, state in actions]
    with ExitStack() as stack:
        active = []
        for section, (command, _, build) in clients.items():
            role = "rules-previous" if section == "previous" else "rules-current"
            log = run_dir / f"{section}.log"
            process = stack.enter_context(running([*command, role, *stages], log))
            wait_ready(process, log, f"RULES_READY {build}")
            active.append((process, log, build))
        for index, (command, state) in enumerate(actions, 1):
            server.stdin.write((command + "\n").encode())
            server.stdin.flush()
            for process, log, _ in active:
                wait_ready(process, log, f"RULES_MATCH {index} {state} ")
        for process, log, build in active:
            if process.wait(timeout=15) != 0:
                raise RuntimeError(f"client {build} failed")
            text = log.read_text()
            if (f"SMOKE_OK discovery client={build} " not in text
                    or f"SMOKE_OK rules client={build} states={len(stages)}" not in text
                    or f"SMOKE_OK load-world client={build} " not in text):
                raise RuntimeError(f"incomplete rules trace for {build}")
            if actions:
                peak = re.search(r"maxWire=(\d+) maxPayload=(\d+)", text)
                if not peak or not (16_384 < int(peak[1]) <= 25_000 and 25_000 < int(peak[2]) <= 32_767):
                    raise RuntimeError(f"missing large wire and decoded rules for {build}")
            # The final state includes a complete team table and a large tag.
            # Keep the full trace in the trial directory for diagnostics.
            for line in text.strip().splitlines():
                print(line if len(line) <= 300 else line[:64] + " ... " + line[-32:], flush=True)


def check_operator_commands(binary, trial, clients, port):
    folder = trial / "operator"
    folder.mkdir()
    log = folder / "server.log"
    command = [binary, "--port", str(port), "--no-tui", "--mode", "survival",
               "--save-file", folder / "world.json"]
    with running(command, log, console=True) as server, ExitStack() as stack:
        def send(lines):
            server.stdin.write((lines + "\n").encode())
            server.stdin.flush()

        wait_ready(server, log, "Headless Console Ready")
        send("pause on")
        wait_ready(server, log, "Console paused the game")
        def reconnect(role, expected):
            attempts = []
            for section, (java, _, build) in clients.items():
                output = folder / f"{role}-{section}.log"
                cmd = [*java, role + "-" + section]
                if role == "return":
                    cmd.extend([folder / build, folder / "live", str(len(attempts))])
                process = stack.enter_context(running(cmd, output))
                attempts.append((process, output, build))
            if role == "return":
                # ArcNet enforces the hard socket cap before ConnectPacket. Lower
                # the cap between these stages to exercise NetServer's separate
                # player-count check with an authenticated administrator.
                for process, output, build in attempts:
                    wait_ready(process, output, f"REGISTERED {build}")
                send("playerlimit 1")
                wait_ready(server, log, "Player limit is now 1.")
                # Each JVM discovers once on startup, twice during admission
                # and once after confirmation. Both share a five-replies-per-
                # second address quota. Start each admission in a fresh window.
                for process, output, build in attempts:
                    time.sleep(1.05)
                    (folder / build).touch()
                    wait_ready(process, output, f"REJOINED {build} admin=true")
                (folder / "live").touch()
                send("playerlimit 2")
                wait_ready(server, log, "Player limit is now 2.")
            for process, output, build in attempts:
                if role == "return":
                    wait_ready(process, output, f"SMOKE_OK roster client={build} phase=confirmed players=2")
                if process.wait(timeout=25) or expected.format(build=build) not in output.read_text():
                    raise RuntimeError(f"missing {role} result for {build}")
                print(output.read_text().strip(), flush=True)

        send("config name Óxido Ω\nconfig desc prueba de red")
        wait_ready(server, log, "desc set to prueba de red.")
        active = []
        for section, (java, _, build) in clients.items():
            client_log = folder / f"{section}.log"
            process = stack.enter_context(running([*java, "operator-" + section], client_log))
            wait_ready(process, client_log, f"OPERATOR_READY {build}")
            active.append((process, client_log, build))
        for index, verb, expected in [(0, None, "false"), (1, "add", "true"), (2, "remove", "false")]:
            if verb:
                send("\n".join(f"admin {verb} oxide-{build}" for _, _, build in active))
            for process, client_log, build in active:
                wait_ready(process, client_log, f"ROLE_MATCH {index} admin={expected}")
                if index == 1:
                    wait_ready(process, client_log, f"OPERATOR_TRACE {build}")
                    wait_ready(process, client_log, f"OPERATOR_SKIP {build}")
        send("fillitems derelict\nrunwve\nyes\nyes")
        for process, client_log, build in active:
            wait_ready(process, client_log, f"OPERATOR_WAVE {build}")
        send("fillitems")
        for process, client_log, build in active:
            wait_ready(process, client_log, f"SMOKE_OK operator client={build}")
        send("\n".join(f"kick oxide-{build}" for _, _, build in active))
        for process, client_log, build in active:
            if process.wait(timeout=15) != 0 or f"SMOKE_OK expelled client={build}" not in client_log.read_text():
                raise RuntimeError(f"incomplete command trace for {build}")
            print(client_log.read_text().strip(), flush=True)
        reconnect("recent", "SMOKE_OK rejected client={build} reason=recentKick")
        for uuid in ["CAcGBQQDAgE=", "AQIDBAUGBwg="]:
            send(f"info {uuid}\npardon {uuid}")
            wait_ready(server, log, f"Pardoned player: {uuid}")
        if log.read_text().count("Times kicked: 1") != 2:
            raise RuntimeError("wrong admin kick history")
        # Reconnect both clients with saved grants and an enabled allowlist.
        # A player limit of one also checks the admin exemption.
        for uuid in ["CAcGBQQDAgE=", "AQIDBAUGBwg="]:
            send(f"whitelist add {uuid}\nadmin add {uuid}")
        send("whitelist on")
        wait_ready(server, log, "Whitelist enabled.")
        send("config whitelist false")
        wait_ready(server, log, "whitelist set to false.")
        send("config whitelist true")
        wait_ready(server, log, "whitelist set to true.")
        reconnect("foreign", "SMOKE_OK rejected client={build} reason=whitelist")
        send("config desc off")
        wait_ready(server, log, "desc set to off.")
        except_supported = r"^OXIDE-(?!160\.(5|9)$).+"
        send(f"name-ban add {except_supported}")
        wait_ready(server, log, f"Banned names by regex: {except_supported}")
        reconnect("return", "ok reconnect=true")
        send(f"name-ban remove {except_supported}")
        wait_ready(server, log, f"Removed name ban: {except_supported}")
        name_pattern = r"^\QOXIDE-160.\E(?=[59]$)\d$"
        send(f"name-ban add {name_pattern}")
        wait_ready(server, log, f"Banned names by regex: {name_pattern}")
        reconnect("banned", "SMOKE_OK rejected client={build} reason=banned")
        send(f"name-ban remove {name_pattern}")
        wait_ready(server, log, f"Removed name ban: {name_pattern}")
        # A capture in an assertion is visible to both consuming references.
        repeat = r"^(?=(?<client>oxide-160\.[59]):)\k<client>:\k<client>$"
        send(f"name-ban add {repeat}")
        wait_ready(server, log, f"Banned names by regex: {repeat}")
        reconnect("banned-repeat", "SMOKE_OK rejected client={build} reason=banned")
        send(f"name-ban remove {repeat}")
        wait_ready(server, log, f"Removed name ban: {repeat}")
        send("subnet-ban add 127.0.0.")
        wait_ready(server, log, "Banned subnet 127.0.0.")
        reconnect("banned-subnet", "SMOKE_OK rejected client={build} reason=banned")
        send("subnet-ban remove 127.0.0.")
        wait_ready(server, log, "Unbanned subnet 127.0.0.")
        send("ban ip 127.0.0.1")
        wait_ready(server, log, "Banned IP: 127.0.0.1")
        reconnect("banned-ip", "SMOKE_OK rejected client={build} reason=banned")
        send("unban 127.0.0.1")
        wait_ready(server, log, "Unbanned player: 127.0.0.1")


def operator_changes():
    def state(mode="survival"):
        return mode + ":" + json.dumps(overrides, separators=(",", ":"))

    overrides = {}
    for key, value in (
        ("buildSpeedMultiplier", 2.5), ("unitMineSpeedMultiplier", 1.25),
        ("winWave", 55), ("waveSpacing", 5400), ("initialWaveSpacing", 7500),
        ("possessionAllowed", False), ("logicUnitBuild", True),
        ("loadout", [{"item": "lead", "amount": 44}]),
        ("teams", {"0": {"checkPlacement": False}, "1": {"buildSpeedMultiplier": 1.5,
                   "infiniteResources": True}, "255": {"protectCores": False}}),
        ("teams", {"0": {}, "1": {"unitCostMultiplier": 0.75}}),
        ("teams", {}),
        ("teams", {"1": {"buildSpeedMultiplier": 1.5, "infiniteResources": True}}),
        ("bannedUnits", ["dagger"]), ("bannedBlocks", ["copper-wall"]),
        ("spawns", []),
        ("spawns", [{"type": "mega", "amount": 2, "scaling": 1.25, "team": 3,
                     "payloads": ["dagger", "flare"], "effect": "overdrive",
                     "items": {"item": "pyratite", "amount": 5}},
                    {"type": "fortress", "begin": 6, "spacing": 3, "max": 7,
                     "shields": 10, "shieldScaling": 4, "spawn": 655398}]),
        ("objectiveFlags", {"values": ["active"]}),
        ("objectives", [{"class": "Flag", "parents": [], "flag": "depart"},
                        {"class": "Timer", "parents": [0], "duration": 1800,
                         "flagsAdded": ["arrived"]}]),
        ("limitX", 2), ("limitY", 3), ("limitWidth", 160), ("limitHeight", 160),
        ("disableOutsideArea", False), ("limitMapArea", True),
        ("limitMapArea", False), ("disableOutsideArea", True),
        ("pvpAutoPause", False), ("allowLogicData", True),
        ("modeName", "Expedición Ω"), ("mission", "Mantén  el sector"),
        ("alwaysPlayMusic", True), ("ambientMusic", ["game1", "game2"]),
        ("darkMusic", ["boss1"]), ("disableMusic", True),
        ("backgroundOffsetX", -0.25), ("backgroundOffsetY", 0.5),
        ("backgroundScl", 2.5), ("backgroundSpeed", 15000),
        ("backgroundTexture", "metal-floor"), ("customBackgroundCallback", "sky"),
        ("cloudColor", "11335566"), ("staticColor", "44330022"),
        ("dynamicColor", {"r": 0.5, "g": 0.75, "b": 0.125, "a": 1}),
        ("hideSpawns", False), ("showOtherTeamPings", True),
        ("schematicsAllowed", False), ("planet", "erekir"),
        ("planetBackground", {"planet": "serpulo", "camUp": {"y": 1}, "zoom": 0.5}),
        ("tags", {"region": "Archipiélago", "variant": "v1"}),
        ("researched", {"values": ["dagger", "duo"]}), ("sector", "erekir-91"),
    ):
        overrides[key] = value
        yield f"rules add {key} {json.dumps(value)}", state()
    # Patch just one field, then switch back to full table replacement.
    overrides["teams"]["1"]["unitCostMultiplier"] = 1.25
    yield "rules teams {1:{unitCostMultiplier:1.25}}", state()
    overrides["teams"] = {"1": {"unitCostMultiplier": 1.5}, "128": {"checkPlacement": False}}
    yield "rules add teams {1:{unitCostMultiplier:1.5},128:{checkPlacement:false}}", state()
    # The original Oxide two-argument syntax remains available.
    overrides["winWave"] = 60
    yield "rules winWave 60", state()
    # ServerControl removes the saved override but keeps the current value
    # until a new ruleset is created.
    yield "rules remove winWave", state()
    # Clear the sector before joining a regular match again.
    yield "rules remove sector", state()
    del overrides["winWave"], overrides["sector"]
    yield "mode sandbox", state("sandbox")
    yield "mode survival", state()
    # A checkpoint must retain the mission while a fresh game must forget it.
    yield "rules remove mission", state()
    # This stage exercises the client read buffer with a poorly compressible
    # value. The next stage restores the original tags before adding teams.
    original = overrides["tags"]
    value = "".join(random.Random(1609).choices("0123456789abcdef", k=19000))
    for tags in ({"sample": value}, original):
        overrides["tags"] = tags
        yield "rules add tags " + json.dumps(tags), state()
    # The full table must fit in the join stream as well as SetRules.
    overrides["teams"] = {
        str(team): {"rtsMinSquad": team + 8, "unitCostMultiplier": .75, "cheat": team == 255}
        for team in range(256)
    }
    yield "rules add teams " + json.dumps(overrides["teams"]), state()
    overrides["teams"]["1"]["buildSpeedMultiplier"] = 1.25
    overrides["teams"]["0"]["checkPlacement"] = False
    yield "rules teams {1:{buildSpeedMultiplier:1.25},0:{checkPlacement:false}}", state()
    # Supplementary code points take four bytes in SetRules and six in
    # the modified UTF-8 string used during world loads.
    overrides["tags"]["orbit"] = "🪐" * 3000
    yield "rules add tags " + json.dumps(overrides["tags"], ensure_ascii=False), state()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6604)
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("rules", args.port)
    try:
        check_operator_commands(binary, trial, clients, args.port)
        # The live mode cycle includes PvP and attack. With one core team
        # either mode can correctly end the round before the next SetRules.
        arena = trial / "glacier.msav"
        with ZipFile(clients["target"][0][2].split(os.pathsep)[0]) as jar:
            arena.write_bytes(jar.read("maps/default/glacier.msav"))
        for mode in ("survival", "sandbox", "attack", "pvp", "editor"):
            run_dir = trial / mode
            run_dir.mkdir()
            log = run_dir / "server.log"
            command = [binary, "--port", str(args.port), "--no-tui", "--mode", mode,
                       "--save-file", run_dir / "world.json"]
            if mode in ("survival", "attack", "pvp"):
                command[1:1] = ["--map-file", arena]
            actions = []
            if mode == "survival":
                actions = [("mode " + name, name) for name in
                           ("sandbox", "pvp", "attack", "editor", "survival")]
                actions.extend(operator_changes())
            with running(command, log, console=True) as server:
                wait_ready(server, log, "Headless Console Ready")
                check_clients(server, clients, run_dir, mode, actions)
                if actions:
                    rejoin = run_dir / "rejoin"
                    rejoin.mkdir()
                    check_clients(server, clients, rejoin, actions[-1][1], [])
                    server.stdin.write(b"save rules\n")
                    server.stdin.flush()
                    wait_ready(server, log, "Saved runtime world to")
                if server.poll() is not None:
                    raise RuntimeError(f"lost {mode} server")
            if actions:
                restore = run_dir / "restore"
                restore.mkdir()
                command[-1] = run_dir / "world-rules.json"
                if not command[-1].is_file():
                    raise RuntimeError("missing rules checkpoint")
                rules = json.loads(command[-1].read_text())["rules_json"]
                size = len(rules.encode("utf-8")) + 4
                if not 25_000 < size <= 32_767:
                    raise RuntimeError(f"expected a large compressible rules payload, got {size}")
                print(f"SMOKE_OK large rules payload={size}", flush=True)
                with running(command, run_dir / "restore.log", console=True) as server:
                    wait_ready(server, run_dir / "restore.log", "Headless Console Ready")
                    check_clients(server, clients, restore, actions[-1][1], [])
                # A different world save in the same server directory must
                # get the persisted global rules independently of checkpoints.
                restart = run_dir / "restart"
                restart.mkdir()
                log = run_dir / "restart.log"
                command[-1] = run_dir / "fresh-world.json"
                with running(command, log, console=True) as server:
                    wait_ready(server, log, "Headless Console Ready")
                    _, raw = actions[-1][1].split(":", 1)
                    persisted = json.loads(raw)
                    del persisted["mission"]
                    start = mode + ":" + json.dumps(persisted, separators=(",", ":"))
                    check_clients(server, clients, restart, start, [])
    except Exception:
        for path in trial.rglob("*.log"):
            print(path, path.read_text()[-4100:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
