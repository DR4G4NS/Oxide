#!/usr/bin/env python3
"""Two official clients vie for one logic-controlled Dagger over independent links."""
import argparse
import re
import sys
from contextlib import ExitStack

from client_smoke import ROOT, prepare_clients, running, simulation_profile, wait_ready, write_dagger_world


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6613)
    parser.add_argument("--simulation-version")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("contest", args.port)
    save = trial / "world.json"
    write_dagger_world(save)
    command = [binary, "--port", str(args.port), "--no-tui", "--save-file", save]
    if args.simulation_version:
        command += ["--simulation-version", args.simulation_version]
    try:
        server_log = trial / "server.log"
        with running(command, server_log, console=True) as server, ExitStack() as stack:
            wait_ready(server, server_log, "Headless Console Ready")
            players = []
            leaver = simulation_profile(clients, args.simulation_version)
            link = ROOT / "tools/smoke/smoke_link.py"
            for side, (java, log, build) in clients.items():
                cmd = [sys.executable, link, str(args.port), *java, "contest-" + side, trial, leaver]
                departure = "controlling" if side == leaver else "reclaimed"
                players.append((stack.enter_context(running(cmd, log)), log, build, departure))
            pilots = set()
            for proc, log, build, departure in players:
                if proc.wait(timeout=75):
                    raise RuntimeError(f"client {build} failed")
                text = log.read_text()
                result = re.search(
                    rf"SMOKE_OK contest client={re.escape(build)} pilots=([tp]{{4}}) "
                    rf"turns=4 retainedLead=3 logicReturns=4 frames=(\d+) departure={departure}", text
                )
                if not result or len(set(result[1])) != 2 or int(result[2]) < 48:
                    raise RuntimeError(f"incomplete handoff trace for {build}")
                pilots.add(result[1])
                print(text.strip(), flush=True)
            if len(pilots) != 1:
                raise RuntimeError("the clients disagreed on who controlled the unit")
            if server.poll() is not None:
                raise RuntimeError("Oxide stopped during the handoff")
    except Exception:
        for path in trial.glob("*.log"):
            print(path, path.read_text()[-4500:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
