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


def stopped(address, send, save):
    with register(address) as pending:
        send("stop", "Stopped server")
        expected = bytes([0, 5, 66, 0, 1, 0, 10])
        frame = pending.recv(7, socket.MSG_WAITALL)
        if frame != expected or pending.recv(1):
            raise RuntimeError(f"pending socket did not receive ServerClose and EOF {frame.hex()}")
    try:
        with socket.create_connection(address, timeout=3):
            raise RuntimeError("stopped server still listening")
    except ConnectionRefusedError:
        pass
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
        udp.settimeout(0.3)
        udp.sendto(bytes([254, 1]), address)
        try:
            udp.recvfrom(500)
        except TimeoutError:
            pass
        else:
            raise RuntimeError("stopped server answered discovery")
    before = save.read_bytes()
    for count, kind in enumerate((socket.SOCK_STREAM, socket.SOCK_DGRAM), 1):
        with socket.socket(socket.AF_INET, kind) as blocker:
            if kind == socket.SOCK_STREAM:
                blocker.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            blocker.bind(address)
            if kind == socket.SOCK_STREAM:
                blocker.listen()
            send("nextmap", "Cannot reopen game sockets", occurrence=count)
            if save.read_bytes() != before:
                raise RuntimeError("failed rebind replaced the world")
    # A valid bind followed by a bad map must release both sockets again.
    send("host Nonexistent", "Could not host map 'Nonexistent'")
    send("saves", "Save slots:")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.bind(address)


def pvp_transition(binary, trial, jar, build):
    log = trial / "pvp.log"
    command = [binary, "--no-tui", "--bind", "127.0.0.1", "--port", "0",
               "--campaign-jar", jar, "--simulation-version", build,
               "--save-file", trial / "pvp.json"]
    with running(command, log, console=True) as server:
        wait_ready(server, log, "Headless Console Ready")

        def send(line):
            server.stdin.write((line + "\n").encode())
            server.stdin.flush()

        reports = 0

        def status(expected, paused, after=-1):
            nonlocal reports
            for _ in range(40):
                send("status")
                reports += 1
                wait_ready(server, log, "World Loop Iterations:", occurrence=reports)
                last = log.read_text().rsplit("--- Server Status ---", 1)[-1]
                ticks = int(re.search(r"Total Ticks Processed: (\d+)", last)[1])
                completed = int(re.search(r"World Loop Iterations: (\d+)", last)[1])
                if ticks != completed:
                    raise AssertionError(f"console reported {ticks} ticks after {completed} world steps")
                if (f"Status: {expected}" in last and f"Paused: {paused}" in last and ticks > after):
                    return ticks
            raise AssertionError(last[:750])

        send("host glacier pvp")
        wait_ready(server, log, "Hot map swap complete: 'glacier' [Pvp]")
        status("HOSTING", "true")
        send("stop")
        wait_ready(server, log, "Stopped server")
        before = status("STOPPED", "false")
        send("host maze survival")
        wait_ready(server, log, "Hot map swap complete: 'maze' [Survival]")
        status("HOSTING", "false", before)
        send("pause on")
        wait_ready(server, log, "Console paused the game")
        send("host archipelago survival")
        wait_ready(server, log, "Hot map swap complete: 'archipelago' [Survival]")
        status("HOSTING", "true")
        send("exit")
        if server.wait(timeout=20):
            raise RuntimeError(log.read_text()[-800:])


