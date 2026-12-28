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

[Managed sectors](src/network/wire/bootstrap/campaign.rs) generate the
194 non-preset Serpulo regions with designs from the operator’s local
JAR. [Launch routes](tools/inspect/CheckRoutes.java) require a captured
adjacent base with a Foundation or Nucleus for numbered launches. Erekir
disallows numbered launches in the pinned profiles. An operator can
supply a custom map for an unnamed Erekir sector with `campaign play`.

[Sector recovery](src/network/simulation/campaign/ruins.rs) covers fixed
spawn positions, destroyed partial builds and both neutral and player
power links. Moving a launch point to another core and surviving partial
constructs need more cases.
[Freight](tools/inspect/CheckShipping.java) covers two-minute turns and both
pad modes. A map transition discards unfinished flights and stale requests.
The rolling production samples resume from the host checkpoint. Equivalence
of every item ingress path and of transient averages after a native reload
remains open. A normal multiplayer `host` command starts a standalone match.

[Research](tools/inspect/CheckCampaign.java) draws from unfrozen off-map
bases first. When rounding changes which of several bases pays the final
item, Java's ObjectMap uses identity hashes. Oxide uses ascending sector
indices. The total charge and eligibility match in the compared cases.
