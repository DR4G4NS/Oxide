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
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO_ROOT / "tools"))

from compatlib.paired_exports import PAIRED_EXPORTS, share_export
from compatlib.probe_shards import CI_SHARDS, SECTOR_PARTS, fixture_shards, replay_order
from compatlib.probe_jvm import ProbeJvm
from compatlib.rpc import call_transports
from compatlib.release_jar import ReleaseResolutionError, target_from_file, verify_current_jar

PATCH_SAVE12_EMPTY = bytes(12)
PATCH_SAVE13_EMPTY = bytes([0, 0, 0, 2, 0, 0, 0, 0])
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "official-159.7"
INSPECT = REPO_ROOT / "tools" / "inspect"
TOOLS_CLASSES = REPO_ROOT / "target" / "tools-classes"


def fail(msg: str) -> None:
    print(f"JAR probe FAILED: {msg}", file=sys.stderr)
    raise SystemExit(1)


def compile_probe(jar: Path) -> None:
    TOOLS_CLASSES.mkdir(parents=True, exist_ok=True)
    # Check and Export classes share setup helpers. Compile the complete set
    # in one javac invocation, including the inspectors used by the tables.
    sources = sorted(source for pattern in ("Check*.java", "Export*.java", "Trace*.java")
                     for source in INSPECT.glob(pattern))
    sources.extend(INSPECT / name for name in (
        "ProbeSave159.java", "InspectBulletCollision.java", "InspectBlockPlacement.java",
        "InspectUnitMovement.java", "InspectUnitProduction.java", "InspectCampaign.java",
    ))
    res = subprocess.run(
        ["javac", "-d", TOOLS_CLASSES, "-cp", jar, *sources],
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
        command = [runner, test, "--test-threads=1"]
        # The two gates can overlap JVM work. Only one Rust test may
        # execute at a time on a shared worker, including save readbacks.
        lock = os.environ.get("OXIDE_FIXTURE_LOCK")
        return ["flock", lock, *command] if lock else command
    args = ["cargo", "test", "--lib"]
    if test == "every_stock_map_can_resume_save_and_send_a_client_world" and "OXIDE_ACTIVE_CHECKPOINTS" in os.environ:
        # The optional simulation visits millions of building turns. Keep
        # debug assertions and the same dependencies, optimizing Oxide alone.
        args += ["--locked", "--config", "profile.test.package.oxide.opt-level=2",
                 "--config", "profile.test.package.oxide.codegen-units=64"]
    return [*args, test, "--", "--test-threads=1"]


CAMPAIGN_JAR_PROBES = {"CheckCampaign", "CheckNumbered", "CheckRecovery", "CheckMapRotation"}


def needs_jar(probe: str, env_key: str) -> bool:
    """Include maps extracted by check_fixtures before dispatching Rust."""
    return probe in CAMPAIGN_JAR_PROBES or env_key in {
        "OXIDE_CANYON_FIXTURES", "OXIDE_CATALOG_FIXTURES", "OXIDE_FILTER_FIXTURES", "OXIDE_BASE_FIXTURES",
    }


def expected_flights(env: dict[str, str]) -> int | None:
    if env.get("OXIDE_COMPARE_FLIGHTS") != "1":
        return None
    initial = {13: 24, 16: 4, 20: 10, 111: 44, 246: 46}
    counts = {f"maps/serpulo/hidden/{sector}.msav": size * 421
              for sector, size in initial.items()}
    counts["maps/serpulo/hidden/111.msav"] += 9 * 419
    counts["maps/serpulo/hidden/254.msav"] = 6 * 420
    selected = env.get("OXIDE_ACTIVE_CHECKPOINTS")
    if selected not in counts:
        fail("flight comparison requires one of " + ", ".join(counts))
    if env.get("OXIDE_MATCH_PROJECTORS") != "1" or not env.get("OXIDE_OBSERVED_IDENTITIES"):
        fail("flight comparison requires matched projector charges and recorded identities")
    return counts[selected]


def check_fixture(jar: Path, directory: Path, env_key: str, tests: list[str],
                  probe: str, marker: str, *, readback_key: str | None = None,
                  server: Path | None = None, build: str, jvm: ProbeJvm | None = None) -> None:
    env = dict(os.environ, CARGO_TERM_COLOR="never")
    required = [marker]
    if probe == "CheckCatalog":
        env["OXIDE_CATALOG_PROFILE"] = build
        samples = expected_flights(env)
        if "OXIDE_ACTIVE_CHECKPOINTS" in env:
            if env.get("OXIDE_RECORD_IDENTITIES") == "1" and not env.get("OXIDE_PRODUCTION_REPORT"):
                fail("recording contact identities requires OXIDE_PRODUCTION_REPORT")
            count = 114 if env["OXIDE_ACTIVE_CHECKPOINTS"] == "all" else 1
            required.append(f"OK active catalog build={build} maps={count} ")
    if env_key == "OXIDE_BASE_FIXTURES":
        env["OXIDE_BASE_JAR"] = str(jar)
    if probe in CAMPAIGN_JAR_PROBES:
        env["OXIDE_CAMPAIGN_JAR"] = str(jar.resolve())

    def run_test(test: str, output: Path = directory) -> None:
        env[env_key] = str(output)
        generated = subprocess.run(
            fixture_command(test),
            cwd=REPO_ROOT, env=env, capture_output=True, text=True,
        )
        if generated.returncode or "1 passed; 0 failed" not in generated.stdout:
            fail(f"{test} fixture generation failed:\n{generated.stdout}\n{generated.stderr}")

    def generate(output: Path) -> None:
        for test in tests:
            run_test(test, output)

    pool = os.environ.get("OXIDE_PAIRED_EXPORTS")
    if pool and probe in PAIRED_EXPORTS:
        if readback_key or needs_jar(probe, env_key):
            fail(f"{probe} cannot share exports with JAR inputs or Rust readbacks")
        share_export(Path(pool), probe, build, directory, generate)
    else:
        generate(directory)
    # The two official editions consume the same bytes generated by Rust.
    # A readback check must pass for each edition before the next overwrites it.
    jvm = jvm or ProbeJvm(TOOLS_CLASSES)
    editions = [("desktop", jar)]
    if server is not None:
        editions.append(("server", server))
    # Keep the all-map replay bounded even on hosts where the JVM sizes
    # its heap for physical RAM instead of the container's memory quota.
    options = ["-Xmx1250m"] if probe in {"CheckCatalog", "CheckFilters", "CheckGeography", "CheckLandscape", "CheckNumbered", "CheckSectorWaves"} else []
    for edition, artifact in editions:
        if probe == "CheckDiagnostics":
            registry = REPO_ROOT / "compat" / build / "rpc.json"
            calls = json.loads(registry.read_text())["rpc"]
            reference = {row["generated_class"]: row["reliable"] for row in calls}
            received = call_transports(artifact, set(reference))
            if received != reference:
                fail(f"{edition} RPC transport differs: {sorted(received.items() ^ reference.items())}")
            print(f"[{edition}] OK RPC transports classes={len(calls)} datagrams={sum(not r for r in received.values())}")
        checked = subprocess.run(
            jvm.command(artifact, options, probe, directory),
            capture_output=True, text=True,
        )
        if checked.returncode or any(text not in checked.stdout for text in required):
            fail(f"{edition} {probe} failed:\n{checked.stdout}\n{checked.stderr}")
        print(f"[{edition}] {checked.stdout.strip()}")
        if probe == "CheckCatalog" and "OXIDE_ACTIVE_CHECKPOINTS" in env:
            # Keep the independent Logic.update replay out of the loader
            # process. World events and AI timers must start in a fresh JVM.
            command = jvm.command(artifact, options, "CheckCatalogTurns", directory)
            if report := env.get("OXIDE_PRODUCTION_REPORT"):
                command.append(str(Path(report).resolve() / f"{build}-{edition}"))
            turns = subprocess.run(command, capture_output=True, text=True)
            expected = f"OK catalog turns build={build} maps={count} ticks={count * 420} "
            observed = "OXIDE_OBSERVED_IDENTITIES" in env
            matched = f"verifiedIdentities={count}" in turns.stdout.split()
            flights = samples is None or f"flightSamples={samples}" in turns.stdout.split()
            if turns.returncode or expected not in turns.stdout or (observed and not matched) or not flights:
                fail(f"{edition} CheckCatalogTurns failed:\n{turns.stdout}\n{turns.stderr}")
            print(f"[{edition}] {turns.stdout.strip()}")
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
    parser.add_argument("--shard", choices=CI_SHARDS + SECTOR_PARTS, help="run one part of the suite (default: all)")
    args = parser.parse_args()
    if args.list_shards:
        print(json.dumps(CI_SHARDS))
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
        ("CheckBulletInventory", [str(REPO_ROOT / "src/game/bullet_inventory.tsv")], "OK bullet inventory ids=200 paths=433"),
    ]:
        checked = subprocess.run(
            ["java", "-cp", f"{jar_path}:{TOOLS_CLASSES}", probe, *probe_args],
            capture_output=True, text=True,
        )
        if checked.returncode or marker not in checked.stdout:
            fail(f"{probe} failed:\n{checked.stdout}\n{checked.stderr}")
        print(checked.stdout.strip())


