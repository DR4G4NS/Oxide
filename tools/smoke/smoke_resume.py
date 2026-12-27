#!/usr/bin/env python3
"""Switch native saves under two connected, paused vanilla clients."""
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
    command = [binary, "--port", str(args.port), "--no-tui", "--mode", "survival",
               "--save-file", trial / "world.json"]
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
            path = trial / f"world-{slot}.msav"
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
        (trial / "world-damaged.msav").write_bytes(advanced.read_bytes()[:-24])
        send("load-msav damaged")
        wait_ready(server, log, "Could not load .msav slot 'damaged'")
        for index, slot in enumerate(("opening", "advanced", "opening"), 1):
            send(f"load-msav {slot}")
            for process, output, build in active:
                wait_ready(process, output, f"RESUME_MATCH {index} {build}")
        for process, output, build in active:
            if process.wait(timeout=20):
                raise RuntimeError(f"restore failed for {build}")
            trace = output.read_text()
            if (f"SMOKE_OK resume client={build} loads=4 reconnects=0" not in trace
                    or sum(line.startswith(f"SMOKE_OK load-world client={build} ")
                           and line.endswith(" trailing=0") for line in trace.splitlines()) != 4):
                raise RuntimeError(f"missing full stream readback in {output}")
            print(trace.strip(), flush=True)


if __name__ == "__main__":
    main()
