#!/usr/bin/env python3
"""Check the installed map registry, one-shot rotation and live ArcNet titles."""
import json
import os
import re
import shutil
import socket
import subprocess
import tempfile
from pathlib import Path

from client_smoke import ROOT, running, target_from_file, verify_current_jar, wait_ready


def listing(port):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.settimeout(3)
        client.connect(("127.0.0.1", port))
        client.send(b"\xfe\x01")
        data = client.recv(501)
    offset = data[0] + 1
    end = offset + 1 + data[offset]
    return data[offset + 1:end].decode()


def register(address):
    client = socket.create_connection(address, timeout=3)
    frame = client.recv(8, socket.MSG_WAITALL)
    if len(frame) != 8 or frame[:4] != bytes([0, 6, 254, 4]):
        client.close()
        raise RuntimeError(f"missing ArcNet RegisterTCP {frame.hex()}")
    return client


def stopped(address, send):
    with register(address) as pending:
        send("stop", "Stopped server")
        expected = bytes([0, 5, 66, 0, 1, 0, 10])
        frame = pending.recv(7, socket.MSG_WAITALL)
        if frame != expected or pending.recv(1):
            raise RuntimeError(f"pending socket did not receive ServerClose and EOF {frame.hex()}")
    with socket.create_connection(address, timeout=3) as late:
        if late.recv(1):
            raise RuntimeError("stopped server sent RegisterTCP")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
        udp.connect(address)
        udp.settimeout(0.4)
        udp.send(bytes([254, 1]))
        try:
            udp.recv(500)
        except TimeoutError:
            return
        raise RuntimeError("stopped server answered discovery")


def exercise(binary, trial, jar, build):
    local = trial / "maps/local"
    local.mkdir(parents=True)
    shutil.copyfile(ROOT / "third_party/mindustry-maps/groundZero.msav", local / "choice.MSAV")
    log = trial / "server.log"
    save = trial / "world.json"
    command = [binary, "--no-tui", "--bind", "127.0.0.1", "--port", "0",
               "--start-paused", "--campaign-jar", jar, "--simulation-version", build, "--save-file", save]
    with running(command, log, console=True) as server:
        wait_ready(server, log, "Headless Console Ready")
        port = int(re.search(r"listening on 127\.0\.0\.1:(\d+)", log.read_text())[1])

        def send(commands, marker):
            server.stdin.write((commands + "\n").encode())
            server.stdin.flush()
            wait_ready(server, log, marker)

        def check(key, title):
            actual = listing(port)
            saved = json.loads(save.read_text())["map_name"]
            if actual != title or saved != key:
                raise RuntimeError(f"UDP title and checkpoint identity {actual!r} {saved!r}, expected {title!r} {key!r}")

        send("shuffle\nmaps default\nreloadmaps", "Reloaded 19 maps into the rotation.")
        registered = re.search(r"Default maps: (.*)", log.read_text())[1].split(", ")
        if (len(registered) != 18 or "canyon" in registered or "veins" not in registered
                or "Shuffle mode is currently 'all'." not in log.read_text()):
            raise RuntimeError(f"unexpected registry {registered}")
        send("host [red]MOLTEN_lake[] attack", "Hot map swap complete: 'moltenLake' [Attack]")
        check("moltenLake", "Molten Lake")
        send("host Canyon", "Could not host map 'Canyon'")
        check("moltenLake", "Molten Lake")
        send("nextmap [blue]DEBRIS FIELD[]", "Queued next map: debrisField")
        address = ("127.0.0.1", port)
        stopped(address, send)
        send("shuffle custom\nhost", "Hot map swap complete: 'local/choice' [Survival]")
        check("local/choice", "Ground Zero")
        with register(address):
            pass
        send("nextmap", "Hot map swap complete: 'debrisField' [Survival]")
        check("debrisField", "Debris Field")
        send("shuffle none\nhost", "No survival map available")
        send("nextmap", "Hot map swap complete: 'archipelago' [Survival]")
        check("archipelago", "Archipelago")
        server.stdin.write(b"exit\n")
        server.stdin.flush()
        if server.wait(timeout=20):
            raise RuntimeError(log.read_text()[-800:])
    print(f"SMOKE_OK rotation build={build} defaults=18 custom=1 swaps=4 listings=5 stop=1 reopened=1", flush=True)


def main():
    profile = os.environ.get("OXIDE_SMOKE_PROFILE", "debug")
    subprocess.run(["cargo", "build", "--locked", *(["--release"] if profile == "release" else [])],
                   cwd=ROOT, check=True)
    root = Path(tempfile.mkdtemp(prefix="smoke-rotation-", dir=ROOT / "target"))
    print(f"Artifacts in {root}", flush=True)
    for section, env in (("target", "MINDUSTRY_CURRENT_JAR"), ("previous", "MINDUSTRY_PREVIOUS_JAR")):
        target = target_from_file(ROOT / "compat/current.toml", section)
        jar = Path(os.environ.get(env, ROOT / ".cache/mindustry" / target.jar_filename)).resolve()
        verify_current_jar(jar, target)
        exercise(ROOT / "target" / profile / "oxide", root / target.build, jar, target.build)


if __name__ == "__main__":
    main()
