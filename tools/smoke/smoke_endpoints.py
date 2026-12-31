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

            def join(phase, actual):
                for section, (base, _, build) in clients.items():
                    client_log = trial / f"{section}-{turn}-{phase}.log"
                    cmd = [base[0], f"-Doxide.smoke.host={host}", *base[1:-1], actual,
                           "endpoint", "New name" if turn else "Oxide"]
                    with running(cmd, client_log) as client:
                        marker = f"SMOKE_OK endpoint client={build} host={host} port={actual}"
                        if client.wait(timeout=25) or marker not in client_log.read_text():
                            raise AssertionError(client_log.read_text()[-1600:])
                        print(marker, flush=True)

            join("boot", match[1])
            if not turn:
                # Set the saved port after binding. A later change to the startup
                # list cannot replace the commands still awaiting execution.
                startup = "config name First,config startCommands default,config name New name"
                server.stdin.write(f"config port {port}\nconfig startCommands {startup}\n".encode())
                # An explicit --port 0 keeps the allocated endpoint for the
                # duration of this process, even after changing the default.
                expected = match[1]
            else:
                # There is no CLI override on the second process.
                expected = str(port + 2 if port <= 65533 else port - 2)
                server.stdin.write(f"config port {expected}\n".encode())
            server.stdin.write(b"stop\nhost maze survival\n")
            server.stdin.flush()
            wait_ready(server, log, "ArcNet TCP/UDP server listening on", occurrence=2)
            ports = re.findall("listening on " + re.escape(address) + r":(\d+)", log.read_text())
            if ports != [match[1], expected]:
                raise AssertionError(f"bound {ports}, expected {[match[1], expected]}")
            join("reopened", expected)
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