def external_map(binary, trial, jar, build):
    """Resume a startup file after changing maps and removing the operator copy."""
    custom = trial / "expedition.msav"
    slot = trial / "world-away.json"
    save = trial / "world.json"
    original = (ROOT / "third_party/mindustry-maps/groundZero.msav").read_bytes()
    custom.write_bytes(original)
    args = [binary, "--no-tui", "--bind", "127.0.0.1", "--port", "0", "--start-paused",
            "--campaign-jar", jar, "--simulation-version", build, "--save-file", save]
    for attempt in range(3):
        log = trial / f"external-{attempt}.log"
        command = args + (["--map-file", custom] if attempt < 2 else [])
        with running(command, log, console=True) as server:
            wait_ready(server, log, "Headless Console Ready")
            port = int(re.search(r"listening on 127\.0\.0\.1:(\d+)", log.read_text())[1])
            if listing(port) != "Ground Zero":
                raise AssertionError("startup file lost its editor title")
            if attempt == 1:
                custom.write_bytes(b"replaced")
                server.stdin.write(b"save away\nhost maze sandbox\nload away\nsaves\n")
                server.stdin.flush()
                wait_ready(server, log, "Save slots:")
                if f"Loaded runtime world from {slot}" not in log.read_text() or listing(port) != "Ground Zero":
                    raise AssertionError(f"external slot failed after rotation in {log}")
            server.stdin.write(b"exit\n")
            server.stdin.flush()
            if server.wait(timeout=20):
                raise RuntimeError(log.read_text()[-800:])
        if json.loads(save.read_text())["map_name"] != "expedition":
            raise AssertionError("lost the startup map key")
    archive, = (trial / "match-bases").glob("*.msav")
    if archive.read_bytes() != original:
        raise AssertionError("wrong base for the startup file")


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

        def send(commands, marker, occurrence=1):
            server.stdin.write((commands + "\n").encode())
            server.stdin.flush()
            wait_ready(server, log, marker, occurrence=occurrence)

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
        stopped(address, send, save)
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
    native = trial / "world-example.msav"
    for attempt, (key, title) in enumerate([("archipelago", "Archipelago"), ("maze", "Maze"), ("maze", "Maze")], 1):
        log = trial / f"restart-{attempt}.log"
        if attempt == 3:
            # A native slot can later be overwritten without changing
            # the immutable base used by the active JSON checkpoint.
            native.write_bytes(b"replaced")
        with running(command, log, console=True) as server:
            wait_ready(server, log, "Headless Console Ready")
            port = int(re.search(r"listening on 127\.0\.0\.1:(\d+)", log.read_text())[1])
            check(key, title)
            if attempt == 1:
                large = trial / "world-islands.json"
                small = trial / "world-labyrinth.json"
                send("save islands", f"Saved runtime world to {large}")
                send("host maze sandbox", "Hot map swap complete: 'maze' [Sandbox]")
                send("save labyrinth", f"Saved runtime world to {small}")
                send("stop", "Stopped server")
                send("load islands", f"Loaded runtime world from {large}")
                check("archipelago", "Archipelago")
                with register(("127.0.0.1", port)):
                    pass
                send("load labyrinth", f"Loaded runtime world from {small}")
                check("maze", "Maze")
                send("save-msav example", f"Exported .msav world to {native}")
            elif attempt == 2:
                if json.loads(save.read_text())["map_start"]["mode"] != "sandbox":
                    raise RuntimeError("lost sandbox preset")
                send("load-msav example", "Resumed .msav slot 'example' on 'maze'")
            server.stdin.write(b"exit\n")
            server.stdin.flush()
            if server.wait(timeout=20):
                raise RuntimeError(log.read_text()[-800:])
    original = save.read_bytes()
    archive, = (trial / "match-bases").glob("*.msav")
    data = bytearray(archive.read_bytes())
    data[len(data) // 2] ^= 1
    archive.write_bytes(data)
    failed = subprocess.run(command, cwd=trial, timeout=20, input=b"exit\n",
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if (failed.returncode == 0 or b"original map bytes" not in failed.stdout
            or save.read_bytes() != original):
        raise RuntimeError("damaged match base did not protect the last valid save")
    pvp_transition(binary, trial, jar, build)
    external = trial / "external"
    external.mkdir()
    external_map(binary, external, jar, build)
    print(f"SMOKE_OK rotation build={build} defaults=18 custom=1 swaps=5 listings=10 "
          "stop=2 occupied=2 reopened=2 slots=2 restarts=3 corrupt=1 pvpResume=1 manualPause=1 external=1", flush=True)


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
