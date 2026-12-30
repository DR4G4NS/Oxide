//! RTS/command orders, logic authority and processor leases. Units facade
//! re-exports through crate::network::units::*.

use crate::network::economy::default_unit_command;
use crate::network::units::controller::unit_uses_command_ai;
use crate::network::world::*;
use dashmap::DashMap;

use super::*;

pub(crate) fn unit_order_has_active_rts_target(order: &UnitOrder) -> bool {
    match order.target_kind {
        0 => order.target_x.is_some(),
        // Older checkpoints marked a retired building with ID -1.
        1 => order.target_id >= 0 || order.target_x.is_some(),
        UnitOrderTarget::RETIRED_BUILDING => true,
        2 => order.target_id >= 0,
        _ => false,
    }
}

/// CommandAI.hasCommand tests only targetPos. An attack target can hold
/// a queue slot before the controller has resolved its first destination.
pub(crate) fn unit_has_active_rts_command(world: &DynamicWorld, unit_id: i32) -> bool {
    world
        .unit_orders
        .get(&unit_id)
        .is_some_and(|o| o.rts_kind() && o.target_x.is_some())
}

/// `CommandAI.maxCommandQueueSize` (CommandAI.java:19: `maxCommandQueueSize
/// = 50`). The queue never holds more entries; the wire codec writes the
/// count as one byte so 50 always fits.
pub(crate) const MAX_COMMAND_QUEUE_SIZE: usize = 50;

/// Java equality for queued command targets — what
/// `CommandAI.commandQueue`'s `!commandQueue.contains(location)`
/// (CommandAI.java:500) compares with. Arc `Seq.contains` uses `.equals()`
/// (Arc/arc-core/src/arc/struct/Seq.java:574-595), and:
///
/// - `Vec2.equals` compares x and y by exact `Float.floatToIntBits`
///   (Arc/arc-core/src/arc/math/geom/Vec2.java:611-618), so two DISTINCT
///   Vec2 instances with identical coordinates are duplicates;
/// - `Building` and `Unit` do not override `equals`, so entity equality is
///   instance identity — the same building tile / same unit id. A Building
///   is never equal to a Unit or a Vec2 (class check), hence the kind match.
pub(crate) fn targets_equal(a: &UnitOrderTarget, b: &UnitOrderTarget) -> bool {
    match (a.kind, b.kind) {
        (1, 1) | (2, 2) => a.id == b.id,
        (0, 0) => a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits(),
        _ => false,
    }
}

/// A point takes effect immediately. An attack replaces the entity
/// reference only. The previous destination (if any) remains visible
/// until the controller computes the new one on its next turn.
pub(crate) fn set_order_active_target(order: &mut UnitOrder, target: UnitOrderTarget) {
    if target.kind == 0 {
        order.target_x = Some(target.x);
        order.target_y = Some(target.y);
    } else if !order.rts_kind() {
        // Processor registers are not a previous CommandAI destination.
        order.target_x = None;
        order.target_y = None;
    }
    order.target_kind = target.kind;
    order.target_id = target.id;
}

/// Clears the ACTIVE target only (`targetPos = null; attackTarget = null`)
/// without touching the queue — the invalidation tail of `defaultBehavior`
/// (CommandAI.java:244-247) and `clearCommands` minus its queue clear
/// (CommandAI.java:177-181).
pub(crate) fn clear_order_active_target(order: &mut UnitOrder) {
    order.target_kind = 0;
    order.target_id = -1;
    order.target_x = None;
    order.target_y = None;
}

