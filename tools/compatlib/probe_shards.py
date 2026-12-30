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

# Scheduling hints for two profiles on one two-core runner. Measured
# both Rust exports and all four JAR replays for each fixture family.
# Start from half their CPU time, allow another quarter of serial Rust
# time for lock contention and include worker waits for batteries and
# door paths. Keep the common case at four and list costs of seven or more.
DEFAULT_COST = 4
COST = {
    "CheckBattery": 31, "CheckAttackOrders": 30, "CheckWaveAI": 23,
    "CheckFallingOrders": 19, "CheckFormation": 19, "CheckRecovery": 16,
    "CheckLogicBuilders": 14,
    "CheckLogicOrders": 14, "CheckMarch": 14, "CheckPlayerSites": 14,
    "CheckTurretHits": 14,
    "CheckOrderFlow": 13, "CheckSectorResume": 13,
    "CheckAssistOrders": 12, "CheckConvoy": 12, "CheckEscort": 12,
    "CheckSurfaceTurns": 12, "CheckBaseGrowth": 11, "CheckCampaign": 11,
    "CheckMissileFlight": 11, "CheckBuildingActions": 10, "CheckCoreStorage": 10,
    "CheckFallingEffects": 10, "CheckInputs": 10, "CheckNameBans": 10,
    "CheckWaveLive": 10, "CheckWreckCombat": 10, "CheckAirPower": 9,
    "CheckChains": 9, "CheckControlSelect": 9, "CheckDoorPaths": 9,
    "CheckDrills": 9, "CheckFallingBuild": 9, "CheckLaunch": 9,
    "CheckPilotWork": 9,
    "CheckLiveRules": 9, "CheckMixedDefense": 9, "CheckPilotWrecks": 9, "CheckPrebuild": 9,
    "CheckSavedPlans": 9, "CheckWreckContacts": 9, "CheckBuilderOrders": 8,
    "CheckDeployment": 8, "CheckTurretFire": 8,
    "CheckWaypoints": 8, "CheckAirTurrets": 7, "CheckAssemblyFlight": 7,
    "CheckCarriers": 7, "CheckCoreBuilders": 7, "CheckDefeat": 7,
    "CheckFallingGuns": 7, "CheckForce": 7, "CheckLineCargo": 7, "CheckLiquidRouting": 7,
    "CheckMinerFlight": 7, "CheckPayloadProduction": 7, "CheckPossession": 7,
    "CheckReleasedTargets": 7,
    "CheckSkirmish": 7, "CheckSquadOrders": 7, "CheckUnitLimits": 7,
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
