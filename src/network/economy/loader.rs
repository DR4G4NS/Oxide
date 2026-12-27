//! Construction and ownership of a cargo loader's Manifold.
use super::{can_create_unit, continuous_liquid_efficiency, stored_liquid_amount};
use crate::network::{
    buildings::{base::set_liquid, construction::building_world_center, data::BuildingData},
    outbound::FrameEmit,
    units::{spawn_unit_world, tether},
    world::{DynamicTile, DynamicWorld},
};
use std::collections::HashMap;

const LOADER: i16 = 281;
const MANIFOLD: i16 = 62;
const BUILD_TIME: f32 = 480.;

fn input() -> (i16, f32) {
    crate::game::production::recipe(LOADER)
        .expect("cargo loader input")
        .liquids[0]
}

pub(super) fn supplied(world: &DynamicWorld, tile: &DynamicTile) -> bool {
    let (liquid, rate) = input();
    world.wave_rules.read().team_rule(tile.team).cheat
        || stored_liquid_amount(tile, liquid) > rate * tile.modifiers.time_scale * 1e-7
}

fn consume(tile: &mut DynamicTile, dt: f32, status: f32, cheat: bool) -> f32 {
    if !tile.enabled || tile.stored_amount > 0 {
        return 0.;
    }
    if cheat {
        return 1.;
    }
    let (liquid, rate) = input();
    let efficiency = status.min(continuous_liquid_efficiency(tile, liquid, rate, dt));
    if efficiency > 0. {
        let left = stored_liquid_amount(tile, liquid) - rate * (dt * efficiency);
        set_liquid(tile, liquid, left.max(0.));
    }
    efficiency
}

pub(super) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut loaders = world
        .tiles
        .iter()
        .filter(|t| t.block == LOADER)
        .map(|t| t.clone())
        .collect::<Vec<_>>();
    loaders.sort_unstable_by_key(|t| t.position);
    let mut changed = false;
    for loader in loaders {
        let key = loader.position;
        let had_unit = loader.stored_amount > 0;
        let linked = had_unit && tether::claim(world, &loader, loader.stored_amount, MANIFOLD);
        let available = !linked && can_create_unit(world, loader.team, MANIFOLD);
        let cheat = world.wave_rules.read().team_rule(loader.team).cheat;
        let status = power.get(&key).copied().unwrap_or(0.).clamp(0., 1.);
        {
            let Some(mut t) = world.tiles.get_mut(&key).filter(|t| {
                t.identity() == loader.identity()
                    && t.team == loader.team
                    && t.block == LOADER
                    && t.stored_amount == loader.stored_amount
            }) else {
                continue;
            };
            // Consumption precedes updateTile. A dead drone leaves the
            // constructor idle for one last tick before it starts again.
            let dt = delta.max(0.) * t.modifiers.time_scale;
            let efficiency = consume(&mut t, dt, status, cheat);
            changed |= t.power_stored != status
                || !matches!(t.building_data.as_deref(), Some(BuildingData::CargoLoader{efficiency:e}) if *e==efficiency);
            t.power_stored = status;
            t.building_data = Some(Box::new(BuildingData::CargoLoader { efficiency }));
            if had_unit && !linked {
                t.stored_amount = -1;
                changed = true;
            }
            if !available || efficiency <= 0. {
                continue;
            }
            t.production_progress += (dt * efficiency) / BUILD_TIME;
            changed = true;
            if t.production_progress < 1. {
                continue;
            }
        }
        let (x, y) = building_world_center(key, LOADER);
        let Some(id) = spawn_unit_world(world, MANIFOLD, loader.team, x, y, 90.) else {
            continue;
        };
        let committed = tether::claim(world, &loader, id, MANIFOLD)
            && world
                .tiles
                .get_mut(&key)
                .filter(|t| {
                    t.identity() == loader.identity()
                        && t.team == loader.team
                        && t.block == LOADER
                        && t.stored_amount <= 0
                })
                .is_some_and(|mut t| {
                    t.production_progress = 0.;
                    t.stored_amount = id;
                    true
                });
        if committed {
            tether::announce(out, key, id);
        } else {
            world.enemies.remove(&id);
            world.unregister_unit_group(id);
        }
    }
    changed
}