/// `CommandAI.commandQueue(Position)` (CommandAI.java:493-503), the single
/// queued-order entry point `InputHandler.commandUnits` drives
/// (InputHandler.java:343-351). Exact 158.1 semantics:
///
/// 1. NO active target (`targetPos == null && attackTarget == null`) — the
///    target is consumed IMMEDIATELY as the active command, never queued
///    (first-queued-target promotion);
/// 2. otherwise it is appended only when the queue holds fewer than
///    [`MAX_COMMAND_QUEUE_SIZE`] (50) entries AND no equal target is
///    already queued ([`targets_equal`]).
///
/// Returns whether anything changed (a duplicate, or the 51st unique
/// target, leaves the order untouched).
pub(crate) fn queue_unit_target(order: &mut UnitOrder, target: UnitOrderTarget) -> bool {
    if !unit_order_has_active_rts_target(order) {
        set_order_active_target(order, target);
        true
    } else if order.queue.len() < MAX_COMMAND_QUEUE_SIZE
        && !order
            .queue
            .iter()
            .any(|queued| targets_equal(queued, &target))
    {
        order.queue.push(target);
        true
    } else {
        false
    }
}

/// Whether a logic binding holds the unit: Logic authority, or a transient
/// logic order (kinds 6-9) issued by `ucontrol` before LogicAI authority is
/// modeled. RTS orders never set this.
pub(crate) fn unit_bound_to_logic(world: &DynamicWorld, unit_id: i32) -> bool {
    if world
        .enemies
        .get(&unit_id)
        .is_some_and(|unit| matches!(unit.authority, UnitAuthority::Logic { .. }))
    {
        return true;
    }
    world
        .unit_orders
        .get(&unit_id)
        .is_some_and(|order| order.target_kind >= 6)
}

/// A native load can leave a valid controller on a descending unit.
/// Read only the ownership fields here so an instruction never needs
/// to clone a carrier's payloads or keep a guard while consulting a tile.
fn subject(world: &DynamicWorld, id: i32) -> Option<(u8, i16, UnitAuthority)> {
    if let Some(u) = world.enemies.get(&id) {
        return (u.health > 0.).then_some((u.team, u.unit_type, u.authority));
    }
    world
        .game_state
        .extras
        .destruction
        .lock()
        .visible_falls()
        .find(|w| w.unit.id == id && w.controller_active && !w.orphan)
        .map(|w| (w.unit.team, w.unit.unit_type, w.unit.authority))
}

impl DynamicWorld {
    /// Change controller data or a held stack without switching entity
    /// groups. The callback must only access the supplied body.
    pub(crate) fn edit_active_body<T>(
        &self,
        id: i32,
        apply: impl FnOnce(&mut EnemyUnit) -> T,
    ) -> Option<T> {
        if let Some(mut u) = self.enemies.get_mut(&id) {
            return Some(apply(&mut u));
        }
        self.game_state
            .extras
            .destruction
            .lock()
            .wrecks
            .iter_mut()
            .find(|w| w.unit.id == id && w.controller_active && !w.orphan)
            .map(|w| apply(&mut w.unit))
    }
}

/// Rust counterpart of the `UnitController.isLogicControllable()`
/// dispatch: Player => false, CommandAI => `!hasCommand()`, everything
/// else (wave AI, LogicAI) => true. This is the authority-driven single
/// source for logic-control eligibility; callers must not re-derive it
/// from `unit_orders` key existence.
pub(crate) fn unit_is_logic_controllable(world: &DynamicWorld, unit_id: i32) -> bool {
    let authority = subject(world, unit_id).map(|(_, _, a)| a);
    match authority {
        None | Some(UnitAuthority::Player { .. }) => false,
        Some(UnitAuthority::Command) => !unit_has_active_rts_command(world, unit_id),
        Some(UnitAuthority::DefaultAi | UnitAuthority::Logic { .. }) => true,
    }
}

/// The authority `Unit.resetController()` (`type.createController`)
/// installs: CommandAI for player-commandable teams, plain AI otherwise.
pub(crate) fn default_unit_authority(world: &DynamicWorld, unit: &EnemyUnit) -> UnitAuthority {
    if unit_uses_command_ai(Some(world), unit) {
        UnitAuthority::Command
    } else {
        UnitAuthority::DefaultAi
    }
}

