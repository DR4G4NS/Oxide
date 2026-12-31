//! Player mining is a unit update. Packets change the target but do not
//! advance the timer, award items or flush pending transfers.
use super::{mine_cost, nearest_mining_core, unit_mine_result, MINED_ITEM_DELAY};
use crate::{
    game::{unit_types::unit_stats, within},
    network::{
        buildings::plans::active_build_target,
        outbound::FrameEmit,
        wire::{auth::player_team, encode_transfer_item_to_frame},
        world::{ControlledUnit, DynamicWorld, EnemyUnit, SessionPlayer, UnitAuthority},
    },
    state::game_state::MinedItem,
};

fn body(world: &DynamicWorld, actor: &SessionPlayer) -> Option<EnemyUnit> {
    if world
        .players
        .get(&actor.unit_id)
        .is_some_and(|p| p.dead || p.health <= 0.)
    {
        return None;
    }
    match actor.controlled_unit {
        ControlledUnit::Building(_) => None,
        ControlledUnit::Standard(id) => world
            .enemies
            .get(&id)
            .filter(|u| {
                u.health > 0.
                    && u.authority
                        == UnitAuthority::Player {
                            player_id: actor.id,
                        }
            })
            .map(|u| u.clone()),
        ControlledUnit::Core => {
            let team = player_team(world, actor);
            let mut unit = EnemyUnit {
                id: actor.unit_id,
                unit_type: crate::network::combat::avatar::session_kind(world, actor, team),
                x: actor.x,
                y: actor.y,
                team,
                mine_progress: actor.mining_progress,
                ..Default::default()
            };
            if let Some(queue) = world
                .strategy
                .player_plans
                .get(&actor.unit_id)
                .filter(|q| q.player == actor.id && q.body == actor.unit_id.into())
            {
                unit.update_building = queue.updating;
                unit.build_plans.extend(queue.plans.first().cloned());
            }
            Some(unit)
        }
    }
}

fn set_timer(world: &DynamicWorld, actor: &SessionPlayer, progress: f32, stop: bool) -> bool {
    let Some(mut live) = world.player_sessions.get_mut(&actor.unit_id).filter(|s| {
        s.id == actor.id
            && s.controlled_unit == actor.controlled_unit
            && s.mining_position == actor.mining_position
    }) else {
        return false;
    };
    live.mining_progress = progress;
    if stop {
        live.mining_position = None;
    }
    drop(live);
    if let Some(id) = actor.controlled_unit.standard_id() {
        let Some(mut unit) = world.enemies.get_mut(&id).filter(|u| {
            u.authority
                == UnitAuthority::Player {
                    player_id: actor.id,
                }
        }) else {
            return false;
        };
        unit.mine_progress = progress;
    }
    true
}

fn set_stack(actor: &mut SessionPlayer, item: i16, amount: i32) {
    actor.carried_item = item;
    actor.carried_amount = amount;
}

fn mirror_stack(world: &DynamicWorld, id: i32, player: i32, item: i16, amount: i32) {
    let session_id = world
        .player_sessions
        .iter()
        .find(|s| s.id == player && s.controlled_unit.standard_id() == Some(id))
        .map(|s| s.unit_id);
    if let Some(key) = session_id {
        if let Some(mut actor) = world
            .player_sessions
            .get_mut(&key)
            .filter(|s| s.id == player && s.controlled_unit.standard_id() == Some(id))
        {
            set_stack(&mut actor, item, amount);
        }
    }
}

/// Delayed additions target the body from which the beam originated.
/// A takeover while the item is airborne changes only the session mirror.
pub(super) fn receive(world: &DynamicWorld, transfer: MinedItem) -> bool {
    let MinedItem {
        unit_id: id,
        item,
        avatar,
        ..
    } = transfer;
    if let Some(owner) = avatar {
        let Some(actor) = world
            .player_sessions
            .get(&id)
            .filter(|p| p.id == owner && p.controlled_unit == ControlledUnit::Core)
            .map(|p| p.clone())
        else {
            return false;
        };
        let Some(unit) = body(world, &actor) else {
            return false;
        };
        let Some(stats) = unit_stats(unit.unit_type) else {
            return false;
        };
        let Some(mut live) = world
            .player_sessions
            .get_mut(&id)
            .filter(|s| s.id == owner && s.controlled_unit == ControlledUnit::Core)
        else {
            return false;
        };
        let old = if live.carried_item == item {
            live.carried_amount
        } else {
            0
        };
        set_stack(
            &mut live,
            item,
            old.saturating_add(1).min(stats.item_capacity),
        );
    } else {
        // The delayed callback still addresses a killed aircraft until
        // impact. Receiving an item does not restore its controller.
        let add = |unit: &mut EnemyUnit| {
            let stats = unit_stats(unit.unit_type)?;
            let old = unit
                .items
                .iter()
                .find(|&&(held, _)| held == item)
                .map_or(0, |entry| entry.1);
            let amount = old.saturating_add(1).min(stats.item_capacity);
            let owner = unit.authority;
            unit.set_stack(item, amount);
            Some((owner, amount))
        };
        let result = if let Some(mut unit) = world.enemies.get_mut(&id) {
            add(&mut unit)
        } else {
            world
                .game_state
                .extras
                .destruction
                .lock()
                .wrecks
                .iter_mut()
                .find(|w| w.unit.id == id)
                .and_then(|w| add(&mut w.unit))
        };
        let Some((owner, amount)) = result else {
            return false;
        };
        if let UnitAuthority::Player { player_id } = owner {
            mirror_stack(world, id, player_id, item, amount);
        }
    }
    true
}

