#!/usr/bin/env python3
"""Join from the other supported patch while the old socket is still open."""
import argparse
import json
import re
import sys
from contextlib import ExitStack

from client_smoke import prepare_clients, running, wait_ready


def exercise(binary, trial, port, clients, version, phase):
    folder = trial / phase
    folder.mkdir()
    log = folder / "server.log"
    command = [binary, "--no-tui", "--port", str(port), "--save-file", folder / "world.json"]
    if version:
        command.extend(["--simulation-version", version])
    first, second = ("previous", "target") if version else ("target", "previous")
    with ExitStack() as stack:
        def launch(section, role, *args):
            java, _, build = clients[section]
            output = folder / f"{role}.log"
            return stack.enter_context(running([*java, role, *args], output)), output, build

        server = stack.enter_context(running(command, log, console=True))
        wait_ready(server, log, "Headless Console Ready")
        old, before, original = launch(first, phase)
        wait_ready(old, before, f"HOLDING {phase} id=")
        # Ping is sent behind a plan on the same TCP stream. Capture the
        # server's authoritative state while the first client is still open.
        server.stdin.write(b"save pending\n")
        server.stdin.flush()
        wait_ready(server, log, "Saved runtime world to ")
        state = json.loads((folder / "world-pending.json").read_text())
        expected = int(phase == "hold-session")
        if len(state["players"]) != expected:
            raise RuntimeError(f"serialized {len(state['players'])} profiles before takeover in {phase}")
        if not expected and any(t["position"] == (45 << 16) | 100 for t in state["tiles"]):
            raise RuntimeError("client started construction before confirmation")
        # Strict mode rejects a duplicate even before the first world is confirmed.
        other, refused, build = launch(second, "duplicate")
        marker = f"SMOKE_OK rejected client={build} reason=idInUse"
        if other.wait(timeout=20) or marker not in refused.read_text() or old.poll() is not None:
            raise RuntimeError("strict duplicate admission failed")

        # Both clients use the same UUID. The two builds send different
        # device IDs, so the server must bind the grant to the old client.
        server.stdin.write(b"admin add AQIDBAUGBwg=\nconfig strict off\n")
        server.stdin.flush()
        wait_ready(server, log, "Admin added: AQIDBAUGBwg=")
        wait_ready(server, log, "Strict mode OFF")
        gate = folder / "old-closed"
        extra = []
        if phase == "hold-session":
            server.stdin.write(b"config allowCustomClients true\n")
            server.stdin.flush()
            wait_ready(server, log, "allowCustomClients set to true.")
            extra.append("custom")
        new, after, _ = launch(second, "takeover", gate, *extra)
        wait_ready(new, after, "REPLACEMENT id=")
        if old.wait(timeout=6) or f"SMOKE_OK displaced client={original}" not in before.read_text():
            raise RuntimeError("old TCP connection did not close after replacement")
        old_id = re.search(r"HOLDING \S+ id=(-?\d+)", before.read_text())[1]
        new_id = re.search(r"REPLACEMENT id=(-?\d+)", after.read_text())[1]
        if old_id == new_id:
            raise RuntimeError("replacement inherited the old player ID")
        server.stdin.write(b"admin add smoke-join\n")
        server.stdin.flush()
        gate.touch()
        if (new.wait(timeout=15) or "phase=replaced players=1" not in after.read_text()
                or f"REPLACEMENT_GRANTED id={new_id}" not in after.read_text()):
            raise RuntimeError("expected one live player after reconnect")
        if server.poll() is not None:
            raise RuntimeError("server exited during reconnect")
        print(f"SMOKE_OK reconnect phase={phase} clients={original}->{build} strict=idInUse players=1 rebound=true custom={bool(extra)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6630)
    parser.add_argument("--simulation-version")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("reconnect", args.port)
    try:
        for phase in ("hold-stream", "hold-session"):
            exercise(binary, trial, args.port, clients, args.simulation_version, phase)
    except Exception:
        for path in trial.glob("*/*.log"):
            print(path, path.read_text()[-2400:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
