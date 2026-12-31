#!/usr/bin/env python3
"""Observe campaign RPCs, consecutive sectors and a real process restart."""
import argparse
from contextlib import ExitStack
import json
import os

from client_smoke import prepare_clients, running, wait_ready


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6637)
    parser.add_argument("--simulation-version", choices=["160.9", "160.5"], default="160.9")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("campaign", args.port)
    profile = "target" if args.simulation_version == "160.9" else "previous"
    archive = clients[profile][0][2].split(os.pathsep)[0]
    save = trial / "checkpoints/world.json"
    cmd = [binary, "--no-tui", "--port", str(args.port), "--save-file", save,
           "--simulation-version", args.simulation_version, "--campaign-jar", archive]

    for phase in ["start", "restart"]:
        log = trial / f"server-{phase}.log"
        with ExitStack() as stack:
            host = stack.enter_context(running(cmd, log, console=True))

            def send(command, marker, *, timeout=25):
                host.stdin.write((command + "\n").encode())
                host.stdin.flush()
                wait_ready(host, log, marker, timeout=timeout)

            wait_ready(host, log, "Headless Console Ready")
            send("pause on", "Console paused the game")
            if phase == "start":
                send("campaign play frozenForest", "sector frozenForest is locked")
                # Generate once before the first client joins. On restart
                # both clients must receive the archived terrain and ruins.
                send("campaign play serpulo-12", "campaign playing serpulo-12", timeout=90)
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
                send("campaign rules difficulty hard", "campaign rules serpulo difficulty=hard")
                watch("CAMPAIGN_DIFFICULTY")
                send("fillitems", "Core filled.")
                for tech in ["conveyor", "junction", "router"]:
                    send(f"campaign research {tech}", f"campaign research {tech} finished=true")
                # Shorten the victory condition, without calling capture directly.
                send("rules add winWave 1", "Updated global rule 'winWave'")
                watch("CAMPAIGN_CAPTURE")
                send("rules remove winWave\ncampaign launch frozenForest copper=126 lead=45", "campaign launched serpulo-64 clients=2")
                watch("CAMPAIGN_READY 1")
                send("pause off", "Game unpaused.")
                watch("CAMPAIGN_CLOCK")
                # Discover both effects on the incoming wave. Neither has
                # a tech node, so they must disappear from join research.
                send("runwave", "Spawned wave")
                watch("CAMPAIGN_STATUS")
                send("pause on\ncampaign status", "campaign active=serpulo-64")
                send("campaign export groundZero", "campaign export serpulo-64 -> serpulo-170")
                send("campaign pads legacy", "campaign pads legacy")
                send("campaign rules hideSpawns true", "campaign rules serpulo hideSpawns=true")
                watch("CAMPAIGN_HIDDEN")
                send("campaign play onset", "campaign playing erekir-10 clients=2")
            else:
                send("campaign play serpulo-12", "campaign playing serpulo-12 clients=2")
                watch("CAMPAIGN_READY 1")
                send("campaign play groundZero", "campaign playing serpulo-170 clients=2")
            for process, output, build in peers:
                if process.wait(timeout=25) or f"SMOKE_OK campaign client={build}" not in output.read_text():
                    raise RuntimeError(output.read_text()[-1600:])
                print(output.read_text().strip().splitlines()[-1])
            if phase == "restart":
                send("campaign status", "destination=serpulo-170")
                send("gameover\ncampaign status", "serpulo-170 core=false captured=false captures=1 losses=1")
            send("exit", "Shutdown complete")
            if host.wait(timeout=10):
                raise RuntimeError(log.read_text()[-1600:])
        saved = json.loads(save.read_text())
        progress = saved["campaign"]
        if (progress["active"] != ("erekir-10" if phase == "start" else "serpulo-170")
                or progress["seconds"] <= 0 or not 0 <= progress["fraction"] < 1
                or progress["statistics"]["serpulo"]["sectors_captured"] != 1
                or progress["statistics"]["serpulo"]["sectors_lost"] != int(phase == "restart")
                or progress["bases"]["serpulo-170"]["captures"] != 1
                or progress["bases"]["serpulo-170"]["losses"] != int(phase == "restart")
                or progress["bases"]["serpulo-64"]["launched_from"] != "serpulo-170"
                or progress["bases"]["serpulo-64"]["attempts"] != 1
                or progress["bases"]["serpulo-64"]["items"][:2] != [126, 45]
                or progress["bases"]["serpulo-64"]["destination"] != "serpulo-170"
                or progress["settings"]["serpulo"]["difficulty"] != "hard"
                or not progress["settings"]["serpulo"]["hide_spawns"]
                or "erekir" in progress["settings"]
                or not {3, 21} <= set(progress.get("effects", []))
                or not progress["legacy_pads"]
                or len(progress["bases"]) != 4
                or progress["bases"]["serpulo-12"]["attempts"] != 1
                or progress["bases"]["serpulo-12"]["win_wave"] != 25
                or not {"conveyor", "junction", "router", "frozenForest"} <= set(progress["unlocked"])):
            raise AssertionError(f"incorrect campaign checkpoint {phase}")


    # A force-ended map still has a physical core. Loading the active
    # checkpoint must keep the loss until the operator relaunches.
    log = trial / "server-defeat.log"
    with running(cmd, log, console=True) as host:
        wait_ready(host, log, "Headless Console Ready")
        host.stdin.write(b"campaign status\n")
        host.stdin.flush()
        wait_ready(host, log, "serpulo-170 core=false captured=false captures=1 losses=1")
        host.stdin.write(b"campaign play groundZero\ncampaign pads modern\ncampaign status\n")
        host.stdin.flush()
        wait_ready(host, log, "serpulo-170 core=true captured=false captures=1 losses=1")
        host.stdin.write(b"save serpulo\ncampaign play onset\ngameover\ncampaign status\n")
        host.stdin.flush()
        wait_ready(host, log, "erekir-10 core=false captured=false captures=0 losses=1")
        host.stdin.write(b"campaign play onset\npause on\nwaves 7\ntime 3 s\ntime NaN\ncampaign status\n")
        host.stdin.flush()
        wait_ready(host, log, "erekir-10 core=true captured=false captures=0 losses=1 wave=7")
        wait_ready(host, log, "Wave countdown must be finite")
        # Restore two independent timelines, including the planet-specific
        # campaign ledger and the loss counters that existed at each save.
        host.stdin.write(b"save erekir\nstop\nload serpulo\n")
        host.stdin.flush()
        wait_ready(host, log, f"Loaded runtime world from {save.with_name('world-serpulo.json')}")
        earlier = json.loads(save.read_text())["campaign"]
        if (earlier["active"] != "serpulo-170" or earlier["legacy_pads"]
                or earlier["bases"]["erekir-10"]["losses"] != 0
                or earlier["bases"]["serpulo-170"]["losses"] != 1):
            raise AssertionError("named slot did not restore the earlier sector ledger")
        host.stdin.write(b"load erekir\n")
        host.stdin.flush()
        wait_ready(host, log, f"Loaded runtime world from {save.with_name('world-erekir.json')}")
        host.stdin.write(b"exit\n")
        host.stdin.flush()
        wait_ready(host, log, "Shutdown complete")
        if host.wait(timeout=10):
            raise RuntimeError(log.read_text()[-1600:])
    saved = json.loads(save.read_text())
    progress = saved["campaign"]
    if (saved["wave"] != 7 or saved["wave_time"] != 180
            or progress["bases"]["serpulo-170"]["losses"] != 1
            or progress["legacy_pads"] or not progress["bases"]["serpulo-170"]["has_core"]
            or progress["active"] != "erekir-10"
            or progress["statistics"]["serpulo"]["sectors_captured"] != 1
            or progress["statistics"]["serpulo"]["sectors_lost"] != 1
            or progress["statistics"]["erekir"]["sectors_lost"] != 1
            or progress["bases"]["erekir-10"]["losses"] != 1
            or not progress["bases"]["erekir-10"]["has_core"]):
        raise AssertionError("relaunch did not survive shutdown")
    print(f"SMOKE_OK sector defeat, relaunch, cross-planet slots and export version={args.simulation_version}")


if __name__ == "__main__":
    main()
