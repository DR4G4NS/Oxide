# Gaps

Concrete, located divergences from Mindustry v8 **160.9** that are still open in
this tree. This is **not** the product-level gap list — that lives in
[README.md](README.md) (§ Gaps — Serpulo / Gaps — Erekir) and summarizes *content coverage and
product limitations*. This file describes *behaviour that is ported but wrong*,
with the exact vanilla anchor and the exact Oxide anchor, so the next agent can
fix one item without re-deriving the investigation.

Navigation, JAR tooling, and the client-in-the-loop harness recipe:
[navigation.md](navigation.md).

## Ground rules

- Keep each fix focused on the requested divergence; combine gaps only when the task explicitly requires it.
- **Verify against the JAR, not against this file.** Line numbers drift; the
  named method is the stable anchor. If the anchor moved, fix the anchor here in
  the same change.
- Every item lists the **test that must exist** before it is closed. A gap
  closed without that test is not closed. If the client predicts the block, the
  test must span **> 360** game ticks and cross a `BlockSnapshot`
  ([ARCHITECTURE.md](ARCHITECTURE.md) § Protocol contract, rule 15).
- When you close a gap, **delete its section** and, if the behaviour is still
  short of vanilla in a smaller way, replace it with the narrower statement. Do
  not leave a changelog behind — that is what git is for.
- `P0` = actively wrong on the wire or contradicts a documented contract.
  `P1` = observable by a player. `P2` = exactness, not yet observed to matter.

