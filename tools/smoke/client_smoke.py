"""Shared processes and verified desktop clients for live protocol tests."""
import hashlib
import json
import os
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from compatlib.release_jar import target_from_file, verify_current_jar


@contextmanager
def running(command, log, *, console=False, env=None):
    with log.open("w") as output, subprocess.Popen(
        command,
        cwd=log.parent,
        env=env,
        stdin=subprocess.PIPE if console else subprocess.DEVNULL,
        stdout=output,
        stderr=subprocess.STDOUT,
    ) as process:
        try:
            yield process
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def wait_ready(process, log, marker, *, timeout=25, occurrence=1):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if log.read_text().count(marker) >= occurrence:
            return
        if process.poll() is not None:
            break
        time.sleep(0.05)
    raise RuntimeError(f"missing {marker} in {log}")


def compile_client(jar, classes):
    # A local run can reuse the same directory across edits. Both the
    # official API and the client observations determine the class files.
    sources = [ROOT / "tools/smoke" / name for name in
               ("SmokeJoin1597.java", "SmokeContest.java", "SmokePilot.java", "SmokeOrders.java", "SmokeLift.java", "SmokeAssist.java", "SmokeVotes.java")]
    if root := os.environ.get("OXIDE_SMOKE_CLASSES"):
        with jar.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256")
        for source in sources:
            digest.update(hashlib.sha256(source.read_bytes()).digest())
        classes = Path(root) / digest.hexdigest()
        if (classes / ".compiled").is_file():
            return classes
    classes.mkdir(parents=True, exist_ok=True)
    print(f"Compiling client for {jar.name}", file=sys.stderr, flush=True)
    subprocess.run(["javac", "-cp", jar, "-d", classes, *sources], cwd=ROOT, check=True)
    (classes / ".compiled").touch()
    return classes


def simulation_profile(clients, version):
    """Choose the map and headless JAR by release, including an explicit current build."""
    if version is None:
        return "target"
    for section, (_, _, build) in clients.items():
        if version == build:
            return section
    raise ValueError(f"unsupported simulation version {version}")


def prepare_clients(prefix, port):
    os.chdir(ROOT)
    profile = os.environ.get("OXIDE_SMOKE_PROFILE", "release")
    if profile not in ("debug", "release"):
        raise ValueError("OXIDE_SMOKE_PROFILE must be debug or release")
    subprocess.run(["cargo", "build", *(["--release"] if profile == "release" else [])], check=True)
    trial = Path(tempfile.mkdtemp(prefix=prefix+"-", dir=ROOT / "target"))
    print(f"Artifacts in {trial}", flush=True)
    clients = {}
    for section, key in [
        ("previous", "MINDUSTRY_PREVIOUS_JAR"),
        ("target", "MINDUSTRY_CURRENT_JAR"),
    ]:
        target = target_from_file(ROOT / "compat/current.toml", section)
        jar = Path(os.environ.get(key, ROOT / ".cache/mindustry" / target.jar_filename)).resolve()
        verify_current_jar(jar, target)
        classes = compile_client(jar, trial / target.build)
        clients[section] = (["java", "-cp", f"{jar}:{classes}", "SmokeJoin1597", str(port)],
                            trial / f"{section}.log", target.build)
    return ROOT / "target" / profile / "oxide", trial, clients


def processor_config(code):
    payload = zlib.compress(struct.pack(">Bi", 1, len(code)) + code + bytes(4))
    return list(struct.pack(">Bi", 14, len(payload)) + payload)


def write_dagger_world(output):
    """Load a Dagger with cargo and a processor that reclaims idle units."""
    world = json.loads((ROOT / "tools/smoke/smoke-unit-payload-world-1597.json").read_text())
    processor = world["tiles"][0]
    pos = (45 << 16) | 100
    source = b"ubind @dagger\nucontrol flag 37 0 0 0 0\nucontrol idle 0 0 0 0 0\nend"
    processor.update(block=432, position=pos, occupied=[pos], enabled=True, inventory=[],
                     config=processor_config(source), health=40.0, power_links=[])
    world.update(version=15, tiles=[processor], core_health=6000, wave_time=10000)
    # Simulate an interrupted session that had been driving this unit.
    world["enemies"][0].update(items=[[1, 3]], flag=0.0, authority={"Player": {"player_id": 777}})
    output.write_text(json.dumps(world))


if __name__ == "__main__":
    print(compile_client(Path(sys.argv[1]).resolve(), Path(sys.argv[2])))
