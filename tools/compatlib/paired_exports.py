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
    "CheckAim": ("bullet-controller-aim",),
    "CheckAirTurrets": ("turret-flight",),
    "CheckAttackOrders": ("pursuit", "watch", "reacquire", "boost-orders"),
    "CheckBarriers": ("barriers",),
    "CheckBattery": ("battery",),
    "CheckBeams": ("bullet-beams",),
    "CheckBeltMotion": ("belt-motion",),
    "CheckChains": ("chains",),
    "CheckConvoy": ("convoy",),
    "CheckCoreRoutes": ("core-routes",),
    "CheckCoreStorage": ("storage", "ingress"),
    "CheckDoorPaths": ("channel",),
    "CheckEscort": ("escort",),
    "CheckFallingCargo": ("falling-cargo",),
    "CheckHoming": ("homing",),
    "CheckImpacts": ("impact",),
    "CheckLightning": ("lightning",),
    "CheckMarch": ("march",),
    "CheckMixedDefense": ("mixed", "replaced"),
    "CheckOverlap": ("overlap",),
    "CheckPathfinder": ("pathfinder",),
    "CheckPlanPreviews": ("preview",),
    "CheckPlasma": ("bullet-plasma",),
    "CheckPlayerHistory": ("players",),
    "CheckPlayerNames": ("display",),
    "CheckRedirects": ("redirect",),
    "CheckReleasedTargets": ("released",),
    "CheckScathe": ("scathe", "air-scathe"),
    "CheckSkirmish": ("skirmish",),
    "CheckTurretFire": ("firing", "turret-control"),
    "CheckTurretHits": (
        "turret-hits-40", "turret-hits-128", "turret-hits-interrupted", "disabled-lancer",
        "turret-hits-cargo-58", "turret-hits-cargo-59", "turret-hits-cargo-60",
    ),
    "CheckVolleys": ("bullet-volleys",),
    "CheckWaveAI": ("wave-ai", "wave-diversions", "wave-workers"),
    "CheckWaveSquad": ("formations",),
    "CheckWreckCombat": ("duel", "duel-zones"),
    "CheckWreckContacts": ("duel-contacts",),
    "CheckWrecks": ("wrecks",),
}


