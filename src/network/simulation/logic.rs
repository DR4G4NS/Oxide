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

/// P0-03: the authoritative LogicAI lease clock — the Rust counterpart of
/// `LogicAI.updateMovement`'s timeout block (desktop 158.1 LogicAI.java:
/// 59-64):
///
/// ```java
/// if(controlTimer > 0 && controller != null && controller.isValid()){
///     controlTimer -= Time.delta;
/// }else{
///     unit.resetController();
///     return;
/// }
/// ```
///
/// Every unit under [`UnitAuthority::Logic`] decrements
/// `remaining_ticks` by the authoritative world delta (Arc's `Time.delta`
/// is 1.0 per tick at 60 TPS on the official server, ServerControl.java:197,
/// so a refreshed lease of 600 expires after 600 ticks). Expiry
/// (`remaining <= 0` on the pre-decrement check, exactly Java's
/// `controlTimer > 0`) or an invalid processor instance (tile gone,
/// replaced by a non-processor, or a new processor on the same tile —
/// Java's `controller.isValid()` is `tile.build == this && !dead`)
/// releases the unit back to its default controller and drops the
/// transient logic order state (kinds 6-9).
///
/// This runs in the world tick — NOT inside `simulate_logic` — because the
/// official unit controller updates once per game tick regardless of any
/// processor's instructions-per-tick budget. Units update before buildings
/// in Java's entity-group order, so the pass runs before `simulate_logic`
/// within a tick: a lease that reached zero is released before that tick's
/// processor step could refresh it (a later `ucontrol` then re-acquires
/// with the first-takeover cleanup, exactly like Java).
pub fn simulate_logic_control_leases(world: &DynamicWorld, delta_ticks: f32) -> bool {
    let logic_units: Vec<i32> = world
        .enemies
        .iter()
        .filter(|unit| matches!(unit.authority, UnitAuthority::Logic { .. }))
        .map(|unit| unit.id)
        .collect();
    let mut changed = false;
    for unit_id in logic_units {
        let lease = world
            .enemies
            .get(&unit_id)
            .and_then(|unit| match unit.authority {
                UnitAuthority::Logic {
                    processor_pos,
                    remaining_ticks,
                    processor_generation,
                } => Some((processor_pos, remaining_ticks, processor_generation)),
                _ => None,
            });
        let Some((processor_pos, remaining_ticks, processor_generation)) = lease else {
            continue;
        };
        let processor_valid = crate::network::units::processor_lease_valid(
            world,
            processor_pos,
            processor_generation,
        );
        if processor_valid && remaining_ticks > 0.0 {
            if let Some(mut control) = world.game_state.extras.logic_controls.get_mut(&unit_id) {
                control.tick(delta_ticks);
            }
            if let Some(mut unit) = world.enemies.get_mut(&unit_id) {
                if let UnitAuthority::Logic {
                    processor_pos,
                    processor_generation,
                    ..
                } = unit.authority
                {
                    unit.authority = UnitAuthority::Logic {
                        processor_pos,
                        remaining_ticks: remaining_ticks - delta_ticks,
                        processor_generation,
                    };
                }
            }
        } else {
            crate::network::units::release_logic_control(world, unit_id);
            changed = true;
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
            target: Some(Target::position(order.target_x?, order.target_y?)),
            unit: (order.target_id >= 0).then_some(order.target_id),
            bullet: None,
            shoot: order.target_kind == 7,
        })
    }) else {
        crate::network::combat::aim::drive(world, out, snapshot, Default::default(), delta_ticks);
        return;
    };
    use crate::network::combat::aim::{drive, Orders, Target};
    let target = if aim.unit.is_some() || aim.bullet.is_some() {
        let current = if let Some(id) = aim.unit {
            Target::sample_unit(world, id)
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
    let order = Orders {
        target,
        logic: true,
        boost,
        shoot: aim.shoot,
        hold: false,
    };
    let result = drive(world, out, snapshot, order, delta_ticks);
    controls.entry(snapshot.id).or_default().shooting = result.shooting;
}
