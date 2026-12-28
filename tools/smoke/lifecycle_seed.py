"""Prepare the shared build, break, kill and respawn scenario from the legacy save."""
import json
import sys
from pathlib import Path

path = Path(sys.argv[1])
world = json.loads(Path(__file__).with_name("smoke-world-158.json").read_text())
# The original 240 HP core can fall before the Zenith reaches the pilot.
world["core_health"] = 6000
# Both clients mine here. The original Maze floor need not contain ore.
ore = (35 << 16) | 100
world["terrain"] = dict(floors=[[ore, 33]], overlays=[[ore, 167]])
# Keep the original ground attacker and bomber. A Zenith can also
# hit the flying core ship, which the Horizon's bombs cannot target.
world["enemies"].append(dict(
    world["enemies"][1], id=3000002, unit_type=17, x=1280.0, y=800.0,
    rotation=180.0, health=700.0, move_speed=1.7, attack_damage=14.0,
    attack_reload_time=40.0, attack_range=140.0,
))
path.write_text(json.dumps(world))
