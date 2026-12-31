# Navigation

Find the code and evidence for one behaviour. Use the section that matches the
question; the [architecture contract](ARCHITECTURE.md) and
[validation matrix](CONTRIBUTING.md#validation) own the implementation rules and
completion checks. Known divergences live in [gaps.md](gaps.md).

| Starting point | Go to |
|---|---|
| Packet name, action, or snapshot field | [Follow a packet](#follow-a-packet) |
| Block name, class, or balance value | [Find the owning domain](#find-the-owning-domain) |
| Uncertain ID, field width, or vanilla behaviour | [Compatibility evidence](#compatibility-evidence) |
| Rust state looks correct but the client rolls back | [Client prediction](#client-prediction) |
| Reproduce against the official client | [Client harness](#client-in-the-loop-harness) |
| Joining client receives different rules | [Streamed rules](#streamed-rules) |

## Compatibility evidence

The [release pins](compat/current.toml) record the source commit, sizes and
SHA-256 digests for both editions of both releases.

1. Use the **verified JAR for the selected profile** as the authority on wire
   layouts and behaviour. Both clients announce build 160.
2. Compare the extracted facts for [160.9](compat/160.9/) and
   [160.5](compat/160.5/). Start with `packets.json`, `rpc.json`,
   `typeio.json`, `content.json`, `entity-sync.json`, `streams.json`,
   `saves.json`, `rules.json` and `logic.json`.
3. Use an external Mindustry checkout at the corresponding `source_commit` to
   follow control flow. Verify layout and constants against the selected JAR.
   Keep the original Java outside `src/`.

From the repository root, run the full comparison with Rust stable, JDK 17 and
Python 3.11 or newer. Keep the downloaded files under `.cache/mindustry/`.

```bash
set -e
MINDUSTRY_CURRENT_JAR="$(python3 tools/fetch_current_mindustry.py --quiet)"
MINDUSTRY_PREVIOUS_JAR="$(python3 tools/fetch_current_mindustry.py --previous --quiet)"
export MINDUSTRY_CURRENT_JAR MINDUSTRY_PREVIOUS_JAR
current="$(python3 tools/fetch_current_mindustry.py --server --quiet)"
previous="$(python3 tools/fetch_current_mindustry.py --server --previous --quiet)"
bash tools/compat_jar_gate.sh --server-jar "$current"
bash tools/compat_jar_gate.sh --previous --server-jar "$previous"
```

[CI](.github/workflows/ci.yml) builds one Rust test executable for the JAR jobs.
Ten Linux jobs each run both releases in separate working directories.
They share a file lock for serial Rust exports and readbacks. Java comparisons
can overlap. A failure in either release fails the job after both have finished.
The [paired exports](tools/compatlib/paired_exports.py) generate both
versions in one Rust run. Four aircraft probes also produce common native
saves and traces. Missile comparisons share three files and read five
additional traces per release. Player input, logic, builder, miner, carrier, formation and
wave probes also separate common traces from the output for each release.
The same file can serve all four JARs for tests including name filters,
order routing, production, world logic, landing pads and live rules.
The job checks file counts, rejects unexpected or empty
files and gives each release a private copy of its own files and the common
inputs. It discards them when it exits. Exports that read a JAR or require a Rust
readback run separately for each release. This includes Rust tests that
read maps extracted from a JAR. The self-tests compare the exporter names
and environment keys between profiles before accepting a shared case.

The groups cover manifests and tables, the complete map catalog, fresh terrain
generation, sector generation and six sets of fixtures.
The [scheduler](tools/compatlib/probe_shards.py) balances the longer tests across those
groups. Its weights count both profiles and both JARs, including the
serialized Rust work and the time spent waiting for path workers.
Weights only choose a group. They never skip or shorten a comparison.
The paired fixture jobs start with the same test for both releases to
train the class archives. The previous release then starts halfway
through its group and wraps around to the second test. This separates
long serial exports that would otherwise compete for the same lock.
The self-tests compare group membership, inputs, markers and readback
keys in both orders. Single-profile and unsharded runs keep the original
registration order.
The `sectors` job combines `geography`, `landscape` and `numbered`,
which also work as individual replay options. Each fixture goes through both official editions.
To repeat one failing group, use `python3 tools/compat_jar_probes.py --list-shards`
and append `--shard` with the group name to the matching gate command above.
Omitting `--shard` runs every group. Keep Rust test execution serial within a job.

The six paired fixture jobs use [HotSpot class sharing](tools/compatlib/probe_jvm.py)
on Java 17. The first comparison for each desktop or server JAR trains its
own class archive. Every comparison still runs in a fresh JVM. The temporary
inspector package and archives stay in that job. Only classes are shared.
A direct gate uses the ordinary class path. For a local timing comparison,
point `OXIDE_FIXTURE_RUNNER` at the Linux test executable built by
[the fixture job](.github/workflows/ci.yml), then run

```sh
export JAVA_TOOL_OPTIONS="-XX:ActiveProcessorCount=2 -Xmx1750m"
for shared in 0 1; do
  for group in 1 2 3 4 5 6; do
    time OXIDE_PROBE_CDS="$shared" taskset -c 0,1 bash tools/ci_jar_pair.sh "fixtures-$group"
  done
done
```

With the same two-CPU allowance and the fixture set from `deee564`,
the six elapsed times in seconds were 442, 398, 407, 372, 421 and 423 with
the ordinary class path and 243, 260, 279, 263, 280 and 309 with sharing.
Both runs produced the same 1,608 success messages after normalizing log
prefixes. These local timings exclude the initial Rust build. They vary with
runner load, scheduler placement, JDK and fixture set.

The current-JAR gate also reads complete liquid-crafter sync/save fixtures,
compares electrolyzer prediction across the 360- and 480-tick snapshots,
checks assembler payload/module/drone contracts, verifies Oxynoe repair
weapon ownership and firing gates, and compares the Navanax EMP/laser
mount traces. These focused scenarios do not replace the full-world join
and gameplay matrix described below.

[CheckWorldSave](tools/inspect/CheckWorldSave.java) loads six assemblers
with a drone and a unit in transit, either at the entrance or in a module.
It checks 15 sync bodies before and after the first zero-time update.
The drone already points to its building on load. Only the first update
publishes its ID in the assembler. A null command on an embarked unit
becomes Move on read. For this comparison the two unordered inventory
records are sorted as whole seven-byte values. All bytes still compare.
Run `cargo test --locked --lib msav_assembler_roundtrip -- --test-threads=1`.


### Manual export checks

Run `python3 tools/check_manual_exports.py` after fetching the four pinned JARs.
It runs the four ignored Rust exporters serially in an empty directory under
`target/`. The two desktop readers validate the entire post-join sequence,
including the 35 Serpulo units and 49 constructor payload types. All four
readers open Save7, Save11, Save12 and Save13 with `SaveIO.load` and check
the headers, dimensions and two wall records. They also open the unmodified
[Save12 and Save13 controls](tests/fixtures/official-159.7/).
For files outside the cache, set `MINDUSTRY_CURRENT_JAR`,
`MINDUSTRY_CURRENT_SERVER_JAR`, `MINDUSTRY_PREVIOUS_JAR` and
`MINDUSTRY_PREVIOUS_SERVER_JAR`.

The manual `VerifyProtocol158` probe selects a separate world header and
constructor batch for Build 158. Its catalog predates `target-dummy` and
its hyper processor reads revision 4. The current comparison uses Build
160 and processor revision 5. This check does not certify the historical
desktop digest or start a server for Build 158.

### Fresh map generation

The `maps` shard compares raw load, join and save for 114 maps. The gate
passes the selected version to [load_msav_world_for](src/engine/msav_roundtrip.rs).
The checkpoint reopens under the same simulation profile. Both JARs check
the recorded profile before reading any result. The original
`load_msav_world` API keeps its default of 160.9.
The Rust tests use the tracked Archipelago and Frontier maps and a
7×7 Save2 with a loaded Nucleus. The JAR gate also supplies Canyon
(Save2), Fortress and Shattered (Save4) from each pinned archive.
No sibling game checkout is required. Run
`cargo test --locked --test hot_host_tests -- --test-threads=1` to verify
a live map replacement, including the cursor, Poly, confirmation barrier
and the disconnect request for a client still loading the old map.
`legacy_core_items_reach_game_state_through_normal_startup` checks a
fixed inventory through normal startup on JSON revisions 1 through 15.

[CheckCatalog](tools/inspect/CheckCatalog.java) also reopens Cruxscape
and sectors 92, 242 and 263 through the server's JSON startup path.
[CheckCheckpoint](tools/inspect/CheckCheckpoint.java) reads the resulting
MSAV and compares payload ownership, health, force projector buildup
and active status durations, including infinity. The Rust fixture checks
every saved building's position, type, team and rotation. To include this
restart on all 114 maps and 718,732 building centers, run both commands.

```sh
OXIDE_EXHAUSTIVE_CHECKPOINTS=1 bash tools/compat_jar_gate.sh --shard maps --server-jar .cache/mindustry/server-160.9.jar
OXIDE_EXHAUSTIVE_CHECKPOINTS=1 bash tools/compat_jar_gate.sh --previous --shard maps --server-jar .cache/mindustry/server-160.5.jar
```

For the slower active-world check, prefix either command with
`CARGO_INCREMENTAL=0 OXIDE_ACTIVE_CHECKPOINTS=all`. To run a single
active map, use its exact JAR path instead of `all`, for example
`OXIDE_ACTIVE_CHECKPOINTS=maps/erekir/origin.msav`.
[The exporter](src/logic/tests/terrain_save.rs) starts hosting, applies
native unit caps and runs 420 simulation ticks per selected map. It
writes the live MSAV, restarts through JSON and sends the recovered
MSAV and network world to the JAR. The two SaveIO reads must retain
each live unit ID, team, type and controller class. For a factory with
a rally on an AI team, run `OXIDE_ACTIVE_CHECKPOINTS=maps/serpulo/hidden/55.msav`.
A target alone must not change FlyingAI or GroundAI into CommandAI
across a restart. The [legacy migration](src/network/wire/persistence.rs)
infers command authority only when the JSON field is absent and the
destination survived validation. The JAR also decodes the block
snapshot batches from the active world. Maps without synchronized
buildings must send none. Require a separate `OK active catalog`
count per JAR.

[CheckCatalogTurns](tools/inspect/CheckCatalogTurns.java) then loads the
original map into a fresh JVM and advances the official logic and physics.
Every step compares the round tick, interval time, wave number, countdown,
game-over flag and ordered deployment types from the Rust spawn packets
against the JAR's events. It compares the team and type of every core ship
at step 420. Require a separate `OK catalog turns` count for both readers.
The fixture seeds deployment and collision jitter independently in Rust.
The deployment check runs before combat outcomes can obscure a missing
spawn. Survivor counts and exact trajectories still require targeted
comparisons.

For a per-building comparison, add `OXIDE_PRODUCTION_REPORT=target/production`
to the active command. The optional
[production trace](tools/inspect/TraceCatalogProduction.java) records
three TSVs under each `<build>-<edition>` directory. `production.tsv` pairs
the running JAR and the JAR's read of the Oxide MSAV by map and origin.
The summary counts progress differences above 0.002 ticks and different
passenger types separately from missing or replaced buildings. Keep the
raw values for diagnosing update order and rounding. Inventory columns use
content IDs and amounts. Native efficiency is quantized and an unbuffered
power module does not retain its live fraction. `survivors.tsv` groups
units by team, type, controller and health sign. A missing group has
count zero. A falling aircraft can still belong to the unit group with
nonpositive health. The transient death flag can be clear after SaveIO
loads it. `positions.tsv` lists each body with coordinates, velocity,
elevation, health, shield, flag, controller building position and cargo.
Compare IDs for units from the same native save. The two servers can
assign different IDs to new units.

For a second comparison, use a new report directory and add
`OXIDE_MATCH_PROJECTORS=1`. The native map omits the initial random
charge of mend and overdrive projectors. Both fixtures draw that charge
from a separate Arc generator per map and origin, and compare every
coordinate and initial value before tick one. Leave this variable unset
for an unmodified load. These reports are observations. Their differences
are separate from the deployment and clock assertions above.

To isolate the order of pre-existing neighbours, record an independent
JAR run and then repeat it with the same initial building identities.
Both runs keep the standard save, join and simulation checks. For example,
run these commands from the repository root.

```sh
(
  export CARGO_INCREMENTAL=0 OXIDE_MATCH_PROJECTORS=1 OXIDE_RECORD_IDENTITIES=1
  export OXIDE_ACTIVE_CHECKPOINTS=maps/serpulo/geothermalStronghold.msav
  OXIDE_PRODUCTION_REPORT=target/natural-ports \
    bash tools/compat_jar_gate.sh --shard maps --server-jar .cache/mindustry/server-160.9.jar
  OXIDE_PRODUCTION_REPORT=target/replayed-ports \
    OXIDE_OBSERVED_IDENTITIES=target/natural-ports/160.9-desktop/identities \
    bash tools/compat_jar_gate.sh --shard maps --server-jar .cache/mindustry/server-160.9.jar
)
```

Use `--previous` and replace both version strings for 160.5. For the
entire catalog set `OXIDE_ACTIVE_CHECKPOINTS=all` on both passes. Keep
the same JDK and JVM options. The first run writes a sorted table of
building positions and identity hashes to `identities/<index>.bin` for
each edition. The [Rust replay](src/logic/tests/terrain_save/identities.rs)
checks the profile, map, count and key uniqueness, then rebuilds contacts
before tick one. It gets no transfer outcomes, simulation state or sorted
neighbour lists from Java. Both JARs must reproduce the identity tables
byte for byte. A different draw fails this diagnostic. Check
`verifiedIdentities` against the selected map count. Neither the tables
nor the comparison flags affect the server executable.

For a grid replay set `OXIDE_ACTIVE_CHECKPOINTS=maps/serpulo/hidden/76.msav`
in both runs above. With the identities and projector charges matched,
[CheckCatalogTurns](tools/inspect/CheckCatalogTurns.java) compares the
1,156 ordered members of the network feeding the centrifuge at (158, 171).
It reads demand, stored charge and the power fraction at that consumer
on every update, with exact float comparisons. Look for `gridSteps=420`
in each replay. This check also runs in the corresponding all-map replay.

To compare [opening flights](tools/inspect/CheckMapFlights.java) on
stock sectors, start a fresh JVM for each map. The first pass records
the contact inputs. On replay both editions must match those inputs.
The [Rust trace](src/logic/tests/terrain_save/flights.rs) observes all
128 original units before tick one and after every step through 420.
It also follows the nine Oct deployed by two processors in sector 111
from tick two. Sector 254 starts with no units. For this map, the probe
reserves the same ID range as Oxide before the first deployment and
sets each layer's random seed. It follows the five Mono and one Flare
spawned within one world unit of the origin from tick one. The other
aircraft participate in combat outside this group.
Each of 60,179 samples per JAR checks the unit ID,
type, position, velocity, rotation, mining timer and tile, cargo and
controller building. The JAR selects its own roster. Other deployments
are still checked by the ordinary turn comparison.

```sh
(
  set -eu
  export CARGO_INCREMENTAL=0 OXIDE_MATCH_PROJECTORS=1 OXIDE_RECORD_IDENTITIES=1
  for profile in 160.9 160.5; do
    args=(--shard maps --server-jar ".cache/mindustry/server-$profile.jar")
    if [[ $profile == 160.5 ]]; then args+=(--previous); fi
    for sector in 13 16 20 111 246 254; do
      dir="target/opening-$profile-$sector"
      export OXIDE_ACTIVE_CHECKPOINTS="maps/serpulo/hidden/$sector.msav"
      OXIDE_PRODUCTION_REPORT="$dir/first" bash tools/compat_jar_gate.sh "${args[@]}"
      OXIDE_PRODUCTION_REPORT="$dir/replay" OXIDE_COMPARE_FLIGHTS=1 \
        OXIDE_OBSERVED_IDENTITIES="$dir/first/$profile-desktop/identities" \
        bash tools/compat_jar_gate.sh "${args[@]}"
    done
  done
)
```

The `flightSamples` totals by sector are 10,104, 1,684, 4,210, 22,295,
19,366 and 2,520. The synchronized runs establish behaviour under matching
inputs. Independent native loads can still give mines and factories
different downstream consumers. See [building identity](gaps.md#building-identity-across-processes).

[CheckChains](tools/inspect/CheckChains.java) and
[CheckSleeping](tools/inspect/CheckSleeping.java) compare 311,040 and
56,160 building turns with each JAR. Rust serializes and restores the
active group eleven times per layout, including the turns around the
one-second idle threshold. The JARs run without interruptions.
[The startup tests](src/network/combat/contacts/tests/sleeping/restart.rs)
also reopen the map and JSON file five times in one run. They check
which turret moves into the vacated slot and where a belt returns on
accepting its next item.

[CheckBlockBatches](tools/inspect/CheckBlockBatches.java) runs under
[CheckSnapshotClock](tools/inspect/CheckSnapshotClock.java). It replays
construction, captures, removals, replacements and a map reload. The
[Rust trace](src/network/simulation/sync/tests/batches.rs) also includes
a JSON restart while the reference server continues uninterrupted.
The comparison covers all bytes of 27 packets carrying 861 centers.
Team IDs sort the groups and registration orders the entries. A batch of
exactly 800 bytes stays open until a complete entry pushes it over 800.
Run `cargo test --locked --lib block_batches_follow -- --test-threads=1`
for the Rust regression or use the JAR gates for the independent replay.
The [mixed survival test](tools/smoke/smoke_mixed_clients.py) follows
two vaults on opposite sides of a router. If the first packet crosses
the limit with just one vault, the [client](tools/smoke/SmokeJoin1597.java)
requires the other vault in the next packet. Its `splitPairs` counter
records how often this happened. Each complete sample must stay within
one item of an even split, including a sample after 360 ticks.

[CheckSupportTurns](tools/inspect/CheckSupportTurns.java) puts two regen
projectors, a shield wall, a radar and a world processor in different
orders. The test checks 3,840 updates including hydrogen use, repairs,
power interruptions, shield recovery, fog radius changes and the
processor's health and efficiency readings. It also compares 7,680
readings of the projectors' accumulated warmup time. The JSON loader
must preserve a clock that crosses 1,000 ticks.

[CheckRegen](tools/inspect/CheckRegen.java) follows 12 layouts over
17,280 ticks. Rust interrupts the simulation's combat state 12 times
per layout. Each JAR checks target order in 24 initial scans,
46,757 repairs, 288 sync bodies and 24 native reloads. The scans cover
both the published building tree and the fallback during initialization. [The restart tests](src/network/economy/regen/tests/restart.rs)
carry a repair across a replacement and six updates, including the
last suppressed turn with zero ticks remaining. They reject repeated
cells, out-of-map positions and values outside the vanilla catalog.

[CheckProjectorTurns](tools/inspect/CheckProjectorTurns.java) changes
the construction order of four pulse sources, a Duo, an idle belt and
a world processor across 32 layouts and 8,160 frames. Both JARs check
the processor's readings, health, speed, membership in the active group
and the duration of each boost or slowdown. An empty belt can receive a
boost while asleep. Its duration starts ticking when the belt wakes.
At a delta of 1.11 ticks, the Duo reverts to 100% between pulses
in four layouts. Both profiles check that exact frame.
The mixed-client processor records the peak over eight ticks and flags
any speed outside 100% and 150%. Both clients must read 150% through
a periodic block snapshot after more than 360 ticks.

[CheckProjectors](tools/inspect/CheckProjectors.java) starts with twenty
damaged targets restored in Rust from revision 14 `base_building_health`
lists. The JAR follows their health, speed and boost timers over 3,840
projector updates and reads 52 sync records. The Rust loader also tests
versions 1 through 15 against replacements, deletions and a complete
second save. Run
`cargo test --locked --lib legacy_damage_updates damaged_map_entries mend_and_overdrive -- --test-threads=1`.

[CheckMapRecords](tools/inspect/CheckMapRecords.java) runs a drill, a
graphite press, a mender and a damaged wall for 1,500 ticks. Oxide loads
compact map data, then resumes two complete checkpoints at ticks 501 and
1,023. Both hosts use seed 1111 at construction. Compare the initial
mender charge before the drill uses the shared random stream and the
first repair at tick 521. The JAR runs without restarts. Compare 6,000 building records,
power cuts, output stacks and the unchanged inventory of a distant core.
The Rust test checks 16 `BlockSnapshot` payloads at 360-tick intervals.
Run `cargo test --locked --lib map_records:: -- --test-threads=1`.

[CheckSavedPlans](tools/inspect/CheckSavedPlans.java) compares the ten
tables from `SaveVersion.writeContentHeader` byte for byte. Six inputs
exercise Save1 through Save3 entity groups, raw integers in Save3,
repeated teams and positions, mixed TypeIO objects, modified UTF-8 and
reordered content. The legacy readers skip five obsolete chunks per
file (including unsigned lengths of 32,768 and 65,535) without creating
actors. Rust rejects both truncated chunks and trailing region bytes. Each JAR observes 15,843
plans including 4,097 read back from each of a complete MSAV and a
personalized world stream. The Rust test first reopens a JSON checkpoint.
Use `cargo test --locked --lib restored_team_plans -- --test-threads=1`
for that path. The `--rounds` clients verify 1,301 configured sorters
on the initial join, the same queue in PvP and an empty queue on Maze.
[CheckSavedOrders](tools/inspect/CheckSavedOrders.java) also exercises
3,848 controllers with canonical and reordered commands and stances,
420 sync previews with the string and byte-array budgets, and an MSAV
with a mining order, two item stances and a configured sorter before
and after Oxide normalizes the content tables.
[CheckSavedBuildings](tools/inspect/CheckSavedBuildings.java) decodes 52
building records against a shuffled registry, assembles processor code,
then writes each payload with current IDs. The directional unloader uses
the live item slot in 160.5 and the saved content name in 160.9. The
probe also compares 864 packed
conveyor loads per profile at the default one-tick read step. The full
MSAV, resave and client stream check eleven installations, including
a directional unloader that selects lead on 160.5 and silicon on 160.9,
a filter nested inside two carriers, two resource modules, a memory cell
and a pad with a delivery in flight. Run the three Rust exporters with
`cargo test --locked --lib engine::world_stream::plans -- --test-threads=1`.
The comparison runs in the same JAR shard as CheckSavedPlans.

The `terrain` shard runs [CheckFilters](tools/inspect/CheckFilters.java) in the
official `World.FilterContext` with a fixed random seed per load. It checks
all 19,586,152 stock tiles plus four custom recipes with 377,696 more tiles.
Each tile contributes its floor, overlay, block and seven data bytes. Across
the 118 loads, 1,662 filters change 429,838 tile triples. The test also
compares both random state words after the last filter. The buffered editor
case uses a modern content header. Some recipes referring to modern IDs
throw a cast exception in Java if run against a legacy content table.

[InspectTerrain](tools/inspect/InspectTerrain.java) emits the terrain facts
with no arguments and the numerical noise gradients with `gradients`. The
[filter engine](src/engine/map_filters/mod.rs) uses the same four-direction
search and queue tie breaking as sector recovery. Run the paired comparisons
with `--shard terrain` and the normal gate for `CheckSectorDamage`.

[CheckMapScripts](tools/inspect/CheckMapScripts.java) runs six more maps
with privileged logic at generation time, including a loop with a stop,
a mirror after a spawn edit and a scatter pass over script-created ice.
It compares 6,144 tile triples and building identities from the native
loader with new Oxide saves. The Rust test also restores those worlds from
JSON without repeating the script.

### Unit inventory evidence

[The inventory](src/game/unit_inventory.tsv) classifies the movement,
controller, target, weapon, payload and work paths in each row. A `FULL` row
has specific tests for its paths. It does not imply identical world evolution
for arbitrary maps, random seeds, mod content or scheduling.

| Unit IDs | Official JAR comparisons in the compatibility gate |
|---|---|
| 0, 3–5, 10, 11, 38, 49 | [CheckDrownTurns](tools/inspect/CheckDrownTurns.java) crosses shores with eight chassis, four floors and partially submerged starts. It compares 1,536 drowning meters, both Arc random words after every turn and the ordered death and destruction calls. The unit is removed once even when both calls arrive during the same update. |
| 0, 11, 38 | [CheckFloorTurns](tools/inspect/CheckFloorTurns.java) compares Dagger, Atrax and Stell on all 11 status floors for 660 ticks. Each route crosses a boundary in both directions, with and without a wall. The checks cover the actual tile reached, velocity, health, shield, duration and movement, reload and drag multipliers. |
| 31, 33, 34, 52, 54 | [CheckFieldTurns](tools/inspect/CheckFieldTurns.java) runs 135 full turns with a moving source or recipient at the field boundary. It checks damage, shield, healing, status expiry and suppression. In 12 Aegires duels both fields are ready, but the second emitter can die before it fires. [CheckPilotFields](tools/inspect/CheckPilotFields.java) repeats both slot orders on all six core ships for 432 ticks, including Erekir ships with and without passengers. |
| 24, 30, 45, 52, 54 | [CheckWaveSquad](tools/inspect/CheckWaveSquad.java) replays 18 formations for 7,470 ticks. It compares Oct's defense and repair, Retusa's beam, bolts and mines, Anthicus volleys, and Quell and Disrupt escort and guidance through loss of the leader or launcher. It checks 3,566 missile poses, 155 damage ticks, 138 repair ticks, 270 passenger poses and 84 shoreline samples. |
| 24, 52, 54 | [CheckCarriers](tools/inspect/CheckCarriers.java) covers loading, unloading and looping routes. [CheckBarriers](tools/inspect/CheckBarriers.java) checks Oct's field. [CheckArea](tools/inspect/CheckArea.java) covers both suppression fields. |
| 24, 30 | [CheckInputs](tools/inspect/CheckInputs.java) compares simultaneous firing and construction under stale or absent input, with Retusa on water. [CheckPlayerSites](tools/inspect/CheckPlayerSites.java) covers possession, placement, demolition, resources and synchronized work in progress. |
| 30 and 20 other chassis | [CheckTerrain](tools/inspect/CheckTerrain.java) tests 105 player-controlled and 10 autonomous units on occupied tiles. It checks death on dry ground for naval units, forced boost on solid terrain, and survival of ground, leg and flying units. |
| 34 | [CheckWaveLive](tools/inspect/CheckWaveLive.java) replays 24 Navanax EMP impacts in water across all six core footprints. It compares the launch tick, velocity, aim, impact tick, pilot and core health, including global and team health multipliers. |
| 46, 53, 55, 65–68 | [CheckMissileFlight](tools/inspect/CheckMissileFlight.java) compares creation, changing aim, owner loss, acceleration, expiration, 6,048 building searches and 70 encounters with units, belts and walls. It checks detonation tick, health, shields, live children and projectiles. It also compares all bytes of 28 unreliable spawn notifications and 204 unit records, including both aim coordinates and every mount. Another 14 disarmed flights retain the same belt across a JSON reload in seven cases and drop the lock on its seven replacements. [CheckMissileOwner](tools/inspect/CheckMissileOwner.java) checks 49 launches and 147 full JSON restarts. A dead launcher still identifies an intended belt, while a living passenger continues to guide the missile and can retarget after getting a new ID on release. A replacement Scathe cannot take over existing flights. Moving the original launcher to another site preserves its control. [CheckMissileTurns](tools/inspect/CheckMissileTurns.java) compares two shots straddling a moving Dagger in 42 layouts. Swapping the final unit into the first vacant slot changes the outcome within one tick. The comparison covers 42 detonations, 30 children, position, shield and health. [CheckMissileMetadata](tools/inspect/CheckMissileMetadata.java) checks the effective acquisition range, including Disrupt's 5. |
| 46, 53, 55, 65–68 | [CheckMissileClocks](tools/inspect/CheckMissileClocks.java) runs with `CheckMissileFlight`. Each JAR follows 28 launches for 3,227 steps alternating between 1.2 and 1.8 ticks. It compares expiration, elapsed time, guidance and 192 pairs of native and sync records. The JAR reads 28 Rust save bodies into new units. The Rust side also reopens 35 JSON checkpoints, including flights with custom initial ages and lifetimes. |
| 46, 53, 55, 65–68 | [CheckMissileScans](tools/inspect/CheckMissileScans.java) checks the actual target in 6,048 turns with variable steps, a clock reset, belt replacements and changes of team. Four JSON body reloads per flight keep the interval origin. The comparison covers 4,354 turns with a lock and 1,274 changes of selection. |
| 46, 53, 55, 58–60, 65–68 | [CheckMissileCargo](tools/inspect/CheckMissileCargo.java) crosses all seven missiles with Evoke, Incite and Emanate loading and releasing a conveyor. It compares 3,819 turns, 75 retained targets and the health and shield after 12 impacts. Both probes run inside `CheckMissileFlight`. |
| 56, 57 | [CheckWaveAI](tools/inspect/CheckWaveAI.java) checks 1,920 moving Renale and Latum steps, including core approach, obstruction, first contact with three pools, health, amounts and the next RNG draw. [CheckTracks](tools/inspect/CheckTracks.java) covers crushing. [CheckFields](tools/inspect/CheckFields.java) varies elevation and delta. [CheckDeployment](tools/inspect/CheckDeployment.java) checks neoplasm on death and five independently timed Renale per Latum. |
| 58–60 | [CheckRespawn](tools/inspect/CheckRespawn.java) compares 240 exits to Evoke, Incite and Emanate, covering direct and chained control, ground and air units, a turret, the boost threshold, loss of the last core, fallback and a changed core type. It checks position, heading, velocity, health, guns, ownership and replacement. |
| 58–60 | [CheckCoreBuilders](tools/inspect/CheckCoreBuilders.java) and [CheckPrebuild](tools/inspect/CheckPrebuild.java) cover BuilderAI, construction and mining. [CheckPlayerMining](tools/inspect/CheckPlayerMining.java), [CheckPlayerSites](tools/inspect/CheckPlayerSites.java) and [CheckInputs](tools/inspect/CheckInputs.java) also drive player control. [CheckRepairBeams](tools/inspect/CheckRepairBeams.java) checks all three repair weapons. [CheckAvatarCargo](tools/inspect/CheckAvatarCargo.java) covers loading, serialization, vulnerability and release. |
| 65–68 | [CheckScathe](tools/inspect/CheckScathe.java) runs all three ammunition types installed and moving inside an Oct. Each set compares 24 launches, 19,800 ticks, every missile and bullet, impact damage, the next random draw and 225 complete turret bodies. The nine airborne flights record 10,872 missile samples, including 6,701 children. |

When a fact is not already extracted:

```bash
# Declared fields and serialization bytecode for a generated packet.
javap -c -p -cp "$MINDUSTRY_CURRENT_JAR" mindustry.gen.UnitBlockSpawnCallPacket

# Quote nested class names so the shell does not expand the dollar sign.
javap -c -p -cp "$MINDUSTRY_CURRENT_JAR" \
  'mindustry.world.blocks.units.Reconstructor$ReconstructorBuild'

unzip -l "$MINDUSTRY_CURRENT_JAR" | rg -i 'reconstructor'
```

A field listing alone does not establish serialization order; inspect the
relevant `write`/`read`/TypeIO bytecode. Reusable extractors live in
[tools/inspect/](tools/inspect/) and [tools/compatlib/](tools/compatlib/).

## Follow a packet

[The extractor](tools/compatlib/rpc.py) reads the send flag directly at the
generated call sites. All 166 registered RPCs, including ten numbered
variants, must agree across overloads and editions. There are 51 datagram
calls in each profile. [CheckDiagnostics](tools/inspect/CheckDiagnostics.java)
compares 128 replies from NetServer for all 16 flag combinations, then
reads the Rust frames as the receiving endpoint. Run
`cargo test --locked --lib session::diagnostics -- --test-threads=1`
for UDP delivery and TCP fallback. The mixed clients also check for an unsolicited world stream or premature
reply, submit a typed menu and compare both acknowledgements to the latest
input from each player.
[CheckIngress](tools/inspect/CheckIngress.java) compares all 173 registered
IDs before and after confirmation. The six high-priority inputs include the
handshake and five RPCs. The JAR readers consume 112 menu, text, tap and
handshake cases, including malformed forms and modified UTF-8 boundaries.
The 22 valid callbacks run through the generated server handlers.
`InputHandler.tileTap` and the menu and text callbacks raise events with
no installed vanilla listener. The two asset-stage requests have no effect
outside negotiation. The test fails on any reply or closed connection.
The empty payload check shared by `RequestDebugStatus` does not suppress
its replies. [SmokeVotes](tools/smoke/SmokeVotes.java) checks both transports
during an active session and two types of world transfer.
Run
`cargo test --locked --lib session::ingress -- --test-threads=1`
for datagram isolation, packet direction and input limits.

[CheckPacketSizes](tools/inspect/CheckPacketSizes.java) tests ten `SetRules`
bodies on both sides of the ArcNet limits. The writer can compress up to
32,767 payload bytes. The client's 25,000-byte read buffer covers the packet
header and the compressed body, excluding the TCP length. Both JARs read
the eight accepted packets and reject writes of 32,768 and 32,769 bytes.
For the inverse case, run
`cargo test --locked --lib lz4_expansion -- --test-threads=1`.
An incompressible payload can grow beyond the wire budget even if it fit
originally. The codec checks the size before writing any bytes.

[CheckDiscovery](tools/inspect/CheckDiscovery.java) compares 35 listings in
all five modes, including ports 32767, 32768 and 65535. Both JARs read
the advertised port as a signed short. On the game port, each response ends after the advertised
port. The LAN receiver sends all 500 bytes of the buffer, with zero padding.
Each text limit counts UTF-8 bytes. If a limit cuts the final character, the
client displays a replacement character. The test alternates six local requests
between both ports. In 160.9 they share five replies per source address per
second. The 160.5 JAR answers all six. Oxide keeps the 160.9 limit on both
profiles to reduce UDP amplification. The [Rust
test](src/network/listener/discovery.rs) also changes the source port per
request and verifies two matches can bind the same LAN discovery port.
Run `cargo test --locked --lib listener::discovery -- --test-threads=1`.

Run `python3 tools/smoke/smoke_endpoints.py 6639` on a host with both
loopbacks to verify the game sockets with both clients. This starts on a
system-selected IPv4 port, saves the next port and command list, then
restarts on IPv6. Each client checks the advertisement, ArcNet registration,
world transfer and confirmed population before and after `stop` and `host`.
The process started with `--port 0` keeps its selected port. Without the
CLI option, a saved edit takes effect on the new bind. The dedicated JAR
oracle records the successive ports passed to the network provider.
`CheckDiscovery` also queries the same provider three times on each side
of a rebind. The per-address window survives the socket change.
The server commands and the Rust smoke test open Glacier in PvP, wait for
the two-team pause, stop and launch Maze in survival. Oxide also checks
that an explicit pause survives a hot map switch. Repeat with
`--simulation-version 160.5` for the earlier simulation.

### Player and unit movement

[CheckPlayerMotion](tools/inspect/CheckPlayerMotion.java) compares 5,568
motion targets, including 960 mech headings and 1,745 corrections.
[CheckInterpolation](tools/inspect/CheckInterpolation.java) then drives
384 accepted inputs through the JAR without snapping to the target.
Among 1,920 steps, 916 have different player and body positions.
The test includes 768 external displacements, 384 samples beyond the last
packet interval and 88 packets claiming death or a different unit.

[CheckPilotLift](tools/inspect/CheckPilotLift.java) runs 16 remote pilots
through 6,144 complete entity updates in play and editor mode. It checks
2,592 client snapshots and 13,824 mount observations while taking off,
flying over a wall and landing. Trigger filtering uses the height when
the packet arrives. Warmup, reload and the 137 shots use the height
after the player update. Run
`cargo test --locked --lib pilot_lift_precedes -- --test-threads=1`.

[CheckPilotLanding](tools/inspect/CheckPilotLanding.java) isolates the
player group from asynchronous displacement. Three pilots compete for
the same landing site in all six join orders. In half the cases, an earlier
player disconnects, moving the last pilot into that slot. The 288 cases
compare 41,472 heights. The first unit built lands immediately in 56 cases.
Run `cargo test --locked --lib pilots_compete_for_a_landing -- --test-threads=1`.

[CheckPhysics](tools/inspect/CheckPhysics.java) starts 2, 8, 32 and 100
remote ships on the same spot. It compares the positions after the
asynchronous physics step, player update and unit interpolation. In 54,376
of 54,528 observations the player moves and the ship returns to its prior
position. This is the stationary control pattern in the load benchmark.
For moving clients, [the flight benchmark](benchmark.md#measuring-movement)
reads the assigned hull ID and checks each pilot against the returned
positions on an eight-second orbit.
[The wave workload](benchmark.md#measuring-enemy-waves) adds eight
console waves and checks the actual ground, air and naval populations
on Maze, Domain and Archipelago. The client also pairs environmental
deaths with removals on Domain.

The same probe compares 81,362 body positions over 2,180 ticks. The
[Rust trace](src/network/units/physics_tests.rs) restores the contact
frame from JSON seven times per layout, covering insertions, changes
of elevation and removals. Four of the nine layouts follow 420 ticks
with descending entity IDs. These include the opening pattern on sector
254, where two ground units disappear before the first collision pass.
Each layer swaps out its own dead bodies. Two layouts also restart
before the first pass and immediately after another pair of removals.
[Startup tests](src/network/combat/checkpoint/replay/contacts.rs) interrupt
a pair of Quads after one has been killed and stack two Daggers twice.
They compare the first 20 ticks on both profiles, keep the next random
draw across an empty interval between waves, check a fresh native frame,
read JSON without the optional field and reject 14 malformed records.
Run `cargo test --locked --lib physics_frames_match dropping_a_live_unit_keeps checkpoint::replay::contacts -- --test-threads=1`.

Run `cargo test --locked --lib interpolation -- --test-threads=1` and
`OXIDE_SMOKE_SCENARIO=mining bash tools/smoke/smoke_join_1597.sh 6597`.
The client waits 600 ms before its first input. The server corrects a
distant request within the first 16 ms of allowed travel. The client
flies to each seam before sending one mining request. It verifies three
core transfers, more than 360 ticks and a periodic vault snapshot.

[CheckRedirects](tools/inspect/CheckRedirects.java) samples 48 paths 134
times each. Twelve unit types change targets around a barrier, including
consecutive changes and formation offsets. The test runs one worker cycle
between samples and controls the one-second recompute timeout. It compares
movement permission, unreachable state, waypoints and the next obstructed
tile. The 160.9 JAR uses the previous completed field for the first lookup
after a replacement. The selected waypoint can persist until a tile
boundary. The 160.5 JAR looks up the moving target during the cooldown
and can wait if that field has expired. The desktop and dedicated JARs
allow 6,048 moves on 160.9 and 4,608 on 160.5.
The Rust trace clears and restores navigation through JSON seven times
per route, including the first worker submission. [Full startup
tests](src/network/combat/checkpoint/replay/routes.rs) reopen the world
before and after request expiry, remove a wall while a route is cached,
and reject 19 malformed records. Run
`cargo test --locked --lib repeated_retargets_around checkpoint::replay::routes -- --test-threads=1`.

[CheckDoorPaths](tools/inspect/CheckDoorPaths.java) replays 48 crossings
with six units and two door sizes. It checks movement, the waypoint,
the next blocked cell and reachability 1,152 times across 96 toggles.
The test lets the previous command expire before each new order.
Opening a door repacks its footprint. Its neighbours retain the wall
penalty, which can delay a fresh order by a tick. On a narrow channel
the 160.5 naval route stops before the open door. On 160.9 the same
route reaches the other side.

[CheckAreaPaths](tools/inspect/CheckAreaPaths.java) sets an inclusive map
rectangle and compares 720 requests along 144 routes. The destination must
be inside for all teams. The long line check and the search for entrances
between regions also restrict player teams to the rectangle. Short collision
sweeps use physical terrain. The test compares AI, PvP and player teams,
including approaches from outside the rectangle and a blocked crossing.

[CheckOrderFlow](tools/inspect/CheckOrderFlow.java) follows 393 routes over
280,620 ticks through the command and logic controllers. Run
`cargo test --locked --lib terrain_tests -- --test-threads=1` to exercise
the Rust side.

### Administration and sessions

[CheckJoinPolicy](tools/inspect/CheckJoinPolicy.java) runs the upstream
connection handler for 192 combinations of admission list, name, protocol
build and client type, including absent and empty type fields. It verifies
14 world sends, 64 private whitelist notices before rejection, six custom
clients in trace data and 30 recorded joins. Clients rejected on build
number reach player history after name validation. List and type refusals
come earlier. The reconnect smoke also exercises a custom type during a
device handoff. The rules smoke checks the private message before the kick.

[CheckRespawn](tools/inspect/CheckRespawn.java) compares 300 delayed
confirmations on two teams, including 600 early camera and build inputs,
repeating and stale sequence numbers, and two confirmations per player.
The six core types cover a second base, loss, replacement and a new core
during the transfer. The JARs and Oxide spawn 240 ships. The other 60
arrivals wait for a core. Compare the player and ship bytes at confirmation
and on two inputs that still report a missing body. The 900 packets cover
the launch impulse, aim, triggers and movement of a dead player's camera.
The comparison reads 1,452 mount timers separately because the normal
unit snapshot omits reload. Run
`cargo test --locked --lib the_first_ship -- --test-threads=1`.
The reconnect smoke sends a plan before confirmation, then waits for
a reliable ping reply before saving. It checks the discovery count,
the absence of a new profile and the untouched building site.

[CheckWorldReload](tools/inspect/CheckWorldReload.java) drives 288 real
`WorldReloader` transitions with living and dead pilots. It checks the
player body in the world stream, two confirmations, elapsed death time,
the next core, 504 sync packets and 432 mount timers. In 15,480 player
updates, 216 ships appear and 72 players keep waiting for a core.
Run `cargo test --locked --lib respawn_tests::reload -- --test-threads=1`.
The two `--rounds` clients hold confirmation until the owner sees an
empty roster on discovery. After confirmation both clients check their
team and the absence of a ship while the game is paused. Each sees a
new ship after play resumes, first in PvP and then in survival.

Use `cargo test --locked --lib registration -- --test-threads=1` to check
the UDP handshake on loopback, including late registrations after TCP exit.
ArcNet connection IDs are opaque. Clients should read the controlled entity
from the player's world and snapshot records. The smoke clients check the
initial ship before mining, possession, handoff or a new world stream.
Calculating the player or avatar ID from `getID()` no longer works.

[CheckMembership](tools/inspect/CheckMembership.java) compares 288 role
and admission checks plus grants to a replacement device in either order of
connection IDs. Oxide keeps the prior reconnect policy. With `strict` off,
a second socket for the same UUID displaces the first one. A different
device must receive its own explicit grant. The console binds that grant
to the confirmed connection even if the previous task is still exiting.
The chat and vote handlers consult live permissions for recipients and
targets. Run `python3 tools/smoke/smoke_reconnect.py` and repeat with
`--simulation-version 160.5` to exercise both directions of the handoff.

[CheckJoinPolicy](tools/inspect/CheckJoinPolicy.java) also submits
108 requests with a player already connected, 54 per strictness setting.
It checks the live name, saved history and admission separately. Strict
mode rejects 36 duplicate names. Only that check strips colors and trims
spaces together. [Name comparison](src/engine/arc_text.rs) maps individual
characters without expanding one letter into two or merging combining
marks. The fixture exports 1,416 non-identity mappings and compares the
key of every Unicode scalar value on Java 17. UUIDs and device keys remain case-sensitive. [CheckChat](tools/inspect/CheckChat.java)
checks 578 commands and 1,106 recipients. [CheckVotes](tools/inspect/CheckVotes.java)
checks 63 ballots and attempted starts, including 154 commands, 30 private
replies, 249 announcements, 12 kicks and 51 timeouts.

[CheckNameBans](tools/inspect/CheckNameBans.java) submits 570 raw name
checks and a second table of 285 patterns against 263 names. The second
table compares all 74,955 decisions, including 11,916 matches. The cases
cover ASCII and Unicode case folding, word boundaries, quoted literals,
scoped flags, line endings and nested assertions in repeated groups.
[Lookaround](src/state/administration/names/look.rs) uses the same input
position for the assertion and the surrounding expression. For example,
`(?<!x)bot` can skip the first occurrence and match the second in
`xbot BOT`. The table includes Java 17's distinct lookbehind windows
for a literal emoji and its hexadecimal escape.

The [backreference table](src/state/administration/names/comparison/references.rs)
checks another 48 expressions against 330 names, including 379 positive
results in 15,840 checks. It covers numbered and named groups, case changes
at the reference, optional and empty captures, repeated references and
independent lookarounds. Another 80 expressions combine assertions
and references on the same 330 names. They check alternative order,
the nearest successful lookbehind, captures across nested conditions
and reuse after an unsuccessful branch. Java 17 returns 26,346 decisions,
including 2,544 matches. The [probe](tools/inspect/CheckNameBans.java)
counts the 54 [JDK overreads](gaps.md#console-name-filters) separately
and checks their Rust results against a case-sensitive comparison
of the same names (11 matches). Run
`cargo test --locked --lib repeated_names_reload -- --test-threads=1`
to check the search limit, its effect on another login at the same address
and the cooldown for an actual match.

The [lookbehind comparison](src/state/administration/names/comparison/windows.rs)
combines greedy and lazy runs with alternatives, assertions and references.
It checks 8,000 searches on 100 short names and 80 rejected patterns.
The JDK can accept a long run with a wrapped 32-bit search window or
reject a repeated group before any search. Set
`OXIDE_EXHAUSTIVE_NAMES=1` on the four-JAR commands to broaden this
table to 1,780 valid patterns, 178,000 searches and 66,951 matches.
The same 80 invalid expressions must still fail at registration.

Rust repeats each accepted pattern after an administration file reload. The stored
spelling is also the key for removal. A filter that exceeded the compilation
budget only after expansion can still load with its legacy matcher.
Run `cargo test --locked --lib administration::names:: -- --test-threads=1`.
The operator test in `tools/smoke/smoke_rules.py` first admits both
versions under a negative assertion and then checks a quoted ban with a
positive assertion on reconnect. Both clients send a mixed-case repetition
under a named capture in a lookahead and two references to it before
testing the subnet ban.

Run `python3 tools/smoke/smoke_votes.py 6615 --official` to exercise
each desktop client against Oxide and its dedicated JAR. Three players
check two help pages, a duplicate name and a vote. Lowering the limit
after RegisterUDP exposes the ConnectPacket rejection. One later
connection receives the registration acknowledgement and EOF. After a
successful vote, both remaining peers must observe the public departure
before the removed player reconnects and receives `recentKick`. Then
`config strict false` lets three variations of one name join a fourth
player. The console lists them before and after kicking the exact match.
The last player takes the vacated slot and is first in line when the
operator bans the name ignoring case. The clients check seven notices,
two public departures and both rejections on return. A banned address
receives the rejection before sending a UUID. Oxide also accepts a UUID,
an IP address or a case-insensitive name when an exact kick target is
absent. The dashboard retains its alphabetical list.

[CheckMapRotation](tools/inspect/CheckMapRotation.java) loads both official
catalogs through `Maps.load`. It checks 18 registered built-ins (the extra
Canyon asset is absent), two custom files and 60 title lookups. An injected
Arc random source puts each candidate first in turn. Across all five modes,
four shuffle settings and every previous map, the 22,840 draws yield 1,200
sets of possible results. Bare `host` preserves a queued override. The
`Maps` object starts with `all`. [CheckHosting](tools/inspect/CheckHosting.java)
starts each dedicated `ServerControl` and compares its effective `custom`
setting with a fresh Oxide installation. The pool falls back to built-in
maps if there are no custom ones. Old
admin files with no shuffle setting keep sequential rotation. Run
`python3 tools/smoke/smoke_rotation.py` for the live title, UDP response,
failed host, queue and checkpoint checks on both profiles. The test also
starts with an external `--map-file`, replaces that file, hosts Maze, loads
a slot from the first map and restarts from JSON alone. It checks that two
explicit starts share one copy in `match-bases/`. Without the JAR, explicit
paths, the embedded world and the old local directories still work. A custom file can shadow a built-in filename in Oxide.

The same smoke test holds a pending TCP registration through `stop`,
requires a typed ServerClose and EOF, then checks TCP refusal and UDP
silence. It occupies each socket separately from another process and
verifies both failures preserve the save and pending rotation. A bad map
after a successful bind must release both sockets again. The test then
hosts a custom map and consumes the queued one on the original port.
The Rust regression repeats the handshake and port handoff three times
on each loopback address family.

The rotation test restores Archipelago (500 × 500) from a stopped Maze
(256 × 256), registers a client and reloads Maze from a second named
slot. It checks the listings and preset across three restarts, overwrites
the original native slot and verifies a damaged base cannot replace the
JSON. [Slot regressions](src/network/wire/bootstrap/checkpoint/tests/maps.rs)
also cover two versions of the same map, legacy slots without a base,
and renamed or externally supplied files. The [campaign test](src/network/wire/bootstrap/campaign/tests.rs)
restores a Serpulo slot with partial freight history after hosting Onset.

[CheckHosting](tools/inspect/CheckHosting.java) checks 18 updates of the
dedicated server clock, eight due saves, file selection under distinct
and tied modification times, and a live MSAV recorded at wave 47. The
server JARs also execute the actual console commands, including manual
pause, retention and `loadautosave`. The operator stops the game with a
confirmed and a pending connection. Both receive the same reliable
`KickCallPacket2` with reason 10. Two calls to `host` (by title and by
shuffle) preserve the request for Debris Field. Their startup handler verifies
`startCommands` order, invalid and empty entries, a case-insensitive
setting and an edit to the next startup list. The desktop JARs provide Arc's
interval and collection behavior and the official save reader.

The same probe compares all 34 `Administration.Config` names and reset
values on both JARs. On the dedicated servers it exercises 34 assignments
and 34 resets through the actual command handler. The updater stays off.
The Rust test reloads both settings snapshots from disk. On a fresh
installation Oxide retains its historical name, description and 50 ms
interval. Explicit `config name default`, `config desc default` and
`config snapshotInterval default` select Server, off and 200 ms respectively.

[Numeric edits](src/console/handler/tests/numbers.rs) cover 17 commands
in each dedicated JAR, including the signed integer limits, mixed decimal
scripts and a port change. `playerlimit off` disables the cap and zero
leaves it unchanged. `config` accepts the signed minimum where the setting
allows negative values. Arc treats that minimum as a parse failure for
`/help`, vote IDs and numeric jump destinations.

The hosting probe also compares six console defaults in both JARs. On each
server JAR it submits two commands over an ephemeral loopback socket and
compares the reply text without terminal colors. It checks ten writes, including UTF-8 byte counts, an open log exactly at
the limit, a restart at equality and a limit change that reopens a lower
number. Run `python3 tools/smoke/smoke_shutdown.py` for the live Oxide
console. It changes address family during a connection, toggles file and
debug output, disables the listener, reopens after standard input closes,
then sends a wave immediately before `exit`.

`config autoPause true` pauses a hosted game with no confirmed players.
It is independent of team readiness in PvP. `config autosave true`
enables [native rotation](src/network/wire/persistence/autosave.rs).
`autosaveSpacing` defaults to 300 seconds of Arc time and `autosaveAmount`
to ten files. The first unpaused frame after loading is eligible. An
interval of zero checks every frame. Oxide limits pending native writes
to one, rejects invalid retention counts, uses UTC and a safe map name,
and prunes previous MSAVs only after an atomic replacement. Files live
in `<save stem>.autosaves/` next to the JSON checkpoint. `saves` lists
them as `auto/<filename>.msav` for `load-msav`.

Both dedicated builds select the **minimum** modification time through
`Seq.min`, with the last directory entry winning ties after conversion
to a float. `loadautosave` follows that behavior for committed files.
The independent `autosave1` JSON slot keeps its original wall-clock
interval and can still be restored with `load autosave1`. Managed campaign
games and installations without native autosaves use this slot for
`loadautosave` as it retains the sector ledger.

The [resume clients](tools/smoke/smoke_resume.py) decode the initial
world and seven native restores without reconnecting. Each client sends
a numbered ping after `ConnectConfirm` on the same connection. The
console waits for both replies before loading another slot. This lets
the server finish admission even when the clients read at different
speeds. A JSON restore then requires a disconnect and a fresh join.

[CheckPresence](tools/inspect/CheckPresence.java) compares the recipients,
order and serialized calls in 32 combinations of first confirmation,
repeated confirmations, pre-join exits, connection notices and private
welcome text. Set `config showConnectMessages false` to suppress public
notices. The private `config motd` accepts `\n` and defaults to `off`.
The [join smoke](tools/smoke/smoke_join_1597.sh) checks a Unicode greeting
and one announcement across three loads on the same connection.

[CheckAdminRequests](tools/inspect/CheckAdminRequests.java) sends 256 generated
calls to the official handler and compares the results with the
[session handler](src/network/session/operator.rs). It covers grants,
revocations, self, absent and protected targets, trace and kick packets,
team changes with typed parameters, and two consecutive manual wave skips.
The two clients in `python3 tools/smoke/smoke_rules.py` each obtain one
private trace and skip one wave during a pause. After revocation their
requests have no effect. A console command advances the game to wave four.

[CheckWaveClock](tools/inspect/CheckWaveClock.java) compares 640 updates of
the automatic timer, including 74 wave starts. Pausing prevents an update.
Waiting for enemies, reaching the winning wave or ending the game can stop
the countdown. If the timer has already reached zero, an unpaused update
still starts a wave when waves are enabled. Run
`cargo test --locked --lib wave_dispatch -- --test-threads=1`.

[CheckRegistry](tools/inspect/CheckRegistry.java) checks the 82 unregistered
IDs, 2,048 combinations of framework type and length and all 256 ping
reply flag values. The JAR starts an ArcNet server on ephemeral loopback
ports. With one registered peer, an unknown ID in UDP leaves the session
open and the same ID over TCP closes it. The [Rust session test](src/network/session/diagnostics.rs)
also exercises a live switch to the previous permissive policy and back.
Only the flag byte 1 denotes a ping reply.
[CheckWorldStreams](tools/inspect/CheckWorldStreams.java) captures 12 consecutive
world transfers (123,607 input bytes) through the JAR's ArcNet connection and
compares every framed byte of the 12 headers and 127 chunks. Stream IDs start
at 1 for a fresh server and advance across joins, map changes and `/sync`.
Run `cargo test --locked --lib repeated_world_transfers -- --test-threads=1`
or `OXIDE_SMOKE_SCENARIO=sync bash tools/smoke/smoke_join_1597.sh` for a live refresh.
[CheckForwarding](tools/inspect/CheckForwarding.java) runs all 13 generated
forwarders with three connections through the default NetProvider delivery
methods. It compares packet bytes and 35 recipients. Four calls exclude the
requester. The [test](src/network/listener/tests/forwarding.rs) makes one
socket ID equal to the sending player's entity ID.

[CheckPlanPreviews](tools/inspect/CheckPlanPreviews.java) drives the generated
client plan handler and a paused NetServer with four peers. It compares the
complete outgoing packet bodies, recipients, group IDs and chunk sizes.
Across 14 polls the peers receive 162 packets, 54 of them empty. The
7,102 delivered records include repeats of the last committed group.
For blocks with rotation, 160.5 relays all eight direction bits and
160.9 takes the direction modulo four.
The [trace](src/network/listener/tests/previews.rs) sends older groups,
adds late fragments before and after the first poll, replaces a partial
batch, exceeds the 1,000-plan group limit and changes teams. Reproduce
with `cargo test --locked --lib preview_batches -- --test-threads=1`.
The mixed clients each submit two 40-plan fragments and check receipt of
the other player's plans in batches of 75 and five. Construction starts
when both clients have decoded the previews and can predict a shot from
the queued builder. In survival both peers also have to predict the shot
with construction active, then see the builder release the plan.

[CheckPlanDirections](tools/inspect/CheckPlanDirections.java) reads 3,634
plans from 182 client snapshots and checks their encoding in a Mega
and a build tower on both sides of an MSAV round trip. Each non-air
block has seven samples. A conveyor and a router also exercise all 256
direction bytes. The conveyor trace compares the BeginPlace packets
and resulting tiles in 768 placements, quick rotations and repairs.
160.5 compares the signed request before rotation and retains it when
reclaiming a derelict belt. 160.9 reduces it modulo four. Run
`cargo test --locked --lib build_plan_directions -- --test-threads=1`.

[CheckBuildingActions](tools/inspect/CheckBuildingActions.java) invokes
the generated rotate and configure handlers 1,329 times. It checks the
ownership gate before the rate limit, the 1,089 calls to the action filter,
732 private corrections, 557 forwarded requests, and the current
configuration for 57 block types. Cases include linked tiles, references
to buildings, dead players, editor mode, repeated actions and a shared
40-request window. For 14 unit blocks, the fixture sends all ten commands
through the current content type and the legacy UnitCommand tag. The
mixed survival clients predict changes to two switches, a factory and
an enemy reconstructor. They check which player receives each correction
and forward, then verify the resulting configurations and a periodic
storage snapshot more than 360 ticks later. An air factory sees two
selections of Mono followed by a request for Mega. The observer receives
all three. Both clients must see no recipe and the mine command.

[CheckSettings](tools/inspect/CheckSettings.java) compares the native
building records after 12,688 `control config` instructions, including
3,448 copies from other buildings. A processor can copy a plan index
from another factory, a command from a reconstructor, the integer from
an illuminator or the five settings of a target dummy. A unit that the
factory cannot build can still accept its current order. Run
`cargo test --locked --lib logic_control_settings factory_choices -- --test-threads=1`
for the [fixture](src/logic/tests/control/copies.rs) and the save checks.

[CheckItemActions](tools/inspect/CheckItemActions.java) submits 10,560
pickup and deposit requests through the generated handlers. It covers
the six cores, a linked container, both owners and all 22 items.
The [fixture](src/network/units/storage_tests/transfers.rs) checks 6,336
filter contexts, 5,808 inventory calls, 8,976 forwards and the raw and net
sector counters after each request. It verifies 29,568 deliveries to the
actor and an observer, including zero stock, a different held item,
partial acceptance, denied actions, the editor and the 220-unit boundary.
[CheckDepositRate](tools/inspect/CheckDepositRate.java) sends another
16 requests from one player. It gives Arc's own Ratekeeper a reproducible
elapsed time while the handler selects the interval. The server allows
two deposits in the same window, including calls at its exact end.
A negative interval resets the count on every call. A fraction that
truncates to zero still groups calls within one millisecond.
Run `cargo test --locked --lib storage_tests::transfers -- --test-threads=1`.

An empty unit stack retains its last item. With zero lead, `@firstItem`
returns null, a lead sensor reads zero and a copper sensor returns null.
[CheckMinerFlight](tools/inspect/CheckMinerFlight.java) and
[CheckLogicControl](tools/inspect/CheckLogicControl.java) check these
values after mining, deposits, discards and processor transfers.
[CheckPilotProperties](tools/inspect/CheckPilotProperties.java) writes
zero and negative counts on 66 piloted bodies and reads 24 ship snapshots.
[CheckUnitBodies](tools/inspect/CheckUnitBodies.java) also reads 70 empty
stacks in each of the native and periodic formats. Rust checks the JAR's
output and the JSON checkpoint. Run
`cargo test --locked --lib all_unit_classes_preserve -- --test-threads=1`.

[CheckEditorTeams](tools/inspect/CheckEditorTeams.java) follows 144 team
changes in editor, survival and administration. It compares the player,
controlled body, 48 building transfers and two native saves. Run
`cargo test --locked --lib team_changes_retain_possession -- --test-threads=1`
to check JSON persistence and the rejection paths as well.

[CheckEditorTick](tools/inspect/CheckEditorTick.java) calls the official
`Logic.update` over 480 frames. It switches the editor on twice, for 312
frames total. It checks the wave timer, both an AI and a piloted Dagger,
an orphan core ship, an item source, a battery, a world processor and
the remaining life of each projectile. A parallel line has a source, a
conveyor and a processor placed while editing. The probe checks 5,760
readings, then loads four MSAV files with opposite editor settings in
strict JSON and Arc's unquoted syntax. The map's editor flag controls
building registration before the host preset. The probe leaves the editor
and observes the first 32 building turns of each save. Run
`cargo test --locked --lib team_tests::editor -- --test-threads=1`.

[CheckEditorTerrain](tools/inspect/CheckEditorTerrain.java) runs 1,125
plans for all 138 instant environment blocks through the official
builder. It compares 813 legal placements, 781 emitted packets, ten
ordered spawns and 1,109 cells after an MSAV reload. The [Rust test](src/network/units/tower_tests/terrain.rs)
also resumes the edited world from JSON. Run
`cargo test --locked --lib editor_terrain -- --test-threads=1` and
`cargo test --locked --lib editor_color -- --test-threads=1` for the
changes between world serialization and confirmation.
[CheckTileLayers](tools/inspect/CheckTileLayers.java) exercises the
processor path across 934 programs and 38,294 cell observations,
including marker removal, ore clearing and colored floors.

For example, `BeginBreak` is an **outbound event**; a player's break request
arrives as a plan inside `ClientSnapshot`.

| Step | Search or owner |
|---|---|
| Name → ID/direction | `rg -n -C1 'BeginBreakCallPacket' compat/160.9/packets.json`; consult `rpc.json` for the source remote method |
| ID → named constant | `rg -n 'BEGIN_BREAK_PACKET_ID' src/network/protocol.rs` |
| Constant → codec/callers | `rg -n 'BEGIN_BREAK_PACKET_ID' src/network/` |
| Incoming build/break action | `rg -n -e CLIENT_SNAPSHOT_PACKET_ID -e apply_build_plans src/network/session/mod.rs` |
| Action → mutation | `apply_build_plans` in [construction.rs](src/network/buildings/construction.rs); actor checks include `actor_action_allowed` |
| Mutation → state | [DynamicWorld/DynamicTile](src/network/world.rs) and the [legacy-field table](ARCHITECTURE.md#legacy-dynamictile-fields) |
| State → replication/persistence | [building snapshots](src/network/buildings/snapshot.rs), [wire codecs](src/network/wire/), [save codec](src/engine/save_io.rs), and [runtime persistence](src/network/wire/persistence.rs) |

Trace the relevant field through sync and the applicable save format; transient
state need not persist, but that decision must match the format's contract.
Search by symbol rather than a stored line number. Starting from a client
symptom, trace backward from the field the client reads to its server writer.

## Find the owning domain

For `additiveReconstructor`:

```bash
rg -n 'additive-reconstructor' compat/160.9/content.json src/game/block_names.tsv
rg -n '^380\b' src/game/*.tsv
rg -n '\b380\b' src/network/ --glob '*.rs'
```

Use the [module map](ARCHITECTURE.md#modules) to choose where the change belongs.
Inspect the relevant methods and inherited behaviour: `Reconstructor` extends
`UnitBlock`, then `PayloadBlock`, then `Block`. Payload movement and sync
prefixes can live in parents; reading every class in full is unnecessary.

For optional source navigation, set `MINDUSTRY_SOURCE` to the external checkout:

```bash
rg -n 'class Reconstructor|extends' \
  "$MINDUSTRY_SOURCE/core/src/mindustry/world/blocks/units/Reconstructor.java"
```

Balance/content inputs live in `src/game/*.tsv`. Find the table's Rust consumer
and any exporter in `tools/inspect/`; not every table uses the same generation
path. Preserve the JAR-derived input as the source of numeric facts.

[CheckUnitTechnology](tools/inspect/CheckUnitTechnology.java) builds the
six factories under every combination of researched plans. It reads 1,056
complete snapshots at creation, the first tick, a research change and a
manual selection. In 1,088 cases covering all 34 upgrades it distinguishes
belt delivery, direct entry and an already held unit. Run
`cargo test --locked --lib production_uses_host -- --test-threads=1`
to check unlocked recipes, AI teams, PvP and bans on both the passenger
and the product. The [host gates](src/network/economy/factories/technology.rs)
use saved campaign progress. A named standalone map keeps the regular
multiplayer defaults.

The [reconstruction regression](src/network/economy/tests/rebuilt.rs)
destroys a prebuilt map tile, completes its team plan and checks that
only a new live building can work. [CheckRouting](tools/inspect/CheckRouting.java)
then follows rebuilt sorters and gates. Its 7,680 ticks include 1,920
under direct control, with the pilot aiming at open and blocked exits
of both router sizes. [CheckProximity](tools/inspect/CheckProximity.java)
covers six rebuilt layouts before and after MSAV reload. It also checks
the [perimeter iterator](src/network/buildings/router.rs) against
`Edges.getEdges` for every block, including the order of all 3,752 offsets.
Only the geometry of the 16 sizes is shared. Each transfer checks the
current neighbours, their ownership and the saved order.

[TraceCraftPorts](tools/inspect/TraceCraftPorts.java) runs in the same
probe. Each reader measures 5,760 smelter updates with eight routers.
It checks 798 deliveries, including first outputs after construction,
replacement and temporary closures. Rust also restarts from JSON twice
per run. The 48 snapshot bodies include the exact progress fraction
before and after a native reload. Only building identities pass from
Java to the simulation. The expected order, destinations and stock
are used for assertions.

[TraceBridgePorts](tools/inspect/TraceBridgePorts.java) runs 16 bridge
layouts in this probe. It measures the receiver and four outlets every
step, including the corner of a two-cell-wide building on the incoming
face. All four bridge types must respect the ordered contacts and reopen
that face when the link clears. The 7,680 steps include 5,440 with an
incoming link and 64 complete receiver sync bodies. Checking those bodies
alone would miss a delivery to the wrong neighbour.

[TraceFluidPorts](tools/inspect/TraceFluidPorts.java) measures six pumps,
three generators, a payload unloader and a liquid source. Each reader
checks 21,120 turns over 44 layouts with partial and blocked outlets
and 176 sync bodies. Each turn also checks volume conservation. The
neoplasia reactor starts half full to avoid an explosion on closure.
The liquid source faces a nearly full receiver to measure pressure
loss after a small transfer.

[TraceItemPorts](tools/inspect/TraceItemPorts.java) measures ten mining
blocks, two separators, a plastanium terminal, a mass driver, a cargo
unload point, a payload unloader and an item source. Each reader checks
15,972 deliveries over 32,640 turns with rotating closures. The stack
terminal and payload unloader alternate full inventories with a single
item. The test checks the receiving routers separately from the 272
source sync bodies.

[CheckDrills](tools/inspect/CheckDrills.java) includes twelve rebuilt ore
layouts among its 80 cases. Run the corresponding Rust checks together.

```bash
cargo test --locked --lib -- --test-threads=1 rebuilt_map_drills per_item_router_cycles router_placement_native smelter_output bridge_outputs_follow liquid_output_pressure item_outputs drill_trace_checks_mixed
```

### Logic source and execution

[CheckTime](tools/inspect/CheckTime.java) compares the raw bits of 8,237
[decimal inputs](src/engine/arc_number.rs) with Arc's numeric reader and
the clock value with `StringMap.getFloat`. Cases include doubles midway
between two floats, mantissa overflow and more than 18 digits after the
decimal point. Another 196,608 checks compare all 65,536 UTF-16 units
in bases 2, 10 and 16. Each decimal digit in the basic multilingual plane
can contribute to the first 18 decimal places. Further digits must be ASCII.
The MSAV reader checks both `tick` and `wavetime`.
It rejects non-finite clocks. [CheckResumeSave](tools/inspect/CheckResumeSave.java)
opens the same native save at process times 0 and 1,500.125. Both loads set
the round tick to 1,061.75 and leave the interval clock alone. A fresh host
starts timers at zero. A native reload and map rotation keep the elapsed
timer time, so a late map tick alone cannot trigger AI reinforcements.
JSON persists the round tick and interval clock separately in double
precision. Older single-clock checkpoints still restore both from that value.
The Rust regression also covers a rejected load and a JSON restart.
Run `cargo test --locked --lib msav_roundtrip::resume -- --test-threads=1`.

[CheckLogicSource](tools/inspect/CheckLogicSource.java) compares 1,586
programs including 21 rejected sources. It checks types, strings, branch
destinations and the numeric value at each of 2,776 instruction boundaries.
The numeric comparison is exact except for a single representable step
allowed for `log10`, `tan` and `atan`. The probe reports the number of
such differences. It also checks 114 names from the headless palette.
Run `cargo test --locked --lib logic::tests::source -- --test-threads=1`.
Regenerate the constants with
[ExportLogicLiterals](tools/inspect/ExportLogicLiterals.java) and the
`colors` or `access` argument on each supported JAR.

[CheckLogicText](tools/inspect/CheckLogicText.java) compares 81,943 UTF-16
units after 764 instructions in 205 programs. The nine alignment constants
need an `@` prefix. Plain names such as `left` remain writable. `format` consumes the first
occurrence of the lowest single-digit placeholder. A pair issued by two
`printchar` calls can span ticks. The probe includes 53 intermediate buffers
ending in a high surrogate, numeric rounding and object truncation at 400
units. Run `cargo test --locked --lib logic::tests::text -- --test-threads=1`.

[CheckMessageUnits](tools/inspect/CheckMessageUnits.java) follows 72 flushes
to three types of message blocks. It compares native tails, snapshots, JSON
reloads and player edits with 16,931 reads. A Java char can remain unpaired.
The existing TypeIO configuration preserves it as modified UTF-8 while JSON
retains a valid string projection. Both real clients check two consecutive
format operations and a pair formed by separate instructions after more
than 360 ticks and a periodic block snapshot in the mixed survival test.

### Logic variable IDs and versioned status operands

[CheckStatementFields](tools/inspect/CheckStatementFields.java) reads
`LogicIO.allStatements` and checks the [defaults and privileges](src/logic/compiler/statements.tsv)
of all 53 registered instructions. Each of the 2,610 assemblies compares
the ordered writable variables and whether the statement runs, occupies an
inert slot or is absent. Cases cover missing and excess operands, 362 enum
choices in 26 fields and both settings of `allowLogicData`. The standalone
compiler still accepts historical Oxide shorthand. Installed programs
use the defaults for the selected release.

The same probe runs 8,136 `lookup` instructions. All 18 content types
assemble. Only blocks, units, items, liquids and teams have lookup tables.
The others overwrite the destination with null. [CheckLogicLocations](tools/inspect/CheckLogicLocations.java)
compares 976 searches and control operations, including every `BlockFlag`
accepted by `ulocate`. Run
`cargo test --locked --lib logic::tests::statements -- --test-threads=1`
and the four-JAR gate. Running `CheckStatementFields` with no arguments
prints the default rows. Pass `--enums` for the [enum cases](src/logic/tests/enums.tsv).

[CheckProcessors](tools/inspect/CheckProcessors.java) compares the order
of all writable variables for 222 programs, eight typed sync packets
handled by the official client decoder and 96 status changes. Both builds
accept `@status-wet` and a variable holding that object. Only 160.9
rewrites the bare name `wet` in the status instruction. Headless visual
instructions reserve their operands even when execution has no effect.
The [processor fixtures](src/logic/tests/processor.rs) also check
`@thisx` and `@thisy` on four processor sizes through native reloads.
Run `cargo test --locked --lib logic::tests::processor -- --test-threads=1`.

[CheckLogicTurns](tools/inspect/CheckLogicTurns.java) runs a micro,
logic or world processor alongside an item source, a belt and a vault.
Four placement orders include a map load and a sleeping belt that changes
the active order. The 24 traces compare 13,824 variable readings, the
instruction budget, belt state, vault contents and group slots across
3,456 updates. [CheckLogicEdits](tools/inspect/CheckLogicEdits.java)
then visits 36 layouts in which a processor replaces or removes a building.
The first active update repeats five programs and advances all twelve new
belts. [CheckRotationTurns](tools/inspect/CheckRotationTurns.java)
compares 16,576 rotation and group readings for seven kinds of conveyor
and conduit. A rotate call and a construction plan wake the same sleeping
transport and its friendly neighbour, without rebuilding either.
In the mixed survival session the builder sends a UDP rotation request
after more than 90 ticks. Both clients apply one forwarded turn and
check both belts after another 360 ticks and a periodic block snapshot.
In survival, both [real clients](tools/smoke/smoke_mixed_clients.py)
read a second vault through periodic snapshots. Lead tracks the processor's
last copper reading while it switches the belt on and off.

[CheckLogicSpawns](tools/inspect/CheckLogicSpawns.java) executes `spawn`
under 12 sets of conditions for each of 70 unit types. They include typed
variables, privileged and regular processors, caps, bans, PvP, numeric
teams and invalid teams. Both profiles create 434 bodies in 840 attempts.
The [replay](src/logic/tests/spawn.rs) compares the output variable,
position jitter, health, elevation, shield, status durations and next
random sample. An active server emits 292 `SpawnEffect` packets and no
`UnitSpawn` for this instruction. Each body joins the regular sync group.
Run `cargo test --locked --lib world_processor_spawn_checks -- --test-threads=1`.

[CheckBindings](tools/inspect/CheckBindings.java) executes 3,520 instructions
against changing team lists. It checks direct unit references, variables
holding unit types, the per-type cursor after shrinking and growing a list,
and changes to `logicUnitControl` with and without privileges. An empty
selection is an object-valued null. A variable can still hold a reference
to a removed unit without granting control of that unit. A second trace
covers 1,920 ticks with 52 program loads and 236 link edits on all four
processor types. Reloading code resets the variables and output buffer
while preserving the per-type indices. Replacing the building resets both.
Run `cargo test --locked --lib logic::tests::bindings -- --test-threads=1`.

[CheckLogicPlans](tools/inspect/CheckLogicPlans.java) reads the active
build queue after each of 3,828 instructions across 11 unit types. It
compares technology locks, AI and PvP exemptions, editor and world
processors, typed configuration, rotations and reuse of a plan for
demolition. [CheckLogicBuilders](tools/inspect/CheckLogicBuilders.java)
follows 120 builds and demolitions through 57,600 simulation ticks.
[CheckWorkCredit](tools/inspect/CheckWorkCredit.java) also compares
382 changes of controller or order across 19 builder types. Every one
of 13,752 turns checks the physical work timer, processor control, plan,
pause flag, block, exact progress and remaining copper. This includes
reissuing a repair order, releasing a pilot, disconnecting and turning a
worker back over to attack AI. Twenty additional checks confirm that a
ship on dry land disappears even after a processor takes control.
Run `cargo test --locked --lib logic_build_tests -- --test-threads=1`.

[CheckLogicRoster](tools/inspect/CheckLogicRoster.java) follows six pilots,
new units, disconnections and falling aircraft for 5,640 instructions.
Indexed `fetch` and `ubind` use the lists sampled before unit updates.
`fetch player` resolves the current body of the indexed pilot.
Run `cargo test --locked --lib logic::tests::roster -- --test-threads=1`.

### Logic weapon control

[CheckAim](tools/inspect/CheckAim.java) compares 7,056 decisions and
16,992 mount commands. The 49 armed types track points and detached
moving bodies at nine distances, with and without boost. Each mount
aims at its own intercept. The unit reports a new aim when a mount
turns to shoot. A boosting Nova can still turn to face that target while
its weapons are disabled. Run
`cargo test --locked --lib mount_lead_and_range -- --test-threads=1`.

[CheckControllerTurns](tools/inspect/CheckControllerTurns.java) runs
`Unit.update` on 14 types after `ucontrol` changes their movement,
boost or target. Its 8,192 turns include fractional steps, 1,206 turns
aloft under boost and 129 shots. The weapon update can fire on the same
step that Nova, Pulsar, Quasar or Vela descends below the flight threshold.
A second set compares 6,144 live turns on eight types. It covers fractional
and full 600-tick timeouts, processor removal, replacement in the same tile,
explicit unbinding and reacquisition. Each of 48 runs interrupts the Rust
combat state through JSON at handoff. The final logic turn updates weapon
aim before checking the lease. It cannot steer, change boost or turn the
chassis toward the requested aim after expiry. Independent Zenith mounts
can still fire at the old coordinates until the next target scan. The JARs
report 2,305 shooting turns, 2,972 boosted turns in flight and 97 shots.
Run `cargo test --locked --lib logic_controller_turns -- --test-threads=1`
and the `CheckLogicOrders` JAR comparison.

[CheckReleasedTargets](tools/inspect/CheckReleasedTargets.java) compares
the firing command, aim and rotation of each independent weapon after
a processor issues `ucontrol targetp` and releases the unit. The 23 types
include four single-target controls. Each type runs 12 cases with units,
buildings, bullets or a point, including team changes, loss of range,
removal and rebuilding at the same coordinates before or after handoff.
Each case interrupts the Rust simulation four times through JSON. With
weapons on cooldown the JARs report 6,624 turns, 25,056 mount samples
and 2,936 shooting turns, 2,432 of them after release. These are trigger
states. See the controller runs above for projectiles actually fired.
Run `cargo test --locked --lib independent_mounts -- --test-threads=1`
and the `CheckReleasedTargets` JAR comparison.

[CheckLogicHarvest](tools/inspect/CheckLogicHarvest.java) compares mine tile,
elapsed work, inventory, position, velocity and facing over 8,800 turns
of 11 unit types. The 110 routes include copper floors and beryllium walls,
a stationary or moving miner, an expired lease, unbinding, removal,
replacement and an explicit stop. Across 5,770 turns with a selected tile,
2,942 continue after LogicAI releases control. The next takeover can clear
the beam without discarding elapsed work. Each route reloads the body and
combat state twice through JSON. Run
`cargo test --locked --lib mining_beams_and_clocks -- --test-threads=1`
and the `CheckLogicOrders` JAR comparison.

[CheckBombDrops](tools/inspect/CheckBombDrops.java) puts live units
and buildings under Horizon and Quad. A second target can trigger the
weapons while the pilot keeps aiming at a distant point. The comparison
uses both `target` and `targetp`, including changes of team, elevation
and the replacement of a router. It covers 4,608 turns, 2,220 unit locks,
564 building locks, 1,992 mount triggers with the instruction's fire flag
off, 180 launches and 432 Rust JSON interruptions per profile.
Run `cargo test --locked --lib logic_bombers -- --test-threads=1`
and the `CheckLogicOrders` JAR comparison.

[CheckShootSpeed](tools/inspect/CheckShootSpeed.java) compares Flare,
Horizon and Quad on either side of each weapon's speed threshold. It
crosses 64 displacement and velocity pairs with six time steps under
remote player and AI control. In 2,304 turns the mounts schedule 1,920
shots, including Flare's delayed rounds. The controllers disagree on
whether to shoot in 576 of the 1,152 pairs. Run
`cargo test --locked --lib minimum_shoot_speed -- --test-threads=1`
and the `CheckMounts` JAR comparison.

[CheckLogicTargets](tools/inspect/CheckLogicTargets.java) sends
`ucontrol targetp` for six piloted ship types, a second unit, a processor
and null. It compares 11,664 sensor values before the instruction, after
the instruction and after the next weapon update. An existing target
reference keeps its last position and velocity after removal. Clearing
the reference stops the trigger on the weapon update. The Rust side saves
and restores its controller and weapon records four times per sequence.
A separate full JSON restart checks mining, boost, transfer delay, movement
and the exact expiry tick through two successive loads. Run
`cargo test --locked --lib restart_during_a_logic_lease -- --test-threads=1`
and
`cargo test --locked --lib targetp_tracks_core_ships -- --test-threads=1`.

The [moving target trace](src/logic/tests/targets/moving.rs) runs 12
shooters with four motion patterns. It separates displacement from
velocity and samples projectile and unit targets over 1,536 turns with
288 JSON interruptions. It holds weapons on cooldown to isolate the
13,824 sensor readings from shoot effects. An additional 64 turns with
Vela's weapon active check 63 slowed turns, 39 charging turns and 25
with a beam attached. This run follows beam creation and skips contact
damage. Run `cargo test --locked --lib targetp_samples -- --test-threads=1`
or the `CheckLogicOrders` comparison with the JARs.

[CheckBulletReferences](tools/inspect/CheckBulletReferences.java) follows
four script references through all 24 expiry orders, with stationary and
moving projectiles. Each trial runs twice. The second run includes eight
JSON interruptions on the Rust side. The probe checks 101,376 sensor
values, 288 allocations through an older reference, edits through that
reference and 1,056 controller turns. The four type-dependent queries
on free slots are [recorded separately](gaps.md#queries-between-projectile-flights).
The overflow trace retires four referenced rounds with 4,996 through
5,001 other releases, both in the same pass and after pre-filling the pool.
The 24 additional cases cover 4,608 sensor values and exactly 40 aliases
after reuse. Rust repeats them with three JSON interruptions per case.
Run `cargo test --locked --lib targets::reuse -- --test-threads=1`
and the `CheckLogicOrders` JAR comparison.

[CheckRepairOrders](tools/inspect/CheckRepairOrders.java) compares
9,000 steering and firing ticks for Poly, Mega and Quad. A second test
lets Poly and Mega idle for 100 ticks before introducing a damaged wall.
It compares 4,284 triggers across two teams and nine random seeds. The
first repair scan is offset by the command controller's initial timer.
For seed 1111 the unit fires on tick 106. For seed 21 it fires on 105.
Run
`cargo test --locked --lib repair_acquisition_clock -- --test-threads=1`.

[CheckPlasmaOrders](tools/inspect/CheckPlasmaOrders.java) compares the
movement controller and both plasma mounts of an Oxynoe. The 14 scenarios
include a damaged friendly wall, stationary enemies on land and in the air,
removal of the target, hold fire and disarm. An allied structure can intercept
plasma and heal. Its damage alone never causes the ship to fire. The Rust
library still exposes `simulate_allied_oxynoe_repair` for explicit requests.
Run `cargo test --locked --lib oxynoe_ -- --test-threads=1`.
The two clients in `smoke_pilot.py --dock` check the idle state through
a periodic block snapshot of a turret with 121.25 health. In the same
round both clients must see a Gamma firing at a hostile wall with its
mining beam on the requested copper deposit.

[CheckArmedCargo](tools/inspect/CheckArmedCargo.java) replays all five
transport commands on Mega, Quad, Oct, Quell and Disrupt. The 100 routes
cover opening fire, holding fire, patrol and pursuit. The enemy leaves at
tick 91. A looping aircraft can wait for cargo with no attack target.
The probe compares 18,000 updates and 800 complete unit records in addition
to the 24,000 transport steps in [CheckCarriers](tools/inspect/CheckCarriers.java).
Run `cargo test --locked --lib units::cargo_tests -- --test-threads=1`.

[CheckCargoResume](tools/inspect/CheckCargoResume.java) keeps the same
aircraft at a single stop for 121 ticks in each direction. Both Rust
restarts preserve the operation through the 60-tick pickup cooldown.
The JAR runs without interruption for all 1,210 comparisons.
Run `cargo test --locked --lib looping_carriers -- --test-threads=1`.

[CheckBoarding](tools/inspect/CheckBoarding.java) changes the creation order
of the carrier, passenger and a third moving unit. Each JAR checks 720
poses across 30 groups. The trace includes pickup, turns lost and repeated
during removal and the passenger's first move after release.
Run `cargo test --locked --lib boarding_swaps -- --test-threads=1`.

### Logic properties and live measurements

[CheckLogicAccess](tools/inspect/CheckLogicAccess.java) sends all 77
`LAccess` properties through the client's `SyncVariable` handler and compares
their use as variables, printed names and saved processor values.
[CheckSensors](tools/inspect/CheckSensors.java) compares 91,116 values per
JAR across 70 unit types, 447 blocks, 282 initialized buildings, items,
liquids and teams. `@config` on unit assemblers returns the selected unit
in 160.9 and null in 160.5. Initial readings alone do not cover every
consumer or production phase.

* [CheckBlockTurns](tools/inspect/CheckBlockTurns.java) inventories all
  447 blocks. The 229 active types have 84 distinct owners of `updateTile`.
  Twelve inherit the empty implementation in `Building`. They still have
  demand, storage or logic interfaces. The [dispatch audit](src/network/buildings/activity/audit.rs)
  compares those roles and the 37 `noUpdateDisabled` flags. It does not
  establish behavioural parity for every combination of modules.
  [Site turns](src/logic/tests/efficiency/turns.rs) cover all 16 sizes for
  512 updates with alternating enablement and 256 native reads after JSON
  restores. A placeholder for air drops out of the update group after its
  first sample and retains that value on the tile.
  Run `cargo test --locked --lib block_turns_ -- --test-threads=1`.
* [CheckActiveEfficiency](tools/inspect/CheckActiveEfficiency.java)
  samples `@efficiency` through `LExecutor.SenseI` after eight updates
  for each of 213 permanent building types with an update loop. A battery
  supplies power before and after a two-turn interruption. The 1,704
  readings include 507 positive values and six nulls from a dry slag
  incinerator. The test also compares 225 MSAV base records and 228 JSON
  restores. These include switch edits after the last consumption sample.
  Run `cargo test --locked --lib updated_buildings_report -- --test-threads=1`.
* [CheckInputs](tools/inspect/CheckInputs.java) compares 230,400 player
  sensor readings, including 57,600 privileged camera values, on duplicate,
  missing and stale input. It also checks 300 close-range aim coordinates
  and 30 headless pings. The weapon aim can differ from the cursor.
  [CheckPlayerSites](tools/inspect/CheckPlayerSites.java) samples build
  coordinates, building and breaking on 211,200 ticks. Core ships and
  possessed builders both expose their current order while paused.
  Of 440 cases, 50 change costs, speed or refunds while work is in
  progress. A fresh client reads each of 296 snapshots. In 32 cases its
  calculated work time differs from the running site's original time.
  [CheckWorldSave](tools/inspect/CheckWorldSave.java) checks the next
  placement or demolition step after loading the native save. See the
  [material ledger tests](src/network/listener/tests/partial_build_tests/ledger.rs)
  for JSON recovery with and without a saved cost multiplier.
* [CheckGrid](tools/inspect/CheckGrid.java) checks 403,200 power readings
  including partial demand, disabled batteries and changes of diode
  direction. The [meter](src/state/power.rs) reports the last completed
  graph update. Charge and capacity are sampled before distribution.
* [CheckLogicIO](tools/inspect/CheckLogicIO.java) follows three displays for
  480 ticks each. Headless drawing leaves the print buffer intact. A flush
  still increments the display operation count, including at capacity.
  Each live display is compared with a block snapshot on tick 360.
* [CheckDisplayTurns](tools/inspect/CheckDisplayTurns.java) removes and
  reinstalls a bridge between two columns of panels. The world processor
  observes width, height and operation counts across 5,376 updates in 28
  placement orders and team layouts. An additional 24 L-shaped placements
  compare the counters after splitting. For 64 banks with pre-existing
  panels the JVM returns object identities and the final operation count
  for a Rust replay. Neither the root nor the neighbour order is an input.
  Run
  `cargo test --locked --lib linked_screens_refresh -- --test-threads=1`.
  The mixed survival clients check the width of two allied panels next
  to an enemy panel in a periodic vault snapshot after more than 360 ticks.

Run `cargo test --locked --lib logic:: -- --test-threads=1` and
`cargo test --locked --lib power_trace -- --test-threads=1`, followed by
the two JAR gates described above.

### Editor shields

[Base shields](src/network/combat/force/base.rs) shrink after loss of
supply and repel or kill intruders according to overlap. Their visual
broken flag is preserved. [CheckBaseShields](tools/inspect/CheckBaseShields.java)
compares 2,880 updates, 8,549 bullet absorptions, 1,105 pushes,
539 kills (279 falling aircraft), 24 snapshots and four reloads.
Run `cargo test --locked --lib base_shield -- --test-threads=1` for
the trace, controller transitions and rejection of malformed saves.

### Power node configuration

[CheckNodeLinks](tools/inspect/CheckNodeLinks.java) checks 21,801 reach
decisions across all five node types and all 129 powered blocks. It
compares 80 live configurations, the link lists used for synchronization
and 427 reverse links. An exact tangent falls outside the laser's reach.
An integer toggles the specified packed position. A Point2 array clears
the previous links before testing each new candidate against the available
slots. The wire accepts up to 255 ordered toggles, including repeated
points. A lone Point2 has no effect on a vanilla node. Older Oxide
configurations with this encoding remain readable.

[CheckAutoLinks](tools/inspect/CheckAutoLinks.java) checks 620 grids,
1,940 operations and 4,540 power modules. A node searches within its own
range when built. A new machine tests the ranges of existing nodes,
starting the insulation ray at the machine. A pickup, a team change
and the removal of an insulating wall leave former links disconnected.
The 160 placements through `setblock` create buildings without the
automatic links of a construction callback. Repeating the same command
preserves links and emits no further tile change. Legacy saves without
a full topology still use the repair pass.
Equal distances preserve team building tree order in the tested layouts.

The mixed survival clients load a full BeamLink with one peer. They
replay the two existing endpoints before replacing the connection.
They inspect all three power modules after more than 360 ticks and
require the regular storage snapshot. The same clients also apply two
`SetTile` calls from a world processor, reject any extra link configuration
and check both power modules again after 360 ticks. The test uses the vanilla
build speed rule at 0.25 to keep the active plan visible across multiple
entity snapshots on a two-CPU host.

### Power contacts and saved coordinates

[CheckPowerGrid](tools/inspect/CheckPowerGrid.java) measures 83,205
connection decisions over 129 powered blocks. It also places a phase
conveyor opposite each of the 127 blocks without a directional scan.
For each of the 1,245 occupied cells it compares a one-way link across
both friendly and enemy teams. The saved coordinate stays intact even
when the cell belongs to a larger building. In Serpulo sector 162,
the phase conveyors at (197, 267) and (191, 267) link to (166, 258)
inside a blast drill. Dropping these links starves two reconstructors.
Run `cargo test --locked --lib power_contacts -- --test-threads=1` to
check graph membership in both orders, link retention and teardown.

### Directional power links

[CheckBeamTurns](tools/inspect/CheckBeamTurns.java) exercises the first
16 updates of 96 new grids. A diode can use a beam connection only after
that node's scan. Both ports reach their remote batteries on the first
turn in 32 of the 96 placement orders and orientations.

[CheckPowerRays](tools/inspect/CheckPowerRays.java) changes the first object
on each ray 320 times over 4,800 updates. It compares ordered links and
graph membership in 26,880 observations, plus 40 snapshot bodies from
both beam sizes. A battery stays outside the active building group, so
obstructing its ray can leave an old link in place. An updating consumer
loses its ray. A separate power-node laser can still supply that consumer.
Run `cargo test --locked --lib economy::tests::rays -- --test-threads=1`.

### Grid demand and supply

[CheckPowerDemand](tools/inspect/CheckPowerDemand.java) measures all 129
powered blocks. For each of the 103 unbuffered consumers it compares
mandatory input availability, requested energy and the status returned
by a small solar panel. The 1,648 cases include filtered inventories,
disabled blocks, fractional deltas, overdrive and residual liquids.
[Input checks](src/network/economy/power/inputs.rs) also apply to idle
consumers. Missing inputs cause the graph to estimate the power the
machine would receive on activation. Full output alone leaves the
machine on the normal supply calculation.
[CheckColdGrid](tools/inspect/CheckColdGrid.java) also starts each of the
103 consumers from a fresh placement. It compares admission, charge,
supply and demand on 824 steps through a disable and reactivation.
A launch pad that has not finished charging can still request power on
the frame it is disabled.

[CheckHeatTurns](tools/inspect/CheckHeatTurns.java) places a processor
at six positions in the update order of a heat source, three conductors
and an atmospheric concentrator. It compares the processor readings,
source controls and final temperatures across 4,608 frames in both
directions with fixed and fractional updates. Conductors reached through
another building publish their results immediately and run once per frame.
[Afflict and Malign](src/network/economy/tests/thermal_routes/turrets.rs)
exercise all 24 placement orders with two sources and two relays.
Across 18,432 turns the JARs check source and relay temperatures, heat
received by the turret, potential and actual efficiency, and reload.
In 374 turns a turret still works on its previous sample when the
incoming heat has just fallen to zero.
[CheckThermalRoutes](tools/inspect/CheckThermalRoutes.java) compares
partial contacts, rotations, splits and cycles. Live placement covers
7,200 ticks, 270 periodic snapshots and 54 native reloads. A map load
adds 12,000 ticks, 510 snapshots and 102 reloads. Each direction of a
four-conductor loop runs with five sets of JVM identities. Rust uses
only the hashes to reconstruct the order and checks each port before
comparing every heat sensor and sync body. The [startup tests](src/network/economy/tests/thermal_routes/restart.rs)
also reopen JSON while the return path is still changing.

In mixed survival both clients start with
a cold source. A switch enables the source, which reaches 1,000 heat. The
processor mirrors the concentrator reading in a vault. The clients require
333 units after the split and a periodic snapshot after 360 ticks.

[CheckGenerators](tools/inspect/CheckGenerators.java),
[CheckDrills](tools/inspect/CheckDrills.java) and
[CheckPumps](tools/inspect/CheckPumps.java) start each case with one seed.
They compare both words of the Arc random stream after each of 57,600,
76,800 and 32,400 building turns respectively. This includes fuel
explosions, consumption, thermal generation, drill warmup and boosted
oil extraction. Even on the headless server, the arguments of an effect
can advance the stream before the next producer or processor runs.
[CheckReactors](tools/inspect/CheckReactors.java) checks the stream after
24,858 surviving turns, including smoke above the heat threshold. The
eight failure turns check the blast separately. [CheckTerrain](tools/inspect/CheckTerrain.java)
also checks guaranteed events and probabilities just above the next random
float. This covers the precision used by coolant and other chance tests.

[CheckGeneratorTurns](tools/inspect/CheckGeneratorTurns.java) advances
the real power and building groups in that order. It checks six types
of generators, both battery sizes, an illuminator and a fuel source
over 7,200 steps and 96 battery snapshots. Reversing placement can
put the source after the generator. A battery updates its charge without
running a building turn. The mixed survival clients compare a one-coal
charge with a processor reading in a periodic vault snapshot.

[CheckConsumerTurns](tools/inspect/CheckConsumerTurns.java) changes
ingredient quantities and output capacity before 2,880 grid updates.
A separator can draw power for one turn after losing its input, but a
full output stops its request at once. An explicit cryofluid drain also
clears the mixer's legacy output slot.

Run `cargo test --locked --lib power_trace:: -- --test-threads=1` to
exercise these fixtures, shared batteries and diode transfers. The
[JAR grid test](tools/inspect/CheckGrid.java) compares 11,520 mixed-supply ticks and
5,760 ticks of chained diodes. It also compares the initial membership
order of 12 [merged networks](src/network/economy/tests/power_trace/order.rs)
and 5,760 battery balances. Eight [rings](src/network/economy/tests/power_trace/links.rs)
exercise 360 integer requests and 128 replacements of link arrays.
The JAR checks membership and charge immediately after an edit,
including cuts with an alternate path. It then runs the graphs with
different deltas. These 3,840 ticks cover 50,688 battery readings and
6,528 ordered members. The four groups include 560 snapshots.
[CheckUtilities](tools/inspect/CheckUtilities.java) compares a processor's
view of two battery levels, door state and solidity across another 5,760
ticks. Diodes and blast doors act at their own places in the building
group. Each transfer re-reads the available charge in both networks.
The grid's stored-power statistic still describes the earlier graph pass.
Run `cargo test --locked --lib power::graph:: -- --test-threads=1` to compare
the component traversal with an exhaustive walk after link, ownership,
footprint, range and instance changes. A diode reads the latest battery
levels on each side even when both graphs retain their membership.

### Core deposits and statistics

[The adjacency test](src/network/buildings/placement/tests/storage.rs)
compares indexed capacity and a full scan during transfers and demolition.
It covers a mirrored vault between two cores, a container touching a
corner and one touching an edge.

[CheckCoreStorage](tools/inspect/CheckCoreStorage.java) covers 384 topology
changes and 12,672 deposits to cores and linked containers, including the exact
incinerator stack limit and a three-item partial acceptance. It compares
acceptance, stock, objective counts, campaign production deltas and the
next random draw after a burn. Run
`cargo test --locked --lib storage_tests:: -- --test-threads=1` for the
[fixtures](src/network/units/storage_tests.rs) and a mixed-core regression.
[Delivery](src/network/core_inventory/delivery.rs) distinguishes single
items from stacks even if the stack contains only one item. Linked storage
forwards singles but writes stacks directly into its shared module.

[CheckPlayerMining](tools/inspect/CheckPlayerMining.java) replays the same
17 miner handoffs in multiplayer and in campaign play. A locked wall plan
on tick 540 leaves the beam active. The 32,640 ticks include 65,280
observations of raw extraction and net core receipts.
The real client also mines away from the core, returns and stops mining
after three deliveries. It sends `DropItem` and checks the empty stack's
item ID and sensors for more than 360 ticks and a periodic vault update.
Run `OXIDE_SMOKE_SCENARIO=mining bash tools/smoke/smoke_join_1597.sh 6599`.

[CheckMiningTurns](tools/inspect/CheckMiningTurns.java) runs two remote
Alpha units for 4,800 updates. A builder competes with a miner for the
last copper or places a wall on the deposit. Two miners compete for the
last free slot. The test changes their order, switches the editor on and
off, and applies movement corrections at the edge of mining and building
range. It checks both unit positions, ore, clocks and carried amounts,
core stock, wall type and construction progress at every step. Run
`cargo test --locked --lib players_mine_after -- --test-threads=1`.

[CheckCoreRoutes](tools/inspect/CheckCoreRoutes.java) follows 21 transport
blocks into Shards and Bastions, directly and through linked containers.
For 480 ticks per route the JAR checks admission, actual stock, objectives,
net deposits and raw production through congestion, burning and reopening.
It reads 416 block bodies. The armored conveyor advances by 0.0801 tiles
per tick in 160.9 and 0.08 in 160.5. Across the 84 routes, the objectives
count 15,086 and 15,036 arrivals respectively. Reproduce the fixtures with
`cargo test --locked --lib core_routes_keep -- --test-threads=1`.

[CheckCoreContention](tools/inspect/CheckCoreContention.java) runs three
construction orders for a copper drill and a graphite press. Each competes
with a belt, duct and direct source for the last slot in a Shard. The
[full frame](src/network/economy/tests/campaign/contention.rs) and the
JAR's live building group agree over 3,600 ticks, 1,362 arrivals and
180 block bodies. Each tick checks local queues, core stock and counters.
The last step checks the stock after leaving the sector. Run
`cargo test --locked --lib competing_lines -- --test-threads=1`.

[CheckMinerFlight](tools/inspect/CheckMinerFlight.java) follows eight
autonomous miners to a near and a distant deposit for 46,080 ticks. The
92,160 counter readings distinguish the 2,775 extracted items from the
2,390 that reach the core before the traces end. Rust reopens its
controller state 48 times in these traces, including the first pending
pickup of each flight. Eight more Mono cases check 3,360 turns at and
one item below the core's stack admission limit. With incineration,
a team with `fillItems` reaches 1,073,741,823 units of each resource,
including the lead on sector 13. A miner drops its load at that limit.
A conveyor can still send a single item to the incinerator.

Another eight traces start with the wave team's default provider, then
read a saved type 9 controller via `TypeIO`. The saved mine order can
select copper only on a lead field. Automatic selection uses the field.
The probe follows both choices with and without an inherited beam at an
empty or full core. It checks 3,360 steps of movement, cargo, core stock,
beam position and clock, then compares the controller bytes after reset.
The status pass advances a saved beam once before MinerAI can cancel it.

[CheckArmedMiners](tools/inspect/CheckArmedMiners.java)
runs another 16 routes and 5,760 updates with a moving enemy. The two
profiles match the JAR's 3,044 firing ticks and 224 complete sync records.
The probe also injects a hold-fire bit into CommandAI. MinerAI keeps firing
when it inherits that bit. The normal stance menu only offers mining choices.
[CheckMinerSchedule](tools/inspect/CheckMinerSchedule.java) follows Quasar
through eight starts and 3,848 item selections. The first switch from copper
to titanium varies from 191 to 237 ticks. The next follows 240 ticks later.
[CheckWorkerLift](tools/inspect/CheckWorkerLift.java) compares motion, cargo,
ore selection, core stocks and weapons over 10,368 turns per JAR. A miner
without a core, without mining speed or with a full core can stop before
changing altitude. An ordinary search without ore still updates altitude.
A full load returns to the core even when no ore remains. The 108 routes
include changing the carried item and toggling storage availability.
Run `cargo test --locked --lib miner_ interrupted_miners -- --test-threads=1`.

[CheckProperties](tools/inspect/CheckProperties.java) checks another 22,176
changes to the sector balance through processor writes.
[CheckLogicControl](tools/inspect/CheckLogicControl.java) repeats 648
unit transfers in a live sector. It compares both counters for copper
and lead after every instruction, including discards and refused moves.
[CheckUnloader](tools/inspect/CheckUnloader.java) samples four standard
layouts and two campaign layouts over 960 ticks each. The latter withdraw
172 items from a core and a linked container. Each withdrawal reduces
the net balance without changing raw production. Another 1,920 updates
compare direct and linked access with the Serpulo and directional
unloaders. Enabling core access takes effect for previously excluded
providers on the next proximity update. Disabling it stops withdrawals
immediately. The Serpulo unloaders move 83 items each, the directional
ones zero. The fixture also reloads the JSON building state four times
per layout and checks 16 periodic block snapshots.

[Return paths](src/network/economy/tests/unloader/returning.rs) put
a container or vault next to both an unloader and its downstream
gate. The source can accept a return when it has a spare slot. Resolve
the route while a full source still holds the item, before opening a
slot. A refusal leaves the selector unchanged. Across 32 layouts and
15,360 updates the JAR observes 768 forward and 944 side deliveries.
The fixture includes a sorter before the gate, compares the stock and
the side selector each tick, then checks 128 periodic block snapshots
through JSON restoration.

[TraceProduction](tools/inspect/TraceProduction.java) reads the official
production counters and records item and liquid unlock events. The drills,
crafters, separators, pumps and generators report these alongside their
existing sensor and save checks for 253,200 ticks across 310 cases.
The [Rust fixture](src/network/economy/tests/campaign.rs) records changes
before the one-second average can consume them.

### Liquid routing and capacity

[CheckLiquidTurns](tools/inspect/CheckLiquidTurns.java) compares four
conduit types in three placement orders with full and fractional ticks.
Each 480-step trace includes a disabled middle segment, draining the tank
and restarting the source. The JAR checks the five volumes and group
slots on every update and reads 96 snapshots across 24 traces. A further
16 traces compare both balances for 7,680 bridge updates and read 64
snapshots. These include sub-tick intervals, links at maximum range,
unlinked outlets and stock that rounds up when divided and multiplied
by the bridge capacity. Reproduce
with `cargo test --locked --lib economy::tests::tanks -- --test-threads=1`
and the four-JAR gate.

[CheckLiquidRouting](tools/inspect/CheckLiquidRouting.java) checks the 107
liquid modules with all 11 liquids, including a disabled receiver and the
two sides of the residual-stock threshold. Six routers, containers and tanks
feed every edge in 72 layouts over 34,560 ticks, including inventories one
float above and below the initial dump threshold. An ongoing dump can still
supply later outlets below that threshold. The JAR reads 288 complete
bodies from BlockSnapshot packets. The tests cover reversed construction,
hostile neighbours, disabled junctions and chains of 19 junctions. JSON
restores the outlet order. Native loads share the
[router identity limitation](gaps.md#building-identity-across-processes).

Half the layouts replay in a campaign with slag, oil, cryofluid,
arkycite or gallium. [CheckBridges](tools/inspect/CheckBridges.java) compares
5,760 updates, including two active sector routes and 24 endpoint reloads.
The two ends can differ in the tick of their first dump.

[CheckPayloadDump](tools/inspect/CheckPayloadDump.java) checks 2,100
admission decisions and exercises both a factory and a conveyor with
67 unit types. The 402 additional cases compare the random state after
creation and after discharge. They include 118 blocked exits and 284
releases with complete spawn notifications and both velocity components.
Another 52 drops from Oct verify the release offset, preserved velocity,
random state and 232 foot positions.
[CheckPassengerRelease](tools/inspect/CheckPassengerRelease.java) removes
twelve kinds of occupied building. It compares 370 decisions while the
old footprint still exists, the next random draw and all 192 successful
spawn packets. Ordinary conveyor exits and removal keep the passenger ID.
A conflicting or missing ID in an older save is reassigned. A building
pickup keeps the passenger inside.
In `smoke_pilot.py --dock` a processor removes a conveyor after the
carrier starts repairing a Duo. Both clients handle the Flare's spawn
packet and see its original ID for over 360 ticks across a subsequent
periodic block snapshot.
[CheckCarriedActivity](tools/inspect/CheckCarriedActivity.java) follows
63 passengers across pickup, 252 in-flight records and release. The
comparison includes four mining targets and 171 mount cooldowns. On
boarding, Vela's own laser keeps exactly ten ticks even when fewer
remained. A different unit's laser retains its existing lifetime.
An Oxide JSON checkpoint preserves the suspended mounts. Loading an
MSAV rebuilds them and retains the passenger's trigger and mining tile.
Run `cargo test --locked --lib held_weapons -- --test-threads=1`.
[CheckFootfalls](tools/inspect/CheckFootfalls.java)
follows four kinds of walkers for 7,800 ticks, including their first
steps after unloading. The comparison covers 258 damage events and 719
pieces of scenery removed.
[CheckDropCaps](tools/inspect/CheckDropCaps.java) compares the order and
bytes of the three calls when a team exceeds its cap during transport.
It checks counts before the drop, after re-entry and after processing
the removal queue. The 192 drops cover 23 deferred removals and nine
blocked releases, plus full teams, exemptions, editor mode and PvP.
Run `cargo test --locked --lib economy::tests::discharge -- --test-threads=1`.

[CheckPayloadLoaders](tools/inspect/CheckPayloadLoaders.java) now follows
16,800 ticks. In four layouts an unloader offers newly extracted liquid
immediately. The receiving router stays disabled. The test drains part of
the contents after the container leaves to exercise residual transfers.
It compares the full sync records of both buildings and all discoveries.
A further 96 cases exercise a tank inside an Oct or a building. They
distinguish `unitPayloadUpdate`, team ownership, the exact dump threshold
and the enabled flags of the tank and its carrier.

Run `cargo test --locked --lib economy::tests::tanks -- --test-threads=1`.

[CheckLiquidReactions](tools/inspect/CheckLiquidReactions.java) tries every
ordered pair of the 11 liquids on four conduits, a reinforced bridge
and a passive router. The 6,288 updates include 630 damage events,
120 steam losses and a 480-tick blocked line with eight snapshot bodies.
It compares inlet identity, amounts, both buildings' health and the
next random draw. Run
`cargo test --locked --lib economy::tests::reactions -- --test-threads=1`.

### Incineration

[CheckDisposal](tools/inspect/CheckDisposal.java) compares the two
incinerators across 1,440 updates with variable delta, power loss, slag,
logic controls, boost and team cheats. It checks all 22 item types and
11 liquids, including the effect draws on the shared random stream.
The JAR reads 12 BlockSnapshot bodies. A native reload resets heat,
while a JSON checkpoint keeps the current ramp. Run
`cargo test --locked --lib incinerator -- --test-threads=1`.

### Sandbox sources and production

[CheckSources](tools/inspect/CheckSources.java) compares 4,320 item and
liquid source bodies over 2,160 updates, including the counter, raw
production, changes of material, slowdown, overdrive and disabled voids.
The [Rust tests](src/network/economy/tests/sources.rs) also check 36
individual BlockSnapshot packets and MSAV chunks. Sources lack
`BlockFlag.synced`. The mixed-client survival test requests three liquid
sources after 360 ticks. Each retains 320 slag while the water balances
are 5,000 with a working void, 10,000 with a closed void and zero with
the source disabled. After 360 ticks the same clients check a payload
unloader holding 40 water and a disabled receiver holding the other 48
from the original container. Each client also waits for a periodic
snapshot of the vaults and mass driver.
For the access check one peer connects before the operator enables
`allowCoreUnloaders`, the other afterwards. The new wall touches only
the unloader fed through a container. After more than 360 ticks both
clients must see one copper there and zero at the direct outlet.
[CheckSeparators](tools/inspect/CheckSeparators.java) checks the production
counters for all 22 items in ten of its 20 cases across both separator
types. Sending a stored item after it was produced cannot count it twice.

### Building footprints and construction

`python3 tools/smoke/smoke_relocation.py 6631` moves a beryllium wall on
Onset, saves a native slot, restarts and resumes it with `load-msav`. The
other client moves the wall back. Its own pickup and drop handlers must
show the correct map before `/sync`, after more than 360 ticks and a
periodic Breach snapshot. The first client rejoins to check both sites.
Pass `--simulation-version 160.5` to reverse the two clients and profile.

[CheckBuildingPickup](tools/inspect/CheckBuildingPickup.java) tests 15,792
admission decisions across 282 blocks. The JAR reads all 5,054 accepted
payloads. An Oct then relocates ten different map buildings. Oxide reopens
its checkpoint five times per layout, including in transit. The JAR keeps
running. The comparison covers 984 cell observations, including the
late-join map, 10 blocked drops and 20 successful drops. Run
`cargo test --locked --lib moving_map_buildings -- --test-threads=1`.

[CheckPartialBuild](tools/inspect/CheckPartialBuild.java) destroys 2×2,
3×3 and 4×4 map walls. It compares 1,276 cell samples during smaller
placements in both orders, demolition and JSON restores. The observations
include origin links, the map sent on join, ore access, solidity and
ground path costs. It also compares 3,948 moves through 658 construction
sites covering 266 building types. An unfinished site is solid when
either the previous or the planned block has its static solid flag set.
An unconfigured plan from old JSON needs an explicit TypeIO null in the
world stream so the next plan and map markers remain readable.

[CheckSiteLedger](tools/inspect/CheckSiteLedger.java) measures progress,
stock, fractions, cumulative charges and remaining items over 5,184 steps.
Players and autonomous builders alternate construction and demolition on
18 sites, with three JSON restores per site. Starting from an MSAV keeps
the balances but loses the preceding direction. Only a switch from
construction to demolition clears the fractions. An overfilled core can
produce a negative receipt. A final large build step can also consume
more than the remaining bill. The compared wall leaves 88 metaglass and
74 plastanium out of 100 each.
[CheckSiteSensors](tools/inspect/CheckSiteSensors.java) runs identical
world processors before and after the site. Both read its planned block
and progress. Only the earlier processor sees the active demolition in
48 of 96 updates.

[CheckBuilderOrders](tools/inspect/CheckBuilderOrders.java) runs the
builder half of [CheckWorkerLift](tools/inspect/CheckWorkerLift.java).
Nova, Pulsar, Quasar and Vela use assist and rebuild orders while a
Dagger is in range. Across 144 starts they hold fire, hold position,
build a wall or cancel the job during takeoff. The 13,824 turns cover
1,296 turns with active plans and 44 shots. The weapon uses the height after lift.
Run `cargo test --locked --lib airborne_builders -- --test-threads=1`.

[CheckAssistOrders](tools/inspect/CheckAssistOrders.java) compares
15,840 updates of the autonomous assistants. Its
[pilot cases](tools/inspect/CheckBuildLeaders.java) add 29,400 turns
with five helper types. An Alpha or a possessed Poly can build, pause,
reverse direction or ask for a block to be dismantled while a unit is
rebuilding it. A player also operates a build tower with continuous
power or a 50-tick outage. The comparison includes 41 site snapshots
and all 68 finish packets. In 57 of these the packet names the pilot,
including 20 building references for the tower. Across 307
more turns a build tower finishes six orders after the pilot starts.
The pilot still receives credit when the first turn has zero global
or team build speed.
The oracle installs the game's Logic listener so completion also
removes overlapping reconstruction plans.

Of 72 simultaneous building choices, 61 follow a unit other than the
nearest. A tower in these same layouts copies a plan in 61 cases. Its
shorter reach applies to both the other builder and the work site.
Compare the team tree and the player group separately.

In 224 further choices, the oracle checks the unit's exact position
and the decision to join a project. It accepts 107. Immobile units and
sites with zero work time require the assistant to be strictly inside
its own build range. All ten phases of the flight wobble are sampled
at the boundary. Another
3,840 samples check the first work scan of the six core ships at two
different world times. Run
`cargo test --locked --lib commanded_assist_follows -- --test-threads=1`.

[CheckBuilderTurns](tools/inspect/CheckBuilderTurns.java) runs an Alpha
and a world processor in a survival match. Across 540 updates it compares
demolition, progress and both material counts against core inventory.
Six additional runs share one copper between two pilots. They alternate
between separate walls and one site, change arrival order and remove a
third unit to exercise the group swap. A controlled build tower takes
its turn between two processors. The observations differ on 124 of 160
ticks with no power, half power and full power in rotation.
Run `cargo test --locked --lib live_processors_observe -- --test-threads=1`.
[CheckSiteVersions](tools/inspect/CheckSiteVersions.java) reads 1,596
revision 0 and 1 records covering 266 target buildings. It compares
modern save and sync bytes, including 532 null and 84 empty arrays.
A revision 0 material row has two floats. Revision 1 also has a signed
balance. A missing previous block becomes air on a fresh read. Run
`cargo test --locked --lib partial_build_tests:: -- --test-threads=1`.

### Projectiles and interceptions

[CheckBulletInventory](tools/inspect/CheckBulletInventory.java) walks the
initialized weapons, turret ammunition and secondary types. It checks the
consumer list and 433 applicable effects for 200 distinct IDs in the
[inventory](src/game/bullet_inventory.tsv). A cell marked `IMPLEMENTED`
identifies a supported code path. The inventory alone cannot prove the
result of a collision. The JAR gate also runs these comparisons.

- [CheckWallContact](tools/inspect/CheckWallContact.java) compares 140
  single mine contacts and 1,988 samples across 28 repeated-contact
  sequences. They include a grounded Flare, an allied unit, a disabled
  mine, global and team health multipliers and both values of
  `ghostBlocks`. Each JAR records 248 triggers, 28 destroyed mines and
  14 rebuild plans. The probe also checks recent damage for repair beams.
- [CheckImpacts](tools/inspect/CheckImpacts.java) checks 154 projectile types
  against a shielded Dagger, shielded Flare, armored Scepter, enemy wall
  and damaged allied wall. Its 4,620 samples cover health, shields,
  velocity, status durations, live children and the next random value.
  Cases include the ground-only chain selection of Obviate and Smite
  interval bolts and Malign's radial impulse at zero splash damage.
- [CheckBeams](tools/inspect/CheckBeams.java) checks 952 line contacts.
  [CheckRepairBeams](tools/inspect/CheckRepairBeams.java) checks 3,240
  updates. [CheckSupportTurrets](tools/inspect/CheckSupportTurrets.java)
  and [CheckWaveSquad](tools/inspect/CheckWaveSquad.java) exercise
  interception and allied repairs during live combat.
- [CheckProjectileMotion](tools/inspect/CheckProjectileMotion.java)
  checks 14,110 positions and guidance updates.
  [CheckSecondary](tools/inspect/CheckSecondary.java) compares fragments,
  periodic shots and lightning. [CheckTurretHits](tools/inspect/CheckTurretHits.java)
  checks 5,203 launches over 34,560 ticks on a 128×128 map, then the three
  Swarmer ammunition types for 1,620 ticks at 40×40. A target moves beyond
  the small map's team index during a burst. The airborne rounds and the next
  queued round can have different aim points. Across both maps the probe
  compares 5,374 shots and 192,770 projectile observations. A third
  run disables each of the 64 configurations six times on the larger map.
  In 11,136 disabled turns a gun retains or acquires a target on 9,584
  and has shots queued on 99. The probe checks warmup, charge, locks,
  firing, ammunition, beams, collisions and periodic full building data.
  The three runs total 8,854 shots and 314,580 projectile observations.
  A further 192 cases switch Evoke, Incite and Emanate between loaded
  and empty in front of every gun and ammunition pair. These cover
  another 34,560 turns, 1,620 launches and 39,632 projectile observations.
  The guns hold a target on 7,362 turns, all while the carrier has cargo.
  Delayed shots continue independently of the lock.
  In a separate 480-tick timeline, a disabled, aligned Lancer with a
  full reload acquires a new wall on tick 101 and completes one delayed
  shot on tick 141. The wall goes from 3,200 to 3,165 HP. Both clients
  in the [docking smoke](tools/smoke/SmokePilot.java) see the loaded
  turret at join, the wall placement, the damage and an empty reload
  in a normal block snapshot. They observe more than 360 ticks after
  the shot. Run `python3 tools/smoke/smoke_pilot.py 6624 --dock` and
  repeat with `--simulation-version 160.5`.
  The [unit comparisons](#compatibility-evidence)
  also cover missile carriers, terminal weapons and split missiles.

### Mass drivers

A [driver](src/network/buildings/driver.rs) reserves a place in the receiving
queue independently of its [bolt](src/network/combat/bolts.rs). The round
joins the normal projectile group and can hit an enemy unit before arrival.
On delivery it checks the original receiver generation. Replacing the
building at the same coordinates cannot recover the cargo. The client
predicts firing locally. A `createBullet` replay lacks the two driver
references and would create another, invalid round.

[CheckDriverTurns](tools/inspect/CheckDriverTurns.java) visits both drivers
and a processor in six orders, with steady and interrupted power. It checks
angles, reservations, inventory, reload, processor readings and 581
observations in flight over 5,760 updates. A reservation that expires
this frame is released before the first building runs.

[CheckDrivers](tools/inspect/CheckDrivers.java) checks 31 launches and
14,400 building bodies over 4,320 updates. [CheckDriverCombat](tools/inspect/CheckDriverCombat.java)
adds 39 shots and 11,700 comparisons of movement, stores, shields,
health, damage and the random stream. Cases include overshooting
the barrel, charged and explosive cargo, a full receiver, interception
and a destroyed receiver. [The checkpoint tests](src/network/combat/bolts/tests.rs)
restore the round in flight, read an older delivery and reject excess cargo.
Replay with `cargo test --locked --lib mass_driver -- --test-threads=1`
and the four-JAR gate. The mixed-client survival test requires both
clients to observe the transfer of 35 copper and 18 lead in ordinary
block snapshots after at least 360 ticks.

## Entity replication

[CheckUnitFocus](tools/inspect/CheckUnitFocus.java) compares complete
records from the first periodic snapshot with `Unit.writeSync` before
an AI update. Across 70 types and four roles (default, wave, PvP and RTS)
the two internal BlockUnit types have no independent record. The other
272 cases include mount controls, command defaults and abilities.
[CheckWaveAI](tools/inspect/CheckWaveAI.java) then follows the unit-level
aim and firing state for 77,347 ticks, including Crawler's final trigger.
A separate trace installs saved rebuild and assist orders on all eleven
eligible wave-team types. The outer controller stays CommandAI. Its
BuilderAI delegate can use FlyingAI or GroundAI according to the chassis,
including FlyingAI for Oct. The probe compares 10,560 ticks, 9,064 mount
fire requests and 396 complete unit records across 22 routes. The stock
sector 20 has seven Poly units with this kind of rebuild order.
It also sends 11 unit types along 110 routes with randomized strategic
orders or a neutral core. The 17,490 additional ticks check movement,
aim, 13,600 mount firing requests and 770 full sync records.

[CheckWaveFields](tools/inspect/CheckWaveFields.java) reads the source cells
of the official ground pathfinder. In 2,560 fields, 915 add one category of
targets to the core destinations. The test compares 8,068 source cells,
including empty generators, disabled buildings, batteries with and without
charge and neutral teams with core capture on and off. With waves disabled,
the game combines each 5,400-tick interval of the round with the field's
JVM identity. The probe supplies the same local identity as Oxide and
checks the start or final microtick of each interval while the host's
timer advances at a different rate.

[CheckTargetOrder](tools/inspect/CheckTargetOrder.java) compares 720
layouts with equal-cost buildings and 1,440 searches for enemy units.
Two to eight bodies share a ring, including groups split between teams,
core ships controlled by players and AI, and targets with different hit
sizes. After removing the first unit the oracle rebuilds the team trees.
The [Rust test](src/network/combat/targeting/tests.rs) checks the selected
IDs for free aim, a turret and an Anthicus missile. Reproduce with
`cargo test --locked --lib equal_cost_targets -- --test-threads=1`
and the four-JAR gate.

[CheckSiteOrder](tools/inspect/CheckSiteOrder.java) repeats building searches
after 8,208 placements, removals, replacements and team changes in 432
layouts. The JAR runs `BulletType.updateHoming` for a damaging and a
repairing projectile after each edit. The 16,416 headings check the
winner without depending on the discarded target's old coordinates.
The [Rust fixture](src/network/combat/targeting/tests/sites.rs)
also saves and resumes every layout. A cold JSON restart and a slot retain
the live winner. A native MSAV reload starts again in map scan order.
Reproduce with `cargo test --locked --lib spatial_targets_ -- --test-threads=1`
and the four-JAR gate. The `--dock` client smoke removes the eastern
wall of a four-way tie. Both clients read the five edits, then verify
that only the northern wall loses health across a periodic block update.

[CheckCoreChoices](tools/inspect/CheckCoreChoices.java) makes 5,440
queries across eight layouts with equidistant targets. Ground units
scan active teams in registration order. For a flagged target, aircraft
visit teams by ID and pick the first registered building in a tie.
Miners lose their destination when the last core disappears.
The test also checks 80 queries after four MSAV loads and eight JSON
restarts. A native load indexes buildings in map order. A JSON restart
keeps the current order, including placements made after loading a map.

The station comparison samples repairs and strategic target eligibility
together over 23,040 building updates. [TraceTargets](tools/inspect/TraceTargets.java)
checks the same decision at every production sensor read for drills,
crafters, generators and reactors. Of 201,738 samples per JAR, 184,965
qualify as targets. Stored items, saturated outputs and a 30-tick cycle
for partially supplied consumers all influence the result. [CheckPads](tools/inspect/CheckPads.java)
adds 17,280 checks of both launch pads. An empty, unpowered pad drops
out of contention unless it has finished charging or logic has disabled it.

The same state backs `@shooting`, `@shootX` and `@shootY`, in tile units.
A weapon can track a moving target even while the chassis retains its
previous aim. A Retusa repair beam can be active while `@shooting` is
false. It therefore does not expose the unit to an enemy in the fog.
At ticks 1, 2 and every 30 ticks the probes compare entire unit records.
The 8,534 samples per JAR cover wave AI, formations, pursuit and patrols
through [CheckWaveSquad](tools/inspect/CheckWaveSquad.java) and
[CheckAttackOrders](tools/inspect/CheckAttackOrders.java) alongside
`CheckWaveAI`. Run
`cargo test --locked --lib units::wave_tests units::attack_tests -- --test-threads=1`.

[CheckCommandBoost](tools/inspect/CheckCommandBoost.java) compares four
boost-capable attackers over 80 routes, with fixed and fractional ticks.
They follow a move order, hold fire, patrol or pursue a moving target.
The 11,520 turns per JAR include 6,546 airborne turns, 7,260 firing
requests and 216 scheduled shots. Range is measured to the target centre.
Run `cargo test --locked --lib boost_orders_follow -- --test-threads=1`
and the `CheckAttackOrders` JAR comparison.

[CheckReacquire](tools/inspect/CheckReacquire.java) follows the same
pursuit probe. Eight attackers face Evoke, Incite and Emanate over 768
scenes. A carrier can unload, rejoin the enemy team or be replaced, with
another fighter entering range on the exact search turn. The probe checks
the command, timer, main target and each controlled mount every turn.
Across 62,592 turns per JAR there are 26,970 turns with a main target,
2,928 search timestamps equal to the current clock, 48,600 occupied mount
targets, 47,158 requests to rotate and 19,089 trigger requests. Wave
weapons stay on reload during this test. Rust interrupts combat with a
JSON round trip at three points per scene, including the search boundary.
Run `cargo test --locked --lib command_search -- --test-threads=1`.

[CheckFogWire](tools/inspect/CheckFogWire.java) sends the generated packets
to the client over 180 steps and checks 246 hidden actors and 12 returns.
The same probe reads 180 initial world streams and compares all 446 unit
records with `inFogTo`. The 28 firing actors beyond sight appear only in
subsequent snapshots, which use `isSyncHidden`.
[CheckJoinEntities](tools/inspect/CheckJoinEntities.java) loads five
complete streams with 80 units, including a pilot with cargo and a
firing enemy on each side of the sight boundary.
[CheckReplication](tools/inspect/CheckReplication.java) runs from the same
fixture. The JAR first populates its own groups via `NetServer.connectConfirm`.
ArcNet reads the compressed frames for ten groups of 1–100 players.
The test compares the order of 482 actors and the counts and lengths of
52 packets with `NetServer.writeEntitySnapshotsAll`. A complete entity may
cross the 800-byte threshold. The initial TCP replay keeps the core body
before its player's reference.

[CheckSyncOrder](tools/inspect/CheckSyncOrder.java) checks 45 changes
across six entity families, including disconnections, replacements, launches
and the final empty group. It compares 584 records in 74 periodic packets
and the class and identity of 421 entries in 45 join sections and four
MSAVs against `SaveVersion.writeWorldEntities`. Launches affect the order
of saved hazards but do not have periodic packets. Player ships share the
unit list with AI ships on both native paths.
The same probe loads six saved weather IDs before and after a puddle,
a fire and a second weather state appear. It reads all 12 world sections,
looks up each actor through `Groups.sync` and checks the original ID.
Run `cargo test --locked --lib imported_weather_cannot -- --test-threads=1`
to include TCP registration and replacement hull reservations.
The [hot import test](src/network/wire/bootstrap/checkpoint/tests/identity.rs)
also prepares two saves from unrelated processes with IDs already leased
to sockets. It checks the original IDs on a cold load, attack targets,
queued commands and memory references through a change of map and a JSON
restart. The JAR loads both streams, adds the two pilots and their ships
and looks up all 14 actors, including each command target.
With fog enabled, `writeEntitySnapshotsTeam` produces 19 hidden lists
containing 50,122 IDs across 20 group states. Populations of 6,000 and
6,220 fit in a single datagram. A set of 8,190 distinct IDs with repeated
byte sequences also fits after compression. Each JAR writes its own list
and reads the Rust packet before and after unordered removals. The local
7,000 and 8,191 cases check splitting when the wire or serializer limit
would otherwise be exceeded.

[CheckArmySave](tools/inspect/CheckArmySave.java) opens the MSAV exported
after a JSON restart in a fresh JVM. It checks all 6,220 Daggers in group
order, including IDs, type, team, position and index lookups. Run
`python3 tools/smoke/smoke_fog.py 6636` and repeat with
`--simulation-version 160.5` to check both clients on each simulation.
Each client sees an empty opposing roster on entry, then three consecutive
24,987-byte hidden lists in the expected order. The server writes all
6,220 IDs on shutdown, together with the two new visitors and 1,025
previously saved profiles. [Profile tests](src/network/wire/bootstrap/checkpoint/tests/profiles.rs)
check the same historical profiles after a map change and cold restart. They
also verify that a rejected write leaves the last readable file intact.

Use `cargo test --locked --lib periodic_sync -- --test-threads=1` to check
expiry, fog isolation and population boundaries. A turret release in the
middle of a shared deadline invalidates both cached control and frames
waiting for their first UDP write. The disconnect path retires them too.
The [clock](src/network/wire/snapshots.rs)
uses 50 ms unless the administrator sets `config snapshotInterval <ms>`.
The two official builds start at 200 ms. The setting survives a restart.
The [server loop](src/network/simulation/sync.rs) checks it once per
update against the last actual publication. Even an interval of zero
cannot trigger more than one batch per update. Clients share the newest
complete batch for their visibility team and skip superseded deadlines.

[CheckSnapshotClock](tools/inspect/CheckSnapshotClock.java) calls the
paused server 192 times. It compares entity and state deadlines at six
settings and block corrections after more than 6,000 ms. Damage polling
after more than 500 ms rereads the current building at each position.
The probe damages and repairs 408 buildings in two batches. A processor
sets health on 144 of them. It compares 340 surviving position/value
pairs in delivery order across five reliable packets, including position
zero, removed buildings, replacements and reuse of an expanded table.
[Pending positions](src/state/strategy/health.rs) are local to the world.
The core loss smoke sets the controlled Duo to 171.25 HP. Both clients
apply the health call. After rejoining they read the same value during
a normal block correction and observe over 360 ticks.
Run `cargo test --locked --lib simulation::sync -- --test-threads=1`.

### Movement after a restart

[CheckFallingSave](tools/inspect/CheckFallingSave.java) interrupts four
simultaneous falls after 11 ticks. A Flare, an Oct with two nested
passengers, an Eclipse and a core Incite share the group with two ground
units. The probe checks the uninterrupted run, an MSAV from each writer,
the native export after JSON recovery, and the entity stream for a new
client. Across 305 frames it compares 1,174 body and sync records, 450
passenger poses, shields, group order, cargo and destruction counts.
Rust reopens the JAR's MSAV and compares the next 60 ticks. Native
loads keep their official controllers. In the absence of targets, their
flight oscillation and heading still change the point of impact.
A second JSON restart preserves these effects. Run `cargo test --locked --lib falling_aircraft_restore -- --test-threads=1`.

[CheckFallingOrders](tools/inspect/CheckFallingOrders.java) loads six
aircraft with nonpositive health. It compares movement and attack orders
saved in MSAV or sent after joining, a two-point route and autonomous fire.
Over 42 descents and 2,058 ticks it checks 4,158 body and sync records,
4,459 weapon states including 2,285 firing commands, and seven Disrupt
launches. Each missile leaves the fixture immediately after the probe
records the launch tick, team and type. The target stays stationary.
The same probe then loads 20 wave aircraft, including all six builder
types acting through their flight controller. Each sees a nearby target,
a distant target or a nearby target with an ally to escort. At tick 44
of the close Antumbra run the aircraft stops flying before it grounds.
The controller stops backing away below 0.09 elevation. Another 24
descents exercise all six core builders in attack mode with and without
an allied core, on an RTS wave team and with prebuilding enabled.
Evoke, Incite and Emanate can track an enemy even when their repair
tools cannot fire at it. Across the 126 descents each JAR compares 6,174
ticks, 13,474 bodies and sync records, 12,985 mounts, 6,238 firing
commands, ten missile launches, 1,786 nonempty AI targets and 96 leader
references. The Rust producer repeats every run
with JSON restarts before steps 13 and 34 and requires identical bytes.

[CheckFallingTargets](tools/inspect/CheckFallingTargets.java) follows
20 aircraft types as targets in 160 native saves. It checks orders
received after a kill or reload and saved attack references with the
attacker on either side of the target in the entity list. The 800 samples
include 2,400 enemy searches with air, ground and combined filters.
[CheckFallingLogic](tools/inspect/CheckFallingLogic.java) runs a fresh
world processor at each sample. The 31,200 typed results include
480 successful fetches, 1,224 hits with six radar filters and 32 sensors
per sample. Of the 480 bodies fetched, 120 report `@dead`. Unlike a
combat search, radar can still find a targetable body after its death
flag is set. A new radar instance avoids a cached 30-tick result.
The Rust fixture repeats each case with a JSON restart before the target
moves, then removes the target and compares two more turns.
Run `cargo test --locked --lib aircraft_identity_survives_native_read -- --test-threads=1`.

[CheckFallingControl](tools/inspect/CheckFallingControl.java) compares
560 mlog programs in 80 flights. The four starting conditions are a
live kill, a native reload, a foreign team and disabled unit control.
The last two retry with world-processor privileges. Compare binding,
`within`, `uradar`, `getBlock`, control, unbinding and the destruction
of the processor itself. The 3,920 samples include 1,920 under LogicAI.
Each sample compares position, rotation, velocity, altitude, vitals,
flag, owner, timeout and the next random value. Rust also repeats
each trace after restoring JSON at steps 12 and 31.
Run `cargo test --locked --lib processors_bind_command -- --test-threads=1`.

[CheckFallingGuns](tools/inspect/CheckFallingGuns.java) compares 74 MSAV
scenes across 20 aircraft types. It covers a live kill, a controller
restored by a native read, a held trigger, death after the first logic
turn and four bursts still pending on the last full turn before impact.
The four replacements use the same ID and type as the retired aircraft.
After another 30 ticks, neither the bullet nor the unit population can
increase from a retired shot. Starting with the same entity ID counter,
the JARs and Rust compare 3,641 turns, 1,932 firing states, 8,023 mounts
and 121 rounds requested. The isolated weapon pass creates 108 bullets.
The comparison checks their owner, type, damage, lifetime, origin and
velocity on the creation tick. It leaves bullet movement to the separate
collision tests. The JAR reads 7,377 entity records through
`EntitySnapshot`, including 7,987 mount commands on descending bodies.
The Rust replay restores JSON at steps 4, 18, 28, 40 and 48. A fresh
logic controller consumes one ID for its coordinate target, which affects
the next missile ID on Disrupt even after the processor releases control.
Run `cargo test --locked --lib logic_guns_during_descent -- --test-threads=1`
and the `CheckFallingGuns` JAR comparison.

The [worker trace](src/network/combat/destruction/wrecks/restart/control/tasks.rs)
uses the same probe for 163 more MSAVs. It runs 847 programs and compares
8,150 samples of construction, demolition, mining and item transfers,
including both sides of the 90-tick timeout. A live kill blocks all 140
attempts to acquire those workers. The 80 flights with work already
assigned check floor and wall ore, release, cancellation and the first
contribution of a builder that banked 6.625 ticks before the hit. Frames
of 0.375 and 1.625 ticks distinguish partial work from a whole counter.
Rust repeats every flight with JSON restores at steps 11, 28 and 38
and the last 80 immediately after the hit. It also checks storage
while an aircraft is being advanced and cleanup of each retired ID.
Run `cargo test --locked --lib wrecks::restart::control::tasks -- --test-threads=1`.

[CheckFallingEffects](tools/inspect/CheckFallingEffects.java) follows six
aircraft through 13 ordered status lists on the live unit pass. The 78 cases
compare 3,379 body samples, 34 death calls and 66 removals. Seven death and
removal calls occur on the same tick. A burning pulse before an overdrive
heal kills a hull with 0.166 health. Reversing the entries lets it survive.
A restored body that recovers above zero resumes normal flight, including
the Oct's field regeneration on that turn. Rust repeats all cases through
JSON restarts before ticks 6, 23 and 41. Run `cargo test --locked --lib
wrecks::restart::effects -- --test-threads=1`.

The same probe runs [CheckCoreEffects](tools/inspect/CheckCoreEffects.java)
with a registered pilot and the six core ships. Ten sequences per hull
cover shields, effect order, direct hits and the reaction of wet units to
shock before and after a kill. The four JARs each check 3,600 turns,
3,408 visible bodies, 42 deaths and 42 removals before
any respawn. Rust checks each unit ID for duplicates and the dead profile
for zero health. Run `cargo test --locked --lib avatar_status_tests --
--test-threads=1`.

[CheckPilotWrecks](tools/inspect/CheckPilotWrecks.java) follows 30 kills
of the six core ships and 60 kills of 20 types taken over on the map.
The pilot can keep the trigger down, fire before the fatal hit, stay
connected or leave on turn zero or eight. Each JAR checks 5,040 turns,
3,584 firing turns, 10,416 mounts and 5,172 synchronized bodies including
the missiles. It compares each of the 194 projectiles by type, owner,
damage, lifetime, origin and velocity before projectile movement.
In 18 flights the repair beams restore health to a friendly wall.
The comparison checks death and destruction order and the pilot,
aim and trigger in observer data. Mining spans 840 beam samples,
30 deliveries pending at death and 1,674 samples with cargo. The
JAR installs a core pilot before adding its ship and uses possession
for a unit on the map. Restoring a supported CommandAI order clears
the beam but preserves elapsed time. Rust repeats all flights with JSON
restarts at turns 11, 22 and 47 and verifies removal on impact.
Run `cargo test --locked --lib pilot_guns_during_descent -- --test-threads=1`.

[CheckPilotWork](tools/inspect/CheckPilotWork.java) compares 96 lethal hits
on ten builder types. It distinguishes a fresh core ship, a core pilot
with an earlier order and possession with and without a saved command.
The pilot leaves on turn eight. The official reader checks 5,376 bodies
for stack, queue, plan location and type, rotation and construction toggle.
Each JAR compares the site and copper stock through impact for 5,472
samples. The cases include 324 samples of demolition, 1,792 paused
and 44 completed jobs. Rust repeats with JSON restores at turns 1, 19
and 47. Run `cargo test --locked --lib pilot_work_after_a_lethal_hit --
--test-threads=1` and the JAR gate. The listener test
`enemy_roles_apply_suicide_orbits_support_and_armor` reads the final stack
from the reliable snapshot and checks that respawn starts empty.

[CheckFlightProperties](tools/inspect/CheckFlightProperties.java) runs
16 processor programs on six aircraft. Each profile checks 6,816 frames
and 96 removals. In `status false wet plane 2` only 160.9 treats `wet` as
a content name. Both versions resolve `@status-wet`. Across these cases
160.9 emits 63 deaths and shows 156 frames with positive health on a
live unit. The 160.5 counts are 58 and 324. Each trajectory also runs
in Rust with JSON restarts before steps 4, 8, 19 and 34. Run
`cargo test --locked --lib wrecks::restart::control::properties -- --test-threads=1`.

[CheckFallingFreight](tools/inspect/CheckFallingFreight.java) compares
45 descents across nine types. A privileged processor still has a reference
after a kill. Normal `payTake` and `payDrop` require an active controller.
Each JAR checks 26 calls byte for byte, 2,250 turns and 756 observations
of loaded aircraft, including the transfer clock and ground occupation.
Rust replays the same routes with JSON restarts at steps 1, 3, 9 and 39.
Run `cargo test --locked --lib wrecks::restart::control::freight -- --test-threads=1`.

[CheckFallingEntry](tools/inspect/CheckFallingEntry.java) adds 52 trips
through two sizes of conveyor. Of 39 accepted selections, 13 reload an MSAV
with the aircraft inside the building. The 13 live kills block selection.
Each JAR compares 1,194 samples aboard and 1,755 after release, including
position, velocity, elevation, identity and the control selection bytes.
The test aligns the next ID before `payEnter`, then checks the coordinate
target allocation and the new passenger ID. A saved passenger has no
ID, so the two allocators start with the same flight phase (ID modulo ten)
and each new ID must stay stable. Rust repeats the traces with five JSON
restarts. Run `cargo test --locked --lib wrecks::restart::control::entry
-- --test-threads=1` and the filter `stale_receivers_restore_the_descent_slot`.

[CheckFallingBuild](tools/inspect/CheckFallingBuild.java) follows 36 more
descents with small and large walls, insufficient copper, a nearby
attacker, a team blueprint and prebuilding. Across 1,764 ticks and 1,800
observations it compares the active plan, block, work fraction, material
counters and core stock. Nine walls finish, including one on impact.
Construction runs before the boundary correction and the landing test.
A builder may spend its last tick on the wall even though its next
controller update never runs. The traces also exercise the one-tile
flight margin and velocity correction at the map edge.

[CheckFallingWork](tools/inspect/CheckFallingWork.java) loads 276 MSAV
files with mining, repair, rebuild and assist orders. Its 13,800 samples
cover movement, aim, the beam timer, deliveries, the internal build
counter, copper spent, the near or distant site, both completion totals
and the next Arc random draw. The switch cases repeat an order, interrupt
it with a move and return to work. Each group has independent assertions.

| Orders | Saves | Samples | Lead returned | Completed walls | Firing samples |
| --- | ---: | ---: | ---: | ---: | ---: |
| Descent | 92 | 4,600 | 520 | 35 | 335 |
| Flight | 92 | 4,600 | 520 | 35 | 307 |
| Switch in flight | 46 | 2,300 | 0 | 6 | 138 |
| Switch in descent | 46 | 2,300 | 0 | 6 | 124 |

Rust also repeats 161 traces with three JSON restarts each. In the first
group alone, 33 restarts occur while an item is in transit. Run
`cargo test --locked --lib descending_workers_keep_actual_ore -- --test-threads=1`.

Each case starts with fresh placement timestamps. A visible placement
can draw a random pitch on the headless server, independently of game
ticks. Calls within 32 ms do not advance the clock. A gap of at least
480 ms draws again. The [clock test](src/state/destruction.rs) covers
the boundaries without sleeping. Schedules on separate hosts can yield
different sequences.

[CheckFallingLoader](tools/inspect/CheckFallingLoader.java) follows a
Manifold bound to a real unit cargo loader. Eight scenarios compare
240 ticks and 240 body and sync records, 123 items picked up, 74 delivered
and four despawns after replacing the original building or changing its
team. A live death frees the loader. Loading a negative-health drone from
MSAV lets its cargo controller run until impact. The JSON trace reopens
at steps 3, 11 and 33 when the drone still exists. Run
`cargo test --locked --lib manifold_tether_observes -- --test-threads=1`.


[CheckLightning](tools/inspect/CheckLightning.java) compares 192 discharges,
2,304 segment origins and 960 ticks of contact, shield and health readings.
The 957 damaged units include equal-distance ties, three enemy teams,
units crossing tree boundaries after indexing, and independent air and
ground masks. Run `cargo test --locked --lib lightning_ties_follow -- --test-threads=1`.

[CheckHoming](tools/inspect/CheckHoming.java) compares 23,040 turns per
JAR. The cases vary original aim, collision history, allowed targets,
fog, map limits and core capture. A direct aim can hit an off-centre
cell of a large block. Version 160.9 gives an enemy on that cell priority
for healing rounds too. The trace records 11,664 locks on 160.9 and
10,796 on 160.5.

[CheckCoreHealing](tools/inspect/CheckCoreHealing.java) fires 288 allied
rounds through six core types. The probe compares 1,152 frames with
primary and secondary cores, including a missing single health point
and full health. It also checks 1,120 area effects at building edges
with suppression active and includes privileged blocks. Run
`cargo test --locked --lib homing::tests:: -- --test-threads=1` to also
check that a second shot sees a repair, removal or team change during
the same tick.

[CheckMounts](tools/inspect/CheckMounts.java) covers 120 controllable
mounts on 50 types. During each 540-tick run the Rust producer replaces
the weapon state, random stream and pending unit bursts with their JSON
round trip every 29 ticks. The JAR runs uninterrupted. This covers
64,800 mount updates, 1,879 bullet launches and 29 missiles per JAR.
The probe records the generated calls with networking active. The 1,879
ordinary shots produce zero `CreateBullet` calls. Both peers simulate the
mounts, even though only the server applies authoritative damage. A join
or a `/sync` must not reissue the projectile group as free shots.
For explicit fireball creation it compares 896 bytes from 32 calls,
including the generator velocity scale before local randomization.
Run `cargo test --locked --lib explicit_fireball_calls initialized_unit_mounts -- --test-threads=1`.
The [mixed client test](tools/smoke/smoke_mixed_clients.py) checks that
both clients can fire the official weapon using the builder's decoded
mount data and that neither receives a duplicate creation call.

[CheckDeathTraffic](tools/inspect/CheckDeathTraffic.java) kills 64 units
between periodic updates, with and without fog. Each run emits 64 reliable
death packets (640 framed bytes). The JAR consumes the last scheduled
snapshot and the death calls, then replays the delayed state. A unit
removed before its first observed death must stay absent. The fixture
covers empty stacks, changed cargo, ground removals and falling aircraft.

[CheckWreckCombat](tools/inspect/CheckWreckCombat.java) compares 128 pursuits
for 12,288 ticks. The last 32 test one or two active drop zones with
loaded Quads from opposing teams. An aircraft on the wave team ignores
the impulse even while falling. Both sides record 224 impacts, 32 pairs
on the same tick, 1,352 updates with both aircraft falling and 49,416
projectile observations. The comparison includes the live group order,
shields, targets, damage, payload detonation and removal. Rust also restores
the projectile group, aiming data, timer pool and weapon state from
JSON at steps 5, 18, 48 and 84 of each pursuit.

[CheckWreckContacts](tools/inspect/CheckWreckContacts.java) replays the 96
two-carrier layouts with the asynchronous body solver enabled. Half start
with a physics frame sampled before the first kill. In layout 32 the first
Quad moves from X = 122 to X = 112.42217 on the second tick. The JAR
checks positions and contact effects on shields, cargo, movement, aim,
damage and removal over 9,216 ticks with 192 impacts, 32 same-tick pairs
and 37,635 projectile observations per edition. Run
`cargo test --locked --lib physical_contact_during -- --test-threads=1`.

`cargo test --locked --lib combat::checkpoint -- --test-threads=1`
includes the full startup path with both an active volley and cargo in flight.
The same suite restarts five times around wall damage, a spill and team
cleanup. It rejects 12 malformed task queues. [CheckDeath](tools/inspect/CheckDeath.java),
[CheckBuildingDeath](tools/inspect/CheckBuildingDeath.java),
[CheckFallingCargo](tools/inspect/CheckFallingCargo.java),
[CheckReactors](tools/inspect/CheckReactors.java) and
[CheckDefeat](tools/inspect/CheckDefeat.java) interrupt the Rust combat
state across scheduled tasks while the JAR advances continuously.
[CheckPlasma](tools/inspect/CheckPlasma.java) compares Navanax's four
independent mounts over 2,940 ticks, with JSON reloads every 19 ticks.
During the 1,260 carrier turns, individual weapons track a loaded builder
1,656 times and the alternate ground unit 660 times. A weapon drops an
unloaded carrier immediately and keeps its scheduled search time.
Run `cargo test --locked --lib turret_locks_follow navanax_plasma_tracks -- --test-threads=1`.
[CheckTurretFire](tools/inspect/CheckTurretFire.java) compares 67 ammo
configurations for 840 ticks each. The producer restores the first delayed
volley and sustained beam when available and reloads every 97 ticks.
Run `cargo test --locked --lib native_falls_resume_position -- --test-threads=1`.

[CheckGunControl](tools/inspect/CheckGunControl.java) follows 64 turret
and ammunition combinations through three controller sequences each.
Over 44,544 turns it executes 1,280 processor instructions and compares
the sensors before and after the gun updates. It covers position and
object commands, missing ammunition, permissions, player possession,
expiry and 4,047 shots. The Rust producer restores the tile from JSON
128 times, including the turn before control returns to the processor.
Run `cargo test --locked --lib processor_turret_control -- --test-threads=1`
or select `CheckTurretFire` for the paired JAR probe.

[CheckFormation](tools/inspect/CheckFormation.java) assigns multi-packet
waypoints to 4,938 members, including 169 aircraft with a restored controller.
After a JSON interruption it measures the original and clipped positions and
the next queued destination. The JAR compares every byte of all 4,938
controllers and reads each with a fresh CommandAI. The queue survives
native loading and the formation is absent. The final stop command
discards the queue and preserves both velocity components.

[A second trace](src/network/combat/checkpoint/replay/formation.rs) follows
three Daggers and three Flares through two waypoints. Rust reloads the
JSON world five times and the JAR runs without interruption. The 2,640
samples compare position, velocity, heading, destination and queue size.
Both clocks start at 1,000 and advance one tick per update so flight
oscillation has the same phase. Run
`cargo test --locked --lib formation_tests checkpoint::replay::formation -- --test-threads=1`.

[CheckWaypoints](tools/inspect/CheckWaypoints.java) checks 147,840
movement steps on 124 open routes. Another 24 routes send a Flare,
Poly, Mega or Oct through a friendly large copper wall, Vault or
Cyclone. These are position commands with two queued destinations.
The JAR compares velocity, rotation, position and queue depth over
10,080 steps, including the approach to a footprint cell away from
the origin. Use
`cargo test --locked --lib position_orders_coast -- --test-threads=1`.

[CheckOrderTargets](tools/inspect/CheckOrderTargets.java) runs 1,512
scenarios through the original InputHandler. It compares 7,560 observations
of direct commands, redirects and queues, including 2,172 active
references, 2,496 queued entries and 456 observations with a target
but no destination. The command carries a fallback point distinct from
its target. The fixture moves an enemy, releases a possessed unit, changes
the cargo of each Erekir core ship and replaces walls. It compares 7,848
serialized controllers, including the interval after removing a wall,
its replacement in the same cell and both native reads. Checkpoint recovery
keeps the stale and replacement orders distinct until the next AI turn.
Run `cargo test --locked --lib attack_tests::targets -- --test-threads=1`.

[CheckFieldResume](tools/inspect/CheckFieldResume.java) breaks the force
fields of a Quasar, an Oct and a phase missile. The Oct carries another
Quasar with a negative shield. Over 560 ticks after each of two loads,
the JAR checks 3,366 active shield values, 1,122 passenger values and
four recoveries. Rust then resumes the official save and checks the same
trajectory. Run `cargo test --locked --lib broken_unit_fields -- --test-threads=1`.

[CheckUnitResume](tools/inspect/CheckUnitResume.java) loads a native save and
a second MSAV after a JSON restart. Four removals and reinsertions permute
the 65 bodies, including all seven timed missiles. The JAR checks the ID,
type, position and velocity in group order and runs 130 movement updates
with steering disabled on open terrain. Rust reopens the JAR's own save.
Run the [Rust regression](src/engine/msav_roundtrip/resume/tests/movement.rs)
with `cargo test --locked --lib serialized_unit_order -- --test-threads=1`.
A second save deliberately repeats three IDs. Both runtimes keep the
first five distinct IDs and append three reassigned bodies in encounter
order. The JAR reopens the recovered save and Rust checks the JAR's output.
Use `cargo test --locked --lib duplicate_native_ids -- --test-threads=1`.

Five more saves place the largest unit ID at the beginning, in the
middle and at the end, and repeat two IDs after the maximum. Each
new body consumes an ID before the reader sets the saved value.
[The allocation test](src/engine/msav_roundtrip/resume/tests/duplicates.rs)
compares the next Oct ID and all 2,100 pairs of coordinates during
420 ticks of flight oscillation per save. Rust also reopens each
official save. Use `cargo test --locked --lib native_actor_ids -- --test-threads=1`.
These cases use fresh unit constructors and IDs above both allocators'
starting values. The JVM also has a process-wide counter and pooled
objects, so earlier matches can affect numeric IDs.

[CheckResumedActivity](tools/inspect/CheckResumedActivity.java) also asks
the JAR to save and reload those 65 types with a trigger and a selected
lead deposit, first in range and then 35 tiles away. Rust checks native
and periodic bytes both immediately on load and after an intervening JSON
restart. The selected tile and trigger survive the read. The 298 mounts
start with no target or trigger. After one unit update eight mining beams
remain. The [test](src/engine/msav_roundtrip/resume/tests/activity.rs)
compares the timer, target, firing state and mining sensor with each JAR.
Run `cargo test --locked --lib saved_triggers -- --test-threads=1` for
the local restart case and the JAR gate for both directions.

[CheckUnitLimits](tools/inspect/CheckUnitLimits.java) loads 1,692 units in
12 native saves. It compares team caps, the order of 828 cap removals,
the surviving IDs, destruction counts and reliable packet bytes. Nine
additional MSAV fixtures from versions 4 through 11 compare the units still
present immediately after the read, before callbacks run. Eight use a
synthetic null stack item which causes a Java exception on destruction.
Oxide treats the empty stack as inert. A JSON checkpoint preserves
posted removals and keeps existing formations when a rule changes. Another 620
cases put stationary and moving bodies in ten environments, including
120 player avatars. The check drains posted calls, compares death shots,
secondary units, puddles and the next random value.

The same probe checks 2,483 production decisions and two objective
thresholds per decision against `Teams.updateTeamStats`, `Units.canCreate`
and `UnitCountObjective`. An Oct carrying a Mega with a Flare occupies
three type slots during a 56-tick fall. Only the Oct counts as a wave
enemy, until impact. The destruction statistic increments on landing.
Run
`cargo test --locked --lib respawn_tests::limits -- --test-threads=1` and
`cargo test --locked --lib native_add_enforces_caps_once -- --test-threads=1`.

[CheckLiveCap](tools/inspect/CheckLiveCap.java) compares 280 groups of
wave spawns, Latum offspring and core reinforcements. It checks the
immediate count, the order of 352 rejections among 1,240 bodies, 1,000
spawn effects, the corresponding destruction notices and the surviving
group order after the application callback. Run
`cargo test --locked --lib live_additions_ -- --test-threads=1` for these
fixtures and a PvP checkpoint between two console batches. Raising the
cap admits a new unit without reversing a previous rejection.

[CheckCoreOrigins](tools/inspect/CheckCoreOrigins.java) restores six
player avatars alongside ordinary AI units of the same six types. It
compares the 12 despawns across two saves and 576 clearance checks on
three assemblers. It also loads a cropped Archipelago Save5 before
and after JSON restarts in both profiles, checking the original position,
class, health and one reliable despawn on the first turn. The
[checkpoint test](src/network/wire/bootstrap/checkpoint/tests/maps.rs)
exercises both cold and named loads and rejects altered or duplicate
outlying bodies.

[CheckUnitEntry](tools/inspect/CheckUnitEntry.java)
distinguishes both origins in 26,448 attempts to enter a payload block.
The JAR accepts 1,757. The routes to entry cover 1,907 movement steps.
A second Rust pass supplies the receiver ID used by older saves and checks
every byte of the movement trace against the snapped position order.
Rust reloads the transport controller just after selecting the receiver.

The same probe runs [CheckLogicEntry](tools/inspect/CheckLogicEntry.java).
It executes 4,860 `ucontrol payEnter` instructions at the footprint edges
of 30 destinations, compares 690 control selections byte for byte and
checks 328 nonzero arrival offsets. Every accepted unit faces a second
attempt while the slot is occupied. The selection packet identifies the
outgoing body. The passenger uses its new identity on subsequent turns.
[CheckLogicFreight](tools/inspect/CheckLogicFreight.java) compares 9,000
`payTake` and `payDrop` calls including 394 pickups and 394 drop attempts.
Each operation uses a separate executor. Both the timer and the deadline
are rounded as Arc floats, including the tick immediately after 90 and
a simulated clock 68 million ticks into the match. In the survival run
of [mixed clients](tools/smoke/smoke_mixed_clients.py), a world processor
boards a Mace near the edge of a disabled payload conveyor. Both peers
apply the selection and check the passenger against a later building
snapshot after more than 360 ticks and a scheduled storage update.

[CheckPassengerOrders](tools/inspect/CheckPassengerOrders.java) follows
orders through two sizes of payload conveyor and an Oct. Each JAR checks
the payload bytes and nine observations per trip, up to 601 updates after
release. The 168 trips cover live and native passengers, processor replacement
and natural expiry. The 1,512 observations include 756 with a processor
controller. Rust repeats the live trips through JSON and restarts a complete
world on each route. Run `cargo test --locked --lib unit_entry::leases
-- --test-threads=1` for these tests and the stale target checks.

[CheckCarrierRemoval](tools/inspect/CheckCarrierRemoval.java) starts eight
carrier types with a wall in the hold. It compares commands, player
selection, `payEnter` and `payTake`. Removing the live carrier clears the
hold on 30 admissions. All 34 rejections retain the original wall. This
callback only runs when leaving the world. Saved passengers keep their
nested cargo. Run the Rust filters `boarding_a_loaded_carrier` and
`nested_and_multiblock_payloads` with a single test thread.

[CheckAssemblyCycle](tools/inspect/CheckAssemblyCycle.java) exercises all six
plans over 11,520 ticks, including 72 completions and 1,512 block snapshots.
In 168 seeded releases it checks the position offsets, leg timing and next
draw from the shared random stream. Ten units enter a receiver directly.
The other 158 produce complete spawn records, compared byte for byte.

### Direct possession, explicit core selection and payload entry

[CheckPossession](tools/inspect/CheckPossession.java) checks all 447
blocks for a controllable proxy and runs 860 server calls. A waiting
player can take a free allied unit without spawning a ship. A privileged
world processor keeps its controller. A null reference releases the body.
The comparison includes the filter, bytes and recipients, docked type and
deferred despawn of abandoned ships. The distributor exposes its proxy to
the server handler even though its client button is hidden. Run
`cargo test --locked --lib possession_resolves -- --test-threads=1`.


The [pilot test](tools/smoke/smoke_pilot.py) can repeat the last-core
scenario on the official headless server. The `--official` run exports
the paused starting world and loads it with the pinned server JAR. Both
clients decode early broadcasts and wait for the world stream to establish
their player IDs before acting. A processor waits for control of the Duo, damages it,
captures an outpost and removes the last friendly core.

The witness waits for three consecutive snapshots containing only its
own ship before the same pilot reconnects. Both clients verify the
coreless wait, control and release of the same damaged turret, at least
361 ticks and a periodic `BlockSnapshot`. They check every core ship
against its player reference and require exactly one spawn after
restoration. The reader uses TypeIO's tile reference for the controlled
building. Its local proxy can have the same numeric ID as an unrelated
ship. When this happens the client prints `LOCAL_PROXY_AND_UNIT`.
Player and ship IDs can differ between servers.

```bash
for profile in 160.9 160.5; do
    python3 tools/smoke/smoke_pilot.py 6622 --core-loss --simulation-version "$profile" --official
    python3 tools/smoke/smoke_pilot.py 6622 --core-loss --simulation-version "$profile"
done
```

[CheckControlSelect](tools/inspect/CheckControlSelect.java) runs the generated
server handler with 24 buildings, nine pilot states and six scenarios.
It compares the action filter, the exact order and bytes of all three
outbound calls, the previous unit, the new avatar or the carried body and
its offset. The 1,296 attempts include team, range, environment and possession
checks. The Rust test is
`cargo test --locked --lib selecting_a_core_or_entering -- --test-threads=1`.
Run `python3 tools/smoke/smoke_pilot.py 6627 --select` and
`python3 tools/smoke/smoke_pilot.py 6624 --dock` to observe the change
from both clients across a periodic block snapshot. A Player may precede
its new hull in the first entity batch. The probe checks the raw unit ID
and its matching controller in that batch and requires the next snapshots
to resolve the same hull through the client's unit registry.

## Client prediction

Rust tests prove the properties they exercise. They do not by themselves prove
that the official client's prediction converges. Useful symptom → cause pairs:

| Symptom | Inspect |
|---|---|
| Client predicts different costs, build speed, or wave timing | Simulation `WaveRules` versus the Rules in the world stream |
| Progress rolls back at a 6 s `BlockSnapshot` | Missing multipliers or different progress rates |
| Released payload or cancelled plan lingers | Missing prompt RPC or wrong event order |
| Client keeps steering a removed unit | Removal from all relevant state collections |
| Instant break/build fails on the client | Begin/finish event ordering and client-side building lifecycle |

These causes can also have Rust regression tests. A real-client scenario adds
evidence about decoding, event application, and prediction. For predicted block
changes, keep the **> 360 game ticks across a `BlockSnapshot`** regression; an
on-demand snapshot alone does not exercise the normal cadence.

## Client-in-the-loop harness

### Run an existing scenario

After [verifying the JAR](#compatibility-evidence), choose the scenario:

| Scenario | Command | Client implementation |
|---|---|---|
| Shared construction, idle builder, demolition, switch corrections and periodic vault snapshots after 360 ticks | `python3 tools/smoke/smoke_mixed_clients.py 6602 --mode survival` | [SmokeJoin1597.java](tools/smoke/SmokeJoin1597.java) |
| Previous simulation with both versions | `python3 tools/smoke/smoke_mixed_clients.py 6603 --mode survival --simulation-version 160.5` | [SmokeJoin1597.java](tools/smoke/SmokeJoin1597.java) |
| Native save recovery without reconnecting, followed by a JSON restart | `python3 tools/smoke/smoke_resume.py 6618` | [Resume test](tools/smoke/smoke_resume.py) |
| Replace an open or unconfirmed session across patches | `python3 tools/smoke/smoke_reconnect.py` | [Reconnect test](tools/smoke/smoke_reconnect.py) |
| Paused shutdown, restart, signals and failed writes | `python3 tools/smoke/smoke_shutdown.py` | [Shutdown test](tools/smoke/smoke_shutdown.py) |
| Have a Poly assist an Alpha, first building and then removing a large wall. Both clients check the active plan, pilot credit and 476 then 488 copper. Each phase requires more than 360 ticks and a periodic construction snapshot | `python3 tools/smoke/smoke_assist.py 6655`, repeat with `--simulation-version 160.5 --pilot previous`. Add `--official` for each dedicated JAR | [SmokeAssist.java](tools/smoke/SmokeAssist.java) |
| Follow an opposing pilot across an attack, a repeated queued order and a direct move. Both players check the same target for over 360 ticks. In a periodic snapshot they decode Duo rotations of 45° and 180° for a processor point and object command. A third Duo turns to 270° only when a script can edit a new shot through an old reference. Both clients verify that `readSync` retains the local angle | `python3 tools/smoke/smoke_orders.py 6653`, repeat with `--simulation-version 160.5`. Add `--official` for each dedicated JAR | [SmokeOrders.java](tools/smoke/SmokeOrders.java) |
| Test Evoke, Incite and Emanate with the same two players. An empty ship loses the attack lock. A carried wall restores targetability. Two denied drops (core protection and an occupied tile) preserve the queue. A legal drop clears the reference and queued attack | Add `--rival-core bastion`, `--rival-core citadel` or `--rival-core acropolis` to the commands above | [smoke_orders.py](tools/smoke/smoke_orders.py) |
| Both clients watch one Nova take off and land three times while the pilot holds the trigger. Each checks the pilot and unit IDs, trigger and mount flags, flight transitions and absence of an extra core ship. Both see Pulsar switch from LogicAI to CommandAI and keep the same copper tile. Each records at least ten more items, over 360 ticks and a periodic Duo snapshot after release. Both servers use a 50 ms entity interval | `python3 tools/smoke/smoke_orders.py 6657 --lift`, repeat with `--simulation-version 160.5`. Add `--official` to each for the dedicated JAR | [SmokeLift.java](tools/smoke/SmokeLift.java) |
| Control a turret or a builder | `python3 tools/smoke/smoke_pilot.py 6620 --builder` | [SmokePilot.java](tools/smoke/SmokePilot.java) |
| Switch from a Duo to a chosen Shard with a Nucleus still alive, check the old ID and one new Alpha | `python3 tools/smoke/smoke_pilot.py 6627 --select` and repeat with `--simulation-version 160.5` | [SmokePilot.java](tools/smoke/SmokePilot.java), [CheckControlSelect.java](tools/inspect/CheckControlSelect.java) |
| Start with `--start-paused`, check four falls before the first step, turn a descending Flare around, check the Quasar inside the Oct as a spawn pushes the carrier north, check the separation of two overlapping Quads and the impact order in both pairs and follow a Dagger drowning in deep water through both reliable calls, then remove two core avatars by changing the environment. Check their absence for over 360 ticks and a periodic block snapshot before both new IDs appear | `python3 tools/smoke/smoke_pilot.py 6628 --environment` and repeat with `--simulation-version 160.5` | [SmokePilot.java](tools/smoke/SmokePilot.java), [CheckUnitLimits.java](tools/inspect/CheckUnitLimits.java) |
| Capture a second outpost, damage the piloted Duo via logic, lose the last friendly core, exit while piloting, rejoin without an avatar, reclaim and release the turret, then restore the core | `python3 tools/smoke/smoke_pilot.py 6622 --core-loss` and repeat with `--simulation-version 160.5` | [SmokePilot.java](tools/smoke/SmokePilot.java), [CheckRespawn.java](tools/inspect/CheckRespawn.java) |
| Release a turret and observe one new Incite at the tower for over 360 ticks and a periodic tower snapshot | `python3 tools/smoke/smoke_pilot.py 6624 --dock` and repeat with `--simulation-version 160.5` | [SmokePilot.java](tools/smoke/SmokePilot.java) |
| Change team while controlling a Duo in the editor, then disable the editor. Check both clients across the rule change, the pilot, two vaults, the conveyor and two edits to its surroundings. Rejoin to read the floor color and glyph orientation | `python3 tools/smoke/smoke_pilot.py 6626 --editor` and repeat with `--simulation-version 160.5` | [SmokePilot.java](tools/smoke/SmokePilot.java) and [CheckEditorTeams.java](tools/inspect/CheckEditorTeams.java) |
| Change maps with two pilots, enter PvP and return to survival. Check both teams, hull identities and control after each reload | `python3 tools/smoke/smoke_pilot.py 6625 --rounds` and repeat with `--simulation-version 160.5` | [SmokePilot.java](tools/smoke/SmokePilot.java) and [CheckTeamCores](tools/inspect/CheckTeamCores.java) for 1,728 joins and 1,440 reassignments with seeded tie breaks |
| Administration, live rule edits and rejoining | `python3 tools/smoke/smoke_rules.py` | [Rules test](tools/smoke/smoke_rules.py) |
| Admission, voting and operator actions | `python3 tools/smoke/smoke_votes.py 6615 --official` | [SmokeVotes.java](tools/smoke/SmokeVotes.java) |
| Join | `bash tools/smoke/smoke_join_1597.sh 6597` | [SmokeJoin1597.java](tools/smoke/SmokeJoin1597.java) |
| Sandbox rules and build/break events | `bash tools/smoke/smoke_sandbox_build_1597.sh 6598` | [SmokeSandboxBuild1597.java](tools/smoke/SmokeSandboxBuild1597.java) |
| Factory/reconstructor payload and progress | `bash tools/smoke/smoke_unit_payload_1597.sh 6599` | [SmokeUnitPayload1597.java](tools/smoke/SmokeUnitPayload1597.java) |
| Survival factory → conveyor → reconstructor → released Mace, then deselect across snapshots | `OXIDE_SMOKE_SCENARIO=survival-cycle bash tools/smoke/smoke_unit_payload_1597.sh 6600` | [SmokeUnitPayload1597.java](tools/smoke/SmokeUnitPayload1597.java) |
| Survival Mono → Poly → Mega, client unit count and plastanium withdrawal | `OXIDE_SMOKE_SCENARIO=survival-air-cycle bash tools/smoke/smoke_unit_payload_1597.sh 6601` | [SmokeUnitPayload1597.java](tools/smoke/SmokeUnitPayload1597.java) |

Use `OXIDE_SMOKE_PROFILE=debug` to shorten local builds. To reproduce the CI
groups, run `bash tools/ci_smoke.sh current`, `bash tools/ci_smoke.sh previous`
and `bash tools/ci_smoke.sh shared` separately. Each group uses a debug build.
Look for `SMOKE_OK mixed` on **both** clients. In the restore trial,
`SMOKE_OK resume` checks eight world streams on the same connection.
`SMOKE_OK json` checks that restoring a valid JSON slot sends the reason
and closes both old sockets. The clients wait for the server to disconnect
them and then rejoin to verify the saved tick, wave and full core stock.
A damaged native or JSON slot must leave both sessions intact.

[CheckUnitProduction](tools/inspect/CheckUnitProduction.java) covers all
10 factory plans and 34 upgrades. A processor samples each machine before
or after its turn with partial power, interruptions and two initial progress
values. The 176 layouts check 2,816 ticks and 880 pairs of JSON and MSAV
restores. [Unit production](src/network/economy/factories/production.rs)
uses the previous turn's upgrade decision to request power. A new payload
can move inward on arrival, then start consuming on the next update.
JSON keeps that decision. Native saves retain the efficiency bytes and
recompute eligibility when the machine updates.

[Queued payloads](src/logic/tests/processor/unit_production/offer.rs)
add 32 layouts and 13,440 steps to that JAR probe. When a conveyor
attempts a transfer, a factory or reconstructor advances first, even if
it cannot take the payload. This step reuses the last efficiency sample.
The fixtures compare stock, liquids, payload type and movement as power
changes before and after the offer in both placement orders. The sector
55 setup starts the additive reconstructor at 195.598 with a crawler.
With another crawler waiting, the Atrax finishes on tick 398 and leaves
on tick 415. With an empty conveyor it finishes on tick 406.

[Reconstructor handoffs](src/logic/tests/processor/unit_production/handoff.rs)
compare the eight upgrade buildings with a clear exit and a receiving
building. A 2.5-tick update moves the slide once. The receiver sees the
body position from the start of that update. A building transfer retains
0.875 work through the idle period and the next arrival. A world spawn
resets work. The 16 cases follow two passengers for 6,720 steps in total,
including 80 JSON reloads and 80 JAR reads of block snapshot bodies.

The 32 queued cases also check 192 factory activation samples. The delay adds
100 global ticks and 50 team ticks. A round at 149.999999 is still below
the threshold even when the interval clock has passed 700. A slow frame
can pass the threshold with only four simulated ticks. The
[assembler cases](tools/inspect/CheckAssemblyCycle.java) start a new round
after 4,800 ticks of host time. They compare 11,520 updates, including
9,344 drawing power.

[CheckLineCargo](tools/inspect/CheckLineCargo.java) follows ten occupied
machines through four conveyor types, two payload drivers and both
deconstructors. It also checks the loader and unloader with compatible
machines, the approach into a payload void, both constructors and a
payload source. The comparison covers 44,784 updates, 214 shots and 1,404
cargo records with the outer building enabled or disabled and both values
of `unitPayloadUpdate`. Disabling a constructor leaves the cargo running.
Disabling the source suspends the cargo too. A new machine retains its
zero consumption sample until its first turn, even after re-encoding.
The held
building runs before the slide. It keeps its own power status and samples
the position from the last slide. A conveyor runs its load even with unit
payload updates disabled. `smoke_pilot.py --dock` reads three graphite
from a press in a conveyor on a periodic block snapshot after 360 ticks.
The same clients see four graphite from a multi-press in a disabled large
constructor, six unspent coal in a disabled source and three graphite in
an enabled source.

[CheckHolderDeath](tools/inspect/CheckHolderDeath.java) breaks eleven
types of holder with loaded containers, batteries and oil. The input
detonates before the holder. A dismantling slot has no input to destroy.
Across 104 cases it compares 547 projectiles, 62 puddles, damage and
knockback over 2,496 ticks with four JSON interruptions per case.

[CheckLineBarrels](tools/inspect/CheckLineBarrels.java) queues a Scatter,
Lancer or Salvo on each holder. It compares 13,392 ticks, 1,080 shots,
4,068 queued states, projectile counts and the target’s shield and HP.
Of 54 trials, 36 transfer a charged turret to another holder. In 18 of
these Rust restores the cargo and callbacks from JSON before continuing
against the uninterrupted JAR trace.

[CheckPayloadTurns](tools/inspect/CheckPayloadTurns.java) exercises all six
placement orders of each source or constructor, conveyor or router and
receiver. A processor reads progress and payload count over 12,960 ticks.
[CheckCargoSensors](tools/inspect/CheckCargoSensors.java) compares 602
readings across carried, stored and dismantled cargo. An active work slot
still answers content queries after the input slot has emptied.
[CheckLogicBuildingTake](tools/inspect/CheckLogicBuildingTake.java)
compares 688 pickup attempts with the same cargo arrangements and eight
carriers. The JAR reads all 414 payloads in transit. It finds 304 loose
loads and 110 whole buildings, including 12 deconstructors that retain
the work piece, progress and fractional refunds. A smaller carrier leaves
the busy machine and its contents in place.

[CheckAirRecycling](tools/inspect/CheckAirRecycling.java) runs both
deconstructors with building and unit cargo in an Oct. Across 32 flights
it compares 17,280 ticks, 597 powered steps and 576 serialized payloads.
The carrier graph supplies the work slot. During the approach, a passenger
follows the moving carrier. Disabling `unitPayloadUpdate` freezes the work
while the carrier still distributes power. Refunds stay with the machine.
Run `cargo test --locked --lib air_power:: -- --test-threads=1` and the
`CheckAirPower` group of the JAR gate for both profiles.

[CheckIdleFlight](tools/inspect/CheckIdleFlight.java) covers 237 portable
building types across 709 flights, including disabled buildings and
interruptions of the update rule. It compares power, mandatory input
checks and both efficiency values for 17,016 steps. The JAR decodes and
rewrites each of 3,545 snapshots before comparing the resulting bodies.

[CheckAirTransport](tools/inspect/CheckAirTransport.java) runs with
CheckBelts. An Oct lifts and drops thirteen kinds of conveyors, ducts
and routers in four orientations. The 216 cases cover frozen, active
and disabled buildings, empty stacks and an onboard power source for
the surge blocks. The check compares 7,344 samples including the item
positions and the rear links of 28 loaded stacks after landing.

[CheckAirIndustry](tools/inspect/CheckAirIndustry.java) supplies each
of the 65 portable production recipes with and without onboard power
and with restricted inputs. The two implementations compare all 22 item
and 11 liquid slots, power requests and both efficiencies on 46,800
steps. The JAR reads and writes 780 payloads. The real clients in
`smoke_pilot.py --dock` see a separator start with ten units of slag
and retain four products after the next periodic block snapshot.

[CheckPilotGuns](tools/inspect/CheckPilotGuns.java) runs with CheckArea.
Three remote players pilot Evoke, Incite and Emanate. Each holds a Duo
aimed at the same Alpha. The six registration orders run in play and in
the editor. The check compares the order of 216 shots, 9,928 bullet
records and the Alpha's health across 1,536 ticks. It starts the shared
random stream after the pilots and the three BlockUnits exist.
In `smoke_pilot.py --dock`, the Incite takes a loaded Duo from a tile
created in the editor. The pilot and observer see the same initial
20 rounds, then track fire for over 360 ticks and a periodic block
snapshot. They also see two objects reach the end of a held belt
and a stack of four finish its movement. The initial client reading
includes the extra step performed by `Conveyor.read`.

[CheckAirTurrets](tools/inspect/CheckAirTurrets.java) moves an Oct with a
gun and a power source through 64 ammunition trials. It compares locks,
rotation, efficiency, reload, queued shots, projectile counts and victim
health and shields for 16,384 ticks. Both profiles produce 2,507 shots,
958 samples with a pending round and 59 trials with damage. The Rust
trace resumes 12 interrupted bursts through the JSON combat record.
Run `cargo test --locked --lib turrets::tests::flight -- --test-threads=1`
for these trials and a pickup and drop with two identical turrets.

[CheckAirSupport](tools/inspect/CheckAirSupport.java) carries 15 types of
support buildings and launch pads on a Disrupt. Its lack of an allied
healing pulse or a bullet shield isolates the equipment from the carrier.
The 46 layouts compare 22,080 steps. A damaged Duo gains health or
overdrive, a Dagger receives repairs, Parallax pulls a Flare and Segment
intercepts incoming rounds. The comparison also tracks force field
buildup, shockwave reload and the origin of each launch. A mobile Regen
Projector retains its targets until a map edit. With one projector in flight
and another on the ground, only the first one commits the pending repairs
within the same update. Pausing payload updates
and disabling the building are separate cases.

[CheckAirLoader](tools/inspect/CheckAirLoader.java) exercises six cargo
loader flights with cap changes, bans, fuel interruptions and pauses.
In 4,320 steps each JAR makes and retires 1,403 Manifolds. The test
compares both reliable packet bodies after matching unit IDs. The spawn
callback names the empty tile. The loader retains its completed clock
and can make a new drone on the next tick. The new body leaves the group
on its own turn because the tile cannot hold the tether.

[CheckAirProduction](tools/inspect/CheckAirProduction.java) compares 30
plans and upgrades from the 12 factories and reconstructors that fit in
an Oct with a power source. It checks 9,600 ticks, 960 payload records,
3,558 samples with a live product and 1,162 pairs of spawn packets.
The factory has the empty tile while in flight. The JAR can send several
pairs for one flying product. The unit group has a single body with the
same identity. For a grounded product, the body blocks a repeat spawn
even if the carrier moved since the preceding sample.

Run `cargo test --locked --lib airborne_factory -- --test-threads=1` to
resume a moving product from both MSAV and JSON. The optional JSON
`carried.released` field also tracks a product which is already in the
unit group. Placing its factory leaves that body in the group. Older
records and native payloads lack a shared object reference. The JAR
decodes 397 records that displayed an already active product as separate
passengers. The restart test covers both formats before and after release.
It checks that the native passenger waits while the cap is full and that
JSON keeps the existing identity across a cap increase and a removal.

[CheckFactoryResume](tools/inspect/CheckFactoryResume.java) loads a Dagger
or Flare factory in an Oct before or after release. The carrier either
keeps the factory or places it on tick four. Rust also restarts from JSON
on tick five. All eight runs raise the cap on tick eight. Across 128 ticks,
104 samples have a passenger and 68 share the active unit. An MSAV saved
after release yields 28 samples with two active units once the cap allows
the separate passenger to leave. Six further cases remove the building,
feed a belt or transfer the unit to a carrier. Only a carrier drop assigns
a new ID. Reproduce with
`cargo test --locked --lib placing_a_carried_factory -- --test-threads=1`.

[CheckContainerRoute](tools/inspect/CheckContainerRoute.java) follows eight
containers through both sizes of payload driver, a loader and an unloader.
Each line starts with 282 graphite in the container. The loader contributes
18. After 540 ticks, intermittent power still prevents the large drivers
from firing. With steady power all eight routes deliver 300 and release the
empty containers. In the differential trace the processor reads and drains
each batch in one turn. In the mixed-client smoke the unloader outputs to
a vault. Both clients check the full stock and a successful typed sensor
query during dismantling after more than 360 ticks and a periodic sync.

[CheckStationTurns](tools/inspect/CheckStationTurns.java) places a world
processor before, after or between three repair stations and a shockwave
tower. It tracks a moving patient, power cuts, coolant use and recharge
with an expiring slowdown over 3,840 updates. The building turn starts
after the modifier clock advances.

[CheckTowerTurns](tools/inspect/CheckTowerTurns.java) interleaves a build
tower, a target dummy and a processor in all six orders. Across 7,680
ticks it compares selected plans, nitrogen, power demand, construction
sites and 96 dummy spawns. The shared blueprint queue advances even when
the embedded builder is out of power. It can accept a new blueprint only
when powered. [CheckDummies](tools/inspect/CheckDummies.java) compares
movement before the pedestal pulls its unit back and state after the pull
over 8,640 updates, including 480 hits. In survival both clients inspect
a processor's record of the selected goal, active construction and the
completed large copper wall after a periodic block snapshot.

[CheckCargoTurns](tools/inspect/CheckCargoTurns.java) tracks Manifold
production, loss of the tethered unit, nitrogen consumption and unloading
over 6,480 updates. The loader reports efficiency while its construction
timer remains private. The progress sensor returns null. Twelve layouts
deliver 2,400 graphite into storage. Both real clients inspect a separate
processor's record of five active stations in survival. It includes the
Manifold loader, all three repair blocks and the shockwave tower.

[CheckCargoOrder](tools/inspect/CheckCargoOrder.java) sends three Manifolds
to the same unloading pad in all six unit insertion orders. Across two teams
and four capacity limits, it checks the remaining stacks and the bytes of
144 pickups and 88 deliveries. A total of 2,388 items arrive. The first
unit to update takes the available space, even when it has the highest ID.

[CheckAssemblyTurns](tools/inspect/CheckAssemblyTurns.java) compares all
six assembly plans. Each receives a final wall, directly or through a
module. Six placement orders per plan cover consumption, processor reads,
progress and the next random value across 5,184 updates. In the mixed-client
game the final carbide wall brings a ship assembler to 26 pieces. Both
clients wait for power and a drone working on the Disrupt plan.

The production smoke also accepts `OXIDE_SMOKE_MAP_FILE=/absolute/path/to/map.msav`.
It places its finite-input production fixture in a separate trial save under
`target/`, preserving the supplied map and existing player saves. The air cycle
uses graphite for the additive reconstructor and metaglass for the multiplicative
reconstructor. Both survival cycles fill a plastanium line from a multiblock drill,
inspect its end, withdraw three of its ten items, and require seven to remain
across snapshots. The released unit must appear once in the official client's
team count. `CheckSupportSnapshots.java`, run by `tools/compat_jar_probes.py`,
also reads complete support-unit/belt snapshots with the target JAR and invokes
the belt's actual draw method across 800 client ticks to detect invisible stacks.
On a map with wave spawns, set `OXIDE_SMOKE_WAVES=1` to start a wave during
production and require both enemy entities and a positive enemy counter on the client.

These scripts compile the client, build Oxide, create a trial save under
`target/`, start the server, assert outcomes, and clean up their server PID.
The `survival-cycle` scenario starts with no units and finite factory inputs,
uses solar power, observes more than 360 reconstructor progress ticks, requires
an upgraded Mace in entity snapshots, and keeps a factory deselected for more
than one 6-second snapshot interval. Its marker is `SMOKE_OK survival-production`.
To sample the short arrival window, the client also advances a separate
official reconstructor for 18 updates, writing and reading every sync body.
With a Dagger 12 world units to the left, the first update moves the payload
with zero efficiency, the second draws power and the eighteenth starts work.
Only the first incoming snapshot can have zero efficiency in the live test,
while the payload is still moving inward and progress is zero.
The join test calls `NetworkIO.loadWorld`, checks that the entire decompressed
stream was consumed and reconnects. To check a particular map, run

```bash
OXIDE_SMOKE_MAP_FILE=/absolute/path/to/map.msav OXIDE_SMOKE_MODE=survival \
  bash tools/smoke/smoke_join_1597.sh 6597
```

Use `OXIDE_SMOKE_MODE=sandbox` for the second mode. With a custom map this
checks the full world load and reconnection. The build and combat scenario
requires the default fixture's coordinates. The dedicated payload test reads the
streamed Rules separately.

Use an available port for TCP and UDP. Historical `*_158` filenames sometimes
supply fixtures or reusable clients; choose the JAR/build explicitly, since
those names are not a second runtime compatibility target.

The sandbox and payload scripts return exit zero with `skip` if their JAR is
missing. Report that as **not run**, not passed. Success requires the server's
`finished loading the world` assertion and, for gameplay scripts, the client
marker `SMOKE_OK sandbox-build` or `SMOKE_OK unit-payload`.

### Extend a scenario

Start from the closest committed harness instead of maintaining a second Java
bootstrap in this document. In `SmokeUnitPayload1597`, `main`,
`allocateWithoutConstructor`, `clientNet`, `readSnapshot`, and
`readStreamedRules` show the relevant setup and decoding. Locate them with:

```bash
rg -n 'main\(|allocateWithoutConstructor|clientNet|readSnapshot|readStreamedRules' \
  tools/smoke/SmokeUnitPayload1597.java
```

Preserve these non-obvious boundaries when adapting it:

- `handled()` decodes deferred packet fields; `handleClient()` applies an event
  to the client world. Use event application when observing that world, or
  explicitly inspect decoded fields as the committed probes do. Do not swallow
  an exception for the event being tested and then claim success.
- Pre-place observed buildings for scenarios that do not load the whole world;
  `readSync` cannot update a local building that does not exist.
- For the partial sandbox/payload probes, accumulate `StreamBegin`/`StreamChunk`
  to the declared total, then send `ConnectConfirmCallPacket`. Use their
  `readStreamedRules` helper; they do not bootstrap a full `NetworkIO.readWorld`.
- Send official `mindustry.gen.*` packet classes without subclassing. Unit
  commands use `posTarget` and `finalBatch`; build plans use `ClientSnapshot`.
- Assert the observation with a bounded timeout and preserve useful logs. An
  exit-zero run that only prints values does not prove the scenario.

`RequestBlockSnapshotCallPacket` can probe a tile immediately to distinguish
wrong state from delayed delivery. Pack its position as `(tileX << 16) | tileY`
and inspect the reply with the target building's `readSync`. For timing bugs,
also observe the normal snapshot cadence and log time since connection.

Manual trials need a distinct save per map under `target/`; a save with
`game_over=true` is not a clean trial. A map-name mismatch can prevent startup.
Keep the PID of the server you launch and stop that PID during cleanup. Place
blocks on buildable tiles: a non-replaceable wall/floor rejection is not evidence
of a placement bug.

## Streamed rules

[CheckLiveRules](tools/inspect/CheckLiveRules.java) runs during each JAR gate.
[Its Rust fixture](src/network/wire/bootstrap/rule_tests.rs) takes both manifests
as input. It tests each field in a map, a live ArcNet `SetRules` frame and a
reloaded checkpoint. It also checks the effective mode and the sector count of
each vanilla planet. Another 30 map loads compare the saved editor flag with
the effective rules of each preset. They include explicit true, false and
omitted values in JSON and Arc syntax. Run `python3 tools/smoke/smoke_rules.py` for real client
joins, hot edits, discovery, reconnects, a saved world and a fresh match with
the same administration data.

[CheckTeamEdits](tools/inspect/CheckTeamEdits.java) compares all 24 fields
of each of 256 teams in the five presets. It checks 130 assignments,
including explicit and absent team zero, changes to team 255 and complete
clears. With all 256 teams configured, the survival fixture's rules
occupy 15,166 bytes before compression. Emitting all default fields took
150,064 bytes and exceeded the 65,535-byte world stream limit.
The 2,426,880 comparisons cover map defaults, the live packet, a reload
and a fresh match with the saved override. `rules add teams`
replaces the table. The shorthand `rules teams` and older administration
files still patch the supplied fields. New full assignments add a
`replace_team_rules` flag to the existing admin file. Later shorthand edits
preserve earlier fields, including across a process restart. Both real clients
follow 70 states in [smoke_rules.py](tools/smoke/smoke_rules.py) before
rejoining, resuming the checkpoint and starting a fresh match. Live
mode changes use Glacier from the local JAR. The clients check for two
core teams in PvP and attack so the round can continue through the next
edit. The ArcNet reader measures two peaks in separate steps. On Glacier
a 19,000-character tag produced a 20,910-byte packet. The full table and
3,000 supplementary characters produced a decoded payload of 28,322 bytes. The test checks
the two size ranges so changes to the compressor can alter the exact peaks.

[CheckLogicRules](tools/inspect/CheckLogicRules.java) exercises all
31 `setrule` options in 317 privileged programs. It compares the live
rules, wave and countdown, the save projection and the presence of
`SetRules` traffic. A processor changes the peer's own rules without a
full rules broadcast. A map area change can emit `SetMapArea`.

Another 517 programs pass block and unit names through a variable and
through the stable `lookup` table before banning and unbanning them.
Of the 517 names, 509 resolve directly. Five legacy blocks and three
internal units have no global. The test also covers 318 valid lookup
results. Text containing a name does not hold a content object.
The standalone Oxide compiler still accepts historical name aliases.
The [mixed survival test](tools/smoke/smoke_mixed_clients.py) saves live
processor edits and compares both clients' rules after a paused restart.

### The 25 additional rule fields

The 93 original operator fields and these 25 share one path through
[`WaveRules`](src/network/units/rules.rs), [metadata validation](src/network/units/rules/metadata.rs)
and [live edits](src/network/runtime.rs). This table names the consumer
of each additional field. The server preserves the presentation settings
so joining clients and reconnecting clients see the same values.

| Fields | Server and client behaviour |
|---|---|
| `pvpAutoPause` | The server counts confirmed teams before advancing the PvP clock. |
| `allowLogicData` | Changes assembly of the privileged processor instruction described below. |
| `planet`, `sector` | Select the rules context and sector-dependent simulation. Managed campaign travel owns both while active. |
| `mission` | A world processor can update the saved text that the HUD displays. |
| `modeName` | Discovery advertises the override. It leaves the effective game mode intact. |
| `researched` | Unlock hints for joining clients. Campaign progress supplies these names and controls spending separately. |
| `tags` | String metadata preserved independently of the map file's tags. |
| `schematicsAllowed` | The client’s schematics dialog checks this flag. Ordinary build plans still undergo server validation. |
| `hideSpawns`, `showOtherTeamPings` | Client minimap and ping drawing. Spawn selection and server ping handling continue. |
| `dynamicColor`, `staticColor`, `cloudColor` | Client fog, minimap and launch rendering. The server still computes visibility. |
| `alwaysPlayMusic`, `disableMusic`, `ambientMusic`, `darkMusic` | Client soundtrack selection. |
| `backgroundOffsetX`, `backgroundOffsetY`, `backgroundScl`, `backgroundSpeed`, `backgroundTexture`, `customBackgroundCallback`, `planetBackground` | Renderer parameters and the name of a client callback. The server executes no callback. |

Removing an override deletes it from the administration file. As in
`ServerControl.rules`, the running match retains the value until the next
play. A rejected edit leaves both the live rules and persisted overrides intact.

### Processor instructions without a server-side effect

`CheckLiveRules` also executes [processor messages](src/logic/tests/messages.rs)
with and without privileges. In headless play, mission text is authoritative.
HUD notifications consume the buffer. The hidden `clientdata` instruction has
no vanilla server channel handler, but `allowLogicData` changes the compiled
instruction count for world processors. [ExportLogicIcons](tools/inspect/ExportLogicIcons.java)
prints the headless name-to-code-point table for mission strings.

For `cutscene` and `playmusic`, the official executor returns immediately
in headless mode. `effect` reaches the headless check in `Effect.shouldCreate`.
`playsound` reaches Arc's uninitialized audio check. These operations still
take instruction slots and allocate operands in source order.
[CheckProcessors](tools/inspect/CheckProcessors.java) compares the resulting
variable indices, including reads and synchronization after these operations.
A compiler diagnostic for an unknown or malformed statement is a separate
case. [CheckLogicSource](tools/inspect/CheckLogicSource.java) compares
source rejection and execution for the programs in the fixture.

- [world_stream.rs](src/engine/world_stream.rs): `inspect_metadata` reads the
  compressed stream; `replace_rules` patches its Rules document.
- [rules.rs](src/network/units/rules.rs): `arc_json_to_strict` allows parsing Arc
  JSON with `serde_json`; `patch_rules_json` preserves unrelated content when
  applying overrides.
- [SmokeUnitPayload1597.java](tools/smoke/SmokeUnitPayload1597.java):
  `readStreamedRules` inflates the stream, checks the current-target data-patch prefix,
  skips its 8-byte header, and reads the Rules with Java `readUTF` (modified
  UTF-8, not a plain UTF-8 string).

### Rounds and sector capture

[CheckCoreCapture](tools/inspect/CheckCoreCapture.java) compares all six
core blocks in 96 layouts. The [fixture](src/network/combat/cores/tests.rs)
records 774 states, 168 destructions and 138 delayed placements. It checks
typed hits, friendly and environmental damage, shots, logic, immediate
counterattacks, shared inventory and recapture. The last enemy core in
a Serpulo sector supplies a missing spawn. Erekir keeps the original
markers. The JAR reads the provisional owner's MSAV. Two JSON restarts
exercise attacker attribution and delivery of the queued packet once.
The core-loss client test also follows an independent outpost from Malis
to Crux by applying both calls and reloading the world.

[CheckCoreStock](tools/inspect/CheckCoreStock.java) reads three more
MSAV files with a Shard, a linked vault and a Nucleus. Teams 0, 2 and
255 have separate stock from Sharded. The test checks both stores
before and after `Logic.play`, on JSON restart and after `fillItems`.
It compares 24 item modules (528 balances) and 36 building sync bodies.
The legacy inventory fallback remains available for worlds without
registered cores.

[CheckObjectiveTurns](tools/inspect/CheckObjectiveTurns.java) runs 288 live
updates on two teams and all six core types. Team supplies and prebuild ships
can complete an objective in the same tick. A completion script that changes
`canGameOver` affects the next tick's check. The 96 scenarios compare the
order of 360 spawn, completion and game-over calls, inventory and counts.
[CheckHostileClock](tools/inspect/CheckHostileClock.java) then compares
384 generated `StateSnapshot` payloads to `NetServer.writeStateSnapshot`
for enemy count, wave, timer, pause, outcome and core inventory. The wave
timer and the packet use the count from the start of the turn. The test
includes 24 mid-turn count changes and 64 paused updates.
[CheckCoreClock](tools/inspect/CheckCoreClock.java) compares the 20,894
inventory bytes in 362 state packets. Teams present at the start of the
step contribute their live cores after scripts run. A new team can wait
through a pause before its inventory appears. The layouts include the
neutral team, teams with only a building or a unit, upgrades, core loss,
and packets with 255 and 256 teams. The latter carries every module but
the one-byte team count wraps to zero on both official builds.
Another 48 layouts begin without a core. Across 336 packets they send
100 inventory modules. A loadout alone contributes none. The test adds
a core during a pause, resumes the world, then removes the core. A legacy
save with a live core at the origin can still supply the inventory.

[CheckRoundState](tools/inspect/CheckRoundState.java) compares the active
[rules and roster](src/network/units/team_tests/rounds.rs) in 328 paused
state checks against `Logic.update`. This covers 140 game overs, 48 captures,
16 changes to attack mode, 1,312 unit limits and the corresponding ArcNet
packets. The dedicated server uses `UpdateGameOver` for the rotation wait.

Run `python3 tools/smoke/smoke_round_end.py 6645 --official` with the
four pinned JARs in `.cache/mindustry/`. This starts each Java server and
then Oxide in the corresponding profile. A confirmed desktop client sees
the full PvP notice, the winner and one reload from Glacier to Veins.
The same client first requests `/sync`. At seven stages it checks a ping
and compares the reliable and datagram status replies. Snapshot IDs
advance from 41 to 52 during the refresh and to 74 in the next game,
despite late samples 51 and 73. The early input and probes travel over
UDP between the last world chunk and the TCP confirmation. Other probes
use TCP. The connection retains its last ID
across each world stream. Status flags stay at 14 during `/sync`, drop
to 10 while the new world waits for confirmation, then return to 14.
A pending ArcNet peer joins before the second game ends. With an empty
queue and `shuffle none`, both connections receive kick reason 4 followed
by EOF. The console reports a closed server. The shared CI group runs the
Oxide half with both desktop clients. The [Rust test](src/network/listener/tests/registration.rs)
also triggers a natural loss and then forces another end during the countdown.

[CheckOccupation](tools/inspect/CheckOccupation.java) follows 192 units for
2,304 turns across both planets. In a captured sector, a non-default team
loses its units on their own turns when it has no players. A player waiting
for a ship still protects its team. The test checks disconnect, PvP,
a final core lost during play, 68 death calls, the following destruction calls and 272 falling positions.
[CheckDefeat](tools/inspect/CheckDefeat.java) follows the conversion of enemy
buildings and the delayed removal of units for 18 layouts, including six
captures, plus 64 loaded payload conveyors. The defeat check captures
the bytes and order of the spawn and destruction calls. Of 28 passengers
that leave their conveyors, 16 fall and 12 die on the ground. The other
36 fail the clearance or cap check and leave no body or kill credit.
[CheckCaptureTerrain](tools/inspect/CheckCaptureTerrain.java) compares
1,620,000 tiles across 162 losses on Serpulo, Erekir and standalone maps.
It checks 16,404 floor changes and 231,498 copper overlays. Eight edits
follow the official floor index through placement and repainting, then
compare the live result and a JSON continuation with local loss or capture
of the whole sector. The gate reads planet data
before initializing presets. [InspectCampaign](tools/inspect/InspectCampaign.java)
exports the 95 active [sector assignments](src/game/sectors.tsv).

[CheckSectorResume](tools/inspect/CheckSectorResume.java) uses the official
sector context, world-load event and save-load event on all 95 presets and
two numbered sectors. Each of four variants returns to the same slot twice.
The 776 visits include 97 hostile cores. They compare the complete rules
and wave number after restoring the sector data. Serpulo supplies a missing
win wave in survival. Erekir reapplies the enemy build speed multiplier
on each MSAV visit. A JSON restart continues the current visit without
running those callbacks again. The archive retains the wave spacing and
remaining timer while off-world invasions can change the win condition.

[CheckGameCounters](tools/inspect/CheckGameCounters.java) checks 426
events with three default teams and eight JSON reloads in Rust. The JAR
runs the actual Logic listeners for a standalone world, Ground Zero,
Onset and Frozen Forest. It compares the current map and both planets
after each event, including build ownership, destroyed construction sites,
unit production, waves and captures. Use
`cargo test --locked --lib map_objectives_and_campaign_statistics -- --test-threads=1`.
The planet totals cover gameplay events. Client time in save dialogs
is outside the headless clock.

[CheckCampaign](tools/inspect/CheckCampaign.java) compares both normal-difficulty
planet rule sets on each preset in attack mode, wave mode and from the
original map metadata. All 95 built-in files, including 46 numeric names
under `serpulo/hidden/`, are read directly from the installed archive by
[CampaignArchive](src/engine/campaign_maps.rs). The inspector compares
the map CRC, each complete rules object through the JAR's JSON reader and
570 effective unit caps. These cases include signed offsets, empty team
records, null weather entries and Arc's wrapped sets of building bans. The inspector forces lazy team defaults on both
sides and checks [all 375 tree nodes](src/game/technologies.tsv), then reads
their `Researched` packets and applies them to the receiving game state.
The [planet settings fixture](src/network/simulation/campaign/settings.rs)
also sends 640 SetRules packets across five difficulties, both planets,
attack and survival, fog, hidden spawns, random wave AI, RTS AI and pause
control. [CheckDeployment](tools/inspect/CheckDeployment.java) compares
32 waves and 3,076 bodies. Three attack maps go through the native
save loader in both servers. The saved round resumes at tick 240.25.
The fresh process starts its interval timers at zero. The JAR checks
both clocks and repeats the controller scan comparisons after loading,
including a blocked route, an explicit core rally and a map with
`wavesSpawnAtCores` disabled. The [restart test](src/network/units/deployment_tests/hosting.rs)
checks that a JSON checkpoint can replace or clear the rally.
[CheckSpawnPush](tools/inspect/CheckSpawnPush.java) compares 3,900 updates
between waves with the countdown stopped. Its 780 cases vary hit size,
distance, overlapping markers and wave eligibility in attack mode. The
two builds move autonomous units on 651 updates and remote pilots on 170.
For remote pilots the impulse changes the position and velocity together.

All five difficulties include regular enemies
and bosses, whose fractional spawn counts round differently. A live
difficulty change preserves the current timer and scales subsequent waves.

[CheckResearchView](tools/inspect/CheckResearchView.java) uses the test JDK 17
serialization constructor to skip graphical initialization. It calls the
official resource cache, spend, unlock, save and objective methods. Eight
payments include two partial purchases, 326 items and six completions.
The inspector selects the donor order from the official cache keys before
checking each balance. Two buildings exercise production discoveries and
objectives over 1,920 ticks with 16 complete block snapshots. The
[construction probe](tools/inspect/CheckPartialBuild.java) compares 1,205
per-tick refund samples across five sets of campaign unlocks, including a
material discovered while reversing a build. Regenerate the node table with `InspectCampaign research`.

[CheckResearchFunding](tools/inspect/CheckResearchFunding.java) exercises
248 payments on both planets with up to 272 sectors. The cases straddle
the three table growth thresholds and mix frozen, lost, overfull and empty
bases. The [Rust replay](src/state/campaign/research/funding/tests.rs) uses
only the sector hashes from that JVM to compute the traversal. It checks
18,008 keys, the total paid and all 21,176 balances per JAR. In a standalone
game the hash input is the stable sector index. The restart test covers
a collision at the last slot that changes which base pays a single item.
Run `cargo test --locked --lib campaign::research::funding -- --test-threads=1`.

[CheckResearchTree](tools/inspect/CheckResearchTree.java) starts with Ground
Zero, continues on Onset and checks all 375 nodes after each action. The
inputs are 46 visits, their captures, item and liquid discoveries and
1,027 payments (5,238,101 items). Each JAR applies its own automatic
unlocks and the dialog's spend operation. The [Rust replay](src/state/campaign/research/progression.rs)
reloads the ledger after every capture and the first partial payment of
each project. The comparison checks all 282 paid projects, including
the remaining credit per resource. The 433,875 node checks cover locks,
parents, objectives and sector shields. The fixture supplies the capture
and production events directly. It tests progression independently of
the battle and transport simulations.
Run `cargo test --locked --lib campaign_research_progresses -- --test-threads=1`.

[CheckResourceEvents](tools/inspect/CheckResourceEvents.java) checks all 22 items
and 11 liquids on both planets, with an enemy producer and in a standalone
game. It compares production totals, both types of research objective, the
60 reliable unlocks and 99 world writes after repeated production. The
liquid cases start at the dump threshold and move one float above it.
Gallium, fissile matter and dormant cyst can complete an objective but have
no technology node to include in the joining player's research list.

[CheckSectorDamage](tools/inspect/CheckSectorDamage.java) compares the 447
static flags, 32 routed attacks on 2,920 buildings, 1,889 ordered plans
and the exact health of 657 damaged survivors. The [loss test](src/network/wire/bootstrap/campaign/tests.rs)
removes the core, then relaunches immediately or after an intermediate map.
On each version 39 of the 41 walls survive as ruins with 41 plans. The same
terrain under Erekir rules restarts without any of these walls or plans.

[CheckRecovery](tools/inspect/CheckRecovery.java) invokes the official
`Control.playSector` callback on the lost world and fresh terrain.
It compares all 311,072 cells across Ground Zero and Maze with and without
enemy spawns. Checks include 1,110 ordered plans, 312 power links, TypeIO
configurations, health and enabled flags. Removing a site fills its slot from
the end of the list, which affects the next plan assigned to a builder.
Of 316 construction and deconstruction sites at 37.5% progress, 158 survive
as neutral structures. Their native progress bytes must match and builders
must leave them alone. Three [relaunches](src/network/wire/bootstrap/campaign/tests/recovery.rs)
check the initial landing point, the other cores and all 22 resource counts
in the hosted world, a recovered archive and a resized map.

[CheckSectorStock](tools/inspect/CheckSectorStock.java) places a linked
container on each of the six cores and deposits stacks above capacity.
It compares 6,336 balances through `SectorInfo.prepare`, 24 settings
reloads, material deliveries, research, launch charges, a universe turn
and `SectorInfo.write`. Run
`cargo test --locked --lib overstock:: -- --test-threads=1` for the
[fixture and live inventory tests](src/network/economy/tests/campaign/overstock.rs).
The two launch charges are separate. A payment can consume only part of
the excess and still bring the remaining stock down to capacity.

[CheckAccelerator](tools/inspect/CheckAccelerator.java) follows the
[interplanetary accelerator](src/network/buildings/accelerator.rs)
for 7,680 ticks with missing materials, partial power, slowdown,
temporary shutdowns and team cheats. It compares 168,960 item limits
and 112 saves, including the older revision without a progress float.
A finished core adds room for a Nucleus inventory. The building record
contains its progress while the mlog sensor returns null. Both clients
request a block snapshot after 360 ticks and also check the readings
from the processor in a periodic vault snapshot. The comparison covers
core construction and storage. It does not exercise the launch menu.
Run `cargo test --locked --lib accelerator:: -- --test-threads=1`.

[CheckPadTurns](tools/inspect/CheckPadTurns.java) compares a processor
and two pads before and after loading cargo in 16 layouts. It checks
the landing stock, water, launch charge, processor readings and next
random value after each of 5,120 updates. They include 64 departures
and 2,944 cooling rolls during descents. The first landing pad to run
processes the previous update's queue, including priority changes.
Run `cargo test --locked --lib landing_and_launch_turns -- --test-threads=1`.

[CheckShipping](tools/inspect/CheckShipping.java) drives real launch payloads,
landing pads, SectorInfo and Universe.runTurn. Replay
`cargo test --locked --lib sector_shipments_redirect -- --test-threads=1`
or run either JAR gate for the comparison. The [fixture](src/network/economy/tests/shipping.rs)
covers 27,960 ticks, 36,582 sync bodies and 280 BlockSnapshot checks.
It redirects a flight, changes a waiting pad's configuration, includes both
modes of Serpulo freight and reloads JSON during flight and at a turn boundary.
Twelve turns cover production, shortages, storage ceilings, frozen bases and
the other planet. The [sector balances](src/state/campaign/shipping.rs) and
[pad queue](src/network/buildings/landing/shipping.rs) have separate owners.
The [depletion trials](src/network/economy/tests/shipping/rates.rs) add
36 routes through two turns each. Suppliers run out before or after the
destination refreshes its import rates. Each JAR checks 15,822 pad updates,
including 14 arrivals. Two arrive after switching from legacy to modern
pads when a previously read table still shows supply. A cold start drops
the table. The named slot keeps it until the next refresh.

[CheckLandingQueue](tools/inspect/CheckLandingQueue.java) compares a pad
removed or changed between reservation and landing. Run
`cargo test --locked --lib pending_arrivals_distinguish -- --test-threads=1`.
The [replay](src/network/economy/tests/shipping/pending.rs) covers 80
scenarios of 401 ticks each. Each JAR checks 90 notices, 89,040 sync bodies
and 666 BlockSnapshot payloads. Four notices go to a site without a pad.
Ten go to a different pad, including replacements with a different centre.
The former competitors swap priorities even when one has left the map.

[CheckPadFlight](tools/inspect/CheckPadFlight.java) has an Oct lift a pad
before and after a reservation, during descent and after touchdown.
Run `cargo test --locked --lib oct_moves_a_landing_pad -- --test-threads=1`.
The [48 flights](src/network/economy/tests/shipping/air.rs) include a second
pad, pickups at six ages, campaign and sandbox play, and a change to
`unitPayloadUpdate` while airborne. The JAR consumes 16,044 complete payload
records and 46,824 ground bodies, with 339 BlockSnapshot checks. Of the 42
touchdowns on the moving pad, 16 happen in flight. Of 1,954 notices, 1,892
target the empty tile and deliver nothing. Checkpoints during flight
restore the carried building and the sector queue separately.

[CheckFreightRestore](tools/inspect/CheckFreightRestore.java) calls
`Sector.saveInfo` and `Sector.loadInfo` with the stock JSON serializers.
It compares 108,000 float values across 5,400 ticks, eight sector changes,
two cold starts and a full 60-sample rollover. Run
`cargo test --locked --lib startup_reseeds -- --test-threads=1` for the
host checkpoint and named-slot paths.

[CheckLaunchPayload](tools/inspect/CheckLaunchPayload.java) compares 2,304
ticks, 12 class 15 records in MSAV and NetworkIO, and six native reloads.
It checks expiry, both destinations, launch team, export rate and the shared
random stream. Legacy pads credit a departing world on reset. Reloading
that saved payload can credit the destination again, whereas a cold read
alone credits once. Run `cargo test --locked --lib saved_pad_credits -- --test-threads=1`
for the live Ground Zero and Frozen Forest transition. The [host checkpoint
test](src/network/economy/tests/shipping/flight.rs) also restores numeric
per-item histories and rejects an unknown cargo item.
[CheckDaylight](tools/inspect/CheckDaylight.java) compares 3,276 clock and
light samples across all 364 playable cells. A further 5,760 ticks drive
both panel sizes, with 1,920 StateSnapshot payloads and 12 block snapshots.
The [test](src/network/economy/tests/daylight.rs) restores fractional time
from JSON. Regenerate [orbital data](src/game/sunlight.tsv) with
`InspectCampaign sunlight`. Only Serpulo changes ambient light automatically,
and Ground Zero opts out.

The same freight fixture runs 420 more universe turns over nine sectors.
[Invasions](src/network/simulation/campaign/invasions.rs) use the sector grid,
a 20-minute grace period and the shared RNG. All four JARs report 23
attacks, including five live rule changes. Run
`cargo test --locked --lib invaded_archive -- --test-threads=1` to check the
archived map, its new victory threshold and a second capture on both profiles.

Run `cargo test --locked --lib -- campaign:: --test-threads=1` for both
profiles' [sector transitions and archive failures](src/network/wire/bootstrap/campaign/tests.rs)
and [progress validation](src/state/campaign/tests.rs). The
[operator entry point](src/network/wire/bootstrap/campaign.rs) uses the ordinary
map transition. The [campaign state](src/state/campaign.rs) owns off-map
balances while the active team's item module owns live inventory.

[CheckSchematic](tools/inspect/CheckSchematic.java) exercises MSCH v0 for
447 registered names and 19 legacy or fallback spellings. It checks the
5,460 surviving tiles against the official reader, including 100 typed
configurations and their relative bridge or driver coordinates.
[CheckLaunch](tools/inspect/CheckLaunch.java) reads an MSCH v1 design using
the game's own reader, writes and reloads its Arc content map, then uses
the same placement and stock operations as the four built-in core designs.
The [launch tests](src/network/wire/bootstrap/campaign/loadout/tests.rs)
compare 447 placement priorities, 894 block and planet combinations,
16 shield states and five launches. They check 39,405 construction items,
1,418 cargo items, each remaining balance, rotation and sorter content.
Two more 13 × 13 loadouts move the same design to different core origins.
The JAR checks remapped payload filters for blocks and units, relative
bridges, both ends of power links and 960 processor writes to a memory
cell. The cell consumes a complete sync entry at tick 360 of each run.
A failed checkpoint leaves both sectors intact on both profiles. Retry
charges once. [CheckRoutes](tools/inspect/CheckRoutes.java) asks the
planet generators to choose a source and counts hostile neighbours for eight
situations at each of the 364 grid positions. Checks include equal distances,
inadequate core sizes, one missing silicon, frozen bases and archived donors.
Regenerate the [grid](src/game/sector_grid.tsv) with `InspectCampaign grid`.
Run the campaign tests above or the four-JAR comparison.

### Campaign weather

The terrain shard compares the weather derived from each of the 95 filtered
preset maps with the official planet generator. [CheckFilters](tools/inspect/CheckFilters.java)
checks the 96 resulting events, including frequencies, durations and
seeded cooldowns. Play resets the schedule with a shuffled copy. The
[weather replay](tools/inspect/CheckWeather.java) then compares the world
ticks, effect refreshes, packets and native reloads. A status can expire
long before the weather event ends. Each of the 21,840 steps also
compares both words of the shared Arc generator before unit updates.
Weather scheduling, wind and construction of a new weather entity can
shift the next AI scan. Loading a JSON checkpoint from before the
`shared_random` field retains its private weather stream.

[CheckWeatherTurns](tools/inspect/CheckWeatherTurns.java) runs all six
weather types over Dagger, Atrax and Flare. It compares movement, status
durations, multipliers, event expiry and the solar panel's simultaneous
production on 2,304 ticks. Light uses the opacity before the weather
entity updates. Wind and status effects apply before the unit moves.
Run `cargo test --locked --lib weather_impulses -- --test-threads=1`.

[CheckSurfaceTurns](tools/inspect/CheckSurfaceTurns.java) combines
rain, puddles and fire in ten creation orders. Dagger, Atrax, Flare and
Elude move into or out of the affected area, or remain inside it. The
test compares health, shield, wet and burning durations, speed multiplier,
liquid amount, fire time and live group order over 5,760 updates. A
puddle expiring on the first tick changes which actor goes next.
Run `cargo test --locked --lib contact_with_fires -- --test-threads=1`
and `cargo test --locked --lib world_turn_removal -- --test-threads=1`.
[CheckFires](tools/inspect/CheckFires.java), [CheckSpills](tools/inspect/CheckSpills.java)
and [CheckPuddles](tools/inspect/CheckPuddles.java) check the bodies,
lifetime, spread, liquid interactions and evaporation independently.
Fire propagation uses the live group cursor even when a fire expires and
another takes its slot. The eight layouts yield 7,613 complete fire records.
Both clients in `smoke_pilot.py --dock` decode rain and fire and observe
a Dagger losing shield and burning on the same tile after 360 ticks and
at least one automatic block snapshot. The same run starts an Oct with
a paused deconstructor, a wall, a stocked ground factory, a Mender
and a Lancer in its hold.
Both clients must observe the six copper and the same single Dagger
after the operator enables `unitPayloadUpdate`. They also confirm that the
factory still displays a Dagger after consuming the inputs. Each client
applies the wall's `BuildHealthUpdate` with 35 damage per Lancer shot,
checks the gun state and reads the healed Duo in a periodic block snapshot.
The probe
combines entity fragments at the 800-byte boundary and requires at least
one split update, so a unit on a different packet from its owner counts.

### Numbered sectors

The geography shard uses [CheckGeography](tools/inspect/CheckGeography.java)
to compare the 194 regions without a preset on Serpulo. It checks the
projection, biome, edge darkness and local noise on 32,786 points. Six
regions also compare the initial map, four smoothing iterations and the
distorted map tile by tile, followed by the full darkness field. Regenerate
the [numerical tables](src/engine/serpulo/) with
`InspectGeography sectors`, `biomes`, `floors` and `borders` against each
pinned JAR. The simplex implementation is shared with logic and map filters.

The landscape shard runs [CheckLandscape](tools/inspect/CheckLandscape.java)
on sectors 1, 12, 32, 93, 152, 153 and 218. The eight checkpoints cover
land passages, two naval layouts, distortion, rivers and mineral patches,
the border, the median filter, inaccessible caves, panels and vegetation.
Each checks both RNG words and every floor, block and overlay, totalling
9,731,200 cells. Numbered sector edges also apply to construction when
`borderDarkness` is off.

Both profiles assign every Serpulo attack base to a preset. The 194
remaining sectors are survival maps. [CheckSectorWaves](tools/inspect/CheckSectorWaves.java)
also exercises the other five combinations of naval, air-only and attack
waves on each of these seeds. It compares 102,112 groups through the
official Rules JSON reader and their counts and shields over 17,460 waves.
[CheckBaseParts](tools/inspect/CheckBaseParts.java) loads the 168 designs
used by runtime base builders and 42 additional map designs from the
operator's local JAR. Five rotations yield 83,920 building comparisons.
For 50 stored rotations the placement angle differs from the schematic
byte. The test compares both values with `Tile.setBlock`. By contrast,
[CheckProximity](tools/inspect/CheckProximity.java) reloads distributors
with cursor 5 or 7 and checks the next 480 ticks and four snapshots
for each restored layout. The test also rotates the center 48 times
across new and reloaded layouts, removes a neighbouring building and
checks routing when a blocked outlet reopens. MSAV retains all seven
rotation bits.

The numbered shard calls the Rust campaign transition and compares the
resulting join stream and initial MSAV with `World.loadSector`. The default
sample uses 12, 32, 68 and 93. [CheckNumbered](tools/inspect/CheckNumbered.java)
checks all 731,148 cells and 234 structures, including order-sensitive
power links, disabled derelicts, item stacks, health, 382 spawn groups and
14 weather entries across the two readers. The test records the two words of
the shared simulation generator before the play event. The JAR uses
those inputs and must match both final words as well as the scheduled
delays. Processors use a different generator. The test also reads wave
settings from the file before restoring the external SectorInfo data.
Sector 12 requires
a paid launch from an adjacent base upgraded to a Foundation. Retrying
the launch must leave the original balance intact.

To extend the same comparison to every generated map, run the following
after fetching the four pinned archives. The exhaustive replay takes
longer than the four-sector CI sample. For each pinned JAR it checks
194 sectors, 34,492,220 cells, 9,648 buildings, 16,944 spawn groups
and 376 weather entries.

```sh
OXIDE_EXHAUSTIVE_SECTORS=1 bash tools/compat_jar_gate.sh --shard numbered --server-jar .cache/mindustry/server-160.9.jar
OXIDE_EXHAUSTIVE_SECTORS=1 bash tools/compat_jar_gate.sh --previous --shard numbered --server-jar .cache/mindustry/server-160.5.jar
```

### Status discovery

[CheckStatusDiscovery](tools/inspect/CheckStatusDiscovery.java) exercises
70 unit types and 23 effects in a standalone match and two sectors. It
compares immunity, explicit removal, first application and repetition for
4,830 combinations and checks the corresponding research objectives.
The official reader consumes all 3,030 reliable
notifications. Enemy wave spawns can discover an effect for the host.

### Campaign clients

The current and previous client groups run
[smoke_campaign.py](tools/smoke/smoke_campaign.py). Each group connects
both clients, observes difficulty changes, research, sector capture and
the first wave's unmoving and invincible effects,
streams Ground Zero, Frozen Forest and Onset, and decodes the 126 copper and 45 lead sent by
`campaign launch` from the destination's first StateSnapshot. The test exits
the process and checks three more world loads on each client after restart.
That trip includes Serpulo 12 with its generated core, 92 derelict
structures, 88 spawn groups and a sandstorm. The harness uses a shortened win
wave and the pinned local client JAR via `--campaign-jar`. No maps are
extracted by this test.

## Tool troubleshooting

Only if `cargo` fails with `error: unknown proxy name: '…'`, force the rustup
shim's `argv[0]` in the current Bash session:

```bash
cargo() { (exec -a cargo "$HOME/.cargo/bin/cargo" "$@"); }
```