# Some suites vary the reference JVM or run both builds inside a single
# trace. Neither their Rust inputs nor their filenames depend on the reader.
COMMON_EXPORTS = {
    "CheckArea": ("area-fields.bin", "avatar-field-turns.bin", "avatar-guns.bin", "field-turns.bin"),
    "CheckArmySave": ("fog-army.msav",),
    "CheckAssemblyCycle": ("assembly-cycle.bin", "assembly-output.bin"),
    "CheckAssemblyFlight": ("assembly-flight.bin",),
    "CheckAssemblyTurns": ("assembly-turns.bin",),
    "CheckAssistOrders": ("assist-orders.bin", "assist-range.bin", "lead-orders.bin", "tower-helper.bin"),
    "CheckAutoPath": ("auto-path.bin", "landing.bin"),
    "CheckBuilderTurns": ("builder-turns.bin",),
    "CheckBuildingDrop": ("landing.bin",),
    "CheckBuildingPickup": ("carrying.bin", "relocation.bin"),
    "CheckCargoFlights": ("flights-cargo.bin",),
    "CheckCargoTurns": ("cargo-turns.bin",),
    "CheckConsumerTurns": ("consumer-turns.bin",),
    "CheckContainerRoute": ("container-route.bin",),
    "CheckCoreBuilders": ("core-orders.bin",),
    "CheckCoreContention": ("core-contention.bin",),
    "CheckCoreRegions": ("core-regions.bin",),
    "CheckCrafters": ("crafts.bin",),
    "CheckCrossfire": ("crossfire.bin",),
    "CheckDefeat": ("defeat-cargo.bin", "defeat.bin", "floor-index.bin", "sector-terrain.bin"),
    "CheckDoors": ("doors.bin",),
    "CheckDrills": ("drills.bin",),
    "CheckDucts": ("ducts.bin",),
    "CheckFog": ("fog.bin",),
    "CheckFogWire": (
        "entity-ids.bin", "fog-wire.bin", "hidden-sync.bin", "hot-ids.bin", "replication.bin", "sync-order.bin",
    ),
    "CheckFootfalls": ("footfalls.bin",),
    "CheckForce": ("force.bin",),
    "CheckGeneratorTurns": ("generator-turns.bin",),
    "CheckGenerators": ("generators.bin",),
    "CheckGrid": ("diodes.bin", "grid.bin", "grid-order.bin", "grid-links.bin"),
    "CheckHeatTurns": ("heat-turns.bin", "heat-turrets.bin"),
    "CheckJoinPolicy": ("admission.bin", "case-pairs.bin", "login-names.bin"),
    "CheckLandingQueue": ("landing-queue.bin",),
    "CheckLineBarrels": ("line-barrels.bin",),
    "CheckLineCargo": ("line-cargo.bin",),
    "CheckLiquidRouting": ("tank-inputs.bin", "tank-outlets.bin"),
    "CheckLiquidTurns": ("liquid-turns.bin", "liquid-forward.bin"),
    "CheckLiveRules": (
        "logic-rules.bin", "messages.bin", "packet-sizes.bin", "rule-content.bin", "rules.bin", "team-edits.bin",
    ),
    "CheckLogicBuilders": ("build-credit.bin", "logic-build.bin"),
    "CheckLogicTurns": ("logic-edits.bin", "logic-turns.bin", "rotation-turns.bin"),
    "CheckMiningTurns": ("mining-turns.bin",),
    "CheckNameBans": (
        "assertions.bin", "invalid-windows.bin", "names.tsv", "patterns.bin", "references.bin", "windows.bin",
    ),
    "CheckObjectiveTurns": ("core-clock.bin", "hostile-clock.bin", "objective-turns.bin"),
    "CheckOrderFlow": ("flow-routes.bin", "logic-routes.bin"),
    "CheckPadFlight": ("pad-flight.bin",),
    "CheckPads": ("pads.bin",),
    "CheckPartialBuild": (
        "campaign-refunds.bin", "construction-solidity.bin", "partial-360.bin", "partial-480.bin",
        "partial-entity-360.bin", "refund-0.bin", "refund-1.bin", "refund-2.bin", "refund-3.bin", "refund-4.bin",
        "site-finish.bin", "site-ledgers.bin", "site-motion.bin", "site-versions.bin", "vacated-footprint.bin",
    ),
    "CheckPayloadLines": ("payload-lines.bin",),
    "CheckPayloadLoaders": ("payload-loaders.bin",),
    "CheckPayloadProduction": ("payload-production.bin",),
    "CheckPayloadTurns": ("payload-turns.bin",),
    "CheckPhysics": ("overlap.bin", "physics.bin"),
    "CheckPilotWork": ("pilot-work.bin", "pilot-work-0.msav", "pilot-work-1.msav"),
    "CheckPilotWrecks": ("pilot-guns.bin",),
    "CheckPlacement": ("sites.bin",),
    "CheckPlayerMining": ("player-ore.bin",),
    "CheckPlayerQueue": ("player-queues.bin",),
    "CheckPlayerSites": ("player-sites.bin",),
    "CheckPrebuild": ("prebuild.bin",),
    "CheckPumps": ("pumps.bin",),
    "CheckReactors": ("reactors.bin",),
    "CheckRegen": ("regen.bin",),
    "CheckRepairStations": ("stations.bin",),
    "CheckResearchTree": ("progression.bin",),
    "CheckRespawn": ("docking.bin", "joining.bin", "respawn.bin"),
    "CheckSeparators": ("separators.bin",),
    "CheckShipping": ("shipping.bin",),
    "CheckShockwave": ("shockwave.bin",),
    "CheckSiteOrder": ("site-order.bin", "site-order.msav"),
    "CheckSquadOrders": ("squad-flight.bin",),
    "CheckStackLines": ("stack-lines.bin",),
    "CheckSurfaceTurns": ("surface-turns.bin",),
    "CheckTeamCores": ("assignment.bin", "team-cores.bin"),
    "CheckTracks": ("tracks.bin",),
    "CheckUnitEntry": (
        "entry-routes.bin", "entry.bin", "logic-entry.bin", "logic-freight.bin", "logic-passengers.bin",
        "nested-holds.bin",
    ),
    "CheckWaypoints": ("waypoints.bin", "building-waypoints.bin"),
}


