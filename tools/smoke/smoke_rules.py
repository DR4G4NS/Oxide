#!/usr/bin/env python3
"""Match Map.applyRules to real world joins and every live SetRules RPC."""
import argparse
import json
import sys
from contextlib import ExitStack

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
            print(text.strip(), flush=True)


def operator_changes():
    def state(mode="survival"):
        return mode + ":" + json.dumps(overrides, separators=(",", ":"))

    overrides = {}
    for key, value in (
        ("buildSpeedMultiplier", 2.5), ("unitMineSpeedMultiplier", 1.25),
        ("winWave", 55), ("waveSpacing", 5400), ("initialWaveSpacing", 7500),
        ("possessionAllowed", False), ("logicUnitBuild", True),
        ("loadout", [{"item": "lead", "amount": 44}]),
        ("teams", {"1": {"buildSpeedMultiplier": 1.5, "infiniteResources": True}}),
        ("bannedUnits", ["dagger"]), ("bannedBlocks", ["copper-wall"]),
    ):
        overrides[key] = value
        yield f"rules add {key} {json.dumps(value)}", state()
    # The original Oxide two-argument syntax remains available.
    overrides["winWave"] = 60
    yield "rules winWave 60", state()
    # ServerControl removes the saved override but keeps the current value
    # until a new ruleset is created.
    yield "rules remove winWave", state()
    del overrides["winWave"]
    yield "mode sandbox", state("sandbox")
    yield "mode survival", state()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6604)
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("rules", args.port)
    try:
        for mode in ("survival", "sandbox", "attack", "pvp", "editor"):
            run_dir = trial / mode
            run_dir.mkdir()
            log = run_dir / "server.log"
            command = [binary, "--port", str(args.port), "--no-tui", "--mode", mode,
                       "--save-file", run_dir / "world.json"]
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
                if server.poll() is not None:
                    raise RuntimeError(f"lost {mode} server")
            if actions:
                # A different world save in the same server directory must
                # get the persisted global rules independently of checkpoints.
                restart = run_dir / "restart"
                restart.mkdir()
                log = run_dir / "restart.log"
                command[-1] = run_dir / "fresh-world.json"
                with running(command, log, console=True) as server:
                    wait_ready(server, log, "Headless Console Ready")
                    check_clients(server, clients, restart, actions[-1][1], [])
    except Exception:
        for path in run_dir.rglob("*.log"):
            print(path, path.read_text()[-4100:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