/// Returns the unit's controller to its default (`Unit.resetController()`).
/// For teams whose units are player-commandable that is Command authority
/// WITHOUT an active target — `hasCommand()` stays false.
pub(crate) fn reset_unit_authority(world: &DynamicWorld, unit_id: i32) {
    // dashmap-guard: allow DM900 reason="default_unit_authority reads wave rules and game state only; it does not access world.enemies"
    let authority = world
        .enemies
        .get(&unit_id)
        .map(|unit| default_unit_authority(world, &unit));
    if let (Some(mut unit), Some(authority)) = (world.enemies.get_mut(&unit_id), authority) {
        unit.authority = authority;
    }
}

/// Binds the unit to a logic processor — the Rust counterpart of
/// `LExecutor.checkLogicAI` installing a LogicAI controller, including its
/// `isLogicControllable()` gate. Returns false (and changes nothing) when
/// another controller currently owns the unit.
pub(crate) fn acquire_logic_control(
    world: &DynamicWorld,
    unit_id: i32,
    processor_pos: i32,
    remaining_ticks: f32,
) -> bool {
    if !unit_is_logic_controllable(world, unit_id) {
        return false;
    }
    let processor_generation = world
        .tiles
        .get(&processor_pos)
        .map(|tile| {
            crate::network::world::note_building_generation(tile.generation);
            tile.generation
        })
        .unwrap_or(0);
    world
        .edit_active_body(unit_id, |unit| {
            if matches!(unit.authority, UnitAuthority::Player { .. }) {
                return false;
            }
            unit.authority = UnitAuthority::Logic {
                processor_pos,
                remaining_ticks,
                processor_generation,
            };
            true
        })
        .unwrap_or(false)
}

/// `LogicAI.logicControlTimeout` (LogicAI.java:18: `60f * 10f`) expressed in
/// TICKS. Arc's `Time.delta` is `getDeltaTime() * 60f` on the official
/// server (ServerControl.java:197), i.e. exactly 1.0 per game tick at 60
/// TPS, so the 600-unit timeout (`controlTimer -= Time.delta`,
/// LogicAI.java:59-64) expires after 600 ticks (10 seconds) and every valid
/// `ucontrol`/`ulocate` resets it (`ai.controlTimer =
/// LogicAI.logicControlTimeout`, LExecutor.java:238/351).
pub(crate) const LOGIC_CONTROL_TIMEOUT_TICKS: f32 = 60.0 * 10.0;

/// Whether the block may hold a unit's Logic lease: the processor family
/// micro 432, logic 433, hyper 434 and the (privileged) world processor
/// 443. A lease holder whose tile is gone or was replaced by any other
/// building is invalid the way Java's `Building.isValid()`
/// (`tile.build == this && !dead`, Building.class 158.1) is.
pub(crate) fn block_is_logic_processor(block: i16) -> bool {
    matches!(block, 432..=434 | 443)
}

/// Whether the lease still points at the same processor instance Java would
/// keep as `LogicAI.controller`: the tile exists, holds a processor block,
/// and the generation matches the Building that acquired the lease
/// (`tile.build == this && !dead`).
pub(crate) fn processor_lease_valid(
    world: &DynamicWorld,
    processor_pos: i32,
    processor_generation: u64,
) -> bool {
    world.tiles.get(&processor_pos).is_some_and(|tile| {
        crate::network::world::note_building_generation(tile.generation);
        let identity = tile.identity();
        block_is_logic_processor(tile.block)
            && identity.position == processor_pos
            && identity.generation == processor_generation
    })
}

/// Drop the controller's mining target, aim and build order (kinds
/// 6–9). The physical miner keeps its partial work. First takeover
/// clears the placement queue separately via [`clear_builder_plans`].
pub(crate) fn clear_transient_logic_orders(world: &DynamicWorld, unit_id: i32) -> f32 {
    let credit = world
        .game_state
        .extras
        .logic_controls
        .remove(&unit_id)
        .map_or(0., |(_, c)| c.build_credit);
    if let Some(mut order) = world.unit_orders.get_mut(&unit_id) {
        if order.target_kind >= 6 {
            order.target_kind = 0;
            order.target_x = None;
            order.target_y = None;
            order.target_id = -1;
        }
    }
    credit
}

