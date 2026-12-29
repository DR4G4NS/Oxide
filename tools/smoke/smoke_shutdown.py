#!/usr/bin/env python3
"""Check that a paused server exits only after committing the last operator actions."""
import argparse
import json
import os
import re
import socket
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


def invalid_admin(binary, trial):
    directory = trial / "invalid-admin"
    directory.mkdir()
    admin = directory / "admin-data.json"
    original = b'{"admins":["legacy"],"whitelist_enabled":true,'
    admin.write_bytes(original)
    result = subprocess.run(
        [binary, "--no-tui", "--bind", "127.0.0.1", "--port", "0"],
        input=b"exit\n", cwd=directory, timeout=20,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    if (not result.returncode or b"Cannot load admin-data.json" not in result.stdout
            or b"listening on" in result.stdout or admin.read_bytes() != original
            or (directory / "world-delta.json").exists()):
        raise RuntimeError("invalid administration data did not prevent hosting")
    admin.write_bytes(original[:-1] + b"}")
    result = subprocess.run(
        [binary, "--no-tui", "--bind", "127.0.0.1", "--port", "0"],
        input=b"exit\n", cwd=directory, timeout=25, check=True,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    saved = json.loads(admin.read_bytes())
    if not saved["whitelist_enabled"] or saved["admins"] != ["legacy"]:
        raise RuntimeError("legacy grant lost on restart")
    print("SMOKE_OK admin invalid=preserved legacy=restored")


def operator(binary, trial):
    directory = trial / "operator"
    directory.mkdir()
    log = directory / "console.log"
    command = [binary, "--no-tui", "--bind", "127.0.0.1", "--port", "0", "--start-paused"]
    env = os.environ.copy()
    env.pop("RUST_LOG", None)  # exercise config debug without a process override

    def connect(address):
        prefix = f"Local command socket listening on {address}:"
        wait_ready(server, log, prefix)
        port = int(re.findall(re.escape(prefix) + r"(\d+)", log.read_text())[-1])
        return socket.create_connection((address.strip("[]"), port), timeout=8)

    def read(client, expected):
        data = b""
        while expected not in data:
            part = client.recv(16384)
            if not part or len(data) > 512_000:
                raise RuntimeError(f"missing {expected!r} in {data[-1000:]!r}")
            data += part

    def closed(client):
        while client.recv(16384):
            pass

    with running(command, log, console=True, env=env) as server:
        wait_ready(server, log, "Headless Console Ready")
        if "Local command socket listening" in log.read_text():
            raise RuntimeError("unexpected socket before enabling local input")
        server.stdin.write(b"config socketInputPort 0\nconfig socketInput on\n")
        server.stdin.flush()
        with connect("127.0.0.1") as client:
            client.sendall(b"config logging false\r\nconfig name Screen only\nconfig name\n")
            read(client, b"'name' is currently Screen only.")
            client.sendall(b"config logging true\nconfig debug on\n")
            read(client, b"Operator debug logging enabled")
            client.sendall(b"config debug false\nconfig maxLogLength 64\nstatus\n")
            read(client, b"Wave: 1")
            client.sendall(b"config maxLogLength default\nconfig socketInputAddress ::1\n")
            closed(client)
        with connect("[::1]") as client:
            client.sendall(b"config socketInputAddress\n")
            read(client, b"'socketInputAddress' is currently ::1.")
            client.sendall(b"config socketInput off\n")
            closed(client)
        wait_ready(server, log, "socketInput set to false.")
        server.stdin.write(b"config socketInput on\n")
        server.stdin.flush()
        server.stdin.close()
        wait_ready(server, log, "Console input closed")
        # Re-enabling with port zero selects a fresh ephemeral port.
        wait_ready(server, log, "Local command socket listening on [::1]:", occurrence=2)
        with connect("[::1]") as client:
            client.sendall(b"runwave\nexit\n")
            closed(client)
        if server.wait(timeout=15) or "Shutdown complete" not in log.read_text():
            raise RuntimeError(log.read_text()[-2400:])

    files = list((directory / "logs").glob("log-*.txt"))
    lines = "\n".join(path.read_text() for path in files)
    if ("Screen only" in lines or "Shutdown complete" not in lines or
            "[End of log file." not in lines or "Operator debug logging enabled" not in lines):
        raise RuntimeError(f"incorrect console log selection across {len(files)} files")
    if json.loads((directory / "world-delta.json").read_text())["wave"] != 2:
        raise RuntimeError("operator wave lost before exit")
    print(f"SMOKE_OK local console ipv4=true ipv6=true rebind=true wave=2 files={len(files)}")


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
    operator(binary, trial)
    invalid_admin(binary, trial)


if __name__ == "__main__":
    main()