Vanilla source paths are relative to an external Mindustry checkout. The target
identity is pinned in [compat/current.toml](compat/current.toml); see
[navigation.md](navigation.md#compatibility-evidence) for verifying the JAR and
using source as a reference. Java is never copied into `src/`.

## Remaining Serpulo behaviour and validation gaps

These limitations do not imply that the corresponding implemented paths have
full vanilla parity. The target oracle remains the pinned 160.9 JAR.

| Area and owner | Remaining behaviour or required evidence |
|---|---|
| Projectiles — `src/network/combat/projectiles.rs` | The two JARs agree on 500 moving launches including inherited velocity, ten guidance cases, 132 proximity fuses and 72 artillery, missile and EMP impacts. In 14,400 sweeps the four desktop and server JARs match the 13,837 unit contacts in tree order and the exact impact coordinates, including 2,995 sweeps with multiple hits. The secondary firing probes cover 176 fragment, interval and lightning cases, 1,665 projectile bodies, 24 missiles and two timed volleys. The player trajectories cover all six core bodies in 384 PvP scenarios. Each JAR also matches 34,072 frames across 952 beam, rail, sap, absorption, knockback and incendiary cases. These include consecutive rail kills. Two overlapping projectors match 3,428 launches and 67,906 moving projectile states over 5,760 ticks. Another 38,400 updates match projector consumption, phase boosts, coolant mixes, logic sensors, 4,978 absorbed shots, 183 blocked explosions and 24 reloads. Two moving barriers, a projector, Duo and Segment agree over 5,760 ticks with 288 launches, 335 point-defense shots and 98,171 projectile states in 160.9 or 98,592 in 160.5. Another eight layouts match 128 placements and 516 launches, including a late Duo, replacements under fire and changes to the order of the building group. The four JARs also agree on 56,160 building group checks with 246 transports going to sleep, 222 waking up and 828 shots in 207 groups of four. Continuous ammunition supply matches 311,040 building checks, 977 deposits, 1,188 withdrawals and 2,075 shots, with 311 transports sleeping and 299 waking. Three conveyor types match 9,360 ticks, including 28,800 group slots and 474 snapshots across fixed, placement and map-load order. A router placed between two existing neighbors can see different port ordering across JVMs. Oxide uses stable placement and edge ordering. |
| Turrets — `src/network/combat/turrets/` | Both builds match the 67 firing combinations for 56,280 updates. The 64 projectile cases also agree on damage, shields, RNG, 186,455 projectile states and 448 full building bodies over 540 ticks per case. The projectile comparison holds the target’s status multipliers fixed. A separate test of Scathe’s three loads runs for 19,800 ticks, tracks moving targets, and checks 24 launches, 9,438 missile states, 5,239 split states and 225 full turret bodies. The two builds have different secondary projectile counts. The elevation tests compare 700 body heights across all 70 types, including 280 transition states. There are 480 stock turret searches and separate checks for missile guidance, radar, lightning and direct contacts. Six skirmishes with three autonomous turrets apiece match 1,822 shots, 50,367 projectile states and 162 full turret bodies on the desktop and server JARs. They compare 51,840 unit updates and all status entries, including 40 updates with a repeated effect. The units use prescribed velocity inputs. An autonomous attack with several squads and mixed support fields remains unverified. |
| Weapons — `src/network/simulation/units.rs`, `waves.rs` | Initialized JARs match 64,800 mount updates with 1,879 projectiles, 29 missiles and all TypeIO mount bytes. Player input, waves, LogicAI and commands share this state. The JARs also match 8,496 mount commands, 1,440 ticks of flying attack runs and 325 launches from 17 units over 3,060 wave updates. Oxynoe, Aegires and Cleroi match 8,064 point defense updates and 82 interceptions per build. Four Navanax plasma mounts match their targets, aim, ignition cells, damage and random state across 1,680 updates, including the previous build’s intercept calculation. All nine repair beams match 3,240 updates per build, including clamped aim, locks and strength. Both builds match 13,440 remote builder updates including 88 shots while working, duplicate and mismatched input, selection, chat and mount bytes. Mixed clients see the firing builder in survival and in a paused sandbox queue. Both clients also retain a Dagger’s cargo and final position through a handoff from logic to a player and back, with 90 ms of latency each way, reordered UDP traffic and 20% packet loss. The link splits at least four client TCP writes across 65 ms gaps while snapshots arrive. Rust also tests interruptions after every byte of a frame. The trace uses one pilot at a time. |
| Destruction — `src/network/combat/destruction/` | The JARs agree on 264 unit inventory scenarios, eight falls and payload cases, a fireball flight and 120 death weapon scenarios with the Crawler and all seven missiles. Direct hits and splash damage match all 21 types of falling aircraft in 168 cases, including 110 early removals. Two simultaneous crashes match 3,072 ticks in 32 cases with charged batteries, explosive cargo and an enemy projector. Another 64 crashes match 6,144 updates of defenders steering through the blast area, including 3,008 injured states and 368 shots. The defenders follow prescribed waypoints. Combat against independently chosen moving targets during a fall still needs coverage. |
| Support units — `src/network/units/mining.rs`, `simulation/units.rs` | Ore selection, available stances and a stationary 800-tick mining cycle match both clients. Both JARs match 22,080 updates of repair, shield regeneration, overclock and self-repair, with 191,520 unit and 13,440 puddle comparisons. The limited repair search matches 128 spatial layouts. Area field checks cover 69 pulses, 105,840 unit states and 51,840 building states per version. Four unit shields match 61,440 shots and 960 unit contacts, including the different force field cooldown and health scaling in 160.5. Eight commanded miners match 46,080 flight and extraction ticks, delivering 2,390 items over short and long routes. Both builds match 16,320 player mining ticks on eleven unit types and six core ships. Of 66 pilot changes, 33 occur with items in transit. Two orders on each live client produced three pickups and three core transfers. With 22 moving units, overlapping fields match 126,720 unit states across four update orders, including the tick when overclock changes reload speed. The two beam stations and the ozone tower agree on 23,040 building states, 145,920 unit states and 576 power graphs, including two coolants in one turret. Both traces prescribe movement and damage. Combat against those groups under live steering still needs coverage. |
| Live rules — `src/network/units/rules.rs`, `wire/bootstrap.rs` | The 160.9 and 160.5 clients match 78 rules states across five game modes on Maze, including edited spawn groups, objectives, flags, rejoining and a fresh process. Both JARs match 5,808 waves across 65 spawn groups and 43,200 objective states. Operator edits are limited to the modeled Rules fields. Full campaign progression across sectors is separate. |
