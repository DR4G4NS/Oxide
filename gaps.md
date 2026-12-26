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
| Projectiles — `src/network/combat/projectiles.rs` | Physical unit trajectories now retain content lifetime and emitted spread angle; homing uses original aim coordinates. Scheduled bursts re-evaluate live shooter position/aim, and missile guidance retains owner identity with content delay/turn/acceleration metadata. Deterministic spread sampling, inherited shooter velocity and nonphysical beam/rail impacts still require matching live target-JAR scenarios. |
| Navigation — `src/network/combat/enemy.rs` | Compare the first pathfinding step with Java Pathfinder on a live `Vars.world`; coordinate conversion alone does not validate the path. |
| Weapons — `src/network/simulation/units.rs`, `waves.rs` | Navanax EMP alternation and independent plasma-mount cadence have initialized-JAR trace regressions. Other units’ per-mount alternation/rotation and firing while mining/building across the order matrix still need matching JAR evidence. |
| Unit death — `src/network/combat/damage.rs` | Stack flammability, fire, carried charge, passengers and drowning still need the complete vanilla lifecycle. |
| Factory configuration — `src/network/wire/tile_config.rs` | Banned-plan deselection needs persistence and observation beyond 360 ticks and a BlockSnapshot. |
| Payload production — `src/network/economy/factories.rs`, `payload.rs` | Assembler loaded/in-transit payloads and progress are not supported by MSAV export/import: `src/engine/save_io.rs` has no UnitAssembler tail reader/writer. The supported JSON state and 480-tick assembler snapshot continuity have dedicated regressions. Broader retained-payload/rally cycles, JAR rereading of `UnitPayload.dump`, and other fractional liquid-supply/input traces remain unverified. |
| Possession — `src/network/wire/unit_control.rs` | Verify replacing LogicAI with player possession through a real client RPC. |
| Support units — `src/network/units/mining.rs`, `simulation/units.rs` | Passive abilities under every controller and ore-selection behaviour still need the full matrix. |
| Live rules — `src/network/units/rules.rs`, `wire/bootstrap.rs` | Complete NetworkIO world loading and the live-session rules matrix remain unverified; typed Rules decoding and TCP join/rejoin cover narrower contracts. |
