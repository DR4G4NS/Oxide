#!/usr/bin/env python3
"""Check that a paused server exits only after committing the last operator actions."""
import argparse
import json
import os
import signal
import subprocess
import tempfile
from pathlib import Path

from client_smoke import ROOT, running, wait_ready


def exercise(binary, trial, port, method, wave):
    log = trial / f"{method}.log"
    save = trial / "checkpoints" / "world.json"
    command = [binary, "--no-tui", "--port", str(port), "--save-file", save]
    with running(command, log, console=True) as server:
        def send(commands):
            server.stdin.write((commands + "\n").encode())
            server.stdin.flush()

        wait_ready(server, log, "Headless Console Ready")
        send("pause on")
        wait_ready(server, log, "Console paused the game")
        send("status")
        wait_ready(server, log, f"Wave: {wave}\n")
        if method == "exit":
            # No delay between operator actions and the shutdown request.
            send("runwave\nfillitems\nexit")
        else:
            send("runwave\nfillitems")
            wait_ready(server, log, "Core filled.")
            if method == "eof":
                server.stdin.close()
                wait_ready(server, log, "Console input closed")
            server.send_signal(signal.SIGINT if method == "interrupt" else signal.SIGTERM)
        if server.wait(timeout=10) or "Shutdown complete" not in log.read_text():
            raise RuntimeError(log.read_text()[-2400:])

    saved = json.loads(save.read_text())
    if saved["wave"] != wave + 1 or saved["core_items"][0] <= 0 or saved["version"] != 15:
        raise RuntimeError(f"{method} lost the last paused world update")
    if not (trial / "admin-data.json").is_file():
        raise RuntimeError("missing administration data")
    print(f"SMOKE_OK shutdown method={method} restored={wave} saved={wave + 1}")


def rejected_write(binary, trial, port):
    log = trial / "rejected.log"
    path = trial / "blocked.json"
    command = [binary, "--no-tui", "--port", str(port), "--save-file", path]
    with running(command, log, console=True) as server:
        wait_ready(server, log, "Headless Console Ready")
        server.stdin.write(b"pause on\n")
        server.stdin.flush()
        wait_ready(server, log, "Console paused the game")
        path.mkdir()
        server.stdin.write(b"exit\n")
        server.stdin.flush()
        if server.wait(timeout=10) == 0 or "Shutdown complete" in log.read_text():
            raise RuntimeError("process reported success after a failed final write")
    if list(trial.glob("blocked.json.tmp*")):
        raise RuntimeError("abandoned checkpoint temporary file")
    print("SMOKE_OK shutdown write failure reported")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", type=int, nargs="?", default=6628)
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked"], cwd=ROOT, check=True)
    binary = ROOT / "target" / "debug" / "oxide"
    trial = Path(tempfile.mkdtemp(prefix="shutdown-", dir=ROOT / "target"))
    print(f"Artifacts in {trial}", flush=True)
    methods = ["exit", "interrupt", "terminate", "eof"] if os.name == "posix" else ["exit"]
    for wave, method in enumerate(methods, 1):
        exercise(binary, trial, args.port, method, wave)
    rejected_write(binary, trial, args.port)


if __name__ == "__main__":
    main()
