//! End-of-frame core loss callbacks and delayed elimination.
//!
//! A replacement in the same frame can save a team. The scheduled
//! destruction of a building belongs to that instance, while a scheduled
//! unit death also requires the unit to still belong to its old team.
use crate::{
    engine::typeio::TeamBlockPlan,
    game::{content::block_placement, within},
    network::{
        buildings::{
            construction::building_world_center, placement::neutralize_batch,
            snapshot::is_core_block,
        },
        combat::{avatar, damage_building, kill_enemy},
        economy::{can_create_unit, payload::payload_dump_world_clear},
        outbound::FrameEmit,
        units::nearby,
        wire::{
            calls::{encode_destroy_payload_frame, encode_set_teams_frame},
            encode_build_destroyed_frame,
        },
        world::{team_core_snapshot, CarriedPayload, DynamicWorld, EnemyUnit},
    },
    state::destruction::{CoreLoss, DeathEffect, TimedEffect},
};
use std::sync::atomic::Ordering;

#[cfg(test)]
mod tests;

pub(super) fn apply_losses(world: &DynamicWorld, out: &dyn FrameEmit) -> bool {
    let pending = std::mem::take(&mut world.game_state.extras.destruction.lock().lost_cores);
    let mut changed = false;
    for loss in pending {
        let team = loss.team;
        let (defeated, local, range) = {
            let rules = world.wave_rules.read();
            let pvp = rules.pvp;
            (
                pvp && rules.cleanup_dead_teams,
                loss.destroyed && !pvp && rules.core_destroy_clear && rules.is_ai_team(team),
                rules.enemy_core_build_radius,
            )
        };
        if !defeated && !local {
            continue;
        }
        let remaining = team_core_snapshot(world, team);
        if defeated && !remaining.is_empty() {
            continue;
        }
        if defeated {
            retire_team(world, out, team);
        } else {
            let candidates = buildings(world, team, Some(loss), range, &remaining);
            convert(world, out, team, candidates);
            crate::network::buildings::construction::terrain::sector::core_lost(
                world, loss, range, &remaining,
            );
        }
        changed = true;
    }
    if changed {
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
    changed
}

/// Both PvP elimination and SectorCaptureEvent retire a whole team.
/// The latter can fire with live enemy cores on a wave-count victory.
pub(crate) fn retire_team(world: &DynamicWorld, out: &dyn FrameEmit, team: u8) {
    for p in &mut world.team_build_plans.write().teams {
        if p.team == i32::from(team) {
            p.plans.clear();
        }
    }
    // Tombstone-only blueprints survive in early Oxide saves.
    for mut t in world.tiles.iter_mut() {
        if t.team == team && t.block == 0 {
            t.stored_amount = 0;
        }
    }
    let candidates = buildings(world, team, None, 0., &[]);
    for core in team_core_snapshot(world, team) {
        crate::network::combat::damage::damage_core_at(world, out, team, core.position, f32::MAX);
    }
    convert(world, out, team, candidates);
    schedule_units(world, team);
}

fn buildings(
    world: &DynamicWorld,
    team: u8,
    local: Option<CoreLoss>,
    range: f32,
    remaining: &[crate::network::world::TeamCore],
) -> Vec<nearby::Entry<(i32, i16)>> {
    let entries = nearby::building_entries(world, team);
    let tree = nearby::Index::buildings(world, &entries);
    let mut result = Vec::new();
    if let Some(loss) = local {
        if range <= 0. {
            return result;
        }
        let (x, y) = building_world_center(loss.position, loss.block);
        tree.visit_rect(
            &entries,
            [x - range, y - range, range * 2., range * 2.],
            &mut |e| {
                if within(x, y, e.x, e.y, range)
                    && !remaining.iter().any(|core| {
                        let (ox, oy) = building_world_center(core.position, core.block);
                        within(ox, oy, e.x, e.y, range)
                    })
                {
                    result.push(*e);
                }
            },
        );
    } else {
        tree.get_objects(&entries, &mut result);
    }
    result.retain(|e| !block_placement(e.value.1).privileged && !is_core_block(e.value.1));
    result
}

struct Captured {
    generation: u64,
    plan: TeamBlockPlan,
    passenger: Option<EnemyUnit>,
}

fn capture(world: &DynamicWorld, team: u8, pos: i32, block: i16) -> Option<Captured> {
    let mut plan = TeamBlockPlan {
        x: (pos >> 16) as i16,
        y: pos as i16,
        rotation: 0,
        block,
        config: vec![0],
    };
    if let Some(mut t) = world.tiles.get_mut(&pos) {
        if t.team != team || t.block != block {
            return None;
        }
        plan.rotation = i16::from(t.rotation);
        plan.config = t.config.clone();
        let passenger = if matches!(t.payload.as_deref(), Some(CarriedPayload::Unit(_))) {
            t.payload_progress = 0.;
            t.payload.take().and_then(|cargo| match *cargo {
                CarriedPayload::Unit(u) => Some(u),
                CarriedPayload::Build(_) => None,
            })
        } else {
            None
        };
        Some(Captured {
            generation: t.generation,
            plan,
            passenger,
        })
    } else {
        world
            .base_buildings
            .get(&pos)
            .filter(|b| b.team == team && b.block == block)
            .map(|_| Captured {
                generation: 0,
                plan,
                passenger: None,
            })
    }
}

fn convert(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    buildings: Vec<nearby::Entry<(i32, i16)>>,
) {
    let mut positions = Vec::with_capacity(buildings.len());
    let mut new_plans = Vec::with_capacity(buildings.len());
    for e in buildings {
        let (pos, block) = e.value;
        let Some(Captured {
            generation,
            plan,
            passenger,
        }) = capture(world, team, pos, block)
        else {
            continue;
        };
        if let Some(mut u) = passenger {
            // The server executes the dump locally before publishing
            // destroyPayload. A rejected unit was never in the group, so
            // it cannot fall, deal impact damage or count as a kill.
            if can_create_unit(world, u.team, u.unit_type)
                && payload_dump_world_clear(world, &u, u.x, u.y)
            {
                crate::network::economy::payload::launch_unit_payload(world, &mut u);
                super::super::guidance::released(world, u.id, &u);
                super::super::guidance::removed(world, &u);
                world.register_unit_group(u.id);
                if let Ok(frame) = crate::network::wire::encode::encode_unit_spawn_frame(world, &u)
                {
                    out.broadcast(frame);
                }
                if !super::unit_death(world, out, &u, false) {
                    world.unregister_unit_group(u.id);
                }
            }
            if let Ok(frame) = encode_destroy_payload_frame(pos) {
                out.broadcast(frame);
            }
        }
        {
            let mut state = world.game_state.extras.destruction.lock();
            if state.rand.next_float() < 0.2 {
                let delay = state.rand.next_float() * 360.;
                state.effects.push(TimedEffect {
                    x: e.x,
                    y: e.y,
                    delay,
                    action: DeathEffect::RetireBuilding {
                        position: pos,
                        generation,
                    },
                });
            }
        }
        // Elimination records even ordinary non-rebuildable blocks.
        new_plans.push(plan);
        positions.push(pos);
    }
    if !new_plans.is_empty() {
        // TeamData.addPlan prepends without checking for duplicates.
        // Splice once so large defeated bases take linear time.
        new_plans.reverse();
        let mut plans = world.team_build_plans.write();
        if let Some(t) = plans.teams.iter_mut().find(|e| e.team == i32::from(team)) {
            new_plans.append(&mut t.plans);
            t.plans = new_plans;
        } else {
            plans.teams.push(crate::engine::typeio::TeamPlans {
                team: i32::from(team),
                plans: new_plans,
            });
        }
    }
    for batch in positions.chunks(1000) {
        neutralize_batch(world, team, batch);
        if let Ok(frame) = encode_set_teams_frame(batch, 0) {
            out.broadcast_critical(frame);
        }
    }
}

fn schedule_units(world: &DynamicWorld, team: u8) {
    let mut ids: Vec<_> = world
        .active_unit_ids()
        .into_iter()
        .filter(|id| {
            world
                .enemies
                .get(id)
                .is_some_and(|u| u.team == team && u.health > 0.)
        })
        .collect();
    let mut players: Vec<_> = world
        .players
        .iter()
        .filter(|p| p.team == team && !p.dead && p.health > 0.)
        .map(|p| *p.key())
        .collect();
    players.sort_unstable();
    ids.extend(
        players
            .into_iter()
            .filter(|&id| avatar::body(world, id).is_some()),
    );
    let mut state = world.game_state.extras.destruction.lock();
    for id in ids {
        let delay = state.rand.next_float() * 300.;
        state.effects.push(TimedEffect {
            x: 0.,
            y: 0.,
            delay,
            action: DeathEffect::RetireUnit { team, id },
        });
    }
}

pub(super) fn retire_unit(world: &DynamicWorld, out: &dyn FrameEmit, team: u8, id: i32) {
    if world.enemies.get(&id).is_some_and(|u| u.team == team) {
        kill_enemy(world, out, id);
    } else if avatar::body(world, id).is_some_and(|u| u.team == team) {
        avatar::damage_avatar(world, out, id, f32::MAX, 0., -1, 0.);
    }
}

pub(super) fn retire_building(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    pos: i32,
    generation: u64,
) {
    let live = world.tiles.get(&pos).map_or_else(
        || generation == 0 && world.base_buildings.contains_key(&pos),
        |t| t.block != 0 && t.generation == generation,
    );
    if live && damage_building(world, pos, f32::MAX).is_some_and(|(gone, _)| gone) {
        if let Ok(frame) = encode_build_destroyed_frame(pos) {
            out.broadcast_critical(frame);
        }
    }
}
