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

### Router identity across processes

[CheckProximity](tools/inspect/CheckProximity.java) compares each output after
placement, obstruction, reopening, removal and native reload. It supplies the
JVM identities of neighbouring buildings to the Rust fixture before checking
the resulting order, transfers and sync bytes. MSAV does not store those
identities. [Oxide](src/network/buildings/router/proximity.rs) uses the local
building generation or origin instead. The first outlet among pre-existing
neighbours can therefore differ between two processes, including two JVMs.
Oxide JSON checkpoints retain the actual ordered list and per-item cursors.

### Campaign transitions

[Managed sectors](src/network/wire/bootstrap/campaign.rs) use supplied maps.
Procedural terrain generation and optional sector invasions still need
coverage. [Launch routes](tools/inspect/CheckRoutes.java) use the vanilla
grid for eligibility. Only presets with a supplied map can receive a paid
launch. An administrator may supply a map to `campaign play` directly. [Custom launch tests](tools/inspect/CheckLaunch.java)
cover MSCH v1 with remapped item IDs, a sorter and a conveyor. Processor
links, payload configurations and older schematic versions remain open. [Sector recovery](src/network/simulation/campaign/ruins.rs)
covers fixed spawn positions on Serpulo. Moving a launch point to another
core, partial construct recovery and cross-map power links need more cases.
[Freight](tools/inspect/CheckShipping.java) covers two-minute turns and both
pad modes. A map transition discards unfinished flights and stale requests.
The rolling production samples resume from the host checkpoint. Equivalence
of every item ingress path and of transient averages after a native reload
remains open. A normal multiplayer `host` command starts a standalone match.

[Research](tools/inspect/CheckCampaign.java) draws from unfrozen off-map
bases first. When rounding changes which of several bases pays the final
item, Java's ObjectMap uses identity hashes. Oxide uses ascending sector
indices. The total charge and eligibility match in the compared cases.
