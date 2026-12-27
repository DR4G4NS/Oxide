#!/usr/bin/env python3
"""Use the official packet serializer with distinct local addresses for one ballot."""
import argparse
import subprocess
import sys

from client_smoke import prepare_clients, running, wait_ready


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6614)
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("votes", args.port)
    for java, log, build in clients.values():
        subprocess.run(["javac", "-cp", java[2], "-d", trial / build,
                        "tools/smoke/SmokeVotes.java"], check=True)
        server_log = trial / build / "server.log"
        command = [binary, "--port", str(args.port), "--no-tui", "--save-file",
                   trial / build / "world.json", "--simulation-version", build]
        try:
            with running(command, server_log, console=True) as server:
                wait_ready(server, server_log, "Headless Console Ready")
                with running([*java[:3], "SmokeVotes", str(args.port)], log) as client:
                    passed = f"OK votes client={build} players=3 vote=true recentKick=true"
                    if client.wait(timeout=35) or passed not in log.read_text():
                        raise RuntimeError("client did not observe the voted kick and cooldown")
                    if server.poll() is not None:
                        raise RuntimeError("server exited during the vote")
                    print(passed, flush=True)
        except Exception:
            for path in (server_log, log):
                if path.exists():
                    print(path, path.read_text()[-3500:], file=sys.stderr)
            raise


if __name__ == "__main__":
    main()
