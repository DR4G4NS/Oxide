#!/usr/bin/env python3
"""Check direct discovery, ArcNet registration and saved startup commands on both loopbacks."""
import argparse
import re
import subprocess

from client_smoke import prepare_clients, running, wait_ready


def exercise(binary, trial, clients, simulation, port):
    for turn, host in enumerate(("127.0.0.1", "::1")):
        log = trial / f"server-{turn}.log"
        command = [binary, "--no-tui", "--bind", host, "--simulation-version", simulation]
        if not turn:
            command.extend(["--port", "0"])
        with running(command, log, console=True) as server:
            wait_ready(server, log, "Headless Console Ready")
            address = "[::1]" if turn else host
            match = re.search("listening on " + re.escape(address) + r":(\d+)", log.read_text())
            if not match or not int(match[1]) or turn and int(match[1]) != port:
                raise AssertionError(log.read_text()[-1500:])
            for section, (base, _, build) in clients.items():
                client_log = trial / f"{section}-{turn}.log"
                cmd = [base[0], f"-Doxide.smoke.host={host}", *base[1:-1], match[1],
                       "endpoint", "New name" if turn else "Oxide"]
                with running(cmd, client_log) as client:
                    marker = f"SMOKE_OK endpoint client={build} host={host} port={match[1]}"
                    if client.wait(timeout=25) or marker not in client_log.read_text():
                        raise AssertionError(client_log.read_text()[-1600:])
                    print(marker, flush=True)
            if not turn:
                # Set the saved port after binding. A later change to the startup
                # list cannot replace the commands still awaiting execution.
                startup = "config name First,config startCommands default,config name New name"
                server.stdin.write(f"config port {port}\nconfig startCommands {startup}\n".encode())
            server.stdin.write(b"exit\n")
            server.stdin.flush()
            if server.wait(timeout=15) or "Shutdown complete" not in log.read_text():
                raise AssertionError(log.read_text()[-1500:])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("port", type=int, nargs="?", default=6639)
    parser.add_argument("--simulation-version", default="160.9")
    args = parser.parse_args()
    exercise(*prepare_clients("endpoints", args.port), args.simulation_version, args.port)
