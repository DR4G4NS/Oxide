#!/usr/bin/env python3
"""Switch native saves under two connected clients and rejoin a JSON slot."""
import argparse
from contextlib import ExitStack

from client_smoke import prepare_clients, running, wait_ready


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("port", type=int, nargs="?", default=6618)
    parser.add_argument("--simulation-version")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("smoke-resume", args.port)
    log = trial / "server.log"
    saves = trial / "saves"
    saves.mkdir()
    command = [binary, "--port", str(args.port), "--no-tui", "--mode", "survival",
               "--save-file", saves / "world.json"]
    if args.simulation_version:
        command += ["--simulation-version", args.simulation_version]
    with running(command, log, console=True) as server, ExitStack() as stack:
        def send(line):
            server.stdin.write((line + "\n").encode())
            server.stdin.flush()

        wait_ready(server, log, "Headless Console Ready")
        send("pause on")
        wait_ready(server, log, "Console paused the game")
        active = []
        for section, (java, output, build) in clients.items():
            process = stack.enter_context(running([*java, "resume-" + section], output))
            wait_ready(process, output, f"RESUME_MATCH 0 {build}")
            active.append((process, output, build))

        def save(slot):
            send(f"save-msav {slot}")
            path = saves / f"world-{slot}.msav"
            wait_ready(server, log, f"Exported .msav world to {path}")
            if path.stat().st_size == 0:
                raise RuntimeError(f"empty save {slot}")
            return path

        opening = save("opening")
        send("runwave\nfillitems")
        wait_ready(server, log, "Core filled.")
        advanced = save("advanced")
        if advanced.read_bytes() == opening.read_bytes():
            raise RuntimeError("expected two distinct saves")
        # Listing must follow the save in the command queue and use the
        # configured directory. Other worlds, directories and temp files stay out.
        (trial / "world-slot.json").touch()
        (saves / "admin-data.json").touch()
        (saves / "world-!invalid.json").touch()
        (saves / "world-directory.msav").mkdir()
        (saves / "world-opening.msav.tmp").touch()
        send("save inventory\nsaves")
        listing = "Save slots: world-advanced.msav, world-inventory.json, world-opening.msav"
        wait_ready(server, log, listing)
        if listing not in log.read_text().splitlines():
            raise RuntimeError("unexpected files in slot list")
        print(f"SMOKE_OK {listing}", flush=True)
        (saves / "world-damaged.msav").write_bytes(advanced.read_bytes()[:-24])
        send("load-msav damaged")
        wait_ready(server, log, "Could not load .msav slot 'damaged'")
        # The first eligible frame captures wave two before advancing it.
        send("config autosave true\npause off")
        wait_ready(server, log, "Autosave completed at ")
        send("pause on\nconfig autosave false\nsaves")
        auto, = (saves / "world.autosaves").glob("auto_*.msav")
        named = f"auto/{auto.name}"
        wait_ready(server, log, f"Save slots: {named}, ")
        loads = ("load-msav opening", "load-msav advanced", "load-msav opening",
                 "loadautosave", "load-msav opening", f"load-msav {named}", "load-msav opening")
        for index, request in enumerate(loads, 1):
            send(request)
            for process, output, build in active:
                wait_ready(process, output, f"RESUME_MATCH {index} {build}")
        for process, output, build in active:
            wait_ready(process, output, f"SMOKE_OK resume client={build} loads=8 reconnects=0")
        (saves / "world-damaged.json").write_bytes(b"{")
        send("load damaged")
        wait_ready(server, log, "Could not load slot 'damaged'")
        send("load inventory")
        for process, output, build in active:
            if process.wait(timeout=35):
                raise RuntimeError(f"restore failed for {build}")
            trace = output.read_text()
            if (f"SMOKE_OK resume client={build} loads=8 reconnects=0" not in trace
                    or f"SMOKE_OK json client={build} serverClosed=true reconnects=1" not in trace
                    or sum(line.startswith(f"SMOKE_OK load-world client={build} ")
                           and line.endswith(" trailing=0") for line in trace.splitlines()) != 9):
                raise RuntimeError(f"missing full stream readback in {output}")
            print(trace.strip(), flush=True)

        # The trial has no installed maps. The template remains available,
        # and a malformed file must stay out of the custom rotation.
        maps = trial / "maps"
        maps.mkdir()
        (maps / "Live_Test.msav").write_bytes(opening.read_bytes())
        (maps / "broken.msav").write_bytes(b"bad header")
        send("maps\nmaps default\nmaps all\nreloadmaps\nnextmap live test")
        wait_ready(server, log, "Queued next map: Live_Test")
        lines = log.read_text().splitlines()
        for expected in ("Custom maps: Live_Test", "Default maps: maze", "All maps: Live_Test, maze",
                         "Reloaded 2 maps into the rotation."):
            if expected not in lines:
                raise RuntimeError(f"missing map output {expected!r}")
        if "Rotating to next map" in log.read_text():
            raise RuntimeError("a named round switched maps before game over")
        send("nextmap")
        wait_ready(server, log, "Console `nextmap` -> hosting 'Live_Test'")
        wait_ready(server, log, "Hot map swap complete: 'Live_Test'")
        print("SMOKE_OK map filters and next round", flush=True)


if __name__ == "__main__":
    main()
