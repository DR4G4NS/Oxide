"""Distribute the complete JAR gate without changing local replay order."""

from collections.abc import Iterable

FIXTURE_SHARDS = tuple(f"fixtures-{i}" for i in range(1, 7))
SECTOR_PARTS = ("geography", "landscape", "numbered")
CI_SHARDS = ("tables", "maps", "terrain", "sectors", *FIXTURE_SHARDS)
MAP_PROBES = {
    "CheckCatalog": "maps",
    "CheckFilters": "terrain",
    "CheckGeography": "geography",
    "CheckSectorWaves": "geography",
    "CheckLandscape": "landscape",
    "CheckNumbered": "numbered",
}

# Approximate cost of an export and four JAR replays on a two-core
# worker. Allow for serialized Rust work and for the real path worker
# waits in Battery and DoorPaths. Keep short probes at the common cost.
DEFAULT_COST = 4
COST = {
    "CheckAttackOrders": 34, "CheckBattery": 29, "CheckFallingOrders": 20, "CheckFormation": 18,
    "CheckWaveAI": 18, "CheckSectorResume": 17, "CheckAssistOrders": 16, "CheckCampaign": 16,
    "CheckLogicBuilders": 16, "CheckOrderFlow": 16, "CheckRecovery": 16, "CheckSurfaceTurns": 16,
    "CheckTurretHits": 16, "CheckPlayerSites": 15, "CheckConvoy": 14, "CheckMarch": 14,
    "CheckFallingBuild": 13, "CheckFallingEffects": 13, "CheckUnitResume": 13, "CheckEscort": 12,
    "CheckSavedPlans": 12, "CheckBuildingActions": 11, "CheckControlSelect": 11,
    "CheckCoreStorage": 11, "CheckInputs": 11, "CheckThermalRoutes": 11, "CheckAirPower": 10,
    "CheckBaseGrowth": 10, "CheckBuilderOrders": 10, "CheckLogicOrders": 10,
    "CheckMissileFlight": 10, "CheckUnitLimits": 10, "CheckWaveLive": 10, "CheckWreckCombat": 10,
    "CheckBeamTurns": 9, "CheckDeployment": 9, "CheckNameBans": 9, "CheckPartialBuild": 9,
    "CheckPathfinder": 9, "CheckPlayerQueue": 9, "CheckPrebuild": 9, "CheckRespawn": 9,
    "CheckSquadOrders": 9, "CheckChains": 8, "CheckLiveRules": 8, "CheckMinerFlight": 8,
    "CheckPadFlight": 8, "CheckPossession": 8, "CheckResumeSave": 8, "CheckSkirmish": 8,
    "CheckTurretFire": 8, "CheckWreckContacts": 8, "CheckAutoPath": 7, "CheckCarriers": 7,
    "CheckCoreCapture": 7, "CheckCoreRegions": 7, "CheckDefeat": 7, "CheckFallingGuns": 7,
    "CheckHosting": 7, "CheckLandingQueue": 7, "CheckMapEdits": 7, "CheckMixedDefense": 7,
    "CheckRegen": 7, "CheckSquads": 7, "CheckStatusTicks": 7, "CheckTargetOrder": 7,
    "CheckUnitHistory": 7, "CheckWaypoints": 7,
}


def fixture_shards(probes: Iterable[str]) -> dict[str, str]:
    """Schedule long comparisons first. Break ties by probe and shard name."""
    loads = dict.fromkeys(FIXTURE_SHARDS, 0)
    schedule = {}
    for name in sorted(probes, key=lambda n: (-COST.get(n, DEFAULT_COST), n)):
        if name in schedule:
            raise ValueError(f"duplicate fixture probe {name}")
        if name in MAP_PROBES:
            schedule[name] = MAP_PROBES[name]
        else:
            group = min(loads, key=loads.__getitem__)
            loads[group] += COST.get(name, DEFAULT_COST)
            schedule[name] = group
    return schedule


def includes(requested: str | None, group: str) -> bool:
    return requested is None or requested == group or (requested == "sectors" and group in SECTOR_PARTS)


def replay_order(schedule: dict[str, str], probes: Iterable[str], shard: str | None, *, stagger: bool) -> list[str]:
    """Keep the class archive warm-up first, then put the second gate half a group ahead."""
    order = [name for name in probes if includes(shard, schedule[name])]
    if not stagger or shard not in FIXTURE_SHARDS or len(order) < 4:
        return order
    middle = len(order) // 2
    return [order[0], *order[middle:], *order[1:middle]]