/// Official `unit.clearBuilding()` (`BuilderComp.plans.clear()`, desktop
/// 158.1 BuilderComp.java:267-269). First LogicAI takeover is the only
/// `checkLogicAI` path that runs it; a later processor refresh keeps the
/// same LogicAI object and does not empty the queue.
pub(crate) fn clear_builder_plans(world: &DynamicWorld, unit_id: i32) {
    world.edit_active_body(unit_id, |unit| {
        unit.cancel_restored_mining();
        unit.build_plans.clear();
    });
}

/// AIController initializes two independent intervals even for LogicAI,
/// whose processor commands do not use the ordinary target search.
pub(crate) fn controller_intervals(world: &DynamicWorld) -> (f32, f32) {
    let mut state = world.game_state.extras.destruction.lock();
    (state.rand.next_float() * 40., state.rand.next_float() * 60.)
}

/// A reset to a fresh controller keeps the physical mounts. Its first
/// automatic target search depends on the time of release.
pub(super) fn reset_logic_clock(world: &DynamicWorld, unit: &EnemyUnit) {
    let (phase, secondary) = controller_intervals(world);
    let now = *world.game_state.simulation_time.read();
    let stats = crate::game::unit_types::unit_stats(unit.unit_type);
    let builder = stats.is_some_and(|s| s.wave_ai == crate::game::unit_types::WaveAI::Builder);
    if builder
        && matches!(
            default_unit_authority(world, unit),
            UnitAuthority::DefaultAi
        )
    {
        crate::network::simulation::units::builder::initialize(
            world,
            unit.id,
            crate::state::game_state::BuilderMode::Core,
            now - secondary,
        );
    }
    let mut weapons = world
        .game_state
        .extras
        .weapons
        .entry(unit.id)
        .or_insert_with(|| crate::state::weapons::Armament::new(unit.unit_type));
    weapons.tracking.scan_time = now - phase;
    weapons.guidance.initialized = stats.is_some() && !builder;
}

/// First-acquisition cleanup of `UnitControlI.checkLogicAI` when the unit
/// is not already under a LogicAI (desktop 158.1 LExecutor.java:328-336,
/// verified with `javap` on desktop.jar 158.1): `unit.mineTile = null`,
/// `unit.clearBuilding()`, and a brand-new LogicAI (empty control/plan/
/// aim). The accumulated mining and construction time stays on the unit.
pub(crate) fn clear_on_first_logic_takeover(world: &DynamicWorld, unit_id: i32) {
    controller_intervals(world);
    // A fresh LogicAI allocates a PosTeam for coordinate targets. The
    // point is private, but its ID precedes the next visible entity.
    world.next_entity_id();
    let credit = clear_controller_memory(world, unit_id);
    clear_builder_plans(world, unit_id);
    // The previous controller's trigger remains visible until the next
    // weapon pass, even if a processor has already supplied a new order.
    let extras = &world.game_state.extras;
    let shooting = extras.weapons.get(&unit_id).is_some_and(|a| a.firing());
    let mut state = extras.logic_controls.entry(unit_id).or_default();
    state.build_credit = credit;
    state.shooting = shooting;
}

