//! Construction and ownership of a cargo loader's Manifold.
use super::{can_create_unit, continuous_liquid_efficiency, stored_liquid_amount};
use crate::network::{
    buildings::{base::set_liquid, construction::building_world_center, data::BuildingData},
    outbound::FrameEmit,
    units::{spawn_unit_world, tether},
    world::{DynamicTile, DynamicWorld},
};
#[cfg(test)]
use std::collections::HashMap;

const LOADER: i16 = 281;
pub(super) const MANIFOLD: i16 = 62;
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

/// The native completion callback is addressed to a tile. The empty tile
/// has no building to receive it, so progress stays full until placement.
pub(super) fn in_flight(
    w: &DynamicWorld,
    t: &mut DynamicTile,
    delta: f32,
    room: bool,
) -> (f32, bool) {
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let dt = delta * t.modifiers.time_scale;
    let efficiency = consume(t, dt, t.power_stored, cheat);
    t.building_data = Some(Box::new(BuildingData::CargoLoader { efficiency }));
    if !t.enabled && crate::game::content::block_stats(t.block).no_update_disabled {
        return (efficiency, false);
    }
    if t.stored_amount > 0 {
        if w.enemies
            .get(&t.stored_amount)
            .is_some_and(|u| u.unit_type == MANIFOLD && u.team == t.team && u.health > 0.)
        {
            return (efficiency, false);
        }
        t.stored_amount = -1;
    }
    if room {
        t.production_progress += dt * efficiency / BUILD_TIME;
    }
    (efficiency, room && t.production_progress >= 1.)
}

#[cfg(test)]
pub(super) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut loaders = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == LOADER)
        .map(|t| t.clone())
        .collect::<Vec<_>>();
    loaders.sort_unstable_by_key(|t| t.position);
    let mut changed = false;
    for loader in loaders {
        let energy = power.get(&loader.position).copied().unwrap_or(0.);
        changed |= update(world, out, loader, delta, energy);
    }
    changed
}

pub(crate) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    loader: DynamicTile,
    delta: f32,
    energy: f32,
) -> bool {
    let mut changed = false;
    let key = loader.position;
    let had_unit = loader.stored_amount > 0;
    let linked = had_unit
        && (tether::claim(world, &loader, loader.stored_amount, MANIFOLD)
            || tether::returning(world, &loader));
    let available = !linked && can_create_unit(world, loader.team, MANIFOLD);
    let cheat = world.wave_rules.read().team_rule(loader.team).cheat;
    let status = energy.clamp(0., 1.);
    {
        let Some(mut t) = world.tiles.get_mut(&key).filter(|t| {
            t.identity() == loader.identity()
                && t.team == loader.team
                && t.block == LOADER
                && t.stored_amount == loader.stored_amount
        }) else {
            return changed;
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
            return changed;
        }
        t.production_progress += (dt * efficiency) / BUILD_TIME;
        changed = true;
        if t.production_progress < 1. {
            return changed;
        }
    }
    let (x, y) = building_world_center(key, LOADER);
    let Some(id) = spawn_unit_world(world, MANIFOLD, loader.team, x, y, 90.) else {
        return changed;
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
    changed
}

#[cfg(test)]
pub(super) fn unload_points(w: &DynamicWorld, delta: f32) -> bool {
    let mut pads = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == 282)
        .map(|t| t.clone())
        .collect::<Vec<_>>();
    pads.sort_by_key(|t| (t.generation, t.position as i16, t.position >> 16));
    let mut changed = false;
    for pad in pads {
        changed |= unload(w, pad, delta);
    }
    changed
}

/// Unload one item per accumulated local tick. The stale timeout
/// runs on unscaled time and only while the bin is full.
pub(crate) fn unload(w: &DynamicWorld, mut pad: DynamicTile, delta: f32) -> bool {
    use super::inventory_total;
    use crate::network::buildings::router;
    let before = inventory_total(&pad.inventory);
    let cap = crate::game::content::block_stats(pad.block).item_capacity;
    let mut cursor = match pad.building_data.as_deref() {
        Some(BuildingData::CargoUnload { cursor }) => *cursor,
        _ => 0,
    };
    let elapsed = pad.production_progress + delta.max(0.) * pad.modifiers.time_scale;
    let rest = elapsed.fract();
    router::dump(w, &mut pad, &mut cursor, elapsed.floor() as usize);
    let sent = before != inventory_total(&pad.inventory);
    let reset = sent || before < cap;
    let timer = if reset {
        0.
    } else {
        pad.transport_progress + delta.max(0.)
    };
    let stale = f32::from(!reset && (pad.ammo_units > 0.5 || timer >= 360.));
    if !sent
        && pad.production_progress == rest
        && pad.transport_progress == timer
        && pad.ammo_units == stale
    {
        return false;
    }
    if let Some(mut live) = w
        .tiles
        .get_mut(&pad.position)
        .filter(|t| t.block == pad.block && t.team == pad.team && t.identity() == pad.identity())
    {
        live.inventory = pad.inventory;
        live.production_progress = rest;
        live.transport_progress = timer;
        live.ammo_units = stale;
        live.building_data = Some(Box::new(BuildingData::CargoUnload { cursor }));
        return true;
    }
    false
}
