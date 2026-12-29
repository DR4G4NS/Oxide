#!/usr/bin/env python3
"""Read one large hidden army from both client builds while the world is paused."""
import argparse
from contextlib import ExitStack
import json

from client_smoke import ROOT, prepare_clients, running, wait_ready


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", type=int, nargs="?", default=6636)
    parser.add_argument("--simulation-version")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("fog", args.port)
    log = trial / "server.log"
    save = trial / "world.json"
    seeds = ROOT / "tools/smoke"
    world = json.loads((seeds / "smoke-sandbox-build-world-1597.json").read_text())
    sample = json.loads((seeds / "smoke-unit-payload-world-1597.json").read_text())["enemies"][0]
    world.update(version=15, core_health=6000., wave_time=10000.,
                 rules_json=json.dumps(dict(fog=True, staticFog=True, waves=True,
                                            canGameOver=False, unitCap=10000)))
    # Simulate previous visitors reusing the same socket across logins.
    # None may acquire a live avatar when the two clients arrive.
    history = {f"visitor-{i:05}": i for i in range(1025)}
    world["players"] = [
        dict(uuid=key, player_id=1111111, unit_id=2111111, flag=value, team=1,
             x=320., y=800., health=220., shield=0., core_kind=37)
        for key, value in history.items()
    ]
    count = 6220
    world["enemies"] = [
        dict(sample, team=2, id=200000 - i * 7, x=1800. + (i % 70) * 8, y=1200. + (i // 70) * 8)
        for i in range(count)
    ]
    save.write_text(json.dumps(world))
    command = [binary, "--port", str(args.port), "--no-tui", "--start-paused",
               "--mode", "survival", "--save-file", save]
    if args.simulation_version:
        command += ["--simulation-version", args.simulation_version]
    try:
        with running(command, log, console=True) as server, ExitStack() as stack:
            wait_ready(server, log, "Headless Console Ready")
            readers = []
            for section, (java, output, build) in clients.items():
                cmd = [*java, "fog-" + section, str(count)]
                readers.append((stack.enter_context(running(cmd, output)), output, build))
            for process, output, build in readers:
                expected = f"SMOKE_OK fog client={build} hidden={count} packets=3"
                if process.wait(timeout=40) or expected not in output.read_text():
                    raise RuntimeError(f"missing fog records for {build}")
                print(output.read_text().strip(), flush=True)
            server.stdin.write(b"exit\n")
            server.stdin.flush()
            if server.wait(timeout=30) or "Shutdown complete" not in log.read_text():
                raise RuntimeError("failed to save the hidden army")
            restored = json.loads(save.read_text())
            if [unit["id"] for unit in restored["enemies"]] != [200000 - i * 7 for i in range(count)]:
                raise RuntimeError("unit order changed during shutdown")
            flags = {p["uuid"]: p["flag"] for p in restored["players"] if p["uuid"] in history}
            if flags != history or len(restored["players"]) != len(history) + len(clients):
                raise RuntimeError("disconnected or live profiles lost during shutdown")
            print(f"SMOKE_OK fog checkpoint units={count} visitors={len(flags)} version={restored['version']}")
    except Exception:
        for path in trial.glob("*.log"):
            print(path, path.read_text()[-1700:])
        raise


if __name__ == "__main__":
    main()
