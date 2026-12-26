#!/usr/bin/env python3
"""Run both pinned official clients in one Oxide world over TCP and UDP."""
import argparse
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
def running(command, log):
    with log.open("w") as output, subprocess.Popen(
        command, cwd=log.parent, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT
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
    while process.poll() is None and time.monotonic() < deadline:
        if marker in log.read_text():
            return
        time.sleep(0.05)
    raise RuntimeError(f"missing {marker} in {log}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", nargs="?", type=int, default=6602)
    args = parser.parse_args()
    os.chdir(ROOT)
    profile = os.environ.get("OXIDE_SMOKE_PROFILE", "release")
    if profile not in ("debug", "release"):
        parser.error("OXIDE_SMOKE_PROFILE must be debug or release")
    subprocess.run(["cargo", "build", *(["--release"] if profile == "release" else [])], check=True)
    trial = Path(tempfile.mkdtemp(prefix="mixed-", dir=ROOT / "target"))
    print(f"Artifacts in {trial}", flush=True)
    clients = {}
    for section, key, role in [
        ("previous", "MINDUSTRY_PREVIOUS_JAR", "mixed-breaker"),
        ("target", "MINDUSTRY_CURRENT_JAR", "mixed-builder"),
    ]:
        target = target_from_file(ROOT / "compat/current.toml", section)
        jar = Path(os.environ.get(key, ROOT / ".cache/mindustry" / target.jar_filename)).resolve()
        verify_current_jar(jar, target)
        classes = trial / target.build
        classes.mkdir()
        subprocess.run(["javac", "-cp", jar, "-d", classes, "tools/smoke/SmokeJoin1597.java"], check=True)
        clients[section] = (["java", "-cp", f"{jar}:{classes}", "SmokeJoin1597", str(args.port), role],
                            trial / f"{section}.log", target.build)

    save = trial / "world.json"
    save.write_bytes((ROOT / "tools/smoke/smoke-sandbox-build-world-1597.json").read_bytes())
    command = [ROOT / "target" / profile / "oxide", "--port", str(args.port),
               "--no-tui", "--mode", "sandbox", "--save-file", save]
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
                if (f"SMOKE_OK load-world client={build} " not in text
                        or f"SMOKE_OK mixed client={build} " not in text):
                    raise RuntimeError(f"missing success marker for {build}")
                print(text.strip())
    except Exception:
        for path in trial.glob("*.log"):
            print(path, path.read_text()[-5000:], file=sys.stderr)
        raise


if __name__ == "__main__":
    main()