pub(crate) fn tick(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    s: &SessionPlayer,
    delta: f32,
) -> bool {
    let Some(pos) = s.mining_position else {
        return false;
    };
    let Some(u) = body(world, s) else {
        return false;
    };
    let Some(stats) = unit_stats(u.unit_type) else {
        return false;
    };
    let x = (pos >> 16) as f32 * 8.;
    let y = pos as i16 as f32 * 8.;
    let Some((item, hardness)) =
        unit_mine_result(world, stats, pos).filter(|_| within(u.x, u.y, x, y, stats.mine_range))
    else {
        return set_timer(world, s, 0., true);
    };
    if active_build_target(world, &u).is_some() {
        return false;
    }
    let scale = {
        let rules = world.wave_rules.read();
        rules.unit_mine_speed_multiplier * rules.team_rule(u.team).unit_mine_speed_multiplier
    };
    let added = delta * stats.mine_speed * scale;
    let progress = u.mine_progress + added;
    let ready = progress >= mine_cost(stats, hardness);
    if !set_timer(world, s, if ready { 0. } else { progress }, false) {
        return false;
    }
    super::sample_mining(world, added);
    if !ready {
        return false;
    }
    crate::network::simulation::campaign::mined(world, u.team, item);
    let deposit = nearest_mining_core(world, &u)
        .filter(|&(_, cx, cy)| within(u.x, u.y, cx, cy, 220.))
        .filter(|&(pos, _, _)| {
            let _transaction = world.persistence_lock.lock();
            crate::network::core_inventory::delivery::at_core(world, u.team, pos, item, 1, false)
                == 1
        });
    let accepts =
        s.carried_amount == 0 || (s.carried_item == item && s.carried_amount < stats.item_capacity);
    if deposit.is_none() && !accepts {
        return set_timer(world, s, 0., true);
    }
    let (sx, sy) = super::transfer_origin(world, x, y);
    if let Some((core, _, _)) = deposit {
        // addItem clamps a full matching stack before transferItemTo
        // removes the delivered piece.
        if s.carried_item == item && s.carried_amount >= stats.item_capacity {
            let amount = (stats.item_capacity - 1).max(0);
            let mut live = world.player_sessions.get_mut(&s.unit_id).filter(|p| {
                p.id == s.id
                    && p.controlled_unit == s.controlled_unit
                    && p.carried_item == item
                    && p.carried_amount == s.carried_amount
            });
            if let Some(actor) = live.as_mut() {
                set_stack(actor, item, amount);
            }
            let copy = live.as_deref().cloned();
            drop(live);
            if let Some(actor) = copy {
                crate::network::wire::transfer::store_controlled_stack(world, &actor);
            }
        }
        if let Ok(frame) = encode_transfer_item_to_frame(u.id, item, 1, sx, sy, core) {
            out.broadcast(frame);
        }
    } else {
        world
            .game_state
            .extras
            .pending_mined_items
            .lock()
            .push(MinedItem {
                unit_id: u.id,
                item,
                remaining: MINED_ITEM_DELAY,
                avatar: (s.controlled_unit == ControlledUnit::Core).then_some(s.id),
            });
    }
    true
}

/// Isolated mining comparisons without movement or a unit group.
#[cfg(test)]
pub(crate) fn simulate(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let mut players: Vec<_> = world
        .player_sessions
        .iter()
        .filter(|p| p.mining_position.is_some())
        .map(|p| p.clone())
        .collect();
    players.sort_by_key(|p| p.unit_id);
    let mut changed = false;
    for player in players {
        changed |= tick(world, out, &player, delta.max(0.));
    }
    changed
}