/// Rust port of `UnitControlI.checkLogicAI` (desktop 158.1
/// LExecutor.java:322-338) followed by the lease refresh every executed
/// `ucontrol`/`ulocate` performs on the passing unit
/// (LExecutor.java:238/351). Conditions, all evaluated before anything
/// changes (a failed gate is a complete no-op):
///
/// - `unitObj instanceof Unit unit && unit.isValid()` — a live bound unit;
/// - `exec.unit.obj() == unit` — trivially holds, the caller passes the
///   executor's own `bound_unit`;
/// - `unit.team == exec.team || exec.privileged`;
/// - `unit.controller().isLogicControllable()` — the P0-01 gate
///   ([`unit_is_logic_controllable`]).
///
/// On pass: a unit not yet under Logic control is taken over with the
/// official "clear old state" cleanup (`unit.mineTile = null` and
/// `unit.clearBuilding()` via [`clear_on_first_logic_takeover`]). A unit
/// already under LogicAI only has its controller pointer / lease refreshed
/// — Java does **not** repeat the mining or building wipe. The lease is
/// re-pointed at THIS processor in both branches (Java assigns
/// `la.controller = exec.thisv.building()`), so a second processor legally
/// steals control with its own position, and the timer is set to
/// [`LOGIC_CONTROL_TIMEOUT_TICKS`].
pub(crate) fn refresh_logic_control(
    world: &DynamicWorld,
    bound_unit: Option<i32>,
    processor_pos: i32,
    processor_team: u8,
    privileged: bool,
) -> bool {
    check_logic_control(
        world,
        bound_unit,
        processor_pos,
        processor_team,
        privileged,
        true,
    )
}

/// Radar can install or redirect LogicAI without renewing its control timeout.
pub(crate) fn check_logic_control(
    world: &DynamicWorld,
    bound_unit: Option<i32>,
    processor_pos: i32,
    processor_team: u8,
    privileged: bool,
    renew: bool,
) -> bool {
    let Some(unit_id) = bound_unit else {
        return false;
    };
    let Some((unit_team, _, authority)) = subject(world, unit_id) else {
        return false;
    };
    let remaining = match authority {
        UnitAuthority::Logic {
            remaining_ticks, ..
        } => Some(remaining_ticks),
        _ => None,
    };
    if unit_team != processor_team && !privileged {
        return false;
    }
    if !unit_is_logic_controllable(world, unit_id) {
        return false;
    }
    if remaining.is_none() {
        // First takeover — official "clear old state" (LExecutor.java:331-334).
        clear_on_first_logic_takeover(world, unit_id);
    }
    let ttl = if renew {
        LOGIC_CONTROL_TIMEOUT_TICKS
    } else {
        remaining.unwrap_or(LOGIC_CONTROL_TIMEOUT_TICKS)
    };
    if !acquire_logic_control(world, unit_id, processor_pos, ttl) {
        return false;
    }
    world
        .unit_orders
        .entry(unit_id)
        .or_insert_with(|| UnitOrder {
            unit_id,
            ..Default::default()
        });
    true
}

/// Rust port of `unit.resetController()` restricted to logic control: drops
/// the Logic authority (back to the team's default controller) together with
/// the transient logic order state that represented the LogicAI object.
///
/// `resetController()` installs a BRAND-NEW controller
/// (`controller(type.createController(self()))`, UnitComp.java:465-467), so
/// nothing the old object held survives. For the default CommandAI that
/// means an empty `commandQueue`, `targetPos`/`attackTarget` null, empty
/// `stances` and `command = type.defaultCommand` (`CommandAI.init`,
/// CommandAI.java:98-104). The port keeps all of that in the single
/// `UnitOrder` entry, so the release must clear the active target slot too:
/// while the unit was logic-controlled that slot held the LogicAI's
/// `moveX/moveY` destination, NOT a CommandAI command. Leaving it behind
/// would make the freshly defaulted controller report `hasCommand()` and
/// permanently lock the unit out of `isLogicControllable()`.
pub(crate) fn release_logic_control(world: &DynamicWorld, unit_id: i32) {
    // The active drill belongs to MinerComp. A controller reset leaves
    // the tile and clock intact until another order supersedes them.
    let mine = super::mining::logic_mine_tile(world, unit_id);
    clear_replaced_controller(world, unit_id);
    let Some(snapshot) = world
        .enemies
        .get(&unit_id)
        .map(|unit| unit.clone())
        .or_else(|| world.observed_fall(unit_id).map(|(body, _)| body))
    else {
        return;
    };
    let default = default_unit_authority(world, &snapshot);
    reset_logic_clock(world, &snapshot);
    if let Some(mut live) = world.enemies.get_mut(&unit_id) {
        reset_released_body(&mut live, default, mine);
    } else {
        // A retained reference can still unbind an inactive LogicAI.
        // Changing this field cannot make a killed aircraft controllable.
        let mut falls = world.game_state.extras.destruction.lock();
        if let Some(w) = falls.wrecks.iter_mut().find(|w| w.unit.id == unit_id) {
            reset_released_body(&mut w.unit, default, mine);
        }
    }
}

