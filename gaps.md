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

### Other controllers during a native descent

[CheckFallingOrders](tools/inspect/CheckFallingOrders.java) covers six
aircraft with CommandAI, including saved and newly received destinations,
attack targets and autonomous weapons. It uses a stationary target.
The producer repeats each trace across two JSON restarts in mid-attack.
The same check covers 20 wave types including the six builder fallbacks
and 24 attack, RTS and prebuild cases with the core builders.
[CheckFallingLoader](tools/inspect/CheckFallingLoader.java) covers the
Manifold and replacement of its loader. An active construction plan
during a descent still needs a comparison.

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
