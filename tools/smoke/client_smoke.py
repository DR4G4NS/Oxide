"""Shared processes and verified desktop clients for live protocol tests."""
import os
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from compatlib.release_jar import target_from_file, verify_current_jar


@contextmanager
def running(command, log, *, console=False):
    with log.open("w") as output, subprocess.Popen(
        command,
        cwd=log.parent,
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


def wait_ready(process, log, marker):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        if marker in log.read_text():
            return
        if process.poll() is not None:
            break
        time.sleep(0.05)
    raise RuntimeError(f"missing {marker} in {log}")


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
        classes = trial / target.build
        classes.mkdir()
        subprocess.run(["javac", "-cp", jar, "-d", classes, "tools/smoke/SmokeJoin1597.java"], check=True)
        clients[section] = (["java", "-cp", f"{jar}:{classes}", "SmokeJoin1597", str(port)],
                            trial / f"{section}.log", target.build)
    return ROOT / "target" / profile / "oxide", trial, clients
