use super::*;
use crate::network::units::{steering, unit_orders::waypoint};
use std::ops::ControlFlow::{self, Break, Continue};

/// MinerAI searches from the nearest core. Its two timers have independent
/// phases. Movement and mine progress do not consume weapon reload counters.
pub fn simulate_mono_mining(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    unit_id: i32,
    delta_ticks: f32,
) -> bool {
    let Some(snapshot) = world.enemies.get(&unit_id).map(|unit| unit.clone()) else {
        world.mono_mining_targets.remove(&unit_id);
        return false;
    };
    update(
        world,
        out,
        snapshot,
        delta_ticks,
        &mut terrain::LandingPass::default(),
    )
}

pub(super) fn update(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    mut snapshot: EnemyUnit,
    delta_ticks: f32,
    landings: &mut terrain::LandingPass,
) -> bool {
    let unit_id = snapshot.id;
    let dt = delta_ticks.max(0.);
    let drag = crate::network::combat::terrain_drag(world, &snapshot);
    integrate_world_velocity(world, out, &mut snapshot, dt, drag);
    if let Some(mut live) = world.enemies.get_mut(&unit_id) {
        live.elevation = snapshot.elevation;
        live.x = snapshot.x;
        live.y = snapshot.y;
        live.velocity_x = snapshot.velocity_x;
        live.velocity_y = snapshot.velocity_y;
    }
    command(world, out, &mut snapshot, dt, Some(landings))
}

pub(crate) fn descending(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    unit: &mut EnemyUnit,
    dt: f32,
) {
    command(world, out, unit, dt, None);
}

fn command(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &mut EnemyUnit,
    dt: f32,
    landings: Option<&mut terrain::LandingPass>,
) -> bool {
    use crate::network::{combat::aim::command::support::Defense, units::mining};
    let unit_id = snapshot.id;
    let Some(stats) = crate::game::unit_types::unit_stats(snapshot.unit_type) else {
        return false;
    };
    let now = *world.game_state.simulation_time.read();
    let stances = if unit_uses_command_ai(Some(world), snapshot) {
        let mut order = world
            .unit_orders
            .entry(unit_id)
            .or_insert_with(|| fresh_command_order(unit_id, 4));
        if order.stances >> 7 == 0 {
            order.stances |= 1 << 7;
        }
        order.stances
    } else {
        1 << 7
    };
    let mut target = world
        .mono_mining_targets
        .get(&unit_id)
        .map(|entry| *entry)
        .unwrap_or_else(|| {
            // The delegated MinerAI starts with its own two scan clocks.
            // The ore interval is measured from time zero.
            let (scan, item) = crate::network::units::controller_intervals(world);
            if stats.mounts > 0 {
                let mut weapons = world
                    .game_state
                    .extras
                    .weapons
                    .entry(unit_id)
                    .or_insert_with(|| crate::state::weapons::Armament::new(snapshot.unit_type));
                weapons.tracking = crate::state::weapons::Tracking {
                    scan_time: now - scan,
                    ..Default::default()
                };
            }
            crate::network::units::mining::MiningTarget {
                item_elapsed: item - dt,
                ore_elapsed: (now - dt).max(0.),
                ..Default::default()
            }
        });
    target.item_elapsed += dt;
    target.ore_elapsed += dt;
    if landings.is_some()
        && target
            .mine_tile
            .is_some_and(|tile| !mining::advance_mine_tile(world, snapshot, tile, dt))
    {
        target.mine_tile = None;
    }
    // The status pass (or the fall) already spent this turn on the
    // saved tile. Adopt the surviving beam only after that debit, so a
    // controller that clears it below also stops the next turn's work.
    let inherited = snapshot.restored_activity.as_ref().and_then(|a| a.mine);
    if let Some(tile) = inherited {
        target.mine_tile.get_or_insert(tile);
        snapshot.cancel_restored_mining();
    }
    steering::visuals(world, snapshot, target.mine_tile, dt);
    if let Some(mut live) = world.enemies.get_mut(&unit_id) {
        if inherited.is_some() {
            live.cancel_restored_mining();
        }
        live.x = snapshot.x;
        live.y = snapshot.y;
        live.rotation = snapshot.rotation;
    }
    let aim = (stats.mounts > 0).then(|| Defense::prepare(world, snapshot, now, dt, true));
    let progress = work(world, out, snapshot, stats, stances, &mut target, dt);
    world.mono_mining_targets.insert(unit_id, target);
    // A full core or an interrupted return can end movement before the
    // boost check. Finishing an ordinary search without ore still lifts.
    let worked = match progress {
        Break(changed) => changed,
        Continue(changed) => {
            let before = snapshot.elevation;
            if let Some(index) = landings.filter(|_| stats.can_boost) {
                snapshot.elevation =
                    index.next_elevation(world, snapshot, stats.boost_when_mining, dt);
                if let Some(mut live) = world.enemies.get_mut(&unit_id) {
                    live.elevation = snapshot.elevation;
                }
            }
            changed || snapshot.elevation != before
        }
    };
    // MinerAI inherits AIController.shouldFire, independently of the
    // parent's hold-fire stance. It follows the ore while aiming.
    let fired = aim.is_some_and(|a| a.fire(world, out, snapshot, false));
    worked || fired
}