# These probes combine common files and profile-specific traces without
# any JAR input. Thirteen of the 65 airlift saves are mid-ride checkpoints.
# Check both counts before publishing either copy.
SAVE_EXPORTS = {
    "CheckBuilderOrders": {"builder-orders.bin": 1, "builder-lift-{build}.bin": 1},
    "CheckCarriers": {
        "armed-cargo-{build}.bin": 1, "boarding-order.bin": 1, "cargo-restart.bin": 1, "carriers.bin": 1,
    },
    "CheckFormation": {"formation-{build}.bin": 1, "group-march-{build}.bin": 1, "target-orders.bin": 1},
    "CheckInputs": {
        "input.bin": 1, "input-chat.bin": 1, "pilot-land.bin": 1, "pilot-lift-{build}.bin": 1,
    },
    "CheckLogicOrders": {
        "logic-actions.bin": 1, "logic-flight.bin": 1, "logic-reuse.bin": 1, "logic-spill.bin": 1,
        "logic-targets-{build}.bin": 1, "logic-motion-{build}.bin": 1,
        "logic-vela-{build}.bin": 1, "logic-bombers-{build}.bin": 1, "logic-pilots-{build}.bin": 1,
        "logic-harvest-{build}.bin": 1,
    },
    "CheckMinerFlight": {
        "miner-flight.bin": 1, "miner-scans.bin": 1, "miner-limits.bin": 1,
        "miner-controller.bin": 1,
        "armed-miners-{build}.bin": 1,
        "miner-lift-{build}.bin": 1,
    },
    "CheckMissileFlight": {
        "missiles.bin": 1, "missile-locks.bin": 1, "missile-owner.bin": 1,
        "clock-{build}.bin": 1, "mscan-{build}.bin": 1, "builder-lock-{build}.bin": 1,
        "missile-impacts-{build}.bin": 1, "missile-turns-{build}.bin": 1,
    },
    "CheckWaveLive": {"naval-emp.bin": 1, "wave-live-{build}.bin": 1},
    "CheckFallingOrders": {
        "orders-*.bin": 126, "orders-*.msav": 126,
        "flight-targets.bin": 1, "flight-*.msav": 160,
        "control.bin": 1, "control-*.msav": 80,
        "tasks.bin": 1, "tasks-*.msav": 163,
    },
    "CheckFallingGuns": {"guns.bin": 1, "guns-*.msav": 74},
    "CheckFallingBuild": {
        "orders-*.bin": 36, "orders-*.msav": 36,
        "work.bin": 1, "work-*.msav": 276,
    },
    "CheckFallingFreight": {
        "freight.bin": 1, "freight-*.msav": 45,
        "airlift.bin": 1, "airlift-*.msav": 65, "airlift-*.ride.msav": 13,
    },
    "CheckFallingEffects": {
        "effects.bin": 1, "core-effects.bin": 1, "effects-*.msav": 78,
        "properties-{build}.bin": 1, "properties-{build}-*.msav": 96,
    },
}

PAIRED_EXPORTS = COMMON_EXPORTS.keys() | DUAL_EXPORTS.keys() | SAVE_EXPORTS.keys()


def export_names(files: Path, probe: str, build: str) -> set[str]:
    if probe in COMMON_EXPORTS:
        return set(COMMON_EXPORTS[probe])
    if probe in DUAL_EXPORTS:
        return {f"{stem}-{build}.bin" for stem in DUAL_EXPORTS[probe]}
    names = set()
    for template, count in SAVE_EXPORTS[probe].items():
        pattern = template.format(build=build)
        found = {p.name for p in files.glob(pattern)}
        if len(found) != count:
            raise ValueError(f"{probe} exported {len(found)} files for {pattern}, expected {count}")
        names.update(found)
    return names


def share_export(pool: Path, probe: str, build: str, destination: Path,
                 generate: Callable[[Path], None]) -> None:
    """Publish only a successful, complete export. Give each gate a private copy."""
    import fcntl  # Only the paired Linux worker uses this path.

    manifest = Path(__file__).resolve().parents[2] / "compat/current.toml"
    builds = {target_from_file(manifest, key).build for key in ("target", "previous")}
    if len(builds) != 2 or build not in builds:
        raise ValueError(f"unexpected simulation profile {build}")
    ready = pool / probe
    with (pool / f"{probe}.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not ready.exists():
            with tempfile.TemporaryDirectory(dir=pool) as tmp:
                files = Path(tmp) / "output"
                files.mkdir()
                generate(files)
                names = set().union(*(export_names(files, probe, version) for version in builds))
                entries = list(files.iterdir())
                if ({p.name for p in entries} != names or
                        any(p.is_symlink() or not p.is_file() or not p.stat().st_size for p in entries)):
                    raise ValueError(f"{probe} must export non-empty files for both profiles: {sorted(names)}")
                files.rename(ready)
                print(f"OK paired Rust export {probe} files={len(names)}")
    for name in export_names(ready, probe, build):
        shutil.copyfile(ready / name, destination / name)
