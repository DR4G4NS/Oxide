"""Read transport flags at actual generated Call send sites, without source checkout."""

from __future__ import annotations

import re
import subprocess
from pathlib import Path


def read_transports(bytecode: str) -> dict[str, bool]:
    """Map generated class to reliable. One, all and forward must agree."""
    transports: dict[str, bool] = {}
    for method in re.split(r"\n\s*\n", bytecode):
        packets = re.findall(r"// class mindustry/gen/(\w+CallPacket\d*)\b", method)
        if not packets:
            continue
        flags = re.findall(
            r"iconst_([01])\s+\d+: invokevirtual [^\n]*"
            r"// Method mindustry/net/Net(?:Connection)?\.send(?:Except)?:",
            method,
        )
        if len(packets) != 1 or len(flags) != 1:
            raise ValueError(f"ambiguous transport for {packets}: {flags}")
        name = packets[0]
        reliable = flags[0] == "1"
        if transports.setdefault(name, reliable) != reliable:
            raise ValueError(f"inconsistent transport for {name}")
    return transports


def call_transports(jar: Path, names: set[str]) -> dict[str, bool]:
    result = subprocess.run(
        ["javap", "-p", "-c", "-classpath", str(jar), "mindustry.gen.Call"],
        capture_output=True, check=True, text=True,
    )
    transports = read_transports(result.stdout)
    if not names or names != transports.keys():
        raise ValueError(
            f"RPC transport mismatch in {jar.name}, "
            f"missing {sorted(names - transports.keys())}, "
            f"extra {sorted(transports.keys() - names)}"
        )
    return transports
