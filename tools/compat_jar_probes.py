#!/usr/bin/env python3
"""Run version-sensitive behavioral probes against the official Build JAR."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
import zipfile
from itertools import cycle
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO_ROOT / "tools"))

from compatlib.release_jar import ReleaseResolutionError, target_from_file, verify_current_jar

PATCH_SAVE12_EMPTY = bytes(12)
PATCH_SAVE13_EMPTY = bytes([0, 0, 0, 2, 0, 0, 0, 0])
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "official-159.7"
PROBE_SRC = REPO_ROOT / "tools" / "inspect" / "ProbeSave159.java"
TOOLS_CLASSES = REPO_ROOT / "target" / "tools-classes"
FIXTURE_SHARDS = ("fixtures-1", "fixtures-2", "fixtures-3", "fixtures-4")
SHARDS = ("tables", "maps", *FIXTURE_SHARDS)


def fail(msg: str) -> None:
    print(f"JAR probe FAILED: {msg}", file=sys.stderr)
    raise SystemExit(1)


def compile_probe(jar: Path) -> None:
    TOOLS_CLASSES.mkdir(parents=True, exist_ok=True)
    res = subprocess.run(
        ["javac", "-d", str(TOOLS_CLASSES), "-cp", str(jar), str(PROBE_SRC),
         str(REPO_ROOT / "tools/inspect/ExportContentCounts.java"),
         str(REPO_ROOT / "tools/inspect/CheckArmoredConveyor.java"),
         str(REPO_ROOT / "tools/inspect/CheckPartialBuild.java"),
         str(REPO_ROOT / "tools/inspect/CheckBuilderReplay.java"),
         str(REPO_ROOT / "tools/inspect/CheckWorldSave.java"),
         str(REPO_ROOT / "tools/inspect/CheckCanyonSave.java"),
         str(REPO_ROOT / "tools/inspect/CheckCatalog.java"),
         str(REPO_ROOT / "tools/inspect/CheckUnitHistory.java"),
         str(REPO_ROOT / "tools/inspect/CheckResumeSave.java"),
         str(REPO_ROOT / "tools/inspect/CheckFog.java"),
         str(REPO_ROOT / "tools/inspect/CheckFogSave.java"),
         str(REPO_ROOT / "tools/inspect/CheckFogWire.java"),
         str(REPO_ROOT / "tools/inspect/CheckPumps.java"),
         str(REPO_ROOT / "tools/inspect/CheckCrafters.java"),
         str(REPO_ROOT / "tools/inspect/CheckThermalRoutes.java"),
         str(REPO_ROOT / "tools/inspect/CheckSeparators.java"),
         str(REPO_ROOT / "tools/inspect/CheckGenerators.java"),
         str(REPO_ROOT / "tools/inspect/CheckReactors.java"),
         str(REPO_ROOT / "tools/inspect/CheckDrills.java"),
         str(REPO_ROOT / "tools/inspect/CheckDrillPower.java"),
         str(REPO_ROOT / "tools/inspect/CheckWeather.java"),
         str(REPO_ROOT / "tools/inspect/CheckObjectives.java"),
         str(REPO_ROOT / "tools/inspect/CheckMapArea.java"),
         str(REPO_ROOT / "tools/inspect/CheckSpawnGroups.java"),
         str(REPO_ROOT / "tools/inspect/CheckBuildingBodies.java"),
         str(REPO_ROOT / "tools/inspect/CheckBuildingPickup.java"),
         str(REPO_ROOT / "tools/inspect/CheckBuildingDrop.java"),
         str(REPO_ROOT / "tools/inspect/CheckMemory.java"),
         str(REPO_ROOT / "tools/inspect/CheckProcessors.java"),
         str(REPO_ROOT / "tools/inspect/CheckLogicIO.java"),
         str(REPO_ROOT / "tools/inspect/CheckUnitBodies.java"),
         str(REPO_ROOT / "tools/inspect/ExportUnitStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportBlockStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportItemStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportEnvironmentStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportFog.java"),
         str(REPO_ROOT / "tools/inspect/ExportProduction.java"),
         str(REPO_ROOT / "tools/inspect/ExportFuel.java"),
         str(REPO_ROOT / "tools/inspect/ExportReactor.java"),
         str(REPO_ROOT / "tools/inspect/ExportDrills.java"),
         str(REPO_ROOT / "tools/inspect/ExportWeather.java"),
         str(REPO_ROOT / "tools/inspect/ExportUnlocks.java"),
         str(REPO_ROOT / "tools/inspect/ExportColorStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportLiquidStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportBulletStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportMountStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportTurretStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportLogicIds.java"),
         str(REPO_ROOT / "tools/inspect/ExportLogicStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportStatusStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportSupportStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportProjectorStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportForce.java"),
         str(REPO_ROOT / "tools/inspect/ExportRegen.java"),
         str(REPO_ROOT / "tools/inspect/ExportRepairStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportDoorStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportShockwave.java"),
         str(REPO_ROOT / "tools/inspect/ExportTransportStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportFieldStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportBarrierStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportPadStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportDriverStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportPayloadStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportConstructionStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportSourceStats.java"),
         str(REPO_ROOT / "tools/inspect/ExportCosts.java"),
         str(REPO_ROOT / "tools/inspect/ExportOreDrops.java"),
         str(REPO_ROOT / "tools/inspect/CheckMining.java"),
         str(REPO_ROOT / "tools/inspect/CheckOrders.java"),
         str(REPO_ROOT / "tools/inspect/CheckMinerFlight.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlayerMining.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlayerMotion.java"),
         str(REPO_ROOT / "tools/inspect/CheckInputs.java"),
         str(REPO_ROOT / "tools/inspect/CheckMechs.java"),
         str(REPO_ROOT / "tools/inspect/CheckWaypoints.java"),
         str(REPO_ROOT / "tools/inspect/CheckFormation.java"),
         str(REPO_ROOT / "tools/inspect/CheckPhysics.java"),
         str(REPO_ROOT / "tools/inspect/CheckCarriers.java"),
         str(REPO_ROOT / "tools/inspect/CheckAirPower.java"),
         str(REPO_ROOT / "tools/inspect/CheckTethers.java"),
         str(REPO_ROOT / "tools/inspect/CheckDummies.java"),
         str(REPO_ROOT / "tools/inspect/CheckAssemblyFlight.java"),
         str(REPO_ROOT / "tools/inspect/CheckAssemblyCycle.java"),
         str(REPO_ROOT / "tools/inspect/CheckCargoFlights.java"),
         str(REPO_ROOT / "tools/inspect/CheckUnitEntry.java"),
         str(REPO_ROOT / "tools/inspect/CheckOrderFlow.java"),
         str(REPO_ROOT / "tools/inspect/CheckAutoPath.java"),
         str(REPO_ROOT / "tools/inspect/CheckAttackOrders.java"),
         str(REPO_ROOT / "tools/inspect/CheckLogicControl.java"),
         str(REPO_ROOT / "tools/inspect/CheckSettings.java"),
         str(REPO_ROOT / "tools/inspect/CheckLogicLocations.java"),
         str(REPO_ROOT / "tools/inspect/CheckLogicOrders.java"),
         str(REPO_ROOT / "tools/inspect/CheckTerrain.java"),
         str(REPO_ROOT / "tools/inspect/CheckFootfalls.java"),
         str(REPO_ROOT / "tools/inspect/CheckTracks.java"),
         str(REPO_ROOT / "tools/inspect/CheckMembership.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlayerHistory.java"),
         str(REPO_ROOT / "tools/inspect/CheckVotes.java"),
         str(REPO_ROOT / "tools/inspect/CheckChat.java"),
         str(REPO_ROOT / "tools/inspect/CheckChatLimits.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlayerNames.java"),
         str(REPO_ROOT / "tools/inspect/CheckNameBans.java"),
         str(REPO_ROOT / "tools/inspect/CheckBeltMotion.java"),
         str(REPO_ROOT / "tools/inspect/CheckStatusTicks.java"),
         str(REPO_ROOT / "tools/inspect/CheckDeath.java"),
         str(REPO_ROOT / "tools/inspect/CheckWrecks.java"),
         str(REPO_ROOT / "tools/inspect/CheckFallingCargo.java"),
         str(REPO_ROOT / "tools/inspect/CheckWreckCombat.java"),
         str(REPO_ROOT / "tools/inspect/CheckRespawn.java"),
         str(REPO_ROOT / "tools/inspect/CheckProjectileMotion.java"),
         str(REPO_ROOT / "tools/inspect/CheckWallContact.java"),
         str(REPO_ROOT / "tools/inspect/CheckSecondary.java"),
         str(REPO_ROOT / "tools/inspect/CheckMounts.java"),
         str(REPO_ROOT / "tools/inspect/CheckBeams.java"),
         str(REPO_ROOT / "tools/inspect/CheckReused.java"),
         str(REPO_ROOT / "tools/inspect/CheckAim.java"),
         str(REPO_ROOT / "tools/inspect/CheckFlights.java"),
         str(REPO_ROOT / "tools/inspect/CheckVolleys.java"),
         str(REPO_ROOT / "tools/inspect/CheckWaveAI.java"),
         str(REPO_ROOT / "tools/inspect/CheckWaveLive.java"),
         str(REPO_ROOT / "tools/inspect/CheckDeployment.java"),
         str(REPO_ROOT / "tools/inspect/CheckTeamCores.java"),
         str(REPO_ROOT / "tools/inspect/CheckBaseParts.java"),
         str(REPO_ROOT / "tools/inspect/CheckBaseGrowth.java"),
         str(REPO_ROOT / "tools/inspect/CheckSquads.java"),
         str(REPO_ROOT / "tools/inspect/CheckSquadOrders.java"),
         str(REPO_ROOT / "tools/inspect/CheckMissileFlight.java"),
         str(REPO_ROOT / "tools/inspect/CheckDefense.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlasma.java"),
         str(REPO_ROOT / "tools/inspect/CheckRepairBeams.java"),
         str(REPO_ROOT / "tools/inspect/CheckTurretStacks.java"),
         str(REPO_ROOT / "tools/inspect/CheckTurretFire.java"),
         str(REPO_ROOT / "tools/inspect/CheckTurretHits.java"),
         str(REPO_ROOT / "tools/inspect/CheckSkirmish.java"),
         str(REPO_ROOT / "tools/inspect/CheckMarch.java"),
         str(REPO_ROOT / "tools/inspect/CheckConvoy.java"),
         str(REPO_ROOT / "tools/inspect/CheckEscort.java"),
         str(REPO_ROOT / "tools/inspect/CheckBattery.java"),
         str(REPO_ROOT / "tools/inspect/CheckDefeat.java"),
         str(REPO_ROOT / "tools/inspect/CheckScathe.java"),
         str(REPO_ROOT / "tools/inspect/CheckForce.java"),
         str(REPO_ROOT / "tools/inspect/CheckCrossfire.java"),
         str(REPO_ROOT / "tools/inspect/CheckMixedDefense.java"),
         str(REPO_ROOT / "tools/inspect/CheckChains.java"),
         str(REPO_ROOT / "tools/inspect/CheckSleeping.java"),
         str(REPO_ROOT / "tools/inspect/CheckGrid.java"),
         str(REPO_ROOT / "tools/inspect/CheckRegen.java"),
         str(REPO_ROOT / "tools/inspect/CheckRepairStations.java"),
         str(REPO_ROOT / "tools/inspect/CheckDoors.java"),
         str(REPO_ROOT / "tools/inspect/CheckLift.java"),
         str(REPO_ROOT / "tools/inspect/CheckRadar.java"),
         str(REPO_ROOT / "tools/inspect/CheckDetonations.java"),
         str(REPO_ROOT / "tools/inspect/CheckSweeps.java"),
         str(REPO_ROOT / "tools/inspect/CheckStationPower.java"),
         str(REPO_ROOT / "tools/inspect/CheckShockwave.java"),
         str(REPO_ROOT / "tools/inspect/CheckShockwavePower.java"),
         str(REPO_ROOT / "tools/inspect/CheckSupportTurrets.java"),
         str(REPO_ROOT / "tools/inspect/CheckProjectors.java"),
         str(REPO_ROOT / "tools/inspect/CheckBelts.java"),
         str(REPO_ROOT / "tools/inspect/CheckDistribution.java"),
         str(REPO_ROOT / "tools/inspect/CheckJunction.java"),
         str(REPO_ROOT / "tools/inspect/CheckBridges.java"),
         str(REPO_ROOT / "tools/inspect/CheckRouting.java"),
         str(REPO_ROOT / "tools/inspect/CheckDucts.java"),
         str(REPO_ROOT / "tools/inspect/CheckCargo.java"),
         str(REPO_ROOT / "tools/inspect/CheckStackLines.java"),
         str(REPO_ROOT / "tools/inspect/CheckUnloader.java"),
         str(REPO_ROOT / "tools/inspect/CheckArea.java"),
         str(REPO_ROOT / "tools/inspect/CheckBarriers.java"),
         str(REPO_ROOT / "tools/inspect/CheckFields.java"),
         str(REPO_ROOT / "tools/inspect/CheckOverlap.java"),
         str(REPO_ROOT / "tools/inspect/CheckPads.java"),
         str(REPO_ROOT / "tools/inspect/CheckDrivers.java"),
         str(REPO_ROOT / "tools/inspect/CheckPayloadDrivers.java"),
         str(REPO_ROOT / "tools/inspect/CheckPayloadLines.java"),
         str(REPO_ROOT / "tools/inspect/CheckPayloadMotion.java"),
         str(REPO_ROOT / "tools/inspect/CheckCollision.java"),
         str(REPO_ROOT / "tools/inspect/CheckPayloadLoaders.java"),
         str(REPO_ROOT / "tools/inspect/CheckPayloadProduction.java"),
         str(REPO_ROOT / "tools/inspect/CheckPayloadSources.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlayerHits.java"),
         str(REPO_ROOT / "tools/inspect/CheckDeathWeapons.java"),
         str(REPO_ROOT / "tools/inspect/CheckBurst.java"),
         str(REPO_ROOT / "tools/inspect/CheckBuildingDeath.java"),
         str(REPO_ROOT / "tools/inspect/CheckFires.java"),
         str(REPO_ROOT / "tools/inspect/CheckSpills.java"),
         str(REPO_ROOT / "tools/inspect/CheckPuddles.java"),
         str(REPO_ROOT / "tools/inspect/CheckSensors.java"),
         str(REPO_ROOT / "tools/inspect/CheckProperties.java"),
         str(REPO_ROOT / "tools/inspect/CheckUnitProperties.java"),
         str(REPO_ROOT / "tools/inspect/CheckPilotProperties.java"),
         str(REPO_ROOT / "tools/inspect/CheckQueries.java"),
         str(REPO_ROOT / "tools/inspect/CheckLogicRounds.java"),
         str(REPO_ROOT / "tools/inspect/CheckMarkers.java"),
         str(REPO_ROOT / "tools/inspect/CheckTime.java"),
         str(REPO_ROOT / "tools/inspect/CheckTileLayers.java"),
         str(REPO_ROOT / "tools/inspect/CheckMapEdits.java"),
         str(REPO_ROOT / "tools/inspect/CheckJoinEntities.java"),
         str(REPO_ROOT / "tools/inspect/CheckPowerGrid.java"),
         str(REPO_ROOT / "tools/inspect/CheckSetCargo.java"),
         str(REPO_ROOT / "tools/inspect/CheckAvatarCargo.java"),
         str(REPO_ROOT / "tools/inspect/ExportNavigation.java"),
         str(REPO_ROOT / "tools/inspect/CheckPathfinder.java"),
         str(REPO_ROOT / "tools/inspect/CheckPayloadDump.java"),
         str(REPO_ROOT / "tools/inspect/InspectBulletCollision.java"),
         str(REPO_ROOT / "tools/inspect/InspectUnitProduction.java"),
         str(REPO_ROOT / "tools/inspect/CheckUnitReload.java"),
         str(REPO_ROOT / "tools/inspect/CheckReconstructorSnapshots.java"),
         str(REPO_ROOT / "tools/inspect/CheckSupportSnapshots.java"),
         str(REPO_ROOT / "tools/inspect/CheckRepairOrders.java"),
         str(REPO_ROOT / "tools/inspect/CheckBuilderOrders.java"),
         str(REPO_ROOT / "tools/inspect/CheckCoreBuilders.java"),
         str(REPO_ROOT / "tools/inspect/CheckBuildTower.java"),
         str(REPO_ROOT / "tools/inspect/CheckTowerSave.java"),
         str(REPO_ROOT / "tools/inspect/CheckPrebuild.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlanOverlap.java"),
         str(REPO_ROOT / "tools/inspect/CheckLogicBuilders.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlacement.java"),
         str(REPO_ROOT / "tools/inspect/CheckReplacement.java"),
         str(REPO_ROOT / "tools/inspect/CheckCoreUpgrades.java"),
         str(REPO_ROOT / "tools/inspect/CheckCoreStorage.java"),
         str(REPO_ROOT / "tools/inspect/CheckCoreRegions.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlacementUnits.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlayerSites.java"),
         str(REPO_ROOT / "tools/inspect/CheckPlayerQueue.java"),
         str(REPO_ROOT / "tools/inspect/InspectBlockPlacement.java"),
         str(REPO_ROOT / "tools/inspect/CheckAssistOrders.java"),
         str(REPO_ROOT / "tools/inspect/CheckLiquidCrafterSnapshots.java"),
         str(REPO_ROOT / "tools/inspect/CheckOxynoeRepair.java"),
         str(REPO_ROOT / "tools/inspect/CheckAssemblerSemantics.java"),
         str(REPO_ROOT / "tools/inspect/TraceNavanax.java"),
         str(REPO_ROOT / "tools/inspect/TraceNavanaxLasers.java"),
         str(REPO_ROOT / "tools/inspect/CheckMissileGuidance.java"),
         str(REPO_ROOT / "tools/inspect/CheckMissileMetadata.java"),
         str(REPO_ROOT / "tools/inspect/ExportBlockUnderBullets.java"),
         str(REPO_ROOT / "tools/inspect/InspectUnitMovement.java"),
         str(REPO_ROOT / "tools/inspect/CheckDelayedWeaponOrigin.java"),
         str(REPO_ROOT / "tools/inspect/CheckMissileProximity.java"),
         str(REPO_ROOT / "tools/inspect/ExportUnitTargetPriority.java")],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        fail(f"javac ProbeSave159:\n{res.stderr}")


def run_probe(jar: Path, *args: str) -> None:
    res = subprocess.run(
        ["java", "-cp", f"{jar}:{TOOLS_CLASSES}", "ProbeSave159", *args],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        fail(f"ProbeSave159 {' '.join(args)}:\n{res.stdout}\n{res.stderr}")
    print(res.stdout.strip())


def fixture_command(test: str) -> list[str]:
    # Each CI worker receives the same libtest executable from this run.
    runner = os.environ.get("OXIDE_FIXTURE_RUNNER")
    if runner:
        return [runner, test, "--test-threads=1"]
    return ["cargo", "test", "--lib", test, "--", "--test-threads=1"]


def check_fixture(jar: Path, directory: Path, env_key: str, tests: list[str],
                  probe: str, marker: str, *, readback_key: str | None = None,
                  server: Path | None = None) -> None:
    env = dict(os.environ, CARGO_TERM_COLOR="never", **{env_key: str(directory)})
    if env_key == "OXIDE_BASE_FIXTURES":
        env["OXIDE_BASE_JAR"] = str(jar)

    def run_test(test: str) -> None:
        generated = subprocess.run(
            fixture_command(test),
            cwd=REPO_ROOT, env=env, capture_output=True, text=True,
        )
        if generated.returncode or "1 passed; 0 failed" not in generated.stdout:
            fail(f"{test} fixture generation failed:\n{generated.stdout}\n{generated.stderr}")

    for test in tests:
        run_test(test)
    # The two official editions consume the same bytes generated by Rust.
    # A readback check must pass for each edition before the next overwrites it.
    editions = [("desktop", jar)]
    if server is not None:
        editions.append(("server", server))
    # Keep the all-map replay bounded even on hosts where the JVM sizes
    # its heap for physical RAM instead of the container's memory quota.
    options = ["-Xmx1250m"] if probe == "CheckCatalog" else []
    for edition, artifact in editions:
        checked = subprocess.run(
            ["java", *options, "-cp", f"{artifact}{os.pathsep}{TOOLS_CLASSES}", probe, str(directory)],
            capture_output=True, text=True,
        )
        if checked.returncode or marker not in checked.stdout:
            fail(f"{edition} {probe} failed:\n{checked.stdout}\n{checked.stderr}")
        print(f"[{edition}] {checked.stdout.strip()}")
        if readback_key:
            env[readback_key] = str(directory)
            for test in tests:
                run_test(test)
            print(f"OK Rust readback of {edition} {probe} output")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--previous", action="store_true")
    parser.add_argument("--check-manifest", action="store_true")
    parser.add_argument("--server-jar", type=Path, help="also replay fixture tests on server-release.jar")
    parser.add_argument("--list-shards", action="store_true", help="print the complete CI matrix as JSON")
    parser.add_argument("--shard", choices=SHARDS, help="run one part of the suite (default: all)")
    args = parser.parse_args()
    if args.list_shards:
        print(json.dumps(SHARDS))
        return 0
    section = "previous" if args.previous else "target"
    release = REPO_ROOT / "compat/current.toml"
    target = target_from_file(release, section)
    key = "MINDUSTRY_PREVIOUS_JAR" if args.previous else "MINDUSTRY_CURRENT_JAR"
    jar = os.environ.get(key)
    if not args.previous and not jar:
        jar = os.environ.get("MINDUSTRY_DESKTOP_JAR")
    if not jar:
        fail(f"Set {key}")
    jar_path = Path(jar).resolve()
    try:
        identity = verify_current_jar(jar_path, target)
    except ReleaseResolutionError as exc:
        fail(str(exc))
    print(f"JAR identity OK for {target.build} sha={identity.sha256}", flush=True)
    server = None
    if args.server_jar is not None:
        server = args.server_jar.resolve()
        try:
            headless = verify_current_jar(server, target_from_file(release, section, server=True))
        except ReleaseResolutionError as exc:
            fail(str(exc))
        print(f"Server identity OK for {target.build} sha={headless.sha256}", flush=True)
    tables = args.shard in (None, "tables")
    if tables and args.check_manifest:
        subprocess.run([
            sys.executable, "tools/mindustry_manifest.py",
            "--build", target.build, "--jar", str(jar_path),
            "--source-ref", target.source_tag, "--source-commit", target.source_commit,
            "--check",
        ], cwd=REPO_ROOT, check=True)
    compile_probe(jar_path)
    if tables:
        check_tables(jar_path, args.previous)
    if args.shard != "tables":
        check_fixtures(jar_path, target, args, server)
    if tables:
        check_saves_and_logic(jar_path)
    scope = f" ({args.shard})" if args.shard else ""
    print(f"== JAR behavioral probes PASSED for Build {target.build}{scope} ==")
    return 0


def check_tables(jar_path: Path, previous: bool) -> None:
    counts = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "ExportContentCounts"],
        capture_output=True, text=True,
    )
    if counts.returncode or counts.stdout != (REPO_ROOT / "src/game/content_counts.tsv").read_text():
        fail(f"TypeIO content bounds differ from initialized JAR: {counts.stderr}")
    print("OK initialized TypeIO content bounds")
    collision = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "InspectBulletCollision"],
        capture_output=True, text=True,
    )
    expected = (REPO_ROOT / "src/game/bullet_collision.tsv").read_text(encoding="utf-8")
    rows = lambda text: [line for line in text.splitlines() if line and line[0].isdigit()]
    if collision.returncode or rows(collision.stdout) != rows(expected):
        fail(f"BulletType collision table differs from initialized target JAR:\n{collision.stderr}")
    print("OK initialized BulletType collision table")
    production = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "InspectUnitProduction"],
        capture_output=True, text=True,
    )
    expected = (REPO_ROOT / "src/game/unit_production.tsv").read_text(encoding="utf-8")
    if production.returncode or rows(production.stdout) != rows(expected):
        fail(f"Unit production recipes differ from initialized target JAR:\n{production.stderr}")
    print("OK initialized unit production recipes and input capacities")
    reload_check = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "CheckUnitReload"],
        capture_output=True, text=True,
    )
    if reload_check.returncode or "OK initialized unit reloads mounts=20" not in reload_check.stdout:
        fail(f"Unit reload probe failed:\n{reload_check.stdout}\n{reload_check.stderr}")
    print(reload_check.stdout.strip())

    under_bullets = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "ExportBlockUnderBullets"],
        capture_output=True, text=True,
    )
    if under_bullets.returncode or under_bullets.stdout != (REPO_ROOT / "src/game/block_under_bullets.tsv").read_text():
        fail(f"Block underBullets table differs from target JAR:\n{under_bullets.stderr}")
    print("OK initialized block underBullets table")
    movement = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "InspectUnitMovement"],
        capture_output=True, text=True,
    )
    if movement.returncode or movement.stdout != (REPO_ROOT / "src/game/unit_movement.tsv").read_text():
        fail(f"Unit movement table differs from initialized target JAR:\n{movement.stderr}")
    print("OK initialized unit movement table")
    placement = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "InspectBlockPlacement"],
        capture_output=True, text=True,
    )
    if placement.returncode or placement.stdout != (REPO_ROOT / "src/game/block_placement.tsv").read_text():
        fail(f"Placement rules differ from initialized target JAR. {placement.stderr}")
    print("OK initialized placement groups")
    for exporter, table in (("ExportFog", "fog"), ("ExportFuel", "fuel"), ("ExportReactor", "reactor"), ("ExportDrills", "drilling"), ("ExportWeather", "weather"), ("ExportUnlocks", "unlocks"), ("ExportProduction", "production_stats"), ("ExportEnvironmentStats", "environment_stats")):
        generated = subprocess.run(
            ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", exporter],
            capture_output=True, text=True,
        )
        if generated.returncode or generated.stdout != (REPO_ROOT / f"src/game/{table}.tsv").read_text():
            fail(f"{table} differs from initialized target JAR. {generated.stderr}")
        print(f"OK initialized {table} table")
    for family in ("block_requirements", "block_build_times", "unit_requirements"):
        costs = subprocess.run(
            ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "ExportCosts", family],
            capture_output=True, text=True,
        )
        if costs.returncode or costs.stdout != (REPO_ROOT / f"src/game/{family}.tsv").read_text():
            fail(f"{family} differ from initialized target JAR: {costs.stderr}")
        print(f"OK initialized {family}")
    for family in ("Unit", "Block", "Environment", "Logic", "Status", "Support", "Projector", "Force", "Regen", "Repair", "Door", "Shockwave", "Transport", "Field", "Barrier", "Pad", "Driver", "Payload", "Construction", "Source", "Item", "Color", "Liquid", "Bullet", "Mount", "Turret", "Barrel", "Ordnance"):
        exporter = [f"Export{family}Stats"]
        if family in ("Force", "Regen", "Shockwave"):
            exporter = [f"Export{family}"]
        if family in ("Barrel", "Ordnance"):
            exporter = ["ExportTurretStats", family.lower()]
        stats = subprocess.run(
            ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", *exporter],
            capture_output=True, text=True,
        )
        source = REPO_ROOT / f"src/game/{family.lower()}_stats.tsv"
        if family == "Transport" and previous:
            source = REPO_ROOT / "src/game/transport1605_stats.tsv"
        if stats.returncode or stats.stdout != source.read_text():
            fail(f"{family} statistics differ from initialized target JAR: {stats.stderr}")
        print(f"OK initialized {family} statistics")
    ids = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "ExportLogicIds"],
        capture_output=True, text=True,
    )
    if ids.returncode or ids.stdout != (REPO_ROOT / "src/game/logic_ids.tsv").read_text():
        fail(f"Logic indices differ from initialized target JAR: {ids.stderr}")
    print("OK initialized logic lookup tables")
    navigation = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "ExportNavigation"],
        capture_output=True, text=True,
    )
    if navigation.returncode or navigation.stdout != (REPO_ROOT / "src/game/block_navigation.tsv").read_text():
        fail(f"Navigation terrain differs from initialized target JAR: {navigation.stderr}")
    print("OK initialized terrain navigation table")
    drops = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "ExportOreDrops"],
        capture_output=True, text=True,
    )
    if drops.returncode or drops.stdout != (REPO_ROOT / "src/game/ore_drops.tsv").read_text():
        fail(f"Ore drops differ from initialized JAR: {drops.stderr}")
    print("OK initialized ore drops and hardness")
    priority = subprocess.run(
        ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", "ExportUnitTargetPriority"],
        capture_output=True, text=True,
    )
    if priority.returncode or priority.stdout != (REPO_ROOT / "src/game/unit_target_priority.tsv").read_text():
        fail(f"Unit target priority table differs from target JAR:\n{priority.stderr}")
    print("OK initialized unit target priority table")



    for test in ["export_liquid_crafter_current_jar_fixtures",
                 "export_electrolyzer_prediction_across_snapshot_fixtures"]:
        generated = subprocess.run(
            fixture_command(test),
            cwd=REPO_ROOT, capture_output=True, text=True,
        )
        if generated.returncode or "1 passed; 0 failed" not in generated.stdout:
            fail(f"Liquid fixture generation failed:\n{generated.stdout}\n{generated.stderr}")
    for probe, probe_args, marker in [
        ("CheckLiquidCrafterSnapshots", [str(REPO_ROOT / "target/liquid-crafter-fixtures")], "LIQUID_CRAFTER_ORACLE_PASS"),
        ("CheckOxynoeRepair", [], "OXYNOE_REPAIR_WEAPON_ORACLE_PASS"),
        ("TraceNavanax", [], "OK TraceNavanax "),
        ("TraceNavanaxLasers", [], "OK TraceNavanaxLasers "),
        ("CheckMissileGuidance", [], "OK MissileAI owner aim delay, turn rate and acceleration"),
        ("CheckDelayedWeaponOrigin", [], "OK Weapon.bullet re-evaluates live muzzle/aim and cancels removed shooter"),
        ("CheckMissileProximity", [], "OK MissileAI proximity acquisition cases=42"),
        ("CheckMissileMetadata", [str(REPO_ROOT / "src/game/unit_missiles.tsv")], "OK initialized missile metadata rows=7"),
    ]:
        checked = subprocess.run(
            ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", probe, *probe_args],
            capture_output=True, text=True,
        )
        if checked.returncode or marker not in checked.stdout:
            fail(f"{probe} failed:\n{checked.stdout}\n{checked.stderr}")
        print(checked.stdout.strip())


def check_fixtures(jar_path, target, args, server) -> None:
    # The full catalog alone replays 114 worlds. Keep it on its own worker.
    groups = cycle(FIXTURE_SHARDS)
    selected = 0

    def fixture_probe(jar, directory, key, tests, probe, marker, **kwargs):
        nonlocal selected
        group = "maps" if probe == "CheckCatalog" else next(groups)
        if args.shard is None or args.shard == group:
            check_fixture(jar, directory, key, tests, probe, marker, server=server, **kwargs)
            selected += 1

    with tempfile.TemporaryDirectory(prefix="jar-probes-") as tmp:
        tmp_path = Path(tmp)
        fixture_probe(jar_path, tmp_path, "OXIDE_RESUME_FIXTURES", [
            "native_msav_keeps_clocks_resources_and_named_statistics_through_official_saves",
        ], "CheckResumeSave", f"OK resume build={target.build} wave=18 tick=1257.25 countdown=76.125 copper=299 counters=11",
            readback_key="OXIDE_RESUME_READBACK")
        with zipfile.ZipFile(jar_path) as archive:
            (tmp_path / "canyon.msav").write_bytes(archive.read("maps/default/canyon.msav"))
            catalog = tmp_path / "catalog"
            catalog.mkdir()
            names = sorted(name for name in archive.namelist()
                           if name.startswith("maps/") and name.endswith(".msav"))
            (catalog / "catalog.txt").write_text("\n".join(names) + "\n", encoding="utf-8")
            for index, name in enumerate(names):
                (catalog / f"{index}.msav").write_bytes(archive.read(name))
        fixture_probe(jar_path, tmp_path, "OXIDE_HISTORY_FIXTURES", [
            "every_registered_unit_loads_all_its_historical_entity_bodies",
        ], "CheckUnitHistory", f"OK unit history build={target.build} types=70 classes=25 bodies=532")
        fixture_probe(jar_path, catalog, "OXIDE_CATALOG_FIXTURES", [
            "every_stock_map_can_resume_save_and_send_a_client_world",
        ], "CheckCatalog", f"OK catalog build={target.build} maps=114 tiles=19586152 buildings=718732")
        fixture_probe(jar_path, tmp_path, "OXIDE_CANYON_FIXTURES", [
            "legacy_canyon_reconstructs_an_entire_nucleus_and_survives_a_current_save",
        ], "CheckCanyonSave", f"OK canyon build={target.build} tiles=62500 footprint=25 items=20000 versions=2,13")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "armored_conveyor_progress_across_requested_snapshot",
        ], "CheckArmoredConveyor", f"OK armored conveyor client={target.build} ticks=480")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "partial_construct_reverses_on_tick_481_and_preserves_breaking_plan",
        ], "CheckPartialBuild", "OK partial build ticks=481 remote break and resources")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "joining_replays_autonomous_sites_and_actual_builder_refs_before_snapshot",
        ], "CheckBuilderReplay", f"OK builder replay build={target.build} packets=7 sites=5")
        fixture_probe(jar_path, tmp_path, "OXIDE_ASSEMBLER_FIXTURE_DIR", [
            "assembler_progress_and_typed_payloads_survive_480_tick_snapshot_window",
            "assembler_received_unit_and_block_payloads_have_complete_in_transit_snapshots",
            "assembler_module_in_transit_snapshots_and_actual_json_checkpoint_keep_payloads",
        ], "CheckAssemblerSemantics", "ASSEMBLER_CLIENT_480_TICKS_SNAPSHOT_PASS")
        fixture_probe(jar_path, tmp_path, "OXIDE_RECONSTRUCTOR_FIXTURE_DIR", [
            "survival_conveyor_delivery_reconstructor_consumes_power_from_actual_payload",
            "reconstructor_supply_limits_inputs_and_liquids_across_480_ticks",
            "f03_unit_factory_plan_minus_one_deselects",
        ], "CheckReconstructorSnapshots", "OK reconstructor complete snapshots")
        fixture_probe(jar_path, tmp_path, "OXIDE_RECONSTRUCTOR_FIXTURE_DIR", [
            "factory_ban_survives_snapshot_checkpoint_and_msav",
            "puddles_survive_the_json_checkpoint_round_trip",
            "factory_two_rallies_cross_door_cap_checkpoint_snapshot_and_full_save",
            "msav_assembler_roundtrip_all_plans_keeps_progress_payloads_drones_and_rally",
        ], "CheckWorldSave", "OK full MSAV assembler tiers=6")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "fog_sources_reveal_exact_disks_at_edges_and_keep_moved_unit_history",
        ], "CheckFog", f"OK fog build={target.build} cases=185 maps=395 cells=8190720 radar=1200")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "fog_exploration_survives_a_checkpoint_msav_and_late_join_without_the_scout",
        ], "CheckFogSave", f"OK fog persistence build={target.build} teams=2 MSAV and NetworkIO")
        fixture_probe(jar_path, tmp_path, "OXIDE_GRID_FIXTURES", [
            "power_connections_for_every_initialized_pair_include_idle_consumers",
        ], "CheckPowerGrid", f"OK power grid build={target.build} blocks=129 pairs=83205 connected=29115")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "world_transfer_contains_visible_units_hazards_and_weather_before_the_first_snapshot",
        ], "CheckJoinEntities", f"OK join entities build={target.build} worlds=5 units=83 "
           "types=68 blocks=2 hazards=10 weather=5")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "fog_wire_scouts_and_player_cross_sight_and_shoot_in_darkness",
        ], "CheckFogWire", f"OK fog network build={target.build} ticks=180 packets=454 hidden=246 returns=12 firing=28")
        fixture_probe(jar_path, tmp_path, "OXIDE_PUMP_FIXTURES", [
            "pumping_tracks_fuel_terrain_power_capacity_and_item_clock_across_snapshots",
        ], "CheckPumps", f"OK pumps build={target.build} cases=60 ticks=32400 snapshots=360")
        fixture_probe(jar_path, tmp_path, "OXIDE_CRAFT_FIXTURES", [
            "crafters_match_item_stacks_liquid_rates_attribute_output_and_mid_cycle_snapshots",
        ], "CheckCrafters", f"OK crafters build={target.build} cases=90 ticks=64800 snapshots=540 reloads=90")
        fixture_probe(jar_path, tmp_path, "OXIDE_HEAT_FIXTURES", [
            "thermal_routes_follow_rotation_partial_overlap_reverse_order_and_cycles",
        ], "CheckThermalRoutes", f"OK thermal build={target.build} cases=12 ticks=7200 snapshots=270 reloads=54")
        fixture_probe(jar_path, tmp_path, "OXIDE_SEPARATOR_FIXTURES", [
            "separator_material_sequence_tracks_tile_seed_block_snapshots_and_save_versions",
        ], "CheckSeparators", f"OK separation build={target.build} cases=20 ticks=21600 snapshots=180 reloads=40 drops=817")
        fixture_probe(jar_path, tmp_path, "OXIDE_SPAWN_FIXTURES", [
            "stock_and_edited_wave_groups_match_counts_shields_and_rejoin",
        ], "CheckSpawnGroups", f"OK spawns build={target.build} cases=9 groups=68 waves=6534 entries=12621 units=133875")
        fixture_probe(jar_path, tmp_path, "OXIDE_AREA_FIXTURES", [
            "map_area_traces_rules_packets_block_resets_and_bounded_unit_motion",
        ], "CheckMapArea", f"OK map area build={target.build} cases=8 steps=112 packets=72 buildings=1120 motions=4032")
        fixture_probe(jar_path, tmp_path, "OXIDE_OBJECTIVE_FIXTURES", [
            "objective_graph_tracks_live_statistics_flags_scripts_dependencies_and_reload",
        ], "CheckObjectives", f"OK objectives build={target.build} cases=16 ticks=1728 completions=320 flags=34 states=43200 reloads=80")
        fixture_probe(jar_path, tmp_path, "OXIDE_WEATHER_FIXTURES", [
            "weather_schedule_logic_sensors_wind_opacity_and_native_bodies",
        ], "CheckWeather", f"OK weather build={target.build} cases=42 ticks=21840 calls=42 snapshots=14432 reloads=233 hits=156")
        fixture_probe(jar_path, tmp_path, "OXIDE_FORCE_FIXTURES", [
            "projector_absorption_recovery_logic_and_reload_follow_live_consumers",
        ], "CheckForce", f"OK force build={target.build} cases=16 ticks=38400 absorbed=4978 blasts=183 broken=27064 residual=21090 snapshots=480 reloads=24")
        fixture_probe(jar_path, tmp_path, "OXIDE_FORCE_FIXTURES", [
            "crossfire_reaches_overlapping_projectors_before_physical_bullets_move",
        ], "CheckCrossfire", f"OK crossfire build={target.build} cases=8 ticks=5760 shots=3428 absorbed=1677 frames=67906 broken=1830")
        fixture_probe(jar_path, tmp_path, "OXIDE_DRILL_FIXTURES", [
            "drill_power_matches_idle_empty_boosted_disabled_and_battery_graphs",
        ], "CheckDrillPower", f"OK drill power build={target.build} graphs=240")
        fixture_probe(jar_path, tmp_path, "OXIDE_DRILL_FIXTURES", [
            "drill_trace_checks_mixed_ore_batches_wall_lanes_and_consumer_state",
        ], "CheckDrills", f"OK drills build={target.build} cases=80 ticks=76800 snapshots=640 reloads=80 delivered=1224")
        fixture_probe(jar_path, tmp_path, "OXIDE_REACTOR_FIXTURES", [
            "reactor_trace_checks_temperature_coolant_restart_and_failure_tick",
        ], "CheckReactors", f"OK reactors build={target.build} cases=32 ticks=24866 snapshots=202 reloads=48 failures=8")
        fixture_probe(jar_path, tmp_path, "OXIDE_GENERATOR_FIXTURES", [
            "generator_trace_compares_burn_filters_inputs_solar_and_thermal_state",
        ], "CheckGenerators", f"OK generators build={target.build} cases=60 ticks=57600 snapshots=480 reloads=120")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "initialized_buildings_consume_the_complete_sync_and_msav_body",
            "nested_buildings_preserve_unframed_cargo_and_reject_truncation",
        ], "CheckBuildingBodies", f"OK building bodies build={target.build} frames=1704 nested=852 chains=8")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "typed_memory_preserves_objects_numbers_and_permissions_across_480_ticks",
        ], "CheckMemory", f"OK typed memory build={target.build} ticks=1440 reads=4320 saves=24")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "live_logic_builds_keep_execution_and_absolute_save_links_across_480_ticks",
            "sync_instruction_sends_typed_variables_by_executor_id_only_when_requested",
        ], "CheckProcessors", f"OK logic processors build={target.build} ticks=1920 reloads=4 sync=4")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "logic_io_matches_packed_canvases_messages_and_displays_after_reload",
        ], "CheckLogicIO", f"OK logic I/O build={target.build} pixels=960 text=228 displays=3 switches=2")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "all_unit_classes_preserve_complete_save_and_sync_bodies",
        ], "CheckUnitBodies", "OK unit bodies types=70 complete save and sync",
            readback_key="OXIDE_OFFICIAL_UNIT_BODIES")
        fixture_probe(jar_path, tmp_path, "OXIDE_DUMP_FIXTURES", [
            "unit_payload_dump_matches_solidity_front_offset_bounds_and_occupancy",
        ], "CheckPayloadDump", "OK UnitPayload.dump cases=2100")
        fixture_probe(jar_path, tmp_path, "OXIDE_PATH_FIXTURES", [
            "pathfinder_costs_and_first_steps_cover_every_tile_before_and_after_refresh",
        ], "CheckPathfinder", "OK Pathfinder + ControlPathfinder live fields=48 cells=76800")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "logic_item_transfers_match_shared_timers_team_range_and_capacity",
        ], "CheckLogicControl", "OK LExecutor transfers=648")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "logic_sensor_values_match_initialized_entities_and_content",
        ], "CheckSensors", "OK LExecutor sensors=15574")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "building_properties_use_live_stacks_fluids_shields_and_batteries",
            "shared_setprop_reads_one_inventory_through_cores_and_linked_storage",
        ], "CheckProperties", f"OK properties build={target.build} stacks=37224 fluids=21714 energy=846 shields=4 enabled=282 shared=22176")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "unit_properties_preserve_dynamic_fields_and_status_durations_in_seconds",
        ], "CheckUnitProperties", f"OK unit properties build={target.build} units=70 dynamic=210 durations=6440 teams=490")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "privileged_writes_keep_the_pilot_and_each_controlled_body_in_sync",
        ], "CheckPilotProperties", f"OK pilot properties build={target.build} cases=66 ships=6 teams=264")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "processor_region_queries_match_tree_order_team_filters_and_aliases",
            "fetch_uses_insertion_order_and_only_typed_filters",
        ], "CheckQueries", f"OK queries build={target.build} queries=1008 hits=5502 fetches=720")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "world_processor_rounds_resolve_every_mount_and_turret_ammunition",
        ], "CheckLogicRounds", f"OK logic rounds build={target.build} rounds=627 missiles=21 sensors=35739")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "marker_edits_survive_checkpoint_msav_and_join_with_localized_text",
        ], "CheckMarkers", f"OK markers build={target.build} programs=41 objects=887 saved=32 joined=31")
        fixture_probe(jar_path, tmp_path, "OXIDE_TIME_FIXTURES", [
            "logic_globals_and_simulation_timers_share_fractional_steps_after_load",
        ], "CheckTime", f"OK clock build={target.build} frames=16384 globals=81920")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "processor_layer_edits_replace_footprints_and_persist_ore_clearing",
        ], "CheckTileLayers", f"OK layers build={target.build} programs=926 cells=37966 packets=128")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "live_maps_keep_terrain_data_building_modules_and_pending_work_without_mutation",
            "bundled_maps_stream_with_current_ids_and_one_body_per_center",
        ], "CheckMapEdits", f"OK map edits build={target.build} loads=3 cells=3072 "
           "maps=5 mapCells=547936 centers=2562")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "processor_payload_type_pushes_pops_and_checks_all_items_for_eight_carriers",
        ], "CheckSetCargo", f"OK set cargo build={target.build} attempts=8272 added=3093 buildings=2648 units=445 removed=5855")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "erekir_core_hold_survives_pickup_drop_and_synchronized_player_bodies",
        ], "CheckAvatarCargo", f"OK avatar cargo build={target.build} frames=27 loaded=21 walls=48")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "logic_locations_and_tile_layers_match_bound_units_teams_and_visibility",
        ], "CheckLogicLocations", "OK LExecutor locate and getBlock=720")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "logic_movement_mining_boost_and_aim_survive_interleaved_orders",
            "logic_mono_keeps_mining_in_flight_for_480_ticks",
        ], "CheckLogicOrders", "OK LogicAI flight+mining ticks=480")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "terrain_movement_matches_all_entities_and_elevation_thresholds",
            "shoreline_contacts_include_treads_legs_and_large_mechs",
            "recovery_while_lifting_and_drowning_remove_unit_on_the_exact_tick",
            "arc_gameplay_random_streams_match_signed_seeds_and_resume",
            "walkers_cross_two_channels_with_seeded_stride_phases",
        ], "CheckTerrain", "OK crossing channels walkers=10 ticks=480")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "heavy_walkers_hit_grounded_enemies_and_break_scenery_on_foot_contact",
        ], "CheckFootfalls", f"OK footfalls build={target.build} ticks=5400 contacts=138 cleared=398 max-error=0.0")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "treads_crush_fragile_enemies_walls_and_props_while_crawlers_follow_motion",
        ], "CheckTracks", f"OK tracks build={target.build} ticks=10080 comparisons=157920 destroyed=266")
        fixture_probe(jar_path, tmp_path, "OXIDE_STATUS_FIXTURES", [
            "every_pair_of_status_effects_updates_shields_health_and_multipliers_in_order",
        ], "CheckStatusTicks", f"OK status ticks build={target.build} units=6 pairs=484 frames=130680")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "scepter_flight_hits_and_lightning_follow_the_entity_collision_phase",
            "reign_fragments_do_not_repeat_when_a_piercing_round_expires",
        ], "CheckBurst", f"OK Scepter flight and contacts build={target.build} ticks=37")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "pvp_projectiles_hit_the_live_core_ship_or_the_intervening_wall",
        ], "CheckPlayerHits", f"OK PvP trajectories build={target.build}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "legacy_units_fire_authoritative_volleys_over_complete_attack_cycles",
        ], "CheckVolleys", f"OK wave volleys build={target.build} ticks=3060 shots=325")
        fixture_probe(jar_path, tmp_path, "OXIDE_WAVE_FIXTURES", [
            "wave_controllers_track_chassis_mounts_flag_priorities_and_escorts",
        ], "CheckWaveAI", f"OK wave AI build={target.build} routes=162 ticks=77347 shots=103277 triggers=2")
        fixture_probe(jar_path, tmp_path, "OXIDE_WAVE_FIXTURES", [
            "mobile_wave_attackers_launch_after_steering_and_apply_instant_damage",
        ], "CheckWaveLive", f"OK mobile volleys build={target.build} routes=45 ticks=16200 launches={1219 if target.build == '160.9' else 1216} missiles=6")
        fixture_probe(jar_path, tmp_path, "OXIDE_WAVE_FIXTURES", [
            "wave_origins_group_loadouts_controller_timers_and_spawn_effect_packets",
            "wave_shockwave_clears_every_hostile_cell_before_the_next_tick",
            "latum_death_places_renale_with_independent_heading_and_controller_clocks",
        ], "CheckDeployment", f"OK wave deployment build={target.build} cases=22 units=2612 children=160 puddles=882 cleared=73")
        fixture_probe(jar_path, tmp_path, "OXIDE_BASE_FIXTURES", [
            "base_designs_sort_anchors_rotate_multiblocks_and_transform_relative_links",
        ], "CheckBaseParts", f"OK base designs build={target.build} parts=168 tiles=50680")
        fixture_probe(jar_path, tmp_path, "OXIDE_BASE_FIXTURES", [
            "base_growth_queues_complete_designs_and_reserves_a_ground_route",
        ], "CheckBaseGrowth", f"OK base growth build={target.build} cases=72 ticks=25920 routes=36 designs=1097 tiles=47635")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "team_core_rules_refill_respawn_and_respect_pvp_and_editor",
        ], "CheckTeamCores", f"OK team rules build={target.build} cases=84 ticks=72072 units=157467 stocks=192192 packets=150")
        fixture_probe(jar_path, tmp_path, "OXIDE_SQUAD_FIXTURES", [
            "squad_controller_priorities_defense_mobilization_and_core_clocks",
        ], "CheckSquads", f"OK squads build={target.build} cases=224 ticks=49536 decisions=416 orders=672 weights=624")
        fixture_probe(jar_path, tmp_path, "OXIDE_SQUAD_FIXTURES", [
            "squad_orders_drive_actual_command_ai_until_engagement_or_abandonment",
        ], "CheckSquadOrders", f"OK squad orders build={target.build} routes=54 ticks=35640 moving=26964 rejected=15")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "launched_missiles_follow_moving_aim_until_expiry_or_shooter_loss",
        ], "CheckMissileFlight", f"OK missile flights build={target.build} routes=28 frames=6130")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "all_initialized_turrets_track_live_reload_barrels_consumption_and_launches",
        ], "CheckTurretFire", f"OK turret firing build={target.build} ticks=56280")
        fixture_probe(jar_path, tmp_path, "OXIDE_ADMIN_FIXTURES", [
            "membership_changes_bind_to_the_admitted_client_after_reload",
        ], "CheckMembership", f"OK membership build={target.build} checks=288 granted=18 allowed=62")
        fixture_probe(jar_path, tmp_path, "OXIDE_LIMIT_FIXTURES", [
            "chat_limits_separate_transport_commands_and_shared_text_history",
        ], "CheckChatLimits", f"OK chat limits build={target.build} cases=10 attempts=68 "
            "delivered=41 warnings=19 floods=4 kicks=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_CHAT_FIXTURES", [
            "client_commands_route_colored_chat_and_private_usage_to_confirmed_recipients",
        ], "CheckChat", f"OK chat build={target.build} commands=568 recipients=1096 team=1024 admin=32 private=40")
        fixture_probe(jar_path, tmp_path, "OXIDE_VOTE_FIXTURES", [
            "client_votes_match_command_feedback_and_results_through_timeout",
            "private_vote_reply_uses_null_chat_metadata_and_reaches_only_the_sender",
        ], "CheckVotes", f"OK votes build={target.build} scenarios=61 commands=149 replies=27 "
            "broadcasts=243 kicks=12 timeouts=49")
        fixture_probe(jar_path, tmp_path, "OXIDE_ADMIN_FIXTURES", [
            "player_history_queries_and_privileged_trace_match_across_renames_and_restarts",
        ], "CheckPlayerHistory", f"OK player history build={target.build} joins=127 kicks=4 profiles=4 "
            f"names={106 if target.build == '160.9' else 125} queries=60 bytes={628 if target.build == '160.9' else 618}")
        fixture_probe(jar_path, tmp_path, "OXIDE_ADMIN_FIXTURES", [
            "packet_names_keep_utf16_limits_and_color_markup_through_fix_and_lookup",
        ], "CheckPlayerNames", f"OK display names build={target.build} cases=436 fixed=278 colors=249 "
            f"limited={60 if target.build == '160.9' else 0}")
        fixture_probe(jar_path, tmp_path, "OXIDE_ADMIN_FIXTURES", [
            "name_filters_match_raw_packet_names_across_reload",
        ], "CheckNameBans", f"OK name bans build={target.build} checks=570 banned=58")
        fixture_probe(jar_path, tmp_path, "OXIDE_BELTS_FIXTURES", [
            "conveyor_push_tracks_mass_drag_lateral_offsets_clogs_and_waking",
        ], "CheckBeltMotion", f"OK belt motion build={target.build} cases=72 ticks=30240 "
            "moving=11560 blocked=3024 dormant=170248")
        fixture_probe(jar_path, tmp_path, "OXIDE_SLEEPING_FIXTURES", [
            "conveyor_chains_wake_in_the_same_building_pass_that_loads_and_fires_duos",
        ], "CheckChains", f"OK chains build={target.build} checks=311040 input=977 "
            f"positions={221355 if target.build == '160.9' else 221060} "
            f"stalled={8738 if target.build == '160.9' else 8740} "
            "slept=311 woke=299 shots=2075 simultaneous=304 unloaded=1188")
        fixture_probe(jar_path, tmp_path, "OXIDE_SLEEPING_FIXTURES", [
            "idle_transport_leaves_and_rejoins_the_building_group_during_firing",
        ], "CheckSleeping", f"OK sleeping build={target.build} checks=56160 slept=246 "
            "woke=222 shots=828 simultaneous=207")
        fixture_probe(jar_path, tmp_path, "OXIDE_MARCH_FIXTURES", [
            "marching_squads_keep_formation_and_field_pulses_under_turret_fire",
        ], "CheckMarch", f"OK march build={target.build} bodies=103680 healed=521 "
            f"shielded=695 hurt={791 if target.build == '160.9' else 793} "
            "moving=103532 shots=864 snapshots=204 mounts=184320 triggered=71163 launched=2090 "
            f"damaged={7550 if target.build == '160.9' else 7573} "
            f"projectiles={94445 if target.build == '160.9' else 95041} destroyed=12 switches=16")
        fixture_probe(jar_path, tmp_path, "OXIDE_DEFEAT_FIXTURES", [
            "core_loss_converts_the_right_buildings_and_schedules_only_eligible_units",
            "eliminated_conveyors_destroy_passengers_but_keep_carried_buildings",
        ], "CheckDefeat", f"OK defeat build={target.build} layouts=12 plans=330 wallTicks=10996 "
            "unitTicks=14936 wallsLost=58 unitsLost=72 cargos=8")
        fixture_probe(jar_path, tmp_path, "OXIDE_CONVOY_FIXTURES", [
            "escort_fields_and_naval_fire_follow_a_single_move_order",
        ], "CheckConvoy", f"OK convoy build={target.build} bodies=63360 healed=198 shielded=3152 "
            f"hurt={271 if target.build == '160.9' else 270} moving=62998 shots=418 snapshots=96 "
            f"mounts=155520 triggered={81598 if target.build == '160.9' else 81599} launched=2661 "
            f"damaged={7001 if target.build == '160.9' else 7000} "
            f"projectiles={113398 if target.build == '160.9' else 113624} "
            "destroyed=0 switches=0 clocks=46080 overclock=8669")
        fixture_probe(jar_path, tmp_path, "OXIDE_VARIABLE_ESCORT_FIXTURES", [
            "naval_escorts_match_under_variable_steps_and_repeated_short_frames",
        ], "CheckEscort", f"OK escort build={target.build} bodies=63360 healed=198 "
            f"shielded={3155 if target.build == '160.9' else 3156} hurt={258 if target.build == '160.9' else 262} "
            f"moving=62893 shots=415 snapshots=96 mounts=155520 triggered={81472 if target.build == '160.9' else 81470} "
            f"launched=2589 damaged={6990 if target.build == '160.9' else 6993} "
            f"projectiles={115147 if target.build == '160.9' else 114797} "
            "destroyed=0 switches=0 clocks=46080 overclock=8669")
        fixture_probe(jar_path, tmp_path, "OXIDE_BATTERY_FIXTURES", [
            "mixed_turrets_defend_against_a_moving_squad_and_retarget_after_losses",
        ], "CheckBattery", f"OK battery build={target.build} bodies=32824 healed=143 shielded=218 "
            f"hurt={65 if target.build == '160.9' else 66} moving=32770 "
            f"shots={74 if target.build == '160.9' else 75} snapshots={14 if target.build == '160.9' else 15} "
            f"mounts=88688 triggered={8574 if target.build == '160.9' else 8974} "
            f"launched={250 if target.build == '160.9' else 267} damaged={566 if target.build == '160.9' else 598} "
            f"projectiles={17858 if target.build == '160.9' else 19388} "
            f"destroyed=12 switches={16 if target.build == '160.9' else 17}")
        fixture_probe(jar_path, tmp_path, "OXIDE_SKIRMISH_FIXTURES", [
            "automatic_turrets_predict_moving_groups_across_status_transitions_and_live_impacts",
            "queued_barrels_follow_team_changes_and_expire_with_their_building_instance",
        ], "CheckSkirmish", f"OK skirmish build={target.build} shots=1822 states=51840 "
            "stacked=20789 multiple=20829 projectiles=50367 snapshots=162")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "autonomous_turrets_match_damage_coolant_and_power_across_live_hits",
        ], "CheckTurretHits", f"OK turret hits build={target.build} ticks=34560 shots=5203 hits=61 bodies=186455")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "scathe_live_ammunition_tracks_guidance_impact_fragments_and_reloads",
        ], "CheckScathe", f"OK Scathe build={target.build} cases=9 ticks=19800 launches=24 missiles=9438 splits=5239 bullets={8123 if target.build == '160.9' else 8334} bodies=225")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "tractor_and_point_defense_track_turns_hits_and_power_over_two_sync_periods",
        ], "CheckSupportTurrets", f"OK support turrets build={target.build} ticks=1440 snapshots=18")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "mend_and_overdrive_heat_charge_and_targets_follow_960_power_and_booster_updates",
        ], "CheckProjectors", f"OK projectors build={target.build} ticks=3840 snapshots=52")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "live_belt_queues_keep_lateral_positions_and_order_over_960_ticks",
        ], "CheckBelts", f"OK belts build={target.build} ticks=9360 snapshots=474 slots=28800")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "distribution_settings_and_cargo_survive_map_join_and_save",
        ], "CheckDistribution", f"OK distribution build={target.build} frames=44")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "four_junction_directions_retain_entry_times_through_congestion_boost_and_clock_reset",
        ], "CheckJunction", f"OK junction build={target.build} ticks=960 reloads=8 accepted=696")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "bridge_endpoints_match_buffer_power_warmup_link_changes_and_save_reloads",
        ], "CheckBridges", f"OK bridges build={target.build} ticks=3840 bodies=7680 reloads=16")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "per_item_router_cycles_and_instant_side_selection_track_960_ticks",
        ], "CheckRouting", f"OK routing build={target.build} ticks=5760 snapshots=48")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "all_duct_directions_track_filtered_blocked_and_powered_transfers_over_960_ticks",
        ], "CheckDucts", f"OK ducts build={target.build} ticks=31680 bodies=39360")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "building_stack_deposits_and_withdrawals_match_all_initialized_item_filters",
        ], "CheckCargo", f"OK stacks build={target.build} operations=26664")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "stack_lines_derive_roles_and_reel_packages_across_rotations_and_power_changes",
        ], "CheckStackLines", f"OK stack lines build={target.build} layouts=2500 ticks=30720 bodies=84480")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "unloader_balances_four_neighbors_and_core_access_over_960_ticks",
        ], "CheckUnloader", f"OK unloader build={target.build} ticks=3840")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "unit_barriers_regenerate_intercept_reflect_push_and_remove_missiles",
        ], "CheckBarriers", f"OK barriers build={target.build} shots=61440 bodies=960 absorbed={10416 if args.previous else 10499} reflected=2384 pushed=200 safe=270")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "offensive_fields_follow_offsets_suppression_boundaries_and_energy_interception",
        ], "CheckArea", f"OK area fields build={target.build} suppressed=10770 pulses=69 targets=105840 buildings=51840")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "unit_fields_track_individual_reload_attachment_range_and_smart_healing",
            "team_tree_retains_traversal_order_after_subdivision_and_boundary_crossings",
        ], "CheckFields", f"OK unit fields build={target.build} ticks=22080 targets=191520 puddles=13440 layouts=128")
        fixture_probe(jar_path, tmp_path, "OXIDE_OVERLAP_FIXTURES", [
            "overlapping_fields_apply_in_unit_order_while_injured_targets_cross_ranges",
        ], "CheckOverlap", f"OK overlapping fields build={target.build} layouts=4 ticks=5760 bodies=126720 healed=1044 shielded=7182 boosted=72482 reloads=72388 clocks=86400 repairs=34560")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "launch_pads_and_landing_pads_run_independent_supply_and_cooldown_cycles",
        ], "CheckPads", f"OK transit pads build={target.build} ticks=8640 bodies=25920 launches=10 arrivals=28 delivered=2616")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "mass_driver_queues_aim_reload_and_release_across_mixed_shots_and_blocked_receivers",
        ], "CheckDrivers", f"OK mass drivers build={target.build} ticks=4320 bodies=14400 shots=31")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "both_payload_drivers_track_queues_charge_alignment_and_recoil",
        ], "CheckPayloadDrivers", f"OK payload drivers build={target.build} ticks=8640 bodies=28800 delivered=33")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "payload_lines_follow_global_clock_through_turns_loops_and_sorted_splits",
        ], "CheckPayloadLines", f"OK payload lines build={target.build} ticks=11520 bodies=57600 delivered=127")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "payload_contact_matches_the_chassis_layer_mass_and_entry_angle",
        ], "CheckPayloadMotion", f"OK payload contact build={target.build} impulses=14400 entries=11840 rides=28800")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "unit_contact_sweeps_corners_open_doors_shores_cliffs_and_world_edges",
        ], "CheckCollision", f"OK Unit.move build={target.build} cases=35840")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "payload_loaders_handle_materials_and_preserve_the_power_fraction_on_roundtrip",
        ], "CheckPayloadLoaders", f"OK payload loaders build={target.build} ticks=14400 admissions=564")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "constructor_filters_cost_and_fractional_refunds_survive_crossing_snapshots",
        ], "CheckPayloadProduction", f"OK payload production build={target.build} ticks=18190 filters=13410 admissions=20304 entries=1440")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "sandbox_payload_sources_create_buildings_and_units_and_feed_voids",
        ], "CheckPayloadSources", f"OK sandbox payloads build={target.build} ticks=7050 bodies=13530 options=12408")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "logic_control_settings_are_typed_and_readable_after_execution",
        ], "CheckSettings", f"OK Logic control build={target.build} changes=34713 rotations=56 colors=1248 enabled=2400 commands=154")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "turret_stacks_preserve_order_across_sync_reload_and_repeated_deliveries",
        ], "CheckTurretStacks", f"OK turret stacks build={target.build} blocks=26 ticks=8160 frames=69")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "initialized_repair_beams_retarget_and_snap_across_all_nine_mounts",
        ], "CheckRepairBeams", f"OK Repair beams build={target.build} updates=3240")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "navanax_plasma_tracks_live_targets_and_updates_beam_position_and_pulses",
        ], "CheckPlasma", f"OK Navanax plasma build={target.build} ticks=1680")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "point_defense_follows_moving_targets_and_tracks_each_initialized_mount",
        ], "CheckDefense", f"OK point defense build={target.build} updates=8064")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "flying_attack_runs_turn_past_the_target_and_obey_release_windows",
        ], "CheckFlights", f"OK FlyingAI build={target.build} ticks=1440")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "mount_lead_and_range_under_logic_control_match_moving_and_point_targets",
        ], "CheckAim", f"OK Controller lead build={target.build} cases=3528 mounts=8496")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "beams_compare_piercing_cutoffs_absorption_sap_and_pulse_timing",
        ], "CheckBeams", f"OK Beam impacts build={target.build} cases=952")
        fixture_probe(jar_path, tmp_path, "OXIDE_RECYCLED_FIXTURES", [
            "reused_projectiles_preserve_trail_beam_and_proximity_cooldowns",
        ], "CheckReused", f"OK reused bullets build={target.build} reused=319 updates=1277 fragments=7")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "initialized_unit_mounts_track_turns_alternation_charging_and_delayed_rounds",
        ], "CheckMounts", f"OK Weapon clocks and launches build={target.build}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "death_weapons_use_the_actual_muzzle_and_wait_for_projectile_update",
        ], "CheckDeathWeapons", f"OK Death weapons build={target.build}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "initialized_fragments_periodic_shots_and_arcs_match_real_child_bodies",
        ], "CheckSecondary", f"OK Secondary projectiles build={target.build}")
        fixture_probe(jar_path, tmp_path, "OXIDE_WALL_FIXTURES", [
            "wall_damage_deflection_and_return_lightning_match_the_contact_tick",
            "mine_trigger_uses_rounded_tiles_ground_state_and_the_bullet_phase",
            "shield_charge_break_pause_and_regeneration_across_sync_boundaries",
        ], "CheckWallContact", f"OK Wall contacts and shield sync build={target.build}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "moving_projectile_launch_drag_weave_and_lifetime_follow_the_owner",
            "flak_arms_on_interval_and_detonates_after_the_delay",
            "artillery_over_multiple_core_cells_matches_the_shot_and_blast_radius",
            "guiding_and_healing_projectiles_choose_the_versioned_aim_before_weaving",
        ], "CheckProjectileMotion", f"OK Bullet motion and guidance build={target.build} samples=14110")
        fixture_probe(jar_path, tmp_path, "OXIDE_GRID_FIXTURES", [
            "solar_and_projector_demand_share_partially_charged_banks_across_ticks",
            "chained_diodes_follow_placement_order_and_keep_disabled_buffers_isolated",
        ], "CheckGrid", f"OK grid build={target.build} cases=12 ticks=11520 active=8628 "
            "partial=2116 unpowered=2852 snapshots=480 diodeTicks=5760 changes=14227")
        fixture_probe(jar_path, tmp_path, "OXIDE_REGEN_FIXTURES", [
            "overlapping_projectors_batch_repairs_and_sample_consumers_before_the_scan",
        ], "CheckRegen", f"OK regen build={target.build} cases=12 ticks=17280 "
            "repairs=46757 active=19414 healing=13696 boosted=12003 partial=3514 snapshots=288 reloads=24")
        fixture_probe(jar_path, tmp_path, "OXIDE_SWEEP_FIXTURES", [
            "moving_contacts_preserve_masks_quadtree_order_and_precise_impact_points",
        ], "CheckSweeps", f"OK moving contacts build={target.build} shots=14400 "
            "contacts=13837 multiple=2995")
        fixture_probe(jar_path, tmp_path, "OXIDE_DETONATION_FIXTURES", [
            "logic_explosions_keep_team_masks_scaled_armor_impulses_tile_delay_and_effect_calls",
            "spawnwave_setrule_explosion_setprop_mutate_world",
        ], "CheckDetonations", f"OK logic explosions build={target.build} cases=384 "
            "bodies=6144 injured=1099 immediate=424 delayed=290 effects=77")
        fixture_probe(jar_path, tmp_path, "OXIDE_RADAR_FIXTURES", [
            "radar_and_uradar_use_ranged_sources_teams_order_and_controller_clocks",
            "player_radar_sensors_follow_the_active_body_and_hide_an_abandoned_core",
        ], "CheckRadar", f"OK logic radar build={target.build} cases=2 outputs=43680 "
            "buildings=13074 units=16388 acquired=8")
        fixture_probe(jar_path, tmp_path, "OXIDE_LIFT_FIXTURES", [
            "elevation_gap_separates_turret_scan_from_radar_homing_beams_and_contacts",
        ], "CheckLift", f"OK flight masks build={target.build} heights=700 "
            "transitions=280 eligible=840 scans=480 checks=7180")
        fixture_probe(jar_path, tmp_path, "OXIDE_DOOR_FIXTURES", [
            "auto_door_toggles_follow_hitbox_edges_liftoff_and_elapsed_disabled_time",
        ], "CheckDoors", f"OK automatic doors build={target.build} cases=8 ticks=7680 "
            "states=46080 disabled=8460 opened=331 closed=323 active=15280 reads=768")
        fixture_probe(jar_path, tmp_path, "OXIDE_STATION_FIXTURES", [
            "repair_stations_track_moving_targets_scan_times_and_optional_coolant",
            "truncated_and_nonfinite_repair_headings_leave_the_live_beam_unchanged",
        ], "CheckRepairStations",
            f"OK repair stations build={target.build} cases=8 ticks=7680 bodies=145920 healed=24600 "
            "builds=23040 active=15794 cooled=3068 partial=1389 targets=42531 reads=192")
        fixture_probe(jar_path, tmp_path, "OXIDE_STATION_FIXTURES", [
            "repair_power_changes_with_the_previous_lock_and_ozone_supply",
        ], "CheckStationPower", f"OK station power build={target.build} graphs=576 active=336")
        fixture_probe(jar_path, tmp_path, "OXIDE_SHOCKWAVE_FIXTURES", [
            "shockwaves_gate_ready_scans_on_power_cyanogen_and_hittable_rounds",
        ], "CheckShockwave",
            f"OK shockwave build={target.build} cases=12 ticks=17280 shots=183900 removed=776 "
            "reduced=910 waves=93 large=56 snapshots=144 reloads=12")
        fixture_probe(jar_path, tmp_path, "OXIDE_SHOCKWAVE_FIXTURES", [
            "shockwave_demand_keeps_idle_ready_towers_off_the_battery",
        ], "CheckShockwavePower", f"OK shockwave power build={target.build} graphs=144 active=72")
        fixture_probe(jar_path, tmp_path, "OXIDE_MIXED_DEFENSE_FIXTURES", [
            "unit_fields_share_the_physics_pass_with_projectors_and_point_defense",
            "replacing_buildings_swaps_group_slots_and_keeps_new_guns_out_of_the_previous_frame",
        ], "CheckMixedDefense",
            f"OK mixed defense build={target.build} cases=8 ticks=5760 shots=3492 "
            f"units={271 if args.previous else 280} fields={354 if args.previous else 364} "
            f"launches=288 locks=3704 hits=335 frames={98592 if args.previous else 98171} "
            f"reflected={6673 if args.previous else 6606} replaced=8 ticks=5760 shots=3492 "
            f"units={272 if args.previous else 305} builds=128 launches=516 "
            f"locks={3838 if args.previous else 3820} hits={335 if args.previous else 333} "
            f"frames={95630 if args.previous else 95041} reflected={6948 if args.previous else 6814}")
        fixture_probe(jar_path, tmp_path, "OXIDE_RESPAWN_FIXTURES", [
            "respawn_waits_for_the_pilots_own_core_and_releases_replaced_blocks",
        ], "CheckRespawn", f"OK respawn build={target.build} cases=96 ticks=40320 buildings=72 "
            "spawns=96 waiting=10412 second=24 syncs=6864")
        fixture_probe(jar_path, tmp_path, "OXIDE_DUEL_FIXTURES", [
            "autonomous_pursuit_under_falling_cargo_retains_movement_and_weapon_targets",
        ], "CheckWreckCombat", f"OK wreck combat build={target.build} ticks=3072 falling=640 moving=9120 "
            "hurt=5616 locks=18432 triggers=18432 fired=672 projectiles=11647")
        fixture_probe(jar_path, tmp_path, "OXIDE_WRECK_FIXTURES", [
            "falling_aircraft_take_direct_and_splash_damage_until_the_wreck_limit",
        ], "CheckWrecks", f"OK wrecks build={target.build} types=21 cases=168 ticks=3702 shots=256 blasts=84 early=110")
        fixture_probe(jar_path, tmp_path, "OXIDE_WRECK_FIXTURES", [
            "overlapping_crashes_separate_carried_charge_item_waves_and_enemy_shields",
        ], "CheckFallingCargo", f"OK falling cargo build={target.build} cases=96 ticks=9216 bodies=2240 hurt=4105 blocked=1948 shots=730 moving=6144")
        fixture_probe(jar_path, tmp_path, "OXIDE_DEATH_FIXTURES", [
            "unit_inventory_destruction_matches_every_item_and_damage_rules",
            "aircraft_fall_before_impact_and_only_carried_buildings_detonate",
            "fireball_uses_drag_and_expires_without_direct_damage",
        ], "CheckDeath", "OK fireball trajectory and ignition ticks=40")
        fixture_probe(jar_path, tmp_path, "OXIDE_DEATH_FIXTURES", [
            "building_death_spills_liquids_and_schedules_inventory_and_power_discharge",
        ], "CheckBuildingDeath", "OK building destruction cases=24 ticks=24 projectiles=100")
        fixture_probe(jar_path, tmp_path, "OXIDE_FIRE_FIXTURES", [
            "fire_lifecycle_and_complete_sync_bodies_on_ground_and_buildings",
        ], "CheckFires", "OK Fire.writeSync cases=8 ticks=550 bodies=7612")
        fixture_probe(jar_path, tmp_path, "OXIDE_SPILL_FIXTURES", [
            "liquid_deposits_on_all_floors_and_contact_pairs_match_jar",
            "neoplasm_converts_water_puddles_and_building_liquid_over_480_ticks",
        ], "CheckSpills", "OK liquid deposits floors=107 pairs=121 cases=7425")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "puddle_evaporation_spread_and_sync_match_live_liquids_over_480_ticks",
        ], "CheckPuddles", "OK Puddle.writeSync liquids=11 ticks=480 bodies=2076")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "direct_entry_compares_every_payload_building_and_unit_at_range_boundaries",
            "moving_entry_matches_flight_boost_and_direct_ground_approaches",
        ], "CheckUnitEntry", f"OK unit entry build={target.build} tests=24360 entered=1631 steps=1907")
        fixture_probe(jar_path, tmp_path, "OXIDE_TETHER_FIXTURES", [
            "cargo_tether_consumption_and_spawn_records",
        ], "CheckTethers", f"OK tethers build={target.build} cases=10 ticks=12000 bodies=413 packets=17")
        fixture_probe(jar_path, tmp_path, "OXIDE_ASSEMBLY_CYCLE_FIXTURES", [
            "assembly_consumption_progress_changes_and_release_match_all_plans",
            "assembly_output_is_held_only_by_a_compatible_allied_receiver",
        ], "CheckAssemblyCycle", f"OK assembly cycle build={target.build} cases=24 ticks=11520 "
            "released=72 blocked=208 snapshots=1512 active=9344 deliveries=168 held=10")
        fixture_probe(jar_path, tmp_path, "OXIDE_ASSEMBLY_FIXTURES", [
            "assembly_flight_and_formation_follow_live_tethers_through_power_changes",
        ], "CheckAssemblyFlight", f"OK assembly build={target.build} cases=12 ticks=25920 units=72260 "
            "placed=63748 spawns=60 lost=12 disabled=2124 snapshots=780")
        fixture_probe(jar_path, tmp_path, "OXIDE_DUMMY_FIXTURES", [
            "target_dummy_tracks_tethered_unit_hits_boosts_and_resets",
            "target_dummy_projectiles_pass_through_pedestal_and_hit_configured_radius",
        ], "CheckDummies", f"OK dummies build={target.build} cases=12 ticks=8640 hits=480 flying=3923 "
            "records=1360 spawns=16 shots=204 contacts=110")
        fixture_probe(jar_path, tmp_path, "OXIDE_CARGO_FLIGHTS", [
            "cargo_routes_match_air_motion_transfers_and_backpressure",
        ], "CheckCargoFlights", f"OK cargo flights build={target.build} cases=16 ticks=23040 bodies=1280 "
            "loads=81 drops=85 stale=17799 stored=2840")
        fixture_probe(jar_path, tmp_path, "OXIDE_AIR_POWER_FIXTURES", [
            "carried_grids_isolate_charge_production_and_consumption_across_sync",
            "core_pickups_power_only_the_pilots_hold_and_keep_charge_after_landing",
        ], "CheckAirPower", f"OK air power build={target.build} layouts=67 states=169920 "
            "bodies=1888 charged=18411 discharged=2331")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "command_cargo_circuits_move_board_unload_and_repeat",
        ], "CheckCarriers", f"OK carrier routes build={target.build} ticks=24000 loaded=300 released=279 poses=34812")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "physics_frames_match_sorted_contacts_layer_changes_and_removal",
        ], "CheckPhysics", f"OK physics build={target.build} ticks=500 bodies=53714")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "formations_match_collision_layers_compression_and_obstacle_rays",
        ], "CheckFormation", f"OK command formations build={target.build} members=4938 clipped={1440 if args.previous else 1451}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "logic_auto_path_uses_core_fields_and_wave_exclusion_radius",
            "boost_landing_respects_occupied_hitboxes_and_solid_ground",
        ], "CheckAutoPath", f"OK auto path build={target.build} routes=96 ticks=51840")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "commanded_pursuit_matches_aim_and_motion_against_units_and_buildings",
            "automatic_targeting_and_patrol_resume_on_the_same_frame",
        ], "CheckAttackOrders", f"OK pursuit build={target.build} routes=196 ticks=117600 rotations={167736 if args.previous else 167826}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "command_flow_around_barriers_matches_steering_and_order_completion",
            "logic_flow_follows_barriers_and_retains_its_destination",
        ], "CheckOrderFlow", f"OK control flow build={target.build} routes=393 ticks=280620 completed=227 retained=165")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "command_waypoints_preserve_inertia_brake_and_finish_in_order",
        ], "CheckWaypoints", f"OK command routes build={target.build} ticks=147840 completed=120")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "mech_feet_follow_commanded_walks_without_turning_on_external_displacements",
        ], "CheckMechs", f"OK mech steps build={target.build} ticks=9600 turns=5535")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "controlled_snapshots_limit_velocity_slide_against_walls_and_keep_mech_headings",
        ], "CheckPlayerMotion", f"OK player motion build={target.build} snapshots=5568 mechs=960 corrections=1745")
        fixture_probe(jar_path, tmp_path, "OXIDE_INPUT_FIXTURES", [
            "building_while_firing_respects_trigger_and_plans_when_motion_is_ignored",
            "p110_send_message2_uses_player_name_not_ip",
        ], "CheckInputs", f"OK inputs build={target.build} cases=28 ticks=13440 accepted=8288 equal=252 ignored=672 shots=472 during=88 quiet=102 finished=28")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "miner_flight_to_distant_and_nearby_ore_matches_entire_pickup_and_return_cycles",
        ], "CheckMinerFlight", f"OK miner flight build={target.build} ticks=46080 delivered=2390")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLAYER_ORE_FIXTURES", [
            "player_mining_keeps_unit_timers_and_delayed_cargo_across_handoffs",
        ], "CheckPlayerMining", f"OK player mining build={target.build} cases=17 ticks=16320 changes=66 toCore=437 pickups=666 beam=13286 quiet=406")
        fixture_probe(jar_path, tmp_path, "OXIDE_ORDERS_FIXTURES", [
            "command_stances_and_miner_targets_follow_live_ore_quadrants",
            "miner_transfer_ticks_and_command_queue_match_client",
        ], "CheckOrders", "OK commands=700 legal=")
        fixture_probe(jar_path, tmp_path, "OXIDE_MINING_FIXTURES", [
            "unit_mining_terrain_and_beam_drills_match_initialized_client_for_480_ticks",
        ], "CheckMining", "OK BeamDrill ticks=480 blocks=2 snapshot and save")
        fixture_probe(jar_path, tmp_path, "OXIDE_SUPPORT_FIXTURES", [
            "plastanium_line_fed_by_multitile_drill_survives_inspection",
            "support_unit_weapons_aim_only_at_real_targets_and_heal_on_impact",
        ], "CheckSupportSnapshots", "OK plastanium drill input and actual draw")
        fixture_probe(jar_path, tmp_path, "OXIDE_SUPPORT_FIXTURES", [
            "repair_orders_keep_the_same_building_until_the_next_scan_and_retreat_after_idle",
        ], "CheckRepairOrders", f"OK repairs build={target.build} ticks=9000 triggers=3024 launches=177")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "builder_orders_match_credit_flight_resource_stalls_and_completion",
        ], "CheckBuilderOrders", f"OK builder orders build={target.build} ticks=47520 finishes=55 copper=1119")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "core_builder_retreat_queue_delivery_and_payments",
        ], "CheckCoreBuilders", f"OK core builders build={target.build} ticks=38880 finishes=36")
        fixture_probe(jar_path, tmp_path, "OXIDE_TOWER_FIXTURES", [
            "build_tower_rebuilds_one_plan_at_a_time_and_matches_resource_and_queue_snapshots",
        ], "CheckBuildTower", f"OK build towers build={target.build} cases=16 ticks=7680 finished=39 packets=75 active=2069")
        fixture_probe(jar_path, tmp_path, "OXIDE_TOWER_SAVE_FIXTURES", [
            "build_tower_native_save_reopens_active_construction_and_queued_configuration",
        ], "CheckTowerSave", f"OK tower save build={target.build} towers=2 plans=3 active=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "prebuild_sorts_priorities_collects_wall_and_floor_ore_and_resumes_work",
        ], "CheckPrebuild", f"OK prebuild build={target.build} ticks=63420 finishes=48 stored=14976")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "building_and_payload_footprints_clear_only_intersecting_team_plans",
        ], "CheckPlanOverlap", f"OK plan overlap build={target.build} cases=128 removed=10308")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "logic_builders_keep_movement_typed_configs_team_payments_and_break_refunds",
        ], "CheckLogicBuilders", f"OK logic builds build={target.build} cases=120 ticks=57600 packets=183")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "placement_on_every_floor_respects_shorelines_resources_borders_and_visibility",
        ], "CheckPlacement", f"OK placement build={target.build} maps=304 cases=86032 allowed=25605")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "initialized_replacement_groups_and_live_footprints_obey_ownership",
        ], "CheckReplacement", f"OK replacement build={target.build} pairs=13479 cases=49320 allowed=17113 breaks=399")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "core_upgrades_finish_at_begin_place_and_remove_exactly_one_price",
        ], "CheckCoreUpgrades", f"OK core upgrades build={target.build} cases=132 upgraded=94 removable=12")
        fixture_probe(jar_path, tmp_path, "OXIDE_CARRY_FIXTURES", [
            "whole_building_pickup_checks_every_initialized_block_and_carrier",
        ], "CheckBuildingPickup", f"OK pickup build={target.build} blocks=282 attempts=15792 admitted=5054 bodies=5054")
        fixture_probe(jar_path, tmp_path, "OXIDE_CARRY_FIXTURES", [
            "building_drops_validate_carrier_collisions_water_and_team_placement_limits",
        ], "CheckBuildingDrop", f"OK landing build={target.build} tests=9600 accepted=4148 blocked=5452")
        fixture_probe(jar_path, tmp_path, "OXIDE_STORAGE_FIXTURES", [
            "attached_storage_joins_and_splits_when_cores_leave_or_switch_teams",
        ], "CheckCoreStorage", f"OK core storage build={target.build} cases=384 moved=192 items=42240 bodies=2880")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "no_build_regions_use_actual_turret_range_team_flags_and_nearest_protected_core",
        ], "CheckCoreRegions", f"OK core regions build={target.build} cases=33264 allowed=20216")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "tile_overlap_distinguishes_leg_walkers_lift_off_and_exact_edge_contact",
        ], "CheckPlacementUnits", f"OK placement units build={target.build} cases=30687 blocked=3380")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "player_build_speeds_material_stalls_and_ranges_use_the_live_builder",
        ], "CheckPlayerSites", f"OK player sites build={target.build} cases=364 ticks=174720 started=294 finished=345 snapshots=236")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "ordered_player_plans_share_one_beam_and_revisit_starved_out_of_range_and_obstructed_sites",
        ], "CheckPlayerQueue", f"OK player queues build={target.build} cases=80 ticks=24000 completed=76")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "assistants_share_one_construction_and_follow_a_moving_core_player",
        ], "CheckAssistOrders", f"OK assist orders build={target.build} ticks=15840 finishes=22 copper=528")
    if not selected:
        fail(f"no probes selected for {args.shard}")
    print(f"OK {selected} Rust fixture probes")


def check_saves_and_logic(jar_path: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="jar-probes-") as tmp:
        tmp_path = Path(tmp)
        save12_patch = tmp_path / "save12-empty.patch"
        save13_patch = tmp_path / "save13-empty.patch"
        save12_patch.write_bytes(PATCH_SAVE12_EMPTY)
        save13_patch.write_bytes(PATCH_SAVE13_EMPTY)
        run_probe(jar_path, "read-save12-patches", str(save12_patch))
        run_probe(jar_path, "reject-save13-patches-on-save12", str(save13_patch))

    save13 = FIXTURE_DIR / "official-save13-empty.msav"
    save12 = FIXTURE_DIR / "official-save12-empty.msav"
    if save13.exists():
        run_probe(jar_path, "read-msav-meta", str(save13))
    else:
        fail(f"missing fixture {save13}")
    if save12.exists():
        run_probe(jar_path, "read-msav-meta", str(save12))
    else:
        fail(f"missing fixture {save12}")

    # SpawnUnitI: team + effect are LVar runtime operands in official bytecode
    res = subprocess.run(
        ["javap", "-classpath", str(jar_path), "-private", "-c", "mindustry.logic.LExecutor$SpawnUnitI"],
        capture_output=True,
        text=True,
    )
    out = res.stdout
    if res.returncode != 0 or "team" not in out:
        fail("javap SpawnUnitI missing team field/method")
    if "effect" not in out:
        fail("javap SpawnUnitI missing effect field")
    # Official run() gates statuses with effect.bool() on the LVar operand.
    if "bool" not in out:
        fail("javap SpawnUnitI missing effect.bool() runtime evaluation")
    print("OK javap SpawnUnitI team+effect runtime LVar operands present")

    # bestCore ranking uses CoreBlock.size
    res = subprocess.run(
        ["javap", "-classpath", str(jar_path), "-c", "mindustry.gen.Player"],
        capture_output=True,
        text=True,
    )
    if "bestCore" not in res.stdout:
        fail("javap PlayerComp.bestCore missing")
    if "comparingInt" not in res.stdout and "dst2" not in res.stdout:
        fail("javap PlayerComp.bestCore missing size/distance ranking")
    print("OK javap PlayerComp.bestCore ranking present")


if __name__ == "__main__":
    raise SystemExit(main())
