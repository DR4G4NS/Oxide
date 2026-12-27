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

## Remaining Serpulo behaviour and validation gaps

### Router identity across processes

[CheckProximity](tools/inspect/CheckProximity.java) compares each output after
placement, obstruction, reopening, removal and native reload. It supplies the
JVM identities of neighbouring buildings to the Rust fixture before checking
the resulting order, transfers and sync bytes. MSAV does not store those
identities. [Oxide](src/network/buildings/router/proximity.rs) uses the local
building generation or origin instead. The first outlet among pre-existing
neighbours can therefore differ between two processes, including two JVMs.
Oxide JSON checkpoints retain the actual ordered list and per-item cursors.

### Losing a core while piloting a turret

[SmokePilot](tools/smoke/SmokePilot.java) exercises possession, destruction
and replacement. The remaining case combines loss of the last core with a
disconnect while a turret is controlled. Compare `PlayerComp.unit` with the
[session teardown](src/network/listener/mod.rs). Check the surviving client's
view, a reconnect and the absence of a second avatar in both profiles.

### Overlapping aircraft losses

[The moving combat fixture](src/network/combat/destruction/wrecks/duel.rs)
covers a falling Quad and moving attackers. A second aircraft shot down during
the first descent still needs a comparison with `UnitComp.killed` and
`UnitComp.destroy`. Compare targeting, impact order, shields, cargo damage and
entity removal in both desktop and headless builds.

### Live rules and campaign transitions

The [operator test](tools/smoke/smoke_rules.py) exercises five game modes,
rule edits, rejoining and restart. The editable fields are the subset handled by
[the rules model](src/network/units/rules.rs) and
[world bootstrap](src/network/wire/bootstrap.rs). For each new field compare
`Map.applyRules`, the live `SetRules` packet and the reloaded world. A
multiplayer map load does not exercise campaign progression between sectors.
