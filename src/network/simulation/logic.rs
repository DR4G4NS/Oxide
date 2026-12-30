//! Logic processors in the simulation pass: config hash, leases, simulate_logic
//! and ucontrol-mining/fire/build autopilot.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::logic::*;
use crate::network::buildings::construction::{block_footprint, dynamic_at};
use crate::network::buildings::power as power_nodes;
use crate::network::buildings::snapshot::*;
use crate::network::combat::enemy::base_building_at;
use crate::network::combat::*;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::network::wire::encode::encode_block_snapshot;
use crate::network::world::*;
use crate::state::game_state::GameState;
use dashmap::DashMap;
use tracing::{debug, error, info, warn};

use super::*;

/// Advance the timer once per unit update, independent of the processor's
/// instruction budget. The current turn may cross zero. A controller that
/// starts at zero, or has lost its building, finishes aiming but cannot steer.
pub(crate) fn lease_expired(
    world: &DynamicWorld,
    id: i32,
    authority: &mut UnitAuthority,
    dt: f32,
) -> bool {
    let UnitAuthority::Logic {
        processor_pos,
        remaining_ticks,
        processor_generation,
    } = authority
    else {
        return false;
    };
    if *remaining_ticks <= 0.
        || !crate::network::units::processor_lease_valid(
            world,
            *processor_pos,
            *processor_generation,
        )
    {
        return true;
    }
    if let Some(mut control) = world.game_state.extras.logic_controls.get_mut(&id) {
        control.tick(dt);
    }
    *remaining_ticks -= dt;
    false
}

/// Isolated lease pass for callers that step the simulator by component.
/// The live scheduler checks each processor in its unit's group slot.
pub fn simulate_logic_control_leases(world: &DynamicWorld, delta_ticks: f32) -> bool {
    let bindings: Vec<_> = world
        .enemies
        .iter()
        .filter(|u| matches!(u.authority, UnitAuthority::Logic { .. }))
        .map(|u| (u.id, u.authority))
        .collect();
    let mut changed = false;
    for (id, prior) in bindings {
        let mut next = prior;
        if lease_expired(world, id, &mut next, delta_ticks) {
            crate::network::units::release_logic_control(world, id);
            changed = true;
        } else if let Some(mut unit) = world.enemies.get_mut(&id).filter(|u| u.authority == prior) {
            unit.authority = next;
        }
    }
    changed
}

mod processors;
pub use processors::simulate_logic;
pub(crate) use processors::{building_turns, BuildingTurn};

pub(crate) fn empty_logic_program() -> Arc<crate::logic::Program> {
    // A program with no instructions; run_tick is a no-op.
    crate::logic::compile("").unwrap_or_else(|| {
        // Unreachable: compile("") always succeeds.
        let program = crate::logic::Program {
            vars: Vec::new(),
            instructions: Vec::new(),
            counter_var: 0,
            this_var: 0,
            unit_var: 0,
            links_var: 0,
            ipt_var: 0,
            runtime_globals: Vec::new(),
        };
        Arc::new(program)
    })
}

/// The miner and weapon components run independently of LogicAI movement.
pub fn simulate_logic_mining(world: &DynamicWorld, snapshot: &EnemyUnit, delta_ticks: f32) {
    let Some(position) = crate::network::units::mining::logic_mine_tile(world, snapshot.id) else {
        return;
    };
    if snapshot.update_building
        && snapshot
            .build_plans
            .first()
            .is_some_and(|p| unit_within_build_range(snapshot, p.position))
    {
        return;
    }
    if !crate::network::units::mining::advance_mine_tile(world, snapshot, position, delta_ticks) {
        if let Some(mut controller) = world.game_state.extras.logic_controls.get_mut(&snapshot.id) {
            controller.mine_tile = None;
        }
        if let Some(mut order) = world.unit_orders.get_mut(&snapshot.id) {
            if order.target_kind == 6 {
                order.target_kind = 0;
                order.target_x = None;
                order.target_y = None;
            }
        }
    }
}

pub fn simulate_logic_fire(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
) {
    finish_aim(world, out, snapshot, delta_ticks, LogicTurn::Updated);
}

pub(crate) fn finish_aim(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
    turn: LogicTurn,
) -> Option<f32> {
    use crate::state::game_state::LogicAim;
    let controls = &world.game_state.extras.logic_controls;
    let (aim, boost) = controls
        .get(&snapshot.id)
        .map_or((None, false), |c| (c.aim, c.boost));
    let Some(aim) = aim.or_else(|| {
        // Compatibility with checkpoints that shared a single order slot.
        let order = world.unit_orders.get(&snapshot.id)?;
        if !matches!(order.target_kind, 7 | 8) {
            return None;
        }
        Some(LogicAim {
            building: None,
            target: Some(Target::position(order.target_x?, order.target_y?)),
            unit: (order.target_id >= 0).then_some(order.target_id),
            bullet: None,
            shoot: order.target_kind == 7,
        })
    }) else {
        return crate::network::combat::aim::drive(
            world,
            out,
            snapshot,
            Default::default(),
            delta_ticks,
        )
        .rotation;
    };
    use crate::network::combat::aim::{drive, Orders, Target};
    let target = if aim.unit.is_some() || aim.bullet.is_some() {
        let current = if let Some(id) = aim.unit {
            if id == snapshot.id {
                // A descending body's indexed copy still has the pose from
                // the start of its turn. The controller sees its current hull.
                let mut t = Target::unit(snapshot);
                if let Some(step) = crate::network::units::collision::last_step(world, id) {
                    t.velocity = step;
                }
                Some(t)
            } else {
                Target::sample_unit(world, id)
            }
        } else {
            aim.bullet.and_then(|id| Target::sample_bullet(world, id))
        };
        if let Some(mut control) = controls.get_mut(&snapshot.id) {
            if let Some(active) = control
                .aim
                .as_mut()
                .filter(|a| a.unit == aim.unit && a.bullet == aim.bullet)
            {
                if current.is_some() {
                    active.target = current;
                } else {
                    // Detach the ID while keeping the last position and step.
                    active.unit = None;
                    active.bullet = None;
                }
            }
        }
        current.or(aim.target)
    } else {
        aim.target
    };
    let order = Orders::logic(world, target, aim, boost, turn);
    let result = drive(world, out, snapshot, order, delta_ticks);
    controls.entry(snapshot.id).or_default().shooting = result.shooting;
    result.rotation
}
