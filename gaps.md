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
