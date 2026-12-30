//! Block spec tables: drills, transport, turrets, factories, logistics,
//! junctions/unloaders/reactors, bridges, mass drivers and inventory helpers.
//! The listener adapter re-exports these through crate::network::listener::*.

use crate::network::economy::*;
use crate::network::units::*;
use crate::network::world::*;

use super::{dynamic_at, frame_generated_packet};
use crate::network::wire::auth::player_team;

use std::sync::Arc;

use crate::network::buildings::construction::{base_block, project_at};
use crate::network::simulation::power::simulate_reactors_with_network;
use crate::network::wire::raw_mine_result;
use dashmap::DashMap;

pub(crate) fn drill_parameters(block: i16) -> Option<(u8, f32, i32)> {
    if !super::drilling::floor(block) {
        return None;
    }
    let s = crate::game::environment::environment(block);
    Some((
        s.tier,
        s.drill_time,
        crate::game::content::block_stats(block).item_capacity,
    ))
}

pub(crate) fn item_transport_speed(
    block: i16,
    version: crate::compat_target::SimulationVersion,
) -> Option<f32> {
    let s = crate::game::building::transport_version(block, version)?;
    match block {
        257 | 258 | 260 => Some(s.speed),
        _ => None,
    }
}

pub(crate) fn dominant_drill_ore(
    world: &DynamicWorld,
    drill: &DynamicTile,
    tier: u8,
) -> Option<(i16, u8, usize)> {
    let mut counts = std::collections::BTreeMap::<(i16, u8), usize>::new();
    let cells;
    let area = if drill.occupied.is_empty() {
        cells = crate::network::buildings::construction::block_footprint(
            world,
            drill.position,
            drill.block,
        )?;
        cells.as_slice()
    } else {
        &drill.occupied
    };
    let attr = crate::game::environment::environment(drill.block);
    for position in area {
        if let Some((item, hardness)) = raw_mine_result(world, *position) {
            if hardness <= tier && attr.drills(item, hardness) {
                *counts.entry((item, hardness)).or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .max_by_key(|((item, _), count)| {
            (
                !crate::game::content::item_stats(*item).is_some_and(|s| s.low_priority),
                *count,
                *item,
            )
        })
        .map(|((item, hardness), count)| (item, hardness, count))
}

pub(crate) fn accept_logistics_item(world: &DynamicWorld, position: i32, item: i16) -> bool {
    accept_logistics_item_from(world, position, item, None, 0)
}

pub(crate) fn accept_logistics_item_from(
    world: &DynamicWorld,
    position: i32,
    item: i16,
    source: Option<i32>,
    depth: u8,
) -> bool {
    offer(world, position, item, source, depth, true)
}

/// Read-only acceptItem. No inventory, selector, clock or team statistic
/// changes until an output is chosen and handleItem is actually called.
pub(crate) fn can_receive(
    world: &DynamicWorld,
    position: i32,
    item: i16,
    source: Option<i32>,
    depth: u8,
) -> bool {
    offer(world, position, item, source, depth, false)
}

fn offer(
    world: &DynamicWorld,
    position: i32,
    item: i16,
    source: Option<i32>,
    depth: u8,
    send: bool,
) -> bool {
    use crate::network::buildings::{bridge, junction, router};
    if depth >= 8 || !(0..22).contains(&item) {
        return false;
    }
    use crate::network::core_inventory::delivery;
    let Some(mut t) = dynamic_at(world, position) else {
        // A legacy unmodified core can exist only in the base map.
        let block = base_block(world, position);
        if !crate::game::content::is_core(block) {
            return false;
        }
        let pos = crate::network::buildings::construction::base_origin(world, position);
        if world.tiles.contains_key(&pos) {
            return false;
        }
        let team = crate::network::world::core_team_at_position(world, pos).unwrap_or(1);
        return delivery::offer(world, team, (pos, block), false, item, send);
    };
    if t.block == 409
        || t.block == 408
            && source
                .and_then(|p| dynamic_at(world, p))
                .is_some_and(|q| q.block == 409)
    {
        return false;
    }
    let key = t.position;
    if crate::game::content::is_core(t.block) {
        return delivery::offer(world, t.team, (key, t.block), false, item, send);
    }
    if let Some(core) = storage_core(world, &t) {
        return delivery::offer(world, t.team, core, true, item, send);
    }
    if matches!(t.block, 198 | 209) {
        return super::disposal::offer_item(world, &t, send);
    }
    if t.block == 413 {
        return t.enabled;
    }
    if matches!(t.block, 259 | 279)
        && !crate::network::buildings::stack::accepts(world, &t, item, source.unwrap_or(key))
    {
        return false;
    }
    if router::instant(t.block) {
        return source.is_some_and(|from| {
            router::Selector::read(&t).route(world, from, item, depth + 1, send)
        });
    }
    if is_plain_conveyor(t.block) {
        return super::transport::offer_plain_conveyor(world, t, item, source, send);
    }
    if matches!(t.block, 266 | 267)
        && source
            .and_then(|p| dynamic_at(world, p))
            .is_some_and(|s| s.team != t.team)
    {
        return false;
    }
    if t.block == 271 && valid_mass_driver_link(world, &t).is_none() {
        return false;
    }
    if matches!(t.block, 262 | 263) && !source.is_some_and(|from| bridge::accepts(world, &t, from))
    {
        return false;
    }
    let mut dir = 0;
    if matches!(t.block, 272..=277 | 280) {
        let Some(edge) =
            source.and_then(|p| crate::network::buildings::duct::admission(world, &t, item, p))
        else {
            return false;
        };
        dir = edge;
    }
    if t.block == 261 {
        let Some(origin) = source else {
            return false;
        };
        let edge = dynamic_at(world, origin)
            .as_ref()
            .and_then(|s| conveyor_facing_edge(s, key))
            .unwrap_or(origin);
        let Some(d) = tile_relative_to(edge, key) else {
            return false;
        };
        let output = offset_position(key, d);
        if dynamic_at(world, output).is_none_or(|q| q.team != t.team)
            && crate::network::world::core_team_at_position(world, output) != Some(t.team)
        {
            return false;
        }
        dir = d;
    }
    let apply = |slot: &mut DynamicTile| match slot.block {
        259 | 279 => crate::network::buildings::cargo::stack(slot, item, 1) == 1,
        261 => junction::accept(slot, dir, item, *world.game_state.simulation_time.read()),
        262 | 263 => bridge::insert(slot, item, *world.game_state.simulation_time.read()),
        266 | 267 => router::insert(slot, source, item),
        272..=277 | 280 => crate::network::buildings::duct::insert(slot, item, dir),
        _ => crate::network::buildings::cargo::add_inputs(world, slot, item, 1) == 1,
    };
    if send {
        world
            .tiles
            .get_mut(&key)
            .filter(|q| q.block == t.block && q.identity() == t.identity() && q.team == t.team)
            .is_some_and(|mut live| apply(&mut live))
    } else {
        apply(&mut t)
    }
}

pub(crate) fn simulate_junctions(world: &DynamicWorld, delta_ticks: f32) -> bool {
    crate::network::buildings::activity::advance(
        world,
        delta_ticks,
        |b| b == 261,
        |t| crate::network::buildings::junction::step(world, t, delta_ticks),
    )
}

pub(crate) fn storage_capacity(block: i16) -> Option<i32> {
    (345..=348)
        .contains(&block)
        .then(|| crate::game::content::block_stats(block).items)
}

pub(crate) fn storage_linked_to_core(world: &DynamicWorld, storage: &DynamicTile) -> bool {
    storage_core(world, storage).is_some()
}

fn storage_core(world: &DynamicWorld, storage: &DynamicTile) -> Option<(i32, i16)> {
    if !crate::game::content::block_stats(storage.block).core_merge {
        return None;
    }
    let cores = crate::network::world::team_core_snapshot(world, storage.team);
    if !cores.is_empty() {
        return cores
            .into_iter()
            .find(|core| {
                core.health > 0.
                    && crate::network::core_inventory::touches_core(&storage.occupied, core)
            })
            .map(|c| (c.position, c.block));
    }
    if storage.team != 1 || !world.cores.is_empty() {
        return None;
    }
    storage.occupied.iter().find_map(|pos| {
        (0..4).find_map(|rotation| {
            let cell = offset_position(*pos, rotation);
            let block = base_block(world, cell);
            crate::game::content::is_core(block).then(|| {
                (
                    crate::network::buildings::construction::base_origin(world, cell),
                    block,
                )
            })
        })
    })
}

pub(crate) fn simulate_unloaders(world: &DynamicWorld, delta_ticks: f32) -> bool {
    crate::network::buildings::activity::advance(
        world,
        delta_ticks,
        |b| b == 270,
        |t| crate::network::buildings::unloader::step(world, t, delta_ticks),
    )
}

pub(crate) fn valid_mass_driver_link(world: &DynamicWorld, driver: &DynamicTile) -> Option<i32> {
    let target = configured_link(driver, world.width, world.height)?;
    let (position, block, team) = project_at(world, target, |other| {
        (other.position, other.block, other.team)
    })?;
    let range = crate::game::building::driver(driver.block)?.range;
    (position != driver.position
        && block == driver.block
        && team == driver.team
        && crate::network::buildings::driver::distance(driver.position, position) <= range)
        .then_some(position)
}

pub(crate) fn move_toward_angle(current: f32, target: f32, maximum: f32) -> f32 {
    let delta = (target - current + 180.0).rem_euclid(360.0) - 180.0;
    (current + delta.clamp(-maximum, maximum)).rem_euclid(360.0)
}

pub(crate) fn angle_near(current: f32, target: f32, tolerance: f32) -> bool {
    ((target - current + 180.0).rem_euclid(360.0) - 180.0).abs() <= tolerance
}

pub(crate) fn configured_item(config: &[u8]) -> Option<i16> {
    (config.len() == 4 && config[0] == 5 && config[1] == 0)
        .then(|| i16::from_be_bytes([config[2], config[3]]))
        .filter(|item| (0..22).contains(item))
}

pub(crate) fn generator_fuel(item: i16) -> Option<(f32, f32)> {
    crate::game::production::fuel(308, item)
        .filter(|_| item >= 0)
        .map(|f| (f.efficiency, f.duration))
}

#[derive(Clone, Copy)]
pub(crate) struct FactoryRecipe {
    pub(crate) inputs: &'static [(i16, i32)],
    pub(crate) output: (i16, i32),
    pub(crate) craft_time: f32,
    pub(crate) capacity: i32,
}

/// Backwards-compatible test/domain entrypoint. Runtime callers use
/// `simulate_reactors_with_network` so overheat events can emit destruction
/// and radial-damage packets.
pub(crate) fn simulate_reactors(world: &DynamicWorld, delta_ticks: f32) -> bool {
    simulate_reactors_with_network(world, &DashMap::new(), delta_ticks)
}

pub(crate) fn factory_recipe(block: i16) -> Option<FactoryRecipe> {
    if !super::crafting::dry(block) {
        return None;
    }
    let stats = crate::game::content::block_stats(block);
    let recipe = crate::game::production::recipe(block)?;
    Some(FactoryRecipe {
        inputs: &recipe.items,
        output: *recipe.products.first()?,
        craft_time: stats.craft_time,
        capacity: stats.item_capacity,
    })
}

pub(crate) fn inventory_total(inventory: &[(i16, i32)]) -> i32 {
    inventory
        .iter()
        .map(|(_, amount)| *amount)
        .fold(0, i32::saturating_add)
}

pub(crate) fn inventory_count(inventory: &[(i16, i32)], item: i16) -> i32 {
    inventory
        .iter()
        .find_map(|(stored, amount)| (*stored == item).then_some(*amount))
        .unwrap_or(0)
}

pub(crate) fn inventory_add(inventory: &mut Vec<(i16, i32)>, item: i16, amount: i32) {
    if let Some((_, stored)) = inventory.iter_mut().find(|(stored, _)| *stored == item) {
        *stored = stored.saturating_add(amount);
    } else if amount > 0 {
        inventory.push((item, amount));
    }
}

pub(crate) fn inventory_remove(inventory: &mut Vec<(i16, i32)>, item: i16, amount: i32) -> bool {
    let Some(index) = inventory.iter().position(|(stored, _)| *stored == item) else {
        return false;
    };
    if inventory[index].1 < amount {
        return false;
    }
    inventory[index].1 -= amount;
    if inventory[index].1 == 0 {
        inventory.remove(index);
    }
    true
}

pub(crate) fn configured_link(tile: &DynamicTile, width: i32, height: i32) -> Option<i32> {
    match tile.config.as_slice() {
        [7, rest @ ..] if rest.len() >= 8 => {
            let dx = i32::from_be_bytes(rest[0..4].try_into().ok()?);
            let dy = i32::from_be_bytes(rest[4..8].try_into().ok()?);
            let x = (tile.position >> 16).checked_add(dx)?;
            let y = i32::from(tile.position as i16).checked_add(dy)?;
            ((0..width).contains(&x) && (0..height).contains(&y))
                .then_some((x << 16) | (y as u16 as i32))
        }
        [1, rest @ ..] if rest.len() >= 4 => Some(i32::from_be_bytes(rest[0..4].try_into().ok()?)),
        _ => None,
    }
}

pub(crate) fn valid_bridge_link(
    world: &DynamicWorld,
    tile: &DynamicTile,
    range: i32,
) -> Option<i32> {
    if tile.block == 298 {
        return crate::network::buildings::duct::link(world, tile);
    }
    let target = configured_link(tile, world.width, world.height)?;
    if crate::network::buildings::bridge::distance(tile.position, target)? > range {
        return None;
    }
    let (width, height) = (world.width, world.height);
    project_at(world, target, |other| {
        other.block == tile.block
            && other.team == tile.team
            && configured_link(other, width, height) != Some(tile.position)
    })?
    .then_some(target)
}

pub(crate) fn offset_position(position: i32, rotation: u8) -> i32 {
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    let (dx, dy) = match rotation % 4 {
        0 => (1, 0),
        1 => (0, 1),
        2 => (-1, 0),
        _ => (0, -1),
    };
    ((x + dx) << 16) | ((y + dy) as u16 as i32)
}

#[cfg(test)]
mod inventory_gate {
    #[test]
    fn turret_ammo_bullet_ids_are_inventoried() {
        for a in crate::game::turrets::ORDNANCE {
            assert!(
                crate::game::bullet_catalog::bullet_is_inventoried(a.bullet),
                "unregistered turret ammo {a:?}"
            );
        }
    }
}
