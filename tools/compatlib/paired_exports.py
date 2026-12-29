"""Share dual-profile Rust exports inside a single Linux CI job."""

from collections.abc import Callable
from pathlib import Path
import shutil
import tempfile

from .release_jar import target_from_file

# Each listed Rust test group is self-contained. In one invocation it
# generates one complete set per simulation version without any JAR input.
# Keep other exports, Java-produced files and Rust readbacks independent.
DUAL_EXPORTS = {
    "CheckAirTurrets": ("turret-flight",),
    "CheckAttackOrders": ("pursuit", "watch"),
    "CheckBattery": ("battery",),
    "CheckChains": ("chains",),
    "CheckConvoy": ("convoy",),
    "CheckCoreStorage": ("storage", "ingress"),
    "CheckEscort": ("escort",),
    "CheckMarch": ("march",),
    "CheckMixedDefense": ("mixed", "replaced"),
    "CheckPathfinder": ("pathfinder",),
    "CheckScathe": ("scathe", "air-scathe"),
    "CheckSkirmish": ("skirmish",),
    "CheckTurretHits": ("turret-hits-40", "turret-hits-128"),
    "CheckWaveAI": ("wave-ai", "wave-diversions"),
    "CheckWaveSquad": ("formations",),
    "CheckWreckCombat": ("duel", "duel-zones"),
}


def share_export(pool: Path, probe: str, build: str, destination: Path,
                 generate: Callable[[Path], None]) -> None:
    """Publish only a successful, complete export. Give each gate a private copy."""
    import fcntl  # Only the paired Linux worker uses this path.

    manifest = Path(__file__).resolve().parents[2] / "compat/current.toml"
    builds = {target_from_file(manifest, key).build for key in ("target", "previous")}
    if len(builds) != 2 or build not in builds:
        raise ValueError(f"unexpected simulation profile {build}")
    names = {f"{stem}-{profile}.bin" for stem in DUAL_EXPORTS[probe] for profile in builds}
    ready = pool / probe
    with (pool / f"{probe}.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not ready.exists():
            with tempfile.TemporaryDirectory(dir=pool) as tmp:
                files = Path(tmp) / "output"
                files.mkdir()
                generate(files)
                entries = list(files.iterdir())
                if ({p.name for p in entries} != names or
                        any(p.is_symlink() or not p.is_file() or not p.stat().st_size for p in entries)):
                    raise ValueError(f"{probe} must export non-empty files for both profiles: {sorted(names)}")
                files.rename(ready)
                print(f"OK paired Rust export {probe} files={len(names)}")
    for stem in DUAL_EXPORTS[probe]:
        name = f"{stem}-{build}.bin"
        shutil.copyfile(ready / name, destination / name)
