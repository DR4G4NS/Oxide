#!/usr/bin/env python3
"""Build the four ignored fixture exporters and read their output with both releases."""

import json
import os
from pathlib import Path
import subprocess
import tempfile

from compatlib.release_jar import target_from_file, verify_current_jar

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / ".cache" / "mindustry"
PINS = ROOT / "compat" / "current.toml"


def export(directory: Path) -> Path:
    # Start with a private working directory so a stale local fixture can never pass.
    build = subprocess.run(
        ["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json-render-diagnostics"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True,
    )
    runner, = (
        row["executable"] for row in map(json.loads, build.stdout.splitlines())
        if row["reason"] == "compiler-artifact" and row.get("executable")
        and row["profile"]["test"] and "lib" in row["target"]["kind"]
    )
    subprocess.run([runner, "export_", "--ignored", "--test-threads=1"], cwd=directory, check=True)
    return directory / "target"


def check(section: str, variable: str, output: Path) -> None:
    desktop = target_from_file(PINS, section)
    server = target_from_file(PINS, section, server=True)
    jar = Path(os.environ.get(f"{variable}_JAR") or CACHE / desktop.jar_filename).resolve()
    headless = Path(os.environ.get(f"{variable}_SERVER_JAR") or CACHE / server.jar_filename).resolve()
    for path, pin in ((jar, desktop), (headless, server)):
        identity = verify_current_jar(path, pin)
        print(f"{pin.jar_filename} sha256={identity.sha256}", flush=True)

    classes = output / desktop.build
    classes.mkdir()
    subprocess.run([
        "javac", "--release", "17", "-cp", jar, "-d", classes,
        "tools/inspect/CheckWorldSave.java", "tools/inspect/ProbeManualSaves.java",
        "tools/smoke/VerifyProtocol158.java",
    ], cwd=ROOT, check=True)
    for path in (jar, headless):
        java = ["java", "-Xmx1g", "-cp", f"{path}{os.pathsep}{classes}"]
        subprocess.run([*java, "ProbeManualSaves", output, ROOT / "tests/fixtures/official-159.7"],
                       cwd=output, check=True)
        if path == jar:
            subprocess.run([*java, "VerifyProtocol158", output / "protocol-158-fixtures"],
                           cwd=output, check=True)


def main() -> None:
    (ROOT / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target", prefix="manual-exports-") as work:
        output = export(Path(work))
        check("target", "MINDUSTRY_CURRENT", output)
        check("previous", "MINDUSTRY_PREVIOUS", output)


if __name__ == "__main__":
    main()
