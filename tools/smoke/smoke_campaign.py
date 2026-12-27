#!/usr/bin/env python3
"""Observe campaign RPCs, consecutive sectors and a real process restart."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
from zipfile import ZipFile

from client_smoke import prepare_clients, running, wait_ready


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6637)
    parser.add_argument("--simulation-version", choices=["160.9", "160.5"], default="160.9")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("campaign", args.port)
    profile = "target" if args.simulation_version == "160.9" else "previous"
    # Use the pinned assets in this throwaway trial only. Neither a server
    # installation nor an exported fixture depends on redistributing maps.
    with ZipFile(clients[profile][0][2].split(os.pathsep)[0]) as jar:
        for name in ["serpulo/groundZero", "serpulo/frozenForest", "erekir/onset"]:
            path = Path("maps", name + ".msav")
            (trial / path).parent.mkdir(exist_ok=True, parents=True)
            (trial / path).write_bytes(jar.read(path.as_posix()))
    save = trial / "checkpoints/world.json"
    cmd = [binary, "--no-tui", "--port", str(args.port), "--save-file", save,
           "--simulation-version", args.simulation_version]

    for phase in ["start", "restart"]:
        log = trial / f"server-{phase}.log"
        with ExitStack() as stack:
            host = stack.enter_context(running(cmd, log, console=True))

            def send(command, marker):
                host.stdin.write((command + "\n").encode())
                host.stdin.flush()
                wait_ready(host, log, marker)

            wait_ready(host, log, "Headless Console Ready")
            send("pause on", "Console paused the game")
            if phase == "start":
                send("campaign play frozenForest", "sector frozenForest is locked")
                send("campaign play groundZero", "campaign playing serpulo-170")
            else:
                send("campaign status", "campaign active=erekir-10")
            peers = []
            for key, (client, _, build) in clients.items():
                output = trial / f"{key}-{phase}.log"
                process = stack.enter_context(running(client + ["campaign-" + key, phase], output))
                peers.append((process, output, build))

            def watch(marker):
                for process, output, build in peers:
                    wait_ready(process, output, f"{marker} {build}")

            watch("CAMPAIGN_READY 0")
            if phase == "start":
                send("fillitems", "Core filled.")
                for tech in ["conveyor", "junction", "router"]:
                    send(f"campaign research {tech}", f"campaign research {tech} finished=true")
                # Shorten the victory condition, without calling capture directly.
                send("rules add winWave 1", "Updated global rule 'winWave'")
                watch("CAMPAIGN_CAPTURE")
                send("rules remove winWave\ncampaign play frozenForest", "campaign playing serpulo-64 clients=2")
                watch("CAMPAIGN_READY 1")
                send("campaign play onset", "campaign playing erekir-10 clients=2")
            else:
                send("campaign play groundZero", "campaign playing serpulo-170 clients=2")
            for process, output, build in peers:
                if process.wait(timeout=25) or f"SMOKE_OK campaign client={build}" not in output.read_text():
                    raise RuntimeError(output.read_text()[-1600:])
                print(output.read_text().strip().splitlines()[-1])
            send("exit", "Shutdown complete")
            if host.wait(timeout=10):
                raise RuntimeError(log.read_text()[-1600:])
        saved = json.loads(save.read_text())
        progress = saved["campaign"]
        if (progress["active"] != ("erekir-10" if phase == "start" else "serpulo-170")
                or progress["bases"]["serpulo-170"]["captures"] != 1
                or len(progress["bases"]) != 3
                or not {"conveyor", "junction", "router", "frozenForest"} <= set(progress["unlocked"])):
            raise AssertionError(f"incorrect campaign checkpoint {phase}")


if __name__ == "__main__":
    main()
