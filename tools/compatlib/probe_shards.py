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

# Approximate seconds for the Rust export and both JARs, rounded from
# Actions runs 52272024772 and 52273147622, adjusted for larger replays
# of portable buildings and missiles. These are scheduling hints only.
COST = {
    "CheckAirPower": 15, "CheckAirTurrets": 7, "CheckScathe": 9,
    "CheckUnitLimits": 38, "CheckBattery": 33, "CheckAttackOrders": 26,
    "CheckMarch": 24, "CheckConvoy": 22, "CheckOrderFlow": 21,
    "CheckEscort": 14, "CheckTurretHits": 13, "CheckRecovery": 12,
    "CheckChains": 12, "CheckWaveAI": 11, "CheckMixedDefense": 11,
    "CheckWreckCombat": 10, "CheckPrebuild": 9, "CheckSkirmish": 9,
    "CheckPlayerSites": 9, "CheckPayloadProduction": 8, "CheckBeltMotion": 7,
    "CheckDrills": 7, "CheckCoreStorage": 7, "CheckPathfinder": 6,
    "CheckCoreBuilders": 6, "CheckCampaign": 6, "CheckResearchTree": 6,
}


def fixture_shards(probes: Iterable[str]) -> dict[str, str]:
    """Schedule long comparisons first. Break ties by probe and shard name."""
    loads = dict.fromkeys(FIXTURE_SHARDS, 0)
    schedule = {}
    for name in sorted(probes, key=lambda n: (-COST.get(n, 3), n)):
        if name in schedule:
            raise ValueError(f"duplicate fixture probe {name}")
        if name in MAP_PROBES:
            schedule[name] = MAP_PROBES[name]
        else:
            group = min(loads, key=loads.__getitem__)
            loads[group] += COST.get(name, 3)
            schedule[name] = group
    return schedule


def includes(requested: str | None, group: str) -> bool:
    return requested is None or requested == group or (requested == "sectors" and group in SECTOR_PARTS)
