# Gaps

These are open divergences or missing comparisons for vanilla multiplayer.
See the [README](README.md#alpha-status) for supported features and the
[compatibility guide](navigation.md#compatibility-evidence) for reproducing
a comparison with the pinned versions.

## Ground rules

Reproduce behaviour against the official release for each profile. Keep the
implementation independent. Use method names as anchors in the external
Mindustry checkout. For client prediction, observe more than 360 game ticks
and a `BlockSnapshot`. Remove a resolved entry once its regression test passes.
Keep the remaining case if a test covers only part of a divergence.

## Remaining vanilla behaviour and validation gaps

### Whole-map production and combat

[CheckCatalogTurns](tools/inspect/CheckCatalogTurns.java) compares the
clock, waves, round state, deployments and core ships on active maps.
The per-building and survivor reports are diagnostic. Start with the
[active catalog replay](navigation.md#fresh-map-generation) and set
`OXIDE_ACTIVE_CHECKPOINTS=all`. Record building identities, then replay
in a separate directory with matching identities and projector charges.
Use the desktop and server JAR of each profile.

The 114-map replay stopped at Caldera, Serpulo 116 or Serpulo 92
in different processes using the same JDK. The initial building hashes
changed. The Caldera case also occurs without the grid comparison.
Keep the identity comparison enabled. A rejected input does not
establish a production difference. For an isolated comparison,
set `OXIDE_ACTIVE_CHECKPOINTS` to the same map path on both passes
and use fresh report directories. A match in isolation leaves the
effect of loading other maps first unverified.

Pair the production rows by map and tile. Check progress above the
0.002-tick tolerance, payloads, item counts, liquid amounts and time
scales separately. A successful deployment comparison can still leave
different stock in a factory or a different number of survivors.
Recheck the naval factory at (171, 191) on sector 76 and the air factory
at (245, 310) on sector 200 after loading other maps in the same process.
Separate 420-tick runs on 76, 200 and 254 agreed across all four JARs
on the 38 production sites and survivor counts. Those runs still showed
different unit states.

To reproduce the sector 254 case, select
`OXIDE_ACTIVE_CHECKPOINTS=maps/serpulo/hidden/254.msav` on both passes.
At tick 420 compare the two team 2 Novas with `GroundAI` in
`positions.tsv`. Both official builds placed one at (1381.05, 1278.43).
The nearest Oxide Nova was at (1326.60, 1102.12), about 185 world units
away. Mono, Dagger and Flare positions also differed. Compare the two
team 2 Flares with `FlyingAI` separately from those under processor
control. These observations describe the saved frame on `9029a08`.
Trace the preceding attacks to locate the first difference.

| Profile | Field at tick 420 | Both official JARs | Oxide |
|---|---|---:|---:|
| 160.9 | Lowest shield | 4.17 | 35 |
| 160.5 | Lowest health | 70 | 10.85 |

[CheckMapFlights](tools/inspect/CheckMapFlights.java) follows all six
aircraft that spawn together at the origin on sector 254 for 420 ticks.
Other Flares enter combat away from the origin. Their shield loss, death
tick and time of impact still need a comparison under the same entity
IDs, random streams and building identities. A falling aircraft can still
appear in `positions.tsv` with nonpositive health. Compare controller,
health and elevation before counting it as a second living unit.

### Unit controllers across a whole match

`FULL` in the [unit inventory](src/game/unit_inventory.tsv) covers the
[listed paths](navigation.md#unit-inventory-evidence). The individual
movement, weapon, payload and controller tests leave combinations open.
For example, compare a processor taking over a carrier during a wave,
a player taking over after the processor and a restart with live cargo.
For guided weapons, track the original shooter, target, impact and
children across controller changes. A matching count of spawned units
alone cannot establish those outcomes.

### Dedicated server configuration

The [operator socket](src/console/socket.rs) accepts only loopback addresses.
The JAR also accepts non-local addresses for its unauthenticated console.
A line may contain up to 65,536 bytes including its terminator. Oxide
disconnects consumers that fall behind the bounded console output queue.
The bleeding-edge JAR updater (`autoUpdate`) does not run in Oxide.

### Console name filters

The [name matcher](src/state/administration/names/look.rs) evaluates
positive and negative lookaround at shared positions, including nested
conditions and repeated groups. The [JAR comparison](tools/inspect/CheckNameBans.java)
uses Java 17. Each filter allows 2 MiB of compiled code and 128 assertion
tables. [Backreferences](src/state/administration/names/look/captures.rs)
can read up to four distinct groups, including captures in assertions.
Searches with backreferences allow 16,384 pending paths, 16,384 states
with distinct capture histories per offset or across active ordered
searches, 1,048,576 transitions and 8 MiB of captured text comparisons. Exceeding a search budget rejects
only that login. The JAR has no equivalent work limit. Java regex syntax,
Unicode properties, case mappings and matches within surrogate pairs can
still differ. In 54 of the 26,400 assertion cases, Java 17 throws
`StringIndexOutOfBoundsException` when a case-insensitive reference
reads beyond a supplementary character. Oxide compares the available
characters and returns a decision. Java 21 also avoids the exception
and differs from Java 17 on two additional comparisons in this table.

### Discovery requests on 160.5

[CheckDiscovery](tools/inspect/CheckDiscovery.java) observes six replies
to six rapid queries from one address on 160.5 and five on 160.9. Oxide
keeps the newer five-per-second limit on both profiles. The shared quota
covers direct and LAN queries.

### Null items in old entity framing examples

Eight [frozen examples](tests/fixtures/msav-world-entities/) use a Dagger
with a null stack item and a team cap of zero. The JAR reads the unit
and posts its removal, then throws in `Unit.destroy` on the null item.
Oxide accepts the empty stack and completes the removal.
[CheckUnitLimits](tools/inspect/CheckUnitLimits.java) compares those
examples at the read boundary and exercises the complete lifecycle
on 12 saves with initialized stacks.

### Queries between projectile flights

[CheckBulletReferences](tools/inspect/CheckBulletReferences.java) observes
a removed projectile after the pooling pass and before the next allocation.
The object has no type in that interval. The four JARs throw
`NullPointerException` for `@maxHealth`, `@range`, `@speed` and `@size`
in all 384 such queries per JAR. Oxide returns null for those fields.
The same probe checks the lifecycle and the other 12 sensors on either
side of the 5,000-object limit. Discarded objects that remain referenced
by scripts are kept separate from the reusable pool.

### Repeated replacements during a building update

A processor replacing an earlier building can move the update cursor back
to the processor. [CheckLogicEdits](tools/inspect/CheckLogicEdits.java)
compares terminating edits. To bound a cycle of repeated replacements,
[Oxide](src/network/buildings/activity.rs) stops a building pass after
the initial number of buildings eligible for updates plus one visit
per map cell. The
[cycle regression](src/logic/tests/processor/edits.rs) reaches that limit.
This guard can defer work in a frame with very many edits.

### Building identity across processes

[CheckProximity](tools/inspect/CheckProximity.java) compares each output after
placement, rotation, obstruction, reopening, removal and native reload. It supplies the
JVM identities of neighbouring buildings to the Rust fixture before checking
the resulting order, transfers and sync bytes. MSAV does not store those
identities. [Oxide](src/network/buildings/router/proximity.rs) uses the local
building generation or origin instead. The first outlet among pre-existing
neighbours can therefore differ between two processes, including two JVMs.
Oxide JSON checkpoints retain the actual ordered list and per-item cursors
of routers. Item and liquid bridges can also prefer different neighbours
when several outlets are already present. A [pump](tools/inspect/TraceFluidPorts.java)
can retain a different amount of liquid when its outlets start at
different pressures. [Drills, separators and other item outputs](tools/inspect/TraceItemPorts.java)
can send the same item to different neighbours while reporting identical
stock. [Smelter transfers](tools/inspect/TraceCraftPorts.java) use
the same ordering for new production and stored items. JSON preserves
the order and cursor. Independent native loads can still supply different
factories first, including the silicon smelters in Geothermal Stronghold.
This can also change where miners fly. The
[opening flight comparison](tools/inspect/CheckMapFlights.java) matches
projector charges and building identities. With independent neighbour
orders on sector 111, Mono units can head for different ore after the
same opening moves. The flight comparison uses a fresh process per map.
The JVM's entity counter can carry over from a previous map. Oxide also
reserves ranges for network players, so new IDs can differ even when
all saved IDs and their order agree.

Power graphs can also accumulate charge or demand in a different order
after independent loads. The [grid replay](tools/inspect/CheckCatalogTurns.java)
checks initial merges and 420 ticks in sector 76 with matched inputs.
[Live cable edits](src/network/economy/power/rewire.rs) preserve the
ordered merges and splits compared on eight rings. Direct contacts
during a split can still depend on the order of nearby buildings.
Automatic links, building removals and team changes can also change
the summation order. Matching graph membership alone does not verify
floating-point sums after such edits.

The same ordering can select a different root for tileable displays
when both arms of an L are present before linking and there is no
lower-left panel. This affects the drawing counter after a split.
[CheckDisplayTurns](tools/inspect/CheckDisplayTurns.java) uses 64 JVM
identity sets for this case. It also compares 24 placement sequences
without sharing any identities. Drawing queues are transient.

In a closed loop of heat conductors the order can also determine which
return paths an upstream relay has seen when a neighbour reads it.
[CheckThermalRoutes](tools/inspect/CheckThermalRoutes.java) checks both
live placement and a bulk rebuild with the observed JVM hashes. The
second turn of the same circuit can deliver 0 or 0.15 heat to the
splitter. A JSON restart preserves the order and the partial return
paths. A new native load assigns fresh identities.

### Ground destinations without waves

With `randomWaveAI` enabled and waves disabled, the official pathfinder
uses the Java object's identity hash in addition to the current time.
[Oxide](src/network/combat/aim/command/wave/fields.rs) uses the team and
movement class as a stable local key. [CheckWaveFields](tools/inspect/CheckWaveFields.java)
compares equal keys. Independent processes can select different destinations
in this mode. With waves enabled, the seed is the wave number.

### Campaign transitions

Compare longer sequences of loss, relaunch and off-map production on
both planets. [CheckRecovery](tools/inspect/CheckRecovery.java) exercises
ruins and rebuild plans on Ground Zero and Maze. It does not establish
the result of every relaunch on generated terrain. A useful comparison
combines an inactive supplier running short, a destination near its
storage limit and a restart just before a universe turn. Compare the
next delivery and the surviving buildings, plans and stock after
returning. Test both a cold restart, which reconstructs production
history from saved rates, and a named slot, which retains samples.
A single MSAV cannot restore the host's other sectors or research.
Keep the [campaign archives and checkpoint](README.md#managed-campaigns) together.

[Managed sectors](src/network/wire/bootstrap/campaign.rs) generate the
194 non-preset Serpulo regions with designs from the operator’s local
JAR. [Launch routes](tools/inspect/CheckRoutes.java) require a captured
adjacent base with a Foundation or Nucleus for numbered launches. Erekir
disallows numbered launches in the pinned profiles. An operator can
supply a custom map for an unnamed Erekir sector with `campaign play`.

[Freight](tools/inspect/CheckShipping.java) covers two-minute turns and both
pad modes, including supply cuts in planetary index order and a live
switch to modern imports. [Launch payloads](tools/inspect/CheckLaunchPayload.java) survive
in MSAV. In legacy mode, leaving a live sector credits the destination when
the entity group resets. Resuming the saved flight can credit it again at
expiry. A cold read alone credits it once. Pending landing-pad requests are
transient on sector changes. [Cold starts and in-process travel](tools/inspect/CheckFreightRestore.java)
match the compared rates and import cooldowns.
[Transport routes](tools/inspect/CheckCoreRoutes.java),
[linked storage](tools/inspect/CheckSectorStock.java) and
[competing lines](tools/inspect/CheckCoreContention.java) cover
congestion, the last free slot, overflow, payments and departure.
A normal multiplayer `host` command starts a standalone match.

[Research funding](tools/inspect/CheckResearchFunding.java) draws from
unfrozen off-map bases first. Even empty bases affect the order of rounded
charges. With the same sector hashes, the order and all 21,176 balances
agree in each JAR. JVM identities are absent from saves and network
messages. Oxide uses sector indices as stable hash inputs, so which base
pays the last items can differ between hosts.

### Longer multiplayer sessions

The [benchmark](benchmark.md) measures a pinned development binary
against both official servers. The 30-minute trials cover 32 clients
on Archipelago. The 100-player trials are shorter. Compare the current
build on large occupied maps with waves, construction and a mid-round
reconnect. Record server CPU, memory, TPS, ping latency, traffic and
gaps between snapshots. Compare the restored factory queues and unit
state as well. Existing loopback measurements cannot establish a player
limit or the behaviour of a long match under network delay.
