#!/usr/bin/env python3
"""Run both pinned official clients in one Oxide world over TCP and UDP."""
import argparse
import sys

from client_smoke import ROOT, prepare_clients, running, wait_ready


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6602)
    parser.add_argument("--simulation-version")
    parser.add_argument("--mode", choices=["survival", "sandbox"], default="sandbox")
    args = parser.parse_args()
    binary, trial, clients = prepare_clients("mixed", args.port)
    clients["previous"][0].extend(["mixed-breaker", args.mode])
    clients["target"][0].extend(["mixed-builder", args.mode])
    save = trial / "world.json"
    save.write_bytes((ROOT / "tools/smoke/smoke-sandbox-build-world-1597.json").read_bytes())
    command = [binary, "--port", str(args.port),
               "--no-tui", "--mode", args.mode, "--save-file", save]
    if args.simulation_version:
        command += ["--simulation-version", args.simulation_version]
    previous, previous_log, previous_build = clients["previous"]
    current, current_log, current_build = clients["target"]
    try:
        with running(command, trial / "server.log") as server:
            wait_ready(server, trial / "server.log", "Headless Console Ready")
            with running(previous, previous_log) as first:
                wait_ready(first, previous_log, f"MIXED_READY {previous_build}")
                with running(current, current_log) as second:
                    if second.wait(timeout=55) or first.wait(timeout=20):
                        raise RuntimeError("client failed")
            if server.poll() is not None:
                raise RuntimeError("server stopped during mixed session")
            for _, log, build in clients.values():
                text = log.read_text()
                if (f"SMOKE_OK discovery client={build} " not in text
                        or f"SMOKE_OK load-world client={build} " not in text
                        or f"SMOKE_OK mixed client={build} " not in text
                        or f"place=true idle=true break=true mode={args.mode} firingBuilder=true chat=true" not in text):
                    raise RuntimeError(f"missing success marker for {build}")
                print(text.strip())
    except Exception:
        for path in trial.glob("*.log"):
            print(path, path.read_text()[-5000:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
