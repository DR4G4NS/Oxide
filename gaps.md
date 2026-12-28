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

### Steering after a native mid-air save

A native load restores a falling aircraft's nonpositive health but resets
its transient death flag. An official controller can steer during the
remaining fall. [CheckFallingSave](tools/inspect/CheckFallingSave.java)
checks the native controllers' idle movement and heading through impact.
A controller given a target or explicit movement orders during this window
has yet to be compared. Oxide keeps the falling unit outside its active
command table.

### Unknown packet IDs

The [ingress check](src/network/session/ingress.rs) keeps the legacy
diagnostic for a well-formed frame with an unregistered ID. Oxide logs
and drops it. The official TCP reader closes that connection. The
[registry comparison](tools/inspect/CheckIngress.java) covers the
173 registered IDs of each profile.

### Null items in old entity framing examples

Eight [frozen examples](tests/fixtures/msav-world-entities/) use a Dagger
with a null stack item and a team cap of zero. The JAR reads the unit
and posts its removal, then throws in `Unit.destroy` on the null item.
Oxide accepts the empty stack and completes the removal.
[CheckUnitLimits](tools/inspect/CheckUnitLimits.java) compares those
examples at the read boundary and exercises the complete lifecycle
on 12 saves with initialized stacks.

### Router identity across processes

[CheckProximity](tools/inspect/CheckProximity.java) compares each output after
placement, rotation, obstruction, reopening, removal and native reload. It supplies the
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

[Freight](tools/inspect/CheckShipping.java) covers two-minute turns and both
pad modes. [Launch payloads](tools/inspect/CheckLaunchPayload.java) survive
in MSAV. In legacy mode, leaving a live sector credits the destination when
the entity group resets. Resuming the saved flight can credit it again at
expiry. A cold read alone credits it once. Pending landing-pad requests are
transient on sector changes. [Cold starts and in-process travel](tools/inspect/CheckFreightRestore.java)
match the compared rates and import cooldowns. The accounting of every
item ingress path has yet to be verified. A normal multiplayer `host`
command starts a standalone match.

[Research](tools/inspect/CheckCampaign.java) draws from unfrozen off-map
bases first. When rounding changes which of several bases pays the final
item, Java's ObjectMap uses identity hashes. Oxide uses ascending sector
indices. The total charge and eligibility match in the compared cases.