def check_fixtures(jar_path, target, args, server) -> None:
    fixtures = {}
    selected = 0

    def fixture_probe(jar, directory, key, tests, probe, marker, **kwargs):
        if probe in fixtures:
            fail(f"duplicate fixture probe {probe}")
        fixtures[probe] = ((jar, directory, key, tests, probe, marker), kwargs)

    with tempfile.TemporaryDirectory(prefix="jar-probes-") as tmp:
        tmp_path = Path(tmp)
        fixture_probe(jar_path, tmp_path, "OXIDE_SAVED_PLANS", [
            "restored_team_plans_keep_large_queues_and_resolve_the_source_registry",
            "saved_orders_rebind_commands_and_apply_stances_in_stream_order",
            "remap_building_records_and_recursive_cargo_before_sync",
        ], "CheckSavedPlans", f"OK saved plans build={target.build} cases=6 groups=14 plans=15843 configs=11681 saves=1 joins=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_RESUME_FIXTURES", [
            "native_msav_keeps_clocks_resources_and_named_statistics_through_official_saves",
        ], "CheckResumeSave", f"OK resume build={target.build} wave=18 tick=1257.25 countdown=76.125 copper=299 counters=11 clocks=2",
            readback_key="OXIDE_RESUME_READBACK")
        fixture_probe(jar_path, tmp_path, "OXIDE_MOTION_FIXTURES", [
            "serialized_unit_order_and_velocity_survive_a_checkpoint_and_the_next_movement_step",
            "saved_triggers_and_mining_survive_until_the_first_controller_update",
            "duplicate_native_ids_do_not_claim_the_id_of_a_later_unique_unit",
            "native_actor_ids_follow_constructor_order_before_the_next_flight",
        ], "CheckUnitResume", f"OK unit resume build={target.build} bodies=65 steps=130 collisions=3 reads=16 allocations=5 wobble=2100",
            readback_key="OXIDE_MOTION_READBACK")
        with zipfile.ZipFile(jar_path) as archive:
            (tmp_path / "canyon.msav").write_bytes(archive.read("maps/default/canyon.msav"))
            catalog = tmp_path / "catalog"
            catalog.mkdir()
            for name in ("fortress.msav","shattered.msav"):
                (catalog / name).write_bytes(archive.read(f"maps/default/{name}"))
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
            "stock_map_names_resolve_the_same_bytes_with_or_without_the_extension",
            "v4_editor_maps_use_short_chunks_and_have_no_entity_mapping",
        ], "CheckCatalog", f"OK catalog build={target.build} maps=114 tiles=19586152 buildings=718732")
        fixture_probe(jar_path, catalog, "OXIDE_FILTER_FIXTURES", [
            "fresh_maps_apply_filters_in_registration_order_and_keep_packed_tile_data",
        ], "CheckFilters", f"OK filters build={target.build} cases=118 stock=19586152")
        fixture_probe(jar_path, tmp_path, "OXIDE_GEOGRAPHY_FIXTURES", [
            "numbered_sector_geography_matches_projection_darkness_and_terrain_passes",
        ], "CheckGeography", f"OK geography build={target.build} sectors=194 samples=32786 tiles=3068400")
        fixture_probe(jar_path, tmp_path, "OXIDE_LANDSCAPE_FIXTURES", [
            "room_layouts_and_resources_follow_the_sector_seed",
        ], "CheckLandscape", f"OK landscape build={target.build} sectors=7 layers=56 tiles=9731200")
        fixture_probe(jar_path, tmp_path, "OXIDE_SECTOR_WAVES", [
            "sector_wave_bands_keep_negative_starts_bosses_and_air_only_draws",
        ], "CheckSectorWaves", f"OK sector waves build={target.build} cases=1164 bands=102112 waves=17460")
        expected = "194" if "OXIDE_EXHAUSTIVE_SECTORS" in os.environ else (
            "4 cells=731148 structures=234 spawns=382 weather=14"
        )
        fixture_probe(jar_path, tmp_path, "OXIDE_NUMBERED_SECTORS", [
            "numbered_campaign_world_uses_the_normal_archive_and_join_paths",
        ], "CheckNumbered", f"OK numbered build={target.build} sectors={expected}")
        fixture_probe(jar_path, tmp_path, "OXIDE_GENERATION_FIXTURES", [
            "map_logic_interleaves_terrain_filters_and_runs_without_a_processor",
        ], "CheckMapScripts", f"OK map scripts build={target.build} cases=6 cells=6144")
        fixture_probe(jar_path, tmp_path, "OXIDE_CANYON_FIXTURES", [
            "legacy_canyon_reconstructs_an_entire_nucleus_and_survives_a_current_save",
            "save2_nucleus_header_matches_the_map_reader",
        ], "CheckCanyonSave", f"OK canyon build={target.build} tiles=62500 footprint=25 items=20000 versions=2,13")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "armored_conveyor_progress_across_requested_snapshot",
        ], "CheckArmoredConveyor", f"OK armored conveyor client={target.build} ticks=480")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "partial_construct_reverses_on_tick_481_and_preserves_breaking_plan",
            "campaign_dismantling_only_refunds_unlocked_materials",
            "construction_reversals_preserve_fractional_and_signed_material_balances",
            "partial_construct_stalls_then_survives_pause_reload_and_resume",
            "demolition_sensor_is_cleared_at_the_sites_turn_in_building_order",
            "construction_versions_preserve_each_fraction_and_distinguish_null_from_empty_arrays",
            "smaller_builds_leave_destroyed_template_cells_empty_across_reloads",
            "construction_solidity_includes_the_previous_block_while_units_cross_a_site",
        ], "CheckPartialBuild", "OK partial build ticks=481 remote break and resources campaign=5 refundSamples=1205")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "live_processors_observe_the_players_build_turn_and_its_cost",
        ], "CheckBuilderTurns", f"OK player build turns build={target.build} ticks=540 active=540 "
           "breaking=120 pairs=1152 complete=12 split=124")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "joining_replays_autonomous_sites_and_actual_builder_refs_before_snapshot",
        ], "CheckBuilderReplay", f"OK builder replay build={target.build} packets=7 sites=5")
        fixture_probe(jar_path, tmp_path, "OXIDE_ASSEMBLER_FIXTURE_DIR", [
            "assembler_progress_and_typed_payloads_survive_480_tick_snapshot_window",
            "assembler_received_unit_and_block_payloads_have_complete_in_transit_snapshots",
            "assembler_module_in_transit_snapshots_and_actual_json_checkpoint_keep_payloads",
        ], "CheckAssemblerSemantics", "ASSEMBLER_CLIENT_480_TICKS_SNAPSHOT_PASS")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "unit_blocks_report_work_and_consume_inputs_in_processor_order",
            "queued_payloads_advance_the_receiving_unit_block_before_acceptance",
            "reconstructor_handoffs_preserve_partial_work_across_passengers",
        ], "CheckUnitProduction", f"OK unit production build={target.build} layouts=176 steps=2816 "
           "working=1246 output=548 wet=920 saves=880 queued=32 queuedTicks=13440 activation=192 "
           "handoffs=16 handoffTicks=6720 handoffFrames=80")
        fixture_probe(jar_path, tmp_path, "OXIDE_RECONSTRUCTOR_FIXTURE_DIR", [
            "survival_conveyor_delivery_reconstructor_consumes_power_from_actual_payload",
            "reconstructor_supply_limits_inputs_and_liquids_across_480_ticks",
            "f03_unit_factory_plan_minus_one_deselects",
        ], "CheckReconstructorSnapshots", "OK reconstructor complete snapshots")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "production_uses_host_technology_at_placement_and_at_each_upgrade_gate",
        ], "CheckUnitTechnology", f"OK unit technology build={target.build} factories=264 syncs=1056 upgrades=1088")
        fixture_probe(jar_path, tmp_path, "OXIDE_RECONSTRUCTOR_FIXTURE_DIR", [
            "factory_ban_survives_snapshot_checkpoint_and_msav",
            "work_time_is_frozen_on_site_and_recomputed_on_native_read",
            "puddles_survive_the_json_checkpoint_round_trip",
            "factory_two_rallies_cross_door_cap_checkpoint_snapshot_and_full_save",
            "msav_assembler_roundtrip_all_plans_keeps_progress_payloads_drones_and_rally",
        ], "CheckWorldSave", "OK full MSAV assembler tiers=6 snapshots=15")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "fog_sources_reveal_exact_disks_at_edges_and_keep_moved_unit_history",
        ], "CheckFog", f"OK fog build={target.build} cases=185 maps=395 cells=8190720 radar=1200")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "fog_exploration_survives_a_checkpoint_msav_and_late_join_without_the_scout",
        ], "CheckFogSave", f"OK fog persistence build={target.build} teams=2 MSAV and NetworkIO")
        fixture_probe(jar_path, tmp_path, "OXIDE_GRID_FIXTURES", [
            "all_power_modules_measure_consumer_admission_and_partial_supply",
        ], "CheckPowerDemand", f"OK demand build={target.build} blocks=129 consumers=103 cases=1648")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "beam_nodes_join_each_side_before_their_first_diode_transfer",
        ], "CheckBeamTurns", f"OK beam turns build={target.build} layouts=96 steps=1536 first=32 charged=1472 links=3072")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "power_node_placement_uses_its_own_range_and_keeps_disconnected_grids_isolated",
        ], "CheckAutoLinks", f"OK auto links build={target.build} grids=620 steps=1940 readings=4540 "
           "connected=992 drops=40 removed=40 edits=160")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "power_node_reach_and_reconfiguration_follow_live_link_capacity",
        ], "CheckNodeLinks", f"OK power links build={target.build} reach=21801 valid=8957 actions=80 links=427 reverse=427")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "power_rays_preserve_independent_links_when_an_obstacle_changes",
        ], "CheckPowerRays", f"OK power rays build={target.build} layouts=10 changes=320 ticks=4800 "
           "observations=26880 snapshots=40")
        fixture_probe(jar_path, tmp_path, "OXIDE_GRID_FIXTURES", [
            "power_connections_for_every_initialized_pair_include_idle_consumers",
            "explicit_power_contacts_resolve_every_occupied_cell_and_keep_the_saved_link",
        ], "CheckPowerGrid", f"OK power grid build={target.build} blocks=129 pairs=83205 connected=29115 "
           "footprints=127 cells=1245 contacts=1245")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "world_transfer_contains_visible_units_hazards_and_weather_before_the_first_snapshot",
        ], "CheckJoinEntities", f"OK join entities build={target.build} worlds=5 units=80 "
           "types=68 blocks=2 hazards=10 weather=5")
        # Load the native map in a fresh JVM, before any synthetic client
        # map can leave simulated spawn points in the global pathfinder.
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "large_armies_keep_unit_order_across_json_and_native_restart",
        ], "CheckArmySave", f"OK saved army build={target.build} units=6220")
        fixture_probe(jar_path, tmp_path, "OXIDE_FOG_FIXTURES", [
            "fog_wire_scouts_and_player_cross_sight_and_shoot_in_darkness",
            "periodic_sync_chunks_complete_entities_and_keeps_arcnet_lengths",
            "periodic_sync_interleaves_arrivals_and_hazards_after_swapped_removals",
            "imported_weather_cannot_alias_fresh_puddles_players_or_core_ships",
            "a_registered_socket_survives_unrelated_native_entity_ids_and_their_references",
            "periodic_sync_hides_armies_in_group_order_and_respects_the_client_buffer",
        ], "CheckFogWire", f"OK fog network build={target.build} ticks=180 packets=274 hidden=246 returns=12 firing=28 worlds=180 loaded=446")
        fixture_probe(jar_path, tmp_path, "OXIDE_PUMP_FIXTURES", [
            "pumping_tracks_fuel_terrain_power_capacity_and_item_clock_across_snapshots",
        ], "CheckPumps", f"OK pumps build={target.build} cases=60 ticks=32400 snapshots=360")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "conduit_lines_follow_live_building_turns_fractional_time_and_wakes",
            "liquid_bridges_time_unlinked_steps_and_credit_the_rounded_offer",
        ], "CheckLiquidTurns", f"OK liquid turns build={target.build} layouts=24 steps=11520 asleep=1668 wakes=120 wet=8260 snapshots=96 bridgeSteps=7680 bridgeWet=4632 bridgeSnapshots=64")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "all_liquid_modules_check_inlet_filter_capacity_and_residual_stock",
            "liquid_tanks_dump_across_every_edge_with_order_and_junctions",
        ], "CheckLiquidRouting", f"OK liquid routing build={target.build} inputs=4708 layouts=72 ticks=34560 snapshots=288")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "pressure_reactions_compare_all_pairs_and_coalesced_damage",
        ], "CheckLiquidReactions", f"OK reactions build={target.build} layouts=49 ticks=6288 snapshots=8 damage=630 steam=120")
        fixture_probe(jar_path, tmp_path, "OXIDE_CRAFT_FIXTURES", [
            "crafters_match_item_stacks_liquid_rates_attribute_output_and_mid_cycle_snapshots",
        ], "CheckCrafters", f"OK crafters build={target.build} cases=90 ticks=64800 snapshots=540 reloads=90")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "heat_sources_relays_and_consumers_share_live_turns_with_processors",
            "heat_turrets_sample_the_previous_output_and_trigger_the_first_relay_visit",
        ], "CheckHeatTurns", f"OK heat turns build={target.build} layouts=24 frames=4608 sampled=12244 hot=12249 off=2100 "
            "gunLayouts=96 gunFrames=18432 supplied=11106 powered=7870 retained=374")
        fixture_probe(jar_path, tmp_path, "OXIDE_HEAT_FIXTURES", [
            "thermal_routes_follow_rotation_partial_overlap_reverse_order_and_cycles",
        ], "CheckThermalRoutes", f"OK thermal build={target.build} cases=32 ticks=19200 snapshots=780 reloads=156",
            readback_key="OXIDE_HEAT_READBACK")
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
            "contact_with_fires_and_puddles_uses_the_live_entity_order_before_velocity",
        ], "CheckSurfaceTurns", f"OK surface turns build={target.build} cases=120 ticks=5760 "
            "wet=1576 burning=1872 damaged=1872 fires=5184")
        fixture_probe(jar_path, tmp_path, "OXIDE_WEATHER_FIXTURES", [
            "weather_impulses_precede_unit_motion_while_solar_reads_initial_light",
        ], "CheckWeatherTurns", f"OK weather turns build={target.build} cases=18 ticks=2304 "
            "moved=1250 wet=384 spores=128 shade=1815")
        fixture_probe(jar_path, tmp_path, "OXIDE_WEATHER_FIXTURES", [
            "weather_schedule_logic_sensors_wind_opacity_and_native_bodies",
        ], "CheckWeather", f"OK weather build={target.build} cases=42 ticks=21840 calls=42 snapshots=14432 reloads=233 hits=156")
        fixture_probe(jar_path, tmp_path, "OXIDE_FORCE_FIXTURES", [
            "editor_base_shields_repel_bodies_and_absorb_rounds_while_power_decays",
        ], "CheckBaseShields", f"OK base shields build={target.build} ticks=2880 absorbed=8549 pushed=1105 killed=539 falling=279 snapshots=24 reloads=4")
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
            "planet_light_drives_solar_panels_and_snapshot_seconds_across_sector_reloads",
        ], "CheckDaylight", f"OK daylight build={target.build} grid=3276 ticks=5760 states=1920 blocks=12")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "all_consumers_start_without_a_power_sample_and_resume_on_their_own_turn",
        ], "CheckColdGrid", f"OK cold grid build={target.build} blocks=103 steps=824 "
            "active=270 served=225 measured=111")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "demand_keeps_prior_ingredients_but_checks_current_output_space",
        ], "CheckConsumerTurns", f"OK consumer turns build={target.build} layouts=16 steps=2880 "
            "admitted=2096 working=1696 partial=853")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "grid_samples_the_previous_building_turn_before_fuel_and_sunlight_change",
        ], "CheckGeneratorTurns", f"OK generator turns build={target.build} layouts=24 steps=7200 "
            "generated=5337 lit=5827 stored=6346 snapshots=96")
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
            "assembled_operand_slots_match_sync_and_processor_save_order",
            "registered_instructions_keep_defaults_permissions_and_variable_ids",
            "status_operands_resolve_at_execution_time_and_respect_the_selected_revision",
        ], "CheckProcessors", f"OK logic processors build={target.build} ticks=1920 reloads=4 sync=8 slots=222 statuses=96")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "processors_sample_belts_at_their_live_building_slot",
            "world_edits_update_the_live_building_cursor_including_replacements",
            "rotation_resets_the_idle_clock_and_wakes_only_friendly_neighbors",
        ], "CheckLogicTurns", f"OK logic turns build={target.build} cases=24 ticks=3456 variables=13824 deliveries=64 disabled=1060 asleep=2040")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "team_lists_change_between_frames_and_preserve_falls_and_pilot_slots",
        ], "CheckLogicRoster", f"OK logic roster build={target.build} ticks=20 instructions=5640 pilots=6 downed=160")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "runtime_unit_bindings_keep_independent_indices_and_obey_live_permissions",
            "processor_edits_keep_binding_indices_until_the_building_is_replaced",
        ], "CheckBindings", f"OK unit bindings build={target.build} steps=3520 selected=2115 disabled=1013 edits=184 ticks=1920 reloads=52 links=236 buildings=8")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "assembler_source_limits_literal_bits_and_control_flow_follow_each_step",
        ], "CheckLogicSource", f"OK logic source build={target.build} programs=1586 rejected=21 steps=2776")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "processor_print_and_format_preserve_utf16_units_between_instructions",
        ], "CheckLogicText", f"OK logic text build={target.build} programs=205 steps=764 units=81943 partial=53")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "access_constants_survive_variable_sync_sensing_and_native_reload",
        ], "CheckLogicAccess", f"OK logic properties build={target.build} access=77 sync=77 sensors=385")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "message_blocks_keep_utf16_at_printflush_config_sync_and_both_reload_paths",
        ], "CheckMessageUnits", f"OK message units build={target.build} writes=72 records=288 reads=16931 partial=120")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "logic_io_matches_packed_canvases_messages_and_displays_after_reload",
        ], "CheckLogicIO", f"OK logic I/O build={target.build} pixels=960 text=228 displays=3 switches=2 ticks=1440 snapshots=3")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "all_unit_classes_preserve_complete_save_and_sync_bodies",
            "first_periodic_pose_uses_only_the_new_controllers_actual_aim",
        ], "CheckUnitBodies", "OK unit bodies types=70 complete save and sync",
            readback_key="OXIDE_OFFICIAL_UNIT_BODIES")
        fixture_probe(jar_path, tmp_path, "OXIDE_DUMP_FIXTURES", [
            "a_removed_payload_holder_dumps_its_passenger_once_if_the_location_allows_it",
        ], "CheckPassengerRelease", f"OK passenger release build={target.build} cases=370 "
            "released=[48, 48, 0, 0, 60, 36, 0]")
        fixture_probe(jar_path, tmp_path, "OXIDE_DUMP_FIXTURES", [
            "unit_payload_dump_matches_solidity_front_offset_bounds_and_occupancy",
            "passenger_discharge_preserves_velocity_rng_and_spawn_notification",
            "oct_drops_restore_foot_positions_and_keep_the_passengers_velocity",
            "oct_keeps_passenger_controls_across_pickup_and_drop",
            "oct_can_release_at_the_cap_but_lowering_it_before_a_drop_posts_removal",
        ], "CheckPayloadDump", "OK UnitPayload.dump cases=2100")
        fixture_probe(jar_path, tmp_path, "OXIDE_PATH_FIXTURES", [
            "pathfinder_costs_and_first_steps_cover_every_tile_before_and_after_refresh",
        ], "CheckPathfinder", "OK Pathfinder + ControlPathfinder live fields=48 cells=76800")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "logic_item_transfers_match_shared_timers_team_range_and_capacity",
        ], "CheckLogicControl", "OK LExecutor transfers=648 units=12 blocks=3 campaign=648 negative=210")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "logic_sensor_values_match_initialized_entities_and_content",
        ], "CheckSensors", "OK LExecutor sensors=91116")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "block_turns_cover_active_content_and_identify_passive_callbacks",
            "block_turns_include_one_shot_and_active_construction_sites",
        ], "CheckBlockTurns", f"OK block turns build={target.build} blocks=447 active=229 "
            "callbacks=84 disabled=37 steps=512 retained=256 enabled=256 saves=256")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "updated_buildings_report_consumption_to_logic_before_and_after_disable",
        ], "CheckActiveEfficiency", f"OK active efficiency build={target.build} blocks=213 steps=1704 active=507 nulls=6 saves=225")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "building_properties_use_live_stacks_fluids_shields_and_batteries",
            "shared_setprop_reads_one_inventory_through_cores_and_linked_storage",
        ], "CheckProperties", f"OK properties build={target.build} stacks=37224 fluids=21714 energy=846 shields=4 enabled=282 shared=22176 sectorDeltas=22176")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "unit_properties_preserve_dynamic_fields_and_status_durations_in_seconds",
        ], "CheckUnitProperties", f"OK unit properties build={target.build} units=70 dynamic=210 durations=6440 teams=490")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "privileged_writes_keep_the_pilot_and_each_controlled_body_in_sync",
        ], "CheckPilotProperties", f"OK pilot properties build={target.build} cases=66 ships=24 teams=264")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "processor_region_queries_match_tree_order_team_filters_and_aliases",
            "fetch_uses_insertion_order_and_only_typed_filters",
        ], "CheckQueries", f"OK queries build={target.build} queries=1008 hits=5502 fetches=720")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "world_processor_rounds_resolve_every_mount_and_turret_ammunition",
        ], "CheckLogicRounds", f"OK logic rounds build={target.build} rounds=627 missiles=21 sensors=35739")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_SPAWNS", [
            "world_processor_spawn_checks_the_cap_result_effects_and_packet_order_for_every_type",
        ], "CheckLogicSpawns", f"OK logic spawns build={target.build} types=70 attempts=840 created=434 events=434 calls=292")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "marker_edits_survive_checkpoint_msav_and_join_with_localized_text",
        ], "CheckMarkers", f"OK markers build={target.build} programs=41 objects=887 saved=32 joined=31")
        fixture_probe(jar_path, tmp_path, "OXIDE_RULE_FIXTURES", [
            "manifest_rules_survive_map_set_rules_and_checkpoint",
            "team_edits_cover_every_field_and_replace_the_whole_table",
            "large_rule_packets_check_serialized_and_decoded_lengths_separately",
            "headless_messages_and_clientdata_obey_processor_privileges_and_compilation_rules",
            "processor_rules_use_runtime_content_and_persist_without_rebroadcasting",
        ], "CheckLiveRules", f"OK live rules build={target.build} maps=118 frames=118 reloads=118 planets=7 messages=250 editor=30")
        fixture_probe(jar_path, tmp_path, "OXIDE_TIME_FIXTURES", [
            "logic_globals_and_simulation_timers_share_fractional_steps_after_load",
            "tick_tags_round_via_the_same_decimal_reader_as_logic_constants",
            "decimal_commands_and_radices_consume_individual_utf16_units",
            "processors_share_the_logic_random_stream_sent_in_state_snapshots",
        ], "CheckTime", f"OK clock build={target.build} frames=16384 globals=81920 draws=4096 snapshots=64")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "processor_layer_edits_replace_footprints_and_persist_ore_clearing",
        ], "CheckTileLayers", f"OK layers build={target.build} programs=934 cells=38294 packets=135 markers=3")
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
        ], "CheckLogicLocations", "OK LExecutor locate and getBlock=976")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "logic_movement_mining_boost_and_aim_survive_interleaved_orders",
            "logic_mono_keeps_mining_in_flight_for_480_ticks",
            "targetp_tracks_core_ships_and_keeps_object_targets_until_replaced",
            "targetp_samples_bullets_and_displacement_at_fractional_ticks",
            "targetp_follows_projectile_objects_through_expiry_pooling_and_reuse",
            "projectile_pool_overflow_preserves_script_references",
            "logic_bombers_also_check_the_enemy_underneath_the_aircraft",
            "logic_controller_turns_combine_movement_boost_aim_and_launches",
            "mining_beams_and_clocks_at_controller_handoff",
        ], "CheckLogicOrders", "OK LogicAI flight+mining ticks=480")
        fixture_probe(jar_path, tmp_path, "OXIDE_LOGIC_FIXTURES", [
            "independent_mounts_track_released_logic_targets",
        ], "CheckReleasedTargets", "OK released turns=6624")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "terrain_movement_matches_all_entities_and_elevation_thresholds",
            "shoreline_contacts_include_treads_legs_and_large_mechs",
            "recovery_while_lifting_and_drowning_remove_unit_on_the_exact_tick",
            "arc_gameplay_random_streams_match_signed_seeds_and_resume",
            "walkers_cross_two_channels_with_seeded_stride_phases",
            "impossible_tiles_kill_grounded_units_or_force_a_boost",
        ], "CheckTerrain", "OK crossing channels walkers=10 ticks=480")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "heavy_walkers_hit_grounded_enemies_and_break_scenery_on_foot_contact",
        ], "CheckFootfalls", f"OK footfalls build={target.build} ticks=7800 contacts=258 cleared=719 max-error=0.0")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "treads_crush_fragile_enemies_walls_and_props_while_crawlers_follow_motion",
        ], "CheckTracks", f"OK tracks build={target.build} ticks=10080 comparisons=157920 destroyed=266")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "campaign_status_discovery_obeys_immunity_and_ignores_the_affected_team",
        ], "CheckStatusDiscovery", f"OK status discovery build={target.build} cases=4830 packets=3030")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "campaign_resource_events_cover_every_item_and_liquid_with_and_without_a_tech_node",
        ], "CheckResourceEvents", f"OK resource events build={target.build} cases=132 samples=396 packets=60 worlds=99")
        fixture_probe(jar_path, tmp_path, "OXIDE_STATUS_FIXTURES", [
            "every_pair_of_status_effects_updates_shields_health_and_multipliers_in_order",
            "floor_effects_follow_the_actual_tile_at_the_end_of_velocity",
            "water_contact_updates_the_shared_random_stream_on_each_turn",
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
            "random_ground_fields_choose_one_live_group_plus_all_enemy_core_tiles",
            "core_and_flagged_targets_follow_registration_and_disappear_with_their_building",
        ], "CheckWaveFields", f"OK wave fields build={target.build} fields=2560 cells=8068 diversions=915")
        fixture_probe(jar_path, tmp_path, "OXIDE_WAVE_FIXTURES", [
            "wave_controllers_track_chassis_mounts_flag_priorities_and_escorts",
            "strategic_wave_targets_drive_actual_routes_and_mount_locks",
            "saved_wave_builders_keep_command_ai_while_delegating_movement_and_targeting",
        ], "CheckWaveAI", f"OK wave AI build={target.build} routes=162 ticks=77347 shots=103277 triggers=2 crawler-steps=1920 consumed-pool-samples=4975")
        fixture_probe(jar_path, tmp_path, "OXIDE_WAVE_FIXTURES", [
            "mobile_wave_attackers_launch_after_steering_and_apply_instant_damage",
            "naval_emp_crosses_the_shoreline_and_damages_core_and_late_arrival",
        ], "CheckWaveLive", f"OK mobile volleys build={target.build} routes=45 ticks=16200 launches={1219 if target.build == '160.9' else 1216} missiles=6 emp=24")
        fixture_probe(jar_path, tmp_path, "OXIDE_WAVE_FIXTURES", [
            "wave_origins_group_loadouts_controller_timers_and_spawn_effect_packets",
            "wave_shockwave_clears_every_hostile_cell_before_the_next_tick",
            "spawn_repulsion_accounts_for_radius_multiple_markers_and_wave_eligibility",
            "latum_death_places_renale_with_independent_heading_and_controller_clocks",
        ], "CheckDeployment", f"OK wave deployment build={target.build} cases=32 units=3076 children=160 puddles=882 cleared=73 maps=3")
        fixture_probe(jar_path, tmp_path, "OXIDE_BASE_FIXTURES", [
            "base_designs_sort_anchors_rotate_multiblocks_and_transform_relative_links",
        ], "CheckBaseParts", f"OK base designs build={target.build} parts=210 tiles=83920")
        fixture_probe(jar_path, tmp_path, "OXIDE_BASE_FIXTURES", [
            "base_growth_queues_complete_designs_and_reserves_a_ground_route",
        ], "CheckBaseGrowth", f"OK base growth build={target.build} cases=72 ticks=25920 routes=36 designs=1097 tiles=47635")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "launch_debits_vanilla_cargo_core_and_schematic_and_maps_content_ids",
            "legacy_schematics_remap_typed_filters_and_relative_targets",
            "launched_controllers_and_payload_filters_resolve_against_the_new_core",
            "sector_routes_observe_frozen_bases_distance_neighbors_and_fixed_stock",
        ], "CheckLaunch", f"OK launch build={target.build} deployments=5 blocks=7 requirements=39405 cargo=1418 environments=894 shields=16 routes=2912")
        fixture_probe(jar_path, tmp_path, "OXIDE_RECOVERY_CASES", [
            "defeat_preserves_the_order_of_ruins_power_links_and_interrupted_plans",
            "relaunch_uses_the_original_landing_site_only_when_preset_and_size_match",
        ], "CheckRecovery", f"OK recovery build={target.build} maps=4 cells=311072 relaunch=3")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "sector_loss_tracks_defense_corridors_damage_and_blueprint_order",
        ], "CheckSectorDamage", f"OK sector damage build={target.build} layouts=32 sites=2920 plans=1889 damaged=657")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "campaign_rules_payments_and_content_packets_match_both_builds",
            "planet_difficulties_and_rule_packets_match_official_campaign_options",
            "only_campaign_owners_discover_produced_items_and_dumped_liquids",
        ], "CheckCampaign", f"OK campaign build={target.build} presets=285 maps=95 caps=570 packets=375 payments=8 items=326 completions=6 production=1920 syncs=16 options=640")
        fixture_probe(jar_path, tmp_path, "OXIDE_FUNDING_FIXTURES", [
            "research_funding_replays_sector_tables_and_balances_on_both_planets",
        ], "CheckResearchFunding", f"OK research funding build={target.build} cases=248 balances=21176",
            readback_key="OXIDE_FUNDING_READBACK")
        fixture_probe(jar_path, tmp_path, "OXIDE_TREE_FIXTURES", [
            "campaign_research_progresses_through_both_planets_with_partial_payments",
        ], "CheckResearchTree", f"OK research tree build={target.build} visits=46 captures=46 projects=282 payments=1027 items=5238101 checks=433875")
        fixture_probe(jar_path, tmp_path, "OXIDE_SECTOR_REVISITS", [
            "archived_sectors_reapply_planet_rules_and_restore_authoritative_wave_metadata",
        ], "CheckSectorResume", f"OK sector resume build={target.build} cases=388 visits=776 enemyCores=97")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "captured_cores_transfer_on_destruction_and_publish_at_the_next_clock_update",
            "json_keeps_the_attacker_and_delayed_packet_while_msav_keeps_only_the_current_building",
            "neutral_cores_keep_their_module_on_replay_refill_and_both_save_paths",
            "registered_targets_keep_live_order_in_checkpoints_and_reindex_msav_in_tile_order",
        ], "CheckCoreCapture", f"OK core capture build={target.build} layouts=96 samples=774 destroyed=168 published=138 saves=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "objective_scripts_see_filled_cores_and_prebuild_before_the_round_check",
            "wave_clock_and_state_snapshot_share_the_pre_update_enemy_count",
            "core_stock_uses_the_present_teams_before_the_update",
        ], "CheckObjectiveTurns", f"OK objective turns build={target.build} cases=96 ticks=288 first=216 immediate=48 second=96 calls=360")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "server_outcomes_use_live_rules_and_distinguish_sector_capture_from_game_over",
            "captured_sectors_retire_unstaffed_ai_teams_during_their_own_update",
        ], "CheckRoundState", f"OK round state build={target.build} sectors=95 steps=328 winners=140 captures=48 secondPhase=16")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "team_core_rules_refill_respawn_and_respect_pvp_and_editor",
            "assign_players_in_confirmation_order_and_rebalance_for_the_new_world",
        ], "CheckTeamCores", f"OK team rules build={target.build} cases=84 ticks=72072 units=157467 stocks=192192 packets=150 joins=1728 reloads=1440")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "wave_dispatch_distinguishes_an_already_due_wave_from_a_suspended_timer",
        ], "CheckWaveClock", f"OK wave clock build={target.build} ticks=640 dispatched=74")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "editor_terrain_changes_only_the_requested_layer_and_replays_native_data",
        ], "CheckEditorTerrain", f"OK editor terrain build={target.build} blocks=138 steps=1125 valid=813 placed=781 restored=1109 markers=10")
        fixture_probe(jar_path, tmp_path, "OXIDE_CORE_FIXTURES", [
            "live_editor_freezes_autonomous_entities_while_pilots_and_clock_advance",
            "editor_map_load_registers_buildings_under_the_saved_rules_before_the_host_preset",
        ], "CheckEditorTick", f"OK editor clock build={target.build} ticks=480 editing=312 readings=5760 live=451 maps=4")
        fixture_probe(jar_path, tmp_path, "OXIDE_SQUAD_FIXTURES", [
            "spatial_targets_after_demolitions_replacements_and_team_changes",
            "spatial_targets_keep_swapped_sites_in_json_and_rescan_native_tiles",
        ], "CheckSiteOrder", f"OK site order build={target.build} layouts=432 edits=8208 turns=16416 native=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_SQUAD_FIXTURES", [
            "equal_cost_targets_follow_team_and_quadrant_order_after_unit_removal",
        ], "CheckTargetOrder", f"OK target order build={target.build} cases=720 scans=1440 removals=720")
        fixture_probe(jar_path, tmp_path, "OXIDE_SQUAD_FIXTURES", [
            "squad_controller_priorities_defense_mobilization_and_core_clocks",
        ], "CheckSquads", f"OK squads build={target.build} cases=224 ticks=49536 decisions=416 orders=672 weights=624")
        fixture_probe(jar_path, tmp_path, "OXIDE_SQUAD_FIXTURES", [
            "squad_orders_drive_actual_command_ai_until_engagement_or_abandonment",
        ], "CheckSquadOrders", f"OK squad orders build={target.build} routes=54 ticks=35640 moving=26964 rejected=15")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "launched_missiles_follow_moving_aim_until_expiry_or_shooter_loss",
            "fractional_missile_flights_resume_native_and_json_clocks",
            "missile_scans_follow_the_visible_clock_after_replacement_and_reload",
            "builder_payload_changes_cancel_missile_locks_before_the_next_scan",
            "missiles_keep_intent_after_owner_removal_and_track_live_passengers",
            "missiles_cross_a_moving_target_in_live_group_order",
            "missile_locks_use_building_centers_discovery_and_shooter_intent",
            "missiles_retain_locks_between_scans_and_trigger_one_death_weapon",
        ], "CheckMissileFlight", f"OK missile flights build={target.build} routes=28 frames=6130 locks=6048 impacts=61")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "all_initialized_turrets_track_live_reload_barrels_consumption_and_launches",
            "processor_turret_control_samples_point_prediction_possession_and_expiration",
        ], "CheckTurretFire", f"OK turret firing build={target.build} ticks=56280")
        fixture_probe(jar_path, tmp_path, "OXIDE_ADMIN_FIXTURES", [
            "membership_changes_bind_to_the_admitted_client_after_reload",
            "reconnect_grants_use_the_confirmed_session_even_before_the_old_socket_exits",
        ], "CheckMembership", f"OK membership build={target.build} checks=288 granted=18 allowed=62 handoffs=2")
        fixture_probe(jar_path, tmp_path, "OXIDE_LIMIT_FIXTURES", [
            "chat_limits_separate_transport_commands_and_shared_text_history",
        ], "CheckChatLimits", f"OK chat limits build={target.build} cases=10 attempts=68 "
            "delivered=41 warnings=19 floods=4 kicks=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_CHAT_FIXTURES", [
            "client_commands_route_colored_chat_and_private_usage_to_confirmed_recipients",
        ], "CheckChat", f"OK chat build={target.build} commands=578 recipients=1106 team=1024 admin=32 private=50")
        fixture_probe(jar_path, tmp_path, "OXIDE_VOTE_FIXTURES", [
            "client_votes_match_command_feedback_and_results_through_timeout",
            "private_vote_reply_uses_null_chat_metadata_and_reaches_only_the_sender",
        ], "CheckVotes", f"OK votes build={target.build} scenarios=63 commands=154 replies=30 "
            "broadcasts=249 kicks=12 timeouts=51")
        fixture_probe(jar_path, tmp_path, "OXIDE_JOIN_POLICY_FIXTURES", [
            "allowlist_custom_build_decisions_and_history_follow_connect_packet_order",
            "login_names_match_the_live_roster_and_saved_history_without_case_expansion",
            "player_name_case_pairs_cover_the_java_17_repertoire",
        ], "CheckJoinPolicy", f"OK admission build={target.build} cases=192 streams=14 notices=64 custom=6 joins=30")
        fixture_probe(jar_path, tmp_path, "OXIDE_SYNC_FIXTURES", [
            "paused_server_sends_current_health_in_chunks_and_observes_the_runtime_interval",
            "block_batches_follow_team_registration_and_rebuild_native_order_on_load",
        ], "CheckSnapshotClock", f"OK snapshot clock build={target.build} updates=192 health=340 batches=[200, 200, 40, 200, 40]")
        fixture_probe(jar_path, tmp_path, "OXIDE_HOSTING_FIXTURES", [
            "dedicated_settings_match_assignments_resets_and_restart",
            "numeric_settings_and_admission_caps_survive_invalid_edits_and_restart",
            "log_rotation_uses_byte_lengths_and_reopens_the_first_available_file",
            "startup_commands_preserve_order_and_only_edit_the_next_invocation",
            "server_autosaves_follow_arc_time_manual_pause_ownership_and_file_selection",
        ], "CheckHosting", f"OK hosting build={target.build} steps=18 saves=8 restores=2 wave=47")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "welcome_is_private_and_connection_messages_follow_first_confirm_and_final_leave",
        ], "CheckPresence", f"OK presence build={target.build} cases=32 public=16 private=8")
        fixture_probe(jar_path, tmp_path, "OXIDE_ADMIN_FIXTURES", [
            "admin_actions_use_live_rights_and_wave_skips_survive_pause_and_disabled_waves",
        ], "CheckAdminRequests", f"OK admin actions build={target.build} cases=256 skips=64 kicks=4 traces=4 transfers=16")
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
            "name_patterns_preserve_raw_spelling_and_ascii_case_in_unicode_classes",
            "name_backreferences_replay_numeric_named_and_repeated_groups_after_restart",
            "java_lookbehind_bounds_and_ordered_branches_with_shared_captures",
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
            "sector_core_loss_replaces_metal_only_outside_surviving_core_cover",
            "capture_distinguishes_an_indexed_floor_from_a_newly_painted_floor_across_reload",
            "eliminated_conveyors_destroy_passengers_but_keep_carried_buildings",
        ], "CheckDefeat", f"OK defeat build={target.build} layouts=18 plans=570 wallTicks=21189 "
            "unitTicks=30467 wallsLost=115 unitsLost=144 cargos=64")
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
            "turrets_in_a_moving_hold_draw_power_and_fire_from_the_carrier",
        ], "CheckAirTurrets", f"OK turret flight build={target.build} cases=64 ticks=16384 "
            "shots=2507 queued=958 hits=59")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "autonomous_turrets_match_damage_coolant_and_power_across_live_hits",
            "disabled_turrets_track_live_targets_and_finish_beams_between_restarts",
            "turret_locks_follow_the_payload_of_each_erekir_core_unit",
        ], "CheckTurretHits", f"OK turret hits build={target.build} ticks=34560 shots=5203 hits=61 "
            "bodies=186455 smallTicks=1620 interrupted=34560 disabled=11136 locked=9584 "
            "queued=99 shooting=9584 totalShots=8854 totalBodies=314580 disabledLancer=480")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "scathe_live_ammunition_tracks_guidance_impact_fragments_and_reloads",
        ], "CheckScathe", f"OK Scathe build={target.build} cases=9 ticks=19800 launches=24 missiles=9438 splits=5239 bullets={8123 if target.build == '160.9' else 8334} bodies=225")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "carried_support_and_launchers_use_their_live_position_and_grid",
        ], "CheckAirSupport", f"OK air support build={target.build} cases=46 steps=22080 "
            "activity=[3703, 2236, 4281, 1407, 877, 1311, 2270]")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "tractor_and_point_defense_track_turns_hits_and_power_over_two_sync_periods",
        ], "CheckSupportTurrets", f"OK support turrets build={target.build} ticks=1440 snapshots=18")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "map_damage_local_production_and_power_survive_promotion_and_two_reloads",
        ], "CheckMapRecords", f"OK compact map build={target.build} ticks=1500 "
            "syncs=6000 copper=2 graphite=2 coal=10")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "mend_and_overdrive_heat_charge_and_targets_follow_960_power_and_booster_updates",
        ], "CheckProjectors", f"OK projectors build={target.build} ticks=3840 snapshots=52")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "projector_pulses_apply_at_their_own_turn_and_preserve_sleeping_belts",
        ], "CheckProjectorTurns", f"OK projector turns build={target.build} cases=32 frames=8160 sleeping=3136 paused=560 accelerated=5352 repaired=5120 gaps=4")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "support_buildings_share_consumption_repair_and_processor_clock",
        ], "CheckSupportTurns", f"OK support turns build={target.build} layouts=12 steps=3840 clocks=7680 wall=3258 radar=3051 repairs=3822 notices=3714")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "live_belt_queues_keep_lateral_positions_and_order_over_960_ticks",
            "loaded_conveyors_keep_their_packets_and_reset_links_at_the_landing_site",
        ], "CheckBelts", f"OK belts build={target.build} ticks=9360 snapshots=474 slots=28800")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "distribution_settings_and_cargo_survive_map_join_and_save",
        ], "CheckDistribution", f"OK distribution build={target.build} frames=44")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "four_junction_directions_retain_entry_times_through_congestion_boost_and_clock_reset",
        ], "CheckJunction", f"OK junction build={target.build} ticks=960 reloads=8 accepted=696")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "bridge_endpoints_match_buffer_power_warmup_link_changes_and_save_reloads",
        ], "CheckBridges", f"OK bridges build={target.build} ticks=5760 bodies=11520 reloads=24")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "per_item_router_cycles_and_instant_side_selection_track_960_ticks",
        ], "CheckRouting", f"OK routing build={target.build} ticks=7680 snapshots=64 manual=1920")
        fixture_probe(jar_path, tmp_path, "OXIDE_PORT_FIXTURES", [
            "router_placement_native_reload_and_reopened_ports_keep_the_proximity_order",
            "smelter_output_order_survives_native_and_json_restarts_and_port_replacement",
            "bridge_outputs_follow_proximity_and_skip_the_incoming_face_of_large_buildings",
            "liquid_output_pressure_tracks_the_filling_order_and_reopening_of_all_four_ports",
            "item_outputs_reopen_each_port_without_resetting_the_cursor",
        ], "CheckProximity", f"OK proximity build={target.build} placements=12 reloads=12 "
            "replacements=24 rotations=48 ticks=11520 snapshots=96 blocks=447 edges=3752 "
            "smelterTicks=5760 smelterSyncs=48 delivered=798 bridgeSteps=7680 bridgeSyncs=64 incoming=5440 "
            "fluidSteps=21120 fluidSyncs=176 itemSteps=32640 itemSyncs=272 itemSent=15972",
            readback_key="OXIDE_PORT_READBACK")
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
            "competing_lines_share_the_last_core_slot_before_sector_departure",
        ], "CheckCoreContention", f"OK core contention build={target.build} cases=6 ticks=3600 bodies=180 arrivals=1362")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "core_routes_keep_objectives_and_sector_totals_through_congestion_and_reopening",
        ], "CheckCoreRoutes", f"OK core routes build={target.build} cases=84 ticks=40320 bodies=416 "
            f"arrivals={15036 if target.build == '160.5' else 15086}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "unloader_balances_four_neighbors_and_core_access_over_960_ticks",
            "changed_core_access_waits_for_the_next_proximity_update",
            "unloaders_resolve_the_gate_before_opening_a_slot_in_the_source",
        ], "CheckUnloader", f"OK unloader build={target.build} ticks=5760 campaign=1920 "
           "taken=172 permissions=1920 sent=166 loops=32 loopTicks=15360")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "unit_barriers_regenerate_intercept_reflect_push_and_remove_missiles",
        ], "CheckBarriers", f"OK barriers build={target.build} shots=61440 bodies=960 absorbed={10416 if args.previous else 10499} reflected=2384 pushed=200 safe=270")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "offensive_fields_follow_offsets_suppression_boundaries_and_energy_interception",
            "area_fields_fire_between_motion_and_the_next_unit_turn",
            "core_avatars_observe_a_field_only_at_their_own_slot",
            "remote_core_guns_fire_in_the_live_unit_sequence",
        ], "CheckArea", f"OK area fields build={target.build} suppressed=10770 pulses=69 targets=105840 buildings=51840")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "unit_fields_track_individual_reload_attachment_range_and_smart_healing",
            "team_tree_retains_traversal_order_after_subdivision_and_boundary_crossings",
        ], "CheckFields", f"OK unit fields build={target.build} ticks=22080 targets=191520 puddles=13440 layouts=128")
        fixture_probe(jar_path, tmp_path, "OXIDE_OVERLAP_FIXTURES", [
            "overlapping_fields_apply_in_unit_order_while_injured_targets_cross_ranges",
        ], "CheckOverlap", f"OK overlapping fields build={target.build} layouts=4 ticks=5760 bodies=126720 healed=1044 shielded=7182 boosted=72482 reloads=72388 clocks=86400 repairs=34560")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "linked_storage_excess_survives_sector_departure_until_a_specific_item_changes",
        ], "CheckSectorStock", f"OK sector stock build={target.build} cases=48 restarts=24 readings=6336")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "freight_cold_and_warm_sector_windows_preserve_cooldowns_and_fractional_rates",
        ], "CheckFreightRestore", f"OK freight restore build={target.build} ticks=5400 switches=8 cold=2 observations=108000")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "sector_shipments_redirect_in_flight_and_share_import_timers_between_pads",
        ], "CheckShipping", f"OK freight build={target.build} ticks=27960 bodies=36582 syncs=280 exported=800 arrivals=21 turns=12 visibility=16 campaignTurns=420 invasions=23 live=5 depletion=36 readouts=15822 deliveries=14")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "pending_arrivals_distinguish_a_removed_competitor_from_a_reconfigured_one",
        ], "CheckLandingQueue", f"OK landing queue build={target.build} cases=80 ticks=32080 calls=90 empty=4 replaced=10 lead=4 bodies=89040 snapshots=666")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "oct_moves_a_landing_pad_across_a_reservation_and_touchdown",
        ], "CheckPadFlight", f"OK pad flight build={target.build} cases=48 ticks=38688 payloads=16044 floor=46824 snapshots=339 calls=1954 empty=1892 touchdowns=42 flying=16")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "accelerator_builds_a_nucleus_and_preserves_fractional_progress",
        ], "CheckAccelerator", f"OK accelerator build={target.build} cases=16 steps=7680 "
            "active=6029 ready=4708 limits=168960 saves=112 hidden=7656")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "landing_and_launch_turns_interleave_with_processor_stock_and_cooling_draws",
        ], "CheckPadTurns", f"OK pad turns build={target.build} cases=16 frames=5120 launches=64 cooling=2944 occupied=656 observed=652")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "launch_pads_and_landing_pads_run_independent_supply_and_cooldown_cycles",
        ], "CheckPads", f"OK transit pads build={target.build} ticks=8640 bodies=25920 launches=10 arrivals=28 delivered=2616")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "mass_driver_progress_and_projectile_delivery_share_the_processor_order",
        ], "CheckDriverTurns", f"OK driver turns build={target.build} layouts=12 steps=5760 delivered=1800 empty=54 flights=581")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "mass_driver_queues_aim_reload_and_release_across_mixed_shots_and_blocked_receivers",
            "mass_driver_bolts_hit_air_ground_and_shields_or_deliver_once",
        ], "CheckDrivers", f"OK mass drivers build={target.build} ticks=4320 bodies=14400 shots=31")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "containers_load_cross_both_payload_driver_sizes_and_return_empty_after_unloading",
        ], "CheckContainerRoute", f"OK container routes build={target.build} steps=8640 received=2400 "
            "locations=[164, 2090, 285, 871, 120]")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "both_payload_drivers_track_queues_charge_alignment_and_recoil",
        ], "CheckPayloadDrivers", f"OK payload drivers build={target.build} ticks=8640 bodies=28800 delivered=33")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "line_turrets_keep_charged_barrels_through_handoff_and_json",
        ], "CheckLineBarrels", f"OK line barrels build={target.build} layouts=54 ticks=13392 "
            "shots=1080 queued=4068 hits=54 moves=36")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "building_holders_update_live_cargo_on_the_empty_tile_without_a_unit_rule",
        ], "CheckLineCargo", f"OK line cargo build={target.build} layouts=396 updates=44784 "
            "active=42416 shots=214 records=1404")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "payload_lines_visit_their_sources_conveyors_and_work_slots_in_live_order",
        ], "CheckPayloadTurns", f"OK payload turns build={target.build} layouts=72 steps=12960 send=9132 moving=7248 receive=2762 working=540")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "cargo_sensors_distinguish_inbound_stock_work_slots_and_assembler_counts",
            "logic_pickup_respects_inbound_and_processing_slots",
        ], "CheckCargoSensors", f"OK cargo sensors build={target.build} cases=86 readings=602 nulls=311")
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
        ], "CheckPayloadLoaders", f"OK payload loaders build={target.build} ticks=16800 admissions=564 contents=96")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "constructor_filters_cost_and_fractional_refunds_survive_crossing_snapshots",
        ], "CheckPayloadProduction", f"OK payload production build={target.build} ticks=18190 filters=13410 admissions=20304 entries=1440")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "sandbox_payload_sources_create_buildings_and_units_and_feed_voids",
        ], "CheckPayloadSources", f"OK sandbox payloads build={target.build} ticks=7050 bodies=13530 options=12408")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "logic_control_settings_are_typed_and_readable_after_execution",
        ], "CheckSettings", f"OK Logic control build={target.build} changes=34713 rotations=56 colors=1248 enabled=2400 commands=154 controls=12688 copies=3448")
        fixture_probe(jar_path, tmp_path, "OXIDE_TURRET_FIXTURES", [
            "turret_stacks_preserve_order_across_sync_reload_and_repeated_deliveries",
        ], "CheckTurretStacks", f"OK turret stacks build={target.build} blocks=26 ticks=8160 frames=69")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "initialized_repair_beams_retarget_and_snap_across_all_nine_mounts",
        ], "CheckRepairBeams", f"OK Repair beams build={target.build} updates=3240")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "navanax_plasma_tracks_live_targets_and_updates_beam_position_and_pulses",
        ], "CheckPlasma", f"OK Navanax plasma build={target.build} ticks=2940")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "point_defense_follows_moving_targets_and_tracks_each_initialized_mount",
        ], "CheckDefense", f"OK point defense build={target.build} updates=8064")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "flying_attack_runs_turn_past_the_target_and_obey_release_windows",
        ], "CheckFlights", f"OK FlyingAI build={target.build} ticks=1440")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "mount_lead_and_range_under_logic_control_match_moving_and_point_targets",
        ], "CheckAim", f"OK Controller lead build={target.build} cases=7056 mounts=16992")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "beams_compare_piercing_cutoffs_absorption_sap_and_pulse_timing",
        ], "CheckBeams", f"OK Beam impacts build={target.build} cases=952")
        fixture_probe(jar_path, tmp_path, "OXIDE_RECYCLED_FIXTURES", [
            "reused_projectiles_preserve_trail_beam_and_proximity_cooldowns",
        ], "CheckReused", f"OK reused bullets build={target.build} reused=319 updates=1277 fragments=7")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "initialized_unit_mounts_track_turns_alternation_charging_and_delayed_rounds",
            "explicit_fireball_calls_use_arguments_before_local_randomization",
            "minimum_shoot_speed_uses_displacement_for_ai_and_velocity_for_players",
        ], "CheckMounts", f"OK Weapon clocks and launches build={target.build} predicted=0 fireballs=32 bytes=896")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "death_weapons_use_the_actual_muzzle_and_wait_for_projectile_update",
        ], "CheckDeathWeapons", f"OK Death weapons build={target.build}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "initialized_fragments_periodic_shots_and_arcs_match_real_child_bodies",
        ], "CheckSecondary", f"OK Secondary projectiles build={target.build}")
        fixture_probe(jar_path, tmp_path, "OXIDE_WALL_FIXTURES", [
            "wall_damage_deflection_and_return_lightning_match_the_contact_tick",
            "mine_trigger_uses_rounded_tiles_ground_state_and_the_bullet_phase",
            "mine_wear_respects_team_health_cooldown_and_rebuild_rules",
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
            "native_grid_merges_keep_battery_sums_in_member_order",
            "live_cable_changes_keep_the_first_graph_and_reflow_both_sides",
        ], "CheckGrid", f"OK grid build={target.build} cases=12 ticks=11520 active=8628 "
            "partial=2116 unpowered=2852 snapshots=560 diodeTicks=5760 changes=14227 sensors=403200 members=288 balances=5760 links=360 graphSteps=3840 arrays=128")
        fixture_probe(jar_path, tmp_path, "OXIDE_REGEN_FIXTURES", [
            "overlapping_projectors_batch_repairs_and_sample_consumers_before_the_scan",
        ], "CheckRegen", f"OK regen build={target.build} cases=12 ticks=17280 "
            "repairs=46757 active=19414 healing=13696 boosted=12003 partial=3514 snapshots=288 reloads=24 scans=24")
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
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "homing_seeks_discovered_targets_and_obeys_aim_and_impact_history",
        ], "CheckHoming", f"OK homing build={target.build} checks=23040 "
            f"locked={11664 if target.build == '160.9' else 10796}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "allied_projectiles_repair_the_contacted_core_and_ignore_a_full_core",
            "projectile_repairs_reach_building_edges_except_privileged_blocks",
            "following_round_passes_a_destroyed_wall_a_switched_core_and_a_finished_repair",
        ], "CheckCoreHealing", f"OK core repairs build={target.build} shots=288 "
            "checks=1152 healed=192 stopped=168 area=1120 repaired=288 pairs=5 through=4")
        fixture_probe(jar_path, tmp_path, "OXIDE_LIFT_FIXTURES", [
            "elevation_gap_separates_turret_scan_from_radar_homing_beams_and_contacts",
        ], "CheckLift", f"OK flight masks build={target.build} heights=700 "
            "transitions=280 eligible=840 scans=480 checks=7180")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "linked_screens_refresh_on_a_friendly_panel_turn",
        ], "CheckDisplayTurns", f"OK displays build={target.build} layouts=28 steps=5376 "
            "linked=2632 pairs=1351 separate=2968 corners=24 existing=64",
            readback_key="OXIDE_DISPLAY_READBACK")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "door_and_diode_updates_are_visible_at_the_processor_slot",
        ], "CheckUtilities", f"OK utilities build={target.build} layouts=12 steps=5760 open=2736 "
            "levels=10560 locked=1368 off=972")
        fixture_probe(jar_path, tmp_path, "OXIDE_DOOR_FIXTURES", [
            "auto_door_toggles_follow_hitbox_edges_liftoff_and_elapsed_disabled_time",
        ], "CheckDoors", f"OK automatic doors build={target.build} cases=8 ticks=7680 "
            "states=46080 disabled=8460 opened=331 closed=323 active=15280 reads=768")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "repair_targets_and_shockwave_charging_share_the_processor_clock",
        ], "CheckStationTurns", f"OK station turns build={target.build} cases=12 steps=3840 healed=3498 "
            "active=[1929, 2835, 2790, 531]")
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
            "docking_replaces_the_erekir_pilot_without_requesting_a_core_launch",
            "the_first_ship_uses_the_camera_and_live_cores_at_confirmation",
        ], "CheckRespawn", f"OK respawn build={target.build} cases=120 ticks=50400 buildings=72 "
            "spawns=120 waiting=13948 second=24 syncs=8592 rejoins=24 docks=240 arrivals=300 inputs=600 ships=240 "
            "packets=900 mounts=1452")
        fixture_probe(jar_path, tmp_path, "OXIDE_RESPAWN_FIXTURES", [
            "a_reloaded_player_waits_for_confirmation_and_the_remaining_death_timer",
        ], "CheckWorldReload", f"OK reload build={target.build} streams=288 inputs=288 "
            "ticks=15480 spawns=216 waiting=72 packets=504 mounts=432")
        fixture_probe(jar_path, tmp_path, "OXIDE_DUEL_FIXTURES", [
            "autonomous_pursuit_under_falling_cargo_retains_movement_and_weapon_targets",
            "falling_carriers_cross_active_drop_zones_before_impact",
        ], "CheckWreckCombat", f"OK wreck combat build={target.build} ticks=12288 falling=3128 moving=36488 "
            "hurt=16807 locks=73728 triggers=73728 fired=2688 projectiles=49416 "
            "impacts=224 overlapping=1352 ties=32 shielded=17204")
        fixture_probe(jar_path, tmp_path, "OXIDE_DUEL_FIXTURES", [
            "physical_contact_during_a_shared_descent_changes_targets_and_impact_positions",
        ], "CheckWreckContacts", f"OK wreck contacts build={target.build} ticks=9216 falling=2488 moving=27368 "
            "hurt=10465 locks=55296 triggers=55296 fired=2016 projectiles=37635 "
            "impacts=192 overlapping=1352 ties=32 shielded=16848")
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
            "mass_deaths_use_the_last_periodic_stack_without_replaying_the_world",
        ], "CheckDeath", "OK fireball trajectory and ignition ticks=40")
        fixture_probe(jar_path, tmp_path, "OXIDE_DEATH_FIXTURES", [
            "lost_payload_lines_destroy_their_incoming_building_before_the_holder",
        ], "CheckHolderDeath", f"OK holder death build={target.build} cases=104 ticks=2496 "
            "destroyed=88 projectiles=547 hurt=30 pools=62")
        fixture_probe(jar_path, tmp_path, "OXIDE_DEATH_FIXTURES", [
            "building_death_spills_liquids_and_schedules_inventory_and_power_discharge",
        ], "CheckBuildingDeath", "OK building destruction cases=24 ticks=24 projectiles=100")
        fixture_probe(jar_path, tmp_path, "OXIDE_FIRE_FIXTURES", [
            "fire_lifecycle_and_complete_sync_bodies_on_ground_and_buildings",
        ], "CheckFires", "OK Fire.writeSync cases=8 ticks=550 bodies=7613")
        fixture_probe(jar_path, tmp_path, "OXIDE_SPILL_FIXTURES", [
            "liquid_deposits_on_all_floors_and_contact_pairs_match_jar",
            "neoplasm_converts_water_puddles_and_building_liquid_over_480_ticks",
        ], "CheckSpills", "OK liquid deposits floors=107 pairs=121 cases=7425")
        fixture_probe(jar_path, tmp_path, "OXIDE_TERRAIN_FIXTURES", [
            "puddle_evaporation_spread_and_sync_match_live_liquids_over_480_ticks",
        ], "CheckPuddles", "OK Puddle.writeSync liquids=11 ticks=480 bodies=2076")
        fixture_probe(jar_path, tmp_path, "OXIDE_POSSESSION_FIXTURES", [
            "possession_resolves_null_occupied_and_privileged_references_before_forwarding",
        ], "CheckPossession", f"OK possession build={target.build} blocks=447 cases=860 filters=759 "
           "forwarded=304 retired=174 waiting=87 deferred=4")
        fixture_probe(jar_path, tmp_path, "OXIDE_SELECT_FIXTURES", [
            "selecting_a_core_or_entering_a_payload_keeps_the_previous_unit_reference",
        ], "CheckControlSelect", f"OK select build={target.build} cases=1296 filters=1107 selections=373 "
           "spawns=189 despawns=27 passengers=130")
        fixture_probe(jar_path, tmp_path, "OXIDE_LIMIT_FIXTURES", [
            "native_caps_apply_at_add_in_original_order_and_leave_old_formations_intact",
            "environment_deaths_retire_units_and_core_avatars_without_delayed_wrecks",
            "team_caps_follow_avatars_and_nested_passengers_until_impact",
            "legacy_add_keeps_the_entity_readable_until_the_posted_turn",
        ], "CheckUnitLimits", f"OK unit limits build={target.build} saves=12 bodies=1692 remaining=864 "
           "over=828 cases=620 pilots=120 incompatible=408 destroyed=1438 requests=2483 held=56 legacy=9")
        fixture_probe(jar_path, tmp_path, "OXIDE_ORIGIN_FIXTURES", [
            "native_orphaned_avatars_despawn_but_regular_core_ship_types_resume",
            "paused_legacy_avatar_reopens_before_first_turn_with_its_original_map",
            "assembler_spawn_clearance_uses_actual_unit_origin",
        ], "CheckCoreOrigins", f"OK core origins build={target.build} despawns=12 clearance=576 blocked=63 cropped=3")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "direct_entry_compares_every_payload_building_and_unit_at_range_boundaries",
            "moving_entry_matches_flight_boost_and_direct_ground_approaches",
            "logic_entry_compares_control_select_and_payload_motion_at_edges",
            "logic_passengers_resume_commands_until_processor_replacement_or_expiry",
            "logic_freight_selects_passengers_across_reach_and_clock_boundaries",
            "boarding_a_loaded_carrier_releases_its_nested_hold_only_on_success",
        ], "CheckUnitEntry", f"OK unit entry build={target.build} tests=26448 entered=1757 steps=1907")
        fixture_probe(jar_path, tmp_path, "OXIDE_TETHER_FIXTURES", [
            "cargo_tether_consumption_and_spawn_records",
        ], "CheckTethers", f"OK tethers build={target.build} cases=10 ticks=12000 bodies=413 packets=17")
        fixture_probe(jar_path, tmp_path, "OXIDE_TETHER_FIXTURES", [
            "a_moving_loader_keeps_progress_and_retires_its_drone_in_group_order",
        ], "CheckAirLoader", f"OK air loader build={target.build} cases=6 ticks=4320 pairs=1403")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "assembly_consumption_tracks_module_arrivals_and_processor_order",
        ], "CheckAssemblyTurns", f"OK assembly turns build={target.build} cases=36 steps=5184 "
            "active=2673 waiting=144 stocked=4446 working=4419")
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
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "cargo_production_and_unloading_share_the_processor_clock",
        ], "CheckCargoTurns", f"OK cargo turns build={target.build} cases=12 steps=6480 "
            "powered=4830 absent=6456 created=12 shipped=2400")
        fixture_probe(jar_path, tmp_path, "OXIDE_CARGO_FLIGHTS", [
            "concurrent_manifolds_take_and_deliver_in_live_group_order",
        ], "CheckCargoOrder", f"OK cargo order build={target.build} cases=48 loads=144 deliveries=88 received=2388")
        fixture_probe(jar_path, tmp_path, "OXIDE_CARGO_FLIGHTS", [
            "cargo_routes_match_air_motion_transfers_and_backpressure",
        ], "CheckCargoFlights", f"OK cargo flights build={target.build} cases=16 ticks=23040 bodies=1280 "
            "loads=81 drops=85 stale=17799 stored=2840")
        fixture_probe(jar_path, tmp_path, "OXIDE_FACTORY_RESUME", [
            "placing_a_carried_factory_tracks_the_output_across_native_reload_and_cap_changes",
        ], "CheckFactoryResume", f"OK factory resume build={target.build} ticks=128 retained=104 "
            "shared=68 spawns=24 doubles=28 exits=6 rekeys=2 blocked=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_AIR_POWER_FIXTURES", [
            "carried_grids_isolate_charge_production_and_consumption_across_sync",
            "core_pickups_power_only_the_pilots_hold_and_keep_charge_after_landing",
            "in_flight_deconstruction_follows_the_carrier_grid_and_update_rule",
            "carried_unit_blocks_retain_the_live_output_without_repeating_the_body",
            "every_empty_carried_building_uses_its_own_consumption_and_flight_cycle",
        ], "CheckAirPower", f"OK air power build={target.build} layouts=67 states=169920 "
            "bodies=1888 charged=18411 discharged=2331")
        fixture_probe(jar_path, tmp_path, "OXIDE_AIR_POWER_FIXTURES", [
            "stocked_buildings_follow_carrier_power_liquids_and_optional_inputs",
        ], "CheckAirIndustry", f"OK air industry build={target.build} cases=195 steps=46800 "
            "active=19940 saves=780")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "command_cargo_circuits_move_board_unload_and_repeat",
            "armed_carriers_scan_hold_pursue_and_resume_while_following_cargo_routes",
            "looping_carriers_retain_their_phase_without_another_destination",
            "boarding_swaps_live_turns_and_unloading_adds_a_passenger_to_this_tick",
        ], "CheckCarriers", f"OK carrier routes build={target.build} ticks=24000 loaded=300 released=279 poses=34812")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "physics_frames_match_sorted_contacts_layer_changes_and_removal",
            "overlapping_remote_ships_keep_contact_offsets_on_players_only",
        ], "CheckPhysics", f"OK physics build={target.build} ticks=2180 bodies=81362 remote=54528 displaced=54376")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "formations_match_collision_layers_compression_and_obstacle_rays",
            "formed_squad_resumes_each_member_across_queued_waypoints",
            "command_targets_follow_live_pilots_cargo_and_building_instances",
        ], "CheckFormation", f"OK command formations build={target.build} members=4938 clipped={1440 if args.previous else 1451} descending=169 stopped=4938 native=4938 resumed=2640")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "logic_auto_path_uses_core_fields_and_wave_exclusion_radius",
            "boost_landing_respects_occupied_hitboxes_and_solid_ground",
        ], "CheckAutoPath", f"OK auto path build={target.build} routes=96 ticks=51840")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "commanded_pursuit_matches_aim_and_motion_against_units_and_buildings",
            "automatic_targeting_and_patrol_resume_on_the_same_frame",
            "command_search_intervals_distinguish_unloaded_allied_and_removed_targets",
            "boost_orders_follow_attack_and_patrol_locks_through_landing_and_firing",
        ], "CheckAttackOrders", f"OK pursuit build={target.build} routes=196 ticks=117600 rotations={167736 if args.previous else 167826}")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "bounded_orders_compare_ai_pvp_edges_and_reentry",
        ], "CheckAreaPaths", f"OK area paths build={target.build} routes=144 samples=720 moved=388 rejected=264")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "fresh_order_after_each_door_change_uses_the_updated_channel_and_shoreline",
        ], "CheckDoorPaths", f"OK door paths build={target.build} layouts=48 changes=96 samples=1152")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "repeated_retargets_around_a_barrier_follow_the_profile_path_cache",
        ], "CheckRedirects", f"OK redirects build={target.build} routes=48 samples=6432")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "command_flow_around_barriers_matches_steering_and_order_completion",
            "logic_flow_follows_barriers_and_retains_its_destination",
        ], "CheckOrderFlow", f"OK control flow build={target.build} routes=393 ticks=280620 completed=227 retained=165")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "command_waypoints_preserve_inertia_brake_and_finish_in_order",
            "position_orders_coast_over_friendly_buildings_before_the_next_waypoint",
        ], "CheckWaypoints", f"OK command routes build={target.build} ticks=147840 completed=120 buildingRoutes=24 buildingTicks=10080")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "mech_feet_follow_commanded_walks_without_turning_on_external_displacements",
        ], "CheckMechs", f"OK mech steps build={target.build} ticks=9600 turns=5535")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "controlled_snapshots_limit_velocity_slide_against_walls_and_keep_mech_headings",
            "remote_body_interpolation_follows_the_player_sample_and_resets_on_control",
        ], "CheckPlayerMotion", f"OK player motion build={target.build} snapshots=5568 mechs=960 corrections=1745 remote=384 steps=1920 shifted=768 distinct=916 extrapolated=384 ignored=88")
        fixture_probe(jar_path, tmp_path, "OXIDE_INPUT_FIXTURES", [
            "building_while_firing_respects_trigger_and_plans_when_motion_is_ignored",
            "pilot_lift_precedes_mounts_in_play_and_editor",
            "pilots_compete_for_a_landing_in_player_order_after_a_departure",
            "p110_send_message2_uses_player_name_not_ip",
        ], "CheckInputs", f"OK inputs build={target.build} cases=30 ticks=14400 accepted=8880 equal=270 ignored=720 shots=550 during=102 quiet=130 finished=30 playerSensors=230400 near=300 headlessPings=30")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "miner_flight_to_distant_and_nearby_ore_matches_entire_pickup_and_return_cycles",
            "miner_stops_and_drops_cargo_at_the_core_stack_limit_in_both_modes",
            "wave_miner_keeps_the_saved_command_until_reset_and_advances_the_beam_once",
            "miner_weapons_track_an_approaching_enemy_without_interrupting_work",
            "interrupted_miners_retain_height_and_check_weapons_after_boost",
            "miner_ai_keeps_mount_timers_and_excludes_unmineable_or_covered_ore",
        ], "CheckMinerFlight", f"OK miner flight build={target.build} ticks=46080 delivered=2390 counters=92160 extracted=2775 deposited=2390 limitTicks=3360 restoredTicks=3360")
        fixture_probe(jar_path, tmp_path, "OXIDE_CLIENT_FIXTURES", [
            "players_mine_after_selecting_plans_and_share_finite_core_capacity_in_live_order",
        ], "CheckMiningTurns", f"OK player mining turns build={target.build} ticks=4800 receipts=1832")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLAYER_ORE_FIXTURES", [
            "player_mining_keeps_unit_timers_and_delayed_cargo_across_handoffs",
        ], "CheckPlayerMining", f"OK player mining build={target.build} cases=34 ticks=32640 changes=132 toCore=873 pickups=1373 beam=26534 quiet=811 sectorDeltas=65280")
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
            "repair_acquisition_clock_survives_a_hundred_idle_ticks",
            "repair_orders_keep_the_same_building_until_the_next_scan_and_retreat_after_idle",
            "oxynoe_plasma_uses_command_targets_while_a_damaged_ally_is_in_range",
        ], "CheckRepairOrders", f"OK repairs build={target.build} ticks=9000 triggers=3024 launches=177")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "builder_orders_match_credit_flight_resource_stalls_and_completion",
            "airborne_builders_check_their_weapons_after_lifting_from_a_plan",
        ], "CheckBuilderOrders", f"OK builder orders build={target.build} ticks=47520 finishes=55 copper=1119")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "core_builder_retreat_queue_delivery_and_payments",
        ], "CheckCoreBuilders", f"OK core builders build={target.build} ticks=38880 finishes=36")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "construction_and_dummy_recovery_run_in_building_order",
        ], "CheckTowerTurns", f"OK tower turns build={target.build} cases=24 steps=7680 "
            "active=1956 spawned=96 working=3060 finished=14970")
        fixture_probe(jar_path, tmp_path, "OXIDE_TOWER_FIXTURES", [
            "build_tower_rebuilds_one_plan_at_a_time_and_matches_resource_and_queue_snapshots",
        ], "CheckBuildTower", f"OK build towers build={target.build} cases=16 ticks=7680 finished=39 packets=75 active=2069")
        fixture_probe(jar_path, tmp_path, "OXIDE_TOWER_SAVE_FIXTURES", [
            "build_tower_native_save_reopens_active_construction_and_queued_configuration",
        ], "CheckTowerSave", f"OK tower save build={target.build} towers=2 plans=3 active=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLAN_DIRECTION_FIXTURES", [
            "build_plan_directions_match_the_selected_profile_in_snapshots_units_and_towers",
        ], "CheckPlanDirections", f"OK plan directions build={target.build} snapshots=182 plans=3634 units=2 towers=2 placements=768")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "prebuild_sorts_priorities_collects_wall_and_floor_ore_and_resumes_work",
        ], "CheckPrebuild", f"OK prebuild build={target.build} ticks=63420 finishes=48 stored=14976")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "building_and_payload_footprints_clear_only_intersecting_team_plans",
        ], "CheckPlanOverlap", f"OK plan overlap build={target.build} cases=128 removed=10308")
        fixture_probe(jar_path, tmp_path, "OXIDE_GAME_STATS_FIXTURES", [
            "map_objectives_and_campaign_statistics_follow_event_teams_across_sector_visits",
        ], "CheckGameCounters", f"OK game counters build={target.build} visits=4 steps=426 ")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "typed_processor_build_plans_keep_permissions_queue_and_reused_config",
        ], "CheckLogicPlans", f"OK logic orders build={target.build} scenarios=132 steps=3828 queued=2432 breaks=1384 references=80")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "logic_builders_keep_movement_typed_configs_team_payments_and_break_refunds",
            "builder_time_carries_across_processor_control_and_unbind",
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
            "moving_map_buildings_survives_restart_in_transit_and_reuses_removed_cells",
        ], "CheckBuildingPickup", f"OK pickup build={target.build} blocks=282 attempts=15792 admitted=5054 bodies=5054 steps=120 landed=20 blocked=10 cells=984")
        fixture_probe(jar_path, tmp_path, "OXIDE_CARRY_FIXTURES", [
            "building_drops_validate_carrier_collisions_water_and_team_placement_limits",
        ], "CheckBuildingDrop", f"OK landing build={target.build} tests=9600 accepted=4148 blocked=5452")
        fixture_probe(jar_path, tmp_path, "OXIDE_STORAGE_FIXTURES", [
            "attached_storage_joins_and_splits_when_cores_leave_or_switch_teams",
            "logistics_and_stack_transfers_distinguish_shared_storage_and_incineration",
        ], "CheckCoreStorage", f"OK core storage build={target.build} cases=384 moved=192 items=42240 bodies=2880 deposits=12672")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "no_build_regions_use_actual_turret_range_team_flags_and_nearest_protected_core",
        ], "CheckCoreRegions", f"OK core regions build={target.build} cases=33264 allowed=20216")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "tile_overlap_distinguishes_leg_walkers_lift_off_and_exact_edge_contact",
        ], "CheckPlacementUnits", f"OK placement units build={target.build} cases=30687 blocked=3380")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "player_build_speeds_material_stalls_and_ranges_use_the_live_builder",
        ], "CheckPlayerSites", f"OK player sites build={target.build} cases=440 ticks=211200 started=365 finished=413 snapshots=296 repriced=32")
        fixture_probe(jar_path, tmp_path, "OXIDE_PLACEMENT_FIXTURES", [
            "ordered_player_plans_share_one_beam_and_revisit_starved_out_of_range_and_obstructed_sites",
        ], "CheckPlayerQueue", f"OK player queues build={target.build} cases=80 ticks=24000 completed=76")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDER_FIXTURES", [
            "assistants_share_one_construction_and_follow_a_moving_core_player",
            "commanded_assist_follows_player_queues_and_honours_dismantling",
            "immobile_assistants_compare_site_distance_with_their_own_work_range",
            "build_tower_assists_a_player_at_the_site",
        ], "CheckAssistOrders", f"OK assist orders build={target.build} ticks=15840 finishes=22 copper=528")
        fixture_probe(jar_path, tmp_path, "OXIDE_WAVE_FIXTURES", [
            "wave_formations_retarget_heal_unload_and_guide_live_salvos",
        ], "CheckWaveSquad", f"OK formations build={target.build} routes=18 ticks=7470 "
            "missiles=3566 damage=155 heals=138 unloaded=270 shoreline=84")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "lightning_ties_follow_team_trees_and_deal_damage_at_each_turn",
        ], "CheckLightning", f"OK lightning build={target.build} cases=192 segments=2304 ticks=960 damaged=957")
        fixture_probe(jar_path, tmp_path, "OXIDE_BULLET_FIXTURES", [
            "registered_rounds_cross_air_ground_armor_shields_and_allied_walls",
        ], "CheckImpacts", f"OK impacts build={target.build} kinds=154 cases=770 "
            "samples=4620 damaged=444 repaired=10")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "incinerators_check_each_inlet_after_heat_slag_and_control_changes",
        ], "CheckDisposal", f"OK disposal build={target.build} ticks=1440 snapshots=12 items=667 liquids=358")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "configured_sources_keep_transient_stocks_and_production_while_voids_close",
        ], "CheckSources", f"OK sources build={target.build} layouts=3 ticks=2160 bodies=4320 snapshots=36")
        fixture_probe(jar_path, tmp_path, "OXIDE_BUILDING_FIXTURES", [
            "launch_payload_world_stream_and_save_reload_share_cargo_and_expiry",
        ], "CheckLaunchPayload", f"OK launch payloads build={target.build} ticks=2304 saves=12 reads=6")
        fixture_probe(jar_path, tmp_path, "OXIDE_RPC_FIXTURES", [
            "debug_status_calls_match_official_flags_and_acknowledgements",
        ], "CheckDiagnostics", f"OK status build={target.build} flags=16 replies=128")
        fixture_probe(jar_path, tmp_path, "OXIDE_RPC_FIXTURES", [
            "generated_forwarders_preserve_arguments_and_select_connections_not_players",
        ], "CheckForwarding", f"OK forwarding build={target.build} classes=13 recipients=35")
        fixture_probe(jar_path, tmp_path, "OXIDE_RPC_FIXTURES", [
            "preview_batches_commit_once_on_the_server_clock_and_follow_team_changes",
        ], "CheckPlanPreviews", f"OK plan previews build={target.build} requests=17 polls=14 frames=162 empty=54 plans=7102")
        fixture_probe(jar_path, tmp_path, "OXIDE_RPC_FIXTURES", [
            "configure_and_rotate_calls_check_ownership_before_filters_and_undo_private_predictions",
        ], "CheckBuildingActions", f"OK building actions build={target.build} cases=1329 filters=1089 undos=732 forwarded=557")
        fixture_probe(jar_path, tmp_path, "OXIDE_TRANSFER_FIXTURES", [
            "player_inventory_calls_preserve_request_filter_and_campaign_quantities",
            "deposit_cooldowns_share_one_window_across_live_rule_edits",
        ], "CheckItemActions", f"OK inventory actions build={target.build} cases=10560 "
           "filters=6336 deliveries=5808 forwards=8976 recipients=29568")
        fixture_probe(jar_path, tmp_path, "OXIDE_ROTATION", [
            "the_rotation_checks_every_possible_first_map_and_consumes_overrides_once",
            "multiplayer_titles_survive_native_saves_and_the_next_network_world",
        ], "CheckMapRotation", f"OK rotation build={target.build} maps=20 names=60 pools=1200 draws=22840 overrides=3 saves=2 joins=2")
        fixture_probe(jar_path, tmp_path, "OXIDE_RPC_FIXTURES", [
            "discovery_limits_each_encoded_field_and_pads_only_the_lan_reply",
        ], "CheckDiscovery", f"OK discovery build={target.build} listings=35 cutMaps=20 datagrams={6 if target.build == '160.5' else 5}")
        fixture_probe(jar_path, tmp_path, "OXIDE_RPC_FIXTURES", [
            "registry_boundary_and_framework_lengths_match_the_arcnet_reader",
            "repeated_world_transfers_use_distinct_headers_and_matching_chunks",
        ], "CheckRegistry", f"OK registry build={target.build} unknown=82 framework=2048 "
           "replies=256 udpIsolated=1 tcpClosed=1")
        fixture_probe(jar_path, tmp_path, "OXIDE_RPC_FIXTURES", [
            "server_ingress_and_menu_limits_match_the_packet_registry",
        ], "CheckIngress", f"OK ingress build={target.build} decisions=346 callbacks=112 valid=22 dispatched=22")
        fixture_probe(jar_path, tmp_path, "OXIDE_RESPAWN_FIXTURES", [
            "team_changes_retain_possession_and_require_editor_or_operator",
        ], "CheckEditorTeams", f"OK editor teams build={target.build} syncs=144 transferred=48 saves=2")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_FIXTURES", [
            "falling_aircraft_restore_their_hold_and_group_slot_on_every_world_stream",
        ], "CheckFallingSave", f"OK falling save build={target.build} samples=305 bodies=1174 "
           "frames=305 syncs=1174 passengers=450", readback_key="OXIDE_FALL_READBACK")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_ORDER_FIXTURES", [
            "native_falls_resume_position_and_attack_orders_until_impact",
            "aircraft_identity_survives_native_read_until_kill_or_impact",
            "processors_bind_command_and_release_aircraft_through_descent",
            "processor_work_and_inventory_follow_a_native_descent_through_restarts",
        ], "CheckFallingOrders", f"OK falling orders build={target.build} cases=126 ticks=6174 "
           "attacks=882 queued=44 missiles=10 bodies=13474 syncs=13474 mounts=12985 shooting=6238 targets=1786 leaders=96")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_ORDER_FIXTURES", [
            "logic_guns_during_descent",
        ], "CheckFallingGuns", "OK descent guns cases=74 samples=3641 firing=1932")
        fixture_probe(jar_path, tmp_path, "OXIDE_PILOT_WORK", [
            "pilot_work_after_a_lethal_hit",
        ], "CheckPilotWork", "OK pilot work cases=96 samples=5472 plans=1832 breaking=324 "
           "paused=1792 loaded=5376 done=44 syncs=5376")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_EFFECTS", [
            "pilot_guns_during_descent",
        ], "CheckPilotWrecks", "OK pilot wrecks cases=90 samples=5040 firing=3584 "
           "mounts=10416 rounds=194 healed=18 other=6 syncs=5172 beams=840 stacks=1674 deliveries=30")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_ORDER_FIXTURES", [
            "saved_plans_contribute_during_descent_and_stop_on_impact",
            "descending_workers_keep_actual_ore_plans_and_repair_targets",
        ], "CheckFallingBuild", f"OK falling build build={target.build} cases=36 ticks=1764 steps=1800 "
           "plans=1295 construction=1574 completed=9 copperLeft=3261")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_FREIGHT", [
            "falling_carriers_observe_logic_transfer_clocks_and_privileged_cargo_changes",
            "processor_entry_suspends_the_native_fall_until_payload_discharge",
        ], "CheckFallingFreight", f"OK falling freight build={target.build} cases=45 samples=2250")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_EFFECTS", [
            "status_deaths_retire_core_ships_once_even_after_a_later_heal",
            "falling_statuses_expire_damage_heal_and_preserve_order_through_restart",
            "world_processor_writes_follow_the_aircraft_until_impact",
        ], "CheckFallingEffects", f"OK falling effects build={target.build} cases=78")
        fixture_probe(jar_path, tmp_path, "OXIDE_FALL_LOADER", [
            "manifold_tether_observes_original_loader_through_death_and_native_descent",
        ], "CheckFallingLoader", f"OK falling loader build={target.build} cases=8 ticks=240 "
           "bodies=240 syncs=240 removed=4 retained=164 loaded=123 delivered=74")
        fixture_probe(jar_path, tmp_path, "OXIDE_FIELD_FIXTURES", [
            "broken_unit_fields_survive_json_native_and_embarked_restarts",
        ], "CheckFieldResume", f"OK field resume build={target.build} ticks=1120 readings=3366 "
           "passengers=1122 recovered=4", readback_key="OXIDE_FIELD_READBACK")
        fixture_probe(jar_path, tmp_path, "OXIDE_LIVE_CAP_FIXTURES", [
            "live_additions_post_rejections_for_waves_children_and_reinforcements",
        ], "CheckLiveCap", f"OK live caps build={target.build} cases=280 bodies=1240 "
           "rejected=352 destroyed=352 effects=1000")
        # Offset the paired profiles so they contend less for the serial
        # Rust runner. Keep both official readbacks inside each fixture.
        schedule = fixture_shards(fixtures)
        stagger = args.previous and bool(os.environ.get("OXIDE_PAIRED_EXPORTS"))
        with tempfile.TemporaryDirectory(prefix="probe-jvm-") as scratch:
            shared = os.environ.get("OXIDE_PROBE_CDS") == "1" and (args.shard or "").startswith("fixtures-")
            jvm = ProbeJvm(TOOLS_CLASSES, Path(scratch) if shared else None)
            for probe in replay_order(schedule, fixtures, args.shard, stagger=stagger):
                params, kwargs = fixtures[probe]
                check_fixture(*params, **kwargs, server=server, build=target.build, jvm=jvm)
                selected += 1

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