fn work(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &mut EnemyUnit,
    stats: &crate::game::unit_types::UnitStats,
    stances: u32,
    target: &mut crate::network::units::mining::MiningTarget,
    dt: f32,
) -> ControlFlow<bool, bool> {
    let unit_id = snapshot.id;
    let team = snapshot.team;
    let rate = crate::network::units::mining::mine_rate(world, team, stats);
    let Some((core_pos, core_x, core_y)) =
        crate::network::units::mining::nearest_mining_core(world, snapshot)
    else {
        return Break(false);
    };
    if rate <= 0.0 || stats.mine_tier < 0 {
        return Break(false);
    }
    let stack = |unit: &EnemyUnit| unit.items.iter().copied().find(|&(_, amount)| amount > 0);
    let (carried_item, carried_amount) = world
        .enemies
        .get(&unit_id)
        .map_or_else(|| stack(snapshot), |unit| stack(&unit))
        .unwrap_or((-1, 0));
    if target.returning {
        target.mine_tile = None;
        if carried_amount == 0 {
            target.returning = false;
            return Break(false);
        }
        steering::circle(world, snapshot, (core_x, core_y), stats.range / 1.8, dt);
        waypoint::commit(world, snapshot);
        if !crate::game::within(snapshot.x, snapshot.y, core_x, core_y, stats.range) {
            return Continue(true);
        }
        let accepted = crate::network::core_inventory::delivery::at_core(
            world,
            team,
            core_pos,
            carried_item,
            carried_amount,
            true,
        );
        target.returning = false;
        snapshot.clear_stack();
        if let Some(mut unit) = world.enemies.get_mut(&unit_id) {
            unit.clear_stack();
        }
        if accepted > 0 {
            if let Ok(frame) = crate::network::wire::encode_transfer_item_to_frame(
                unit_id,
                carried_item,
                carried_amount,
                snapshot.x,
                snapshot.y,
                core_pos,
            ) {
                out.broadcast(frame);
            }
        }
        return Continue(true);
    }
    if target.item_elapsed >= 240.0 || target.item.is_none() {
        if target.item_elapsed >= 240.0 {
            target.item_elapsed = 0.0;
        }
        target.item = miner_target_item(world, stats, team, stances);
    }
    if target.item.is_some_and(|item| {
        let max = crate::network::core_inventory::delivery::max_accepted(world, team);
        items_for_team(world, team)
            .get(item as usize)
            .copied()
            .unwrap_or(0)
            >= max
    }) {
        target.mine_tile = None;
        snapshot.clear_stack();
        if let Some(mut unit) = world.enemies.get_mut(&unit_id) {
            unit.clear_stack();
        }
        return Break(carried_amount > 0);
    }
    // A full load must go back even if the last ore has disappeared.
    if carried_amount >= stats.item_capacity
        || (carried_amount > 0 && target.item.is_some_and(|item| carried_item != item))
    {
        target.returning = true;
        return Continue(true);
    }
    if target.ore_elapsed >= 60.0 {
        target.ore_elapsed = 0.0;
        if let Some(item) = target.item {
            let index = crate::network::units::mining::ore_index(world);
            target.ore = if stats.mine_floor {
                index.closest(core_x, core_y, item, false)
            } else {
                None
            };
            if target.ore.is_none() && stats.mine_walls {
                target.ore = index.closest(core_x, core_y, item, true);
            }
        }
    }
    // A pending ore search does not cancel a valid beam. In particular
    // the first scan can be sixty turns after loading a native map.
    let Some(pos) = target.ore else {
        return Continue(false);
    };
    let (tx, ty) = ((pos >> 16) as f32 * 8.0, pos as i16 as f32 * 8.0);
    let drop = crate::network::units::mining::unit_mine_result(world, stats, pos)
        .filter(|_| crate::game::within(tx, ty, snapshot.x, snapshot.y, stats.mine_range));
    if drop.is_some() {
        target.mine_tile = Some(pos);
    }
    let flying = snapshot.elevation >= 0.09;
    steering::approach(
        world,
        snapshot,
        (tx, ty),
        stats.mine_range / 2.,
        20.,
        flying,
        dt,
    );
    waypoint::commit(world, snapshot);
    Continue(true)
}

pub(crate) fn miner_target_item(
    world: &DynamicWorld,
    stats: &crate::game::unit_types::UnitStats,
    team: u8,
    stances: u32,
) -> Option<i16> {
    let stored = items_for_team(world, team);
    let selected = if stances & (1 << 7) != 0 {
        stats.mine_items
    } else {
        stances >> 8
    };
    let index = crate::network::units::mining::ore_index(world);
    // Arc Seq.min replaces its selection on equal scores. The last tied item wins.
    (0..crate::network::core_inventory::ITEM_COUNT as i16)
        .rev()
        .filter(|&item| selected & (1 << item) != 0 && index.can_mine(stats, item))
        .min_by_key(|&item| stored.get(item as usize).copied().unwrap_or(0))
}

#[cfg(test)]
pub(crate) fn mono_target_item(world: &DynamicWorld, team: u8) -> Option<i16> {
    miner_target_item(
        world,
        crate::game::unit_types::unit_stats(MONO.unit_type)?,
        team,
        1 << 7,
    )
}