pub(super) fn reset_released_body(body: &mut EnemyUnit, default: UnitAuthority, mine: Option<i32>) {
    if matches!(body.authority, UnitAuthority::Logic { .. }) {
        body.authority = default;
        if mine.is_some() {
            body.restored_activity.get_or_insert_default().mine = mine;
        }
    }
}

/// BuilderComp keeps its time when a new controller drops the old
/// plans and targets. Return only that unit's elapsed work to the caller.
fn clear_controller_memory(world: &DynamicWorld, unit_id: i32) -> f32 {
    let work = world.game_state.extras.builders.remove(&unit_id);
    world.mono_mining_targets.remove(&unit_id);
    if let Some(mut weapons) = world.game_state.extras.weapons.get_mut(&unit_id) {
        // A new AI must acquire its own target. The physical mounts
        // and any in-progress volleys stay on the body.
        weapons.tracking = Default::default();
        weapons.guidance = Default::default();
        weapons.support = Default::default();
        weapons.work_command = None;
        weapons.turning_away = false;
    }
    let credit = clear_transient_logic_orders(world, unit_id);
    work.map_or(credit, |(_, b)| b.credit)
}

pub(crate) fn clear_replaced_controller(world: &DynamicWorld, unit_id: i32) {
    let credit = clear_controller_memory(world, unit_id);
    if credit > 0. {
        world
            .game_state
            .extras
            .builders
            .entry(unit_id)
            .or_default()
            .credit = credit;
    }
    let default_command = subject(world, unit_id)
        .map(|(_, kind, _)| crate::network::economy::default_unit_command(kind));
    if let (Some(mut order), Some(default_command)) =
        (world.unit_orders.get_mut(&unit_id), default_command)
    {
        clear_order_active_target(&mut order);
        order.queue.clear();
        order.stances = 0;
        order.logic_control = crate::network::world::logic_control::IDLE;
        order.payload_cooldown = 0.0;
        order.command = default_command;
    }
}

/// Whether a command packet may still reach this unit's order state — the
/// Rust counterpart of `unit.controller() instanceof CommandAI`
/// (InputHandler.java:333 commandUnits, :422 setUnitCommand, :456
/// setUnitStance). A POSSESSED unit's controller is the Player and a
/// logic-bound unit's is a LogicAI, so both are skipped entirely: commands
/// never touch the order of a unit a player drives (P0-05 possession
/// lifecycle). Team/type commandability itself stays answered by the
/// actor-team gate the callers already apply.
///
/// Safe to call while holding an `enemies` read guard: neither branch takes
/// a conflicting write lock.
pub(crate) fn unit_command_ai_reachable(world: &DynamicWorld, unit: &EnemyUnit) -> bool {
    !matches!(
        unit.authority,
        UnitAuthority::Player { .. } | UnitAuthority::Logic { .. }
    ) && super::unit_uses_command_ai(Some(world), unit)
        && !world
            .unit_orders
            .get(&unit.id)
            .is_some_and(|order| order.target_kind >= 6)
}

pub(crate) fn fresh_command_order(unit_id: i32, command: u8) -> UnitOrder {
    UnitOrder {
        unit_id,
        command,
        stances: 0,
        payload_cooldown: 0.0,
        target_kind: 0,
        target_id: -1,
        target_x: None,
        target_y: None,
        logic_control: crate::network::world::logic_control::IDLE,
        queue: Vec::new(),
    }
}
