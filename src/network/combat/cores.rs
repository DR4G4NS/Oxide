//! Destruction can transfer a core before the round checks for a winner.
//! The reliable SetTile arrives on the following clock update. It builds
//! a second instance, so the provisional shield ends at that boundary.
use super::{destruction, enemy};
use crate::{
    network::{
        buildings::{
            construction::{replacement::set_network_block, terrain},
            health, placement, plans,
        },
        core_inventory::storage,
        economy::{building_center, inventory::items_for_owner},
        outbound::FrameEmit,
        wire::{calls::encode_set_tile_frame, encode_build_destroyed_frame},
        world::{register_team_core, team_core_snapshot, DynamicTile, DynamicWorld, TeamCore},
    },
    state::destruction::{CoreAttacker, DeathEffect, TimedEffect},
};
use std::sync::atomic::Ordering;

#[cfg(test)]
mod tests;

enum Hit {
    From(Option<u8>, f32),
    Bare(f32),
    Destroy,
}

pub(super) fn strike(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    pos: i32,
    from: Option<u8>,
    damage: f32,
) -> bool {
    apply(world, out, team, pos, Hit::From(from, damage))
}

pub(super) fn bare(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    pos: i32,
    damage: f32,
) -> bool {
    apply(world, out, team, pos, Hit::Bare(damage))
}

/// Fire and liquid damage have no team parameter. Keep the owner and
/// queued destruction on the core path, including map-native structures.
pub(crate) fn environmental(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    pos: i32,
    amount: f32,
) -> bool {
    let owner = world
        .tiles
        .get(&pos)
        .map(|t| (t.team, t.block))
        .or_else(|| world.base_buildings.get(&pos).map(|t| (t.team, t.block)));
    if let Some((team, _)) = owner.filter(|&(_, block)| crate::game::content::is_core(block)) {
        bare(world, out, team, pos, amount);
        true
    } else {
        false
    }
}

/// Direct logic assignment to zero calls buildDestroyed without a
/// damage multiplier, a healthChanged notification or a shield test.
pub(crate) fn destroy(world: &DynamicWorld, out: &dyn FrameEmit, team: u8, pos: i32) -> bool {
    apply(world, out, team, pos, Hit::Destroy)
}

fn apply(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    target_position: i32,
    hit: Hit,
) -> bool {
    let cores = team_core_snapshot(world, team);
    let primary = cores
        .first()
        .map(|core| core.position)
        .unwrap_or(world.core_position);
    let target = cores
        .iter()
        .find(|core| core.position == target_position)
        .copied();
    if target.is_none()
        && !(team == 1 && target_position == world.core_position && cores.is_empty())
    {
        return false;
    }
    let previous = if team == 1 && target_position == primary {
        *world.game_state.core_health.read()
    } else {
        target.map(|core| core.health).unwrap_or(0.0)
    };
    if previous <= 0.0 {
        return false;
    }
    let block = target.map(|core| core.block).unwrap_or(339);

    if let Hit::From(source, _) = hit {
        let mut state = world.game_state.extras.destruction.lock();
        if state.core_hits.get(&target_position) == Some(&CoreAttacker::Captured) {
            return false;
        }
        if let Some(other) = source.filter(|&s| s != team) {
            state
                .core_hits
                .insert(target_position, CoreAttacker::Team(other));
        }
    }
    let health = match hit {
        Hit::Destroy => 0.,
        Hit::Bare(damage) | Hit::From(_, damage) => {
            let health_multiplier = {
                let rules = world.wave_rules.read();
                rules.block_health_multiplier * rules.team_rule(team).block_health_multiplier
            };
            world
                .building_last_damage
                .insert(target_position, *world.game_state.simulation_time.read());
            let effective = if health_multiplier.abs() <= 0.000001 {
                previous + 1.0
            } else {
                damage / health_multiplier
            };
            (previous - effective).max(0.0)
        }
    };
    if !world.cores.contains_key(&team) {
        register_team_core(
            world,
            team,
            TeamCore {
                position: target_position,
                block,
                health,
                max_health: world.core_max_health,
            },
        );
    }

    if matches!(hit, Hit::Destroy) {
        health::set_core(world, team, target_position, 0.);
    } else {
        health::assign_core(world, team, target_position, health);
    }
    world.persistence_dirty.store(true, Ordering::Relaxed);
    if health > 0. {
        return false;
    }
    remove(world, out, team, target_position, block, cores.len());
    true
}

fn remove(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    position: i32,
    block: i16,
    count: usize,
) {
    let (capture, spawn) = {
        let r = world.wave_rules.read();
        (
            r.core_capture,
            team == r.wave_team
                && count <= 1
                && r.details
                    .sector
                    .as_deref()
                    .is_some_and(|id| id.starts_with("serpulo-")),
        )
    };
    crate::network::simulation::statistics::destroyed(world, team, block);
    if spawn && world.enemy_spawns.read().is_empty() {
        terrain::overlay(world, position, 1);
    }
    let owner = if capture {
        match world
            .game_state
            .extras
            .destruction
            .lock()
            .core_hits
            .get(&position)
        {
            Some(CoreAttacker::Team(source)) => *source,
            _ => 0,
        }
    } else {
        // A regular core can detonate its shared item module. A captured
        // core makes a cosmetic explosion, with no stored explosives.
        if world.wave_rules.read().damage_explosions {
            let inventory = items_for_owner(&world.game_state, team)
                .into_iter()
                .enumerate()
                .filter(|&(_, count)| count > 0)
                .map(|(id, count)| (id as i16, count))
                .collect();
            destruction::building_death(
                world,
                &DynamicTile {
                    block,
                    team,
                    position,
                    inventory,
                    ..Default::default()
                },
            );
        }
        0
    };
    let tile = world.tiles.get(&position).map(|tile| tile.clone());
    if let Some(tile) = tile {
        placement::teardown_building_in_place(world, position);
        plans::destroyed(world, enemy::dynamic_building_tombstone(&tile));
    } else if let Some((_, base)) = world.base_buildings.remove(&position) {
        plans::destroyed(world, enemy::base_building_tombstone(&base));
    }
    world.base_buildings.remove(&position);
    storage::core_destroyed(world, team, position);
    if capture {
        set_network_block(world, position, block, owner);
        let (x, y) = building_center(position, block);
        let mut state = world.game_state.extras.destruction.lock();
        state.core_hits.insert(position, CoreAttacker::Captured);
        state.effects.push(TimedEffect {
            x,
            y,
            delay: 0.,
            action: DeathEffect::PublishCore {
                position,
                block,
                owner,
            },
        });
    }
    if let Ok(frame) = encode_build_destroyed_frame(position) {
        out.broadcast(frame);
    }
    crate::network::simulation::outcome::check(world, out, None);
}

pub(super) fn publish(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    position: i32,
    block: i16,
    owner: u8,
) {
    set_network_block(world, position, block, owner);
    if let Ok(frame) = encode_set_tile_frame(position, block, owner, 0) {
        out.broadcast(frame);
    }
}
