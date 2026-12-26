//! Block spec tables: drills, transport, turrets, factories, logistics,
//! junctions/unloaders/reactors, bridges, mass drivers and inventory helpers.
//! The listener adapter re-exports these through crate::network::listener::*.

use crate::network::economy::*;
use crate::network::units::*;
use crate::network::world::*;

use super::{dynamic_at, frame_generated_packet};
use crate::network::wire::auth::player_team;

use std::sync::Arc;

use crate::network::buildings::construction::base_block;
use crate::network::buildings::reactor;
use crate::network::economy::payload::constructor_item_capacity;
use crate::network::simulation::power::simulate_reactors_with_network;
use crate::network::wire::raw_mine_result;
use dashmap::DashMap;

pub(crate) fn drill_parameters(block: i16) -> Option<(u8, f32, i32)> {
    match block {
        325 => Some((2, 600.0, 10)),
        326 => Some((3, 400.0, 10)),
        327 => Some((4, 280.0, 10)),
        328 => Some((5, 280.0, 20)),
        337 => Some((6, 720.0, 40)),
        338 => Some((7, 281.25, 60)),
        _ => None,
    }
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
    for position in &drill.occupied {
        if let Some((item, hardness)) = raw_mine_result(world, *position) {
            if hardness <= tier {
                *counts.entry((item, hardness)).or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .max_by_key(|((item, _), count)| (*count, std::cmp::Reverse(*item)))
        .map(|((item, hardness), count)| (item, hardness, count))
}

pub(crate) fn dump_drill_item(world: &DynamicWorld, key: i32) -> bool {
    let Some(drill) = world.tiles.get(&key).map(|tile| tile.clone()) else {
        return false;
    };
    if drill.stored_amount <= 0 {
        return false;
    }
    let mut targets = Vec::new();
    for position in &drill.occupied {
        for rotation in 0..4 {
            let target = offset_position(*position, rotation);
            if !drill.occupied.contains(&target) && !targets.contains(&target) {
                targets.push(target);
            }
        }
    }
    if !targets
        .into_iter()
        .any(|target| accept_logistics_item_from(world, target, drill.stored_item, Some(key), 0))
    {
        return false;
    }
    if let Some(mut drill) = world.tiles.get_mut(&key) {
        drill.stored_amount -= 1;
        if drill.stored_amount == 0 {
            drill.stored_item = -1;
        }
    }
    true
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

fn offer_core(world: &DynamicWorld, team: u8, item: i16, send: bool) -> bool {
    if send {
        return crate::network::core_inventory::deposit_core_items(world, team, item, 1) == 1;
    }
    let cap = crate::network::core_inventory::core_item_capacity(world, team);
    cap > 0
        && (world.wave_rules.read().core_incinerates
            || items_for_team(world, team)
                .get(item as usize)
                .copied()
                .unwrap_or(0)
                < cap)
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
    if matches!(base_block(world, position), 339..=344) {
        let team = crate::network::world::core_team_at_position(world, position).unwrap_or(1);
        return offer_core(world, team, item, send);
    }
    let Some(mut t) = dynamic_at(world, position) else {
        return false;
    };
    let key = t.position;
    if matches!(t.block, 339..=344) || storage_linked_to_core(world, &t) {
        return offer_core(world, t.team, item, send);
    }
    if matches!(t.block, 198 | 413) {
        return t.enabled;
    }
    if matches!(t.block, 259 | 279 | 272..=277 | 280) {
        let from = source.unwrap_or(position);
        if !duct_accept_item(world, key, item, from) {
            return false;
        }
        if send {
            duct_store_item(world, key, item);
        }
        return true;
    }
    if router::instant(t.block) {
        return source.is_some_and(|from| router::route(world, &t, from, item, depth + 1, send));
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
        261 => junction::accept(slot, dir, item, *world.game_state.simulation_time.read()),
        262 | 263 => bridge::insert(slot, item, *world.game_state.simulation_time.read()),
        266 | 267 => router::insert(slot, source, item),
        _ => insert_inventory(world, slot, item),
    };
    if send {
        world
            .tiles
            .get_mut(&key)
            .filter(|q| q.block == t.block && q.generation == t.generation)
            .is_some_and(|mut live| apply(&mut live))
    } else {
        apply(&mut t)
    }
}

fn insert_inventory(world: &DynamicWorld, target: &mut DynamicTile, item: i16) -> bool {
    if matches!(target.block, 271 | 408) {
        if inventory_total(&target.inventory)
            >= crate::game::content::block_stats(target.block).item_capacity
        {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if let Some(capacity) = storage_capacity(target.block) {
        if inventory_count(&target.inventory, item) >= capacity {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if crate::game::turrets::turret(target.block).is_some() {
        return crate::network::buildings::turret::insert(target, item);
    }
    if let Some(s) = crate::game::building::projector(target.block) {
        if !s.items().any(|id| id == item)
            || inventory_count(&target.inventory, item)
                >= crate::game::content::block_stats(target.block).item_capacity
        {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if target.block == FORCE_PROJECTOR_BLOCK {
        if item != 11 || inventory_total(&target.inventory) >= 10 {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if target.block == REGEN_PROJECTOR_BLOCK {
        if item != 11 || inventory_total(&target.inventory) >= 10 {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if target.block == 308 {
        if generator_fuel(item).is_none() || inventory_total(&target.inventory) >= 10 {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if target.block == 315 {
        if item != reactor::THORIUM_ITEM
            || inventory_count(&target.inventory, item) >= reactor::ITEM_CAPACITY
        {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if target.block == 316 {
        if item != 14 || inventory_total(&target.inventory) >= 10 {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if let Some(plan) = unit_factory_recipe(target.block, &target.config) {
        let rules = world.wave_rules.read();
        let cost_multiplier =
            rules.unit_cost_multiplier.max(0.) * rules.team_rule(target.team).unit_cost_multiplier;
        let capacity = (unit_factory_item_capacity(target.block, item) as f32 * cost_multiplier)
            .round() as i32;
        if capacity == 0
            || !plan
                .requirements
                .iter()
                .any(|(accepted, _)| *accepted == item)
            || inventory_count(&target.inventory, item) >= capacity
        {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if let Some(recipe) = reconstructor_recipe(target.block) {
        let rules = world.wave_rules.read();
        let cost_multiplier =
            rules.unit_cost_multiplier.max(0.) * rules.team_rule(target.team).unit_cost_multiplier;
        let capacity = (reconstructor_item_capacity(target.block, item) as f32
            * cost_multiplier.max(0.0))
        .round() as i32;
        if capacity == 0
            || !recipe.items.iter().any(|(accepted, _)| *accepted == item)
            || inventory_count(&target.inventory, item) >= capacity
        {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if matches!(target.block, 406 | 407) {
        let capacity = constructor_item_capacity(target.block, &target.config, item);
        if capacity == 0 || inventory_count(&target.inventory, item) >= capacity {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    if let Some(recipe) = factory_recipe(target.block) {
        if !recipe.inputs.iter().any(|(accepted, _)| *accepted == item)
            || inventory_total(&target.inventory) >= recipe.capacity
        {
            return false;
        }
        inventory_add(&mut target.inventory, item, 1);
        return true;
    }
    let Some(recipe) = liquid_factory_recipe(target.block) else {
        return false;
    };
    if !recipe
        .item_inputs
        .iter()
        .any(|(accepted, _)| *accepted == item)
        || inventory_total(&target.inventory) >= recipe.item_capacity
    {
        return false;
    }
    inventory_add(&mut target.inventory, item, 1);
    true
}

pub(crate) fn simulate_junctions(world: &DynamicWorld, delta_ticks: f32) -> bool {
    crate::network::buildings::junction::advance(world, delta_ticks)
}

pub(crate) fn storage_capacity(block: i16) -> Option<i32> {
    (345..=348)
        .contains(&block)
        .then(|| crate::game::content::block_stats(block).items)
}

pub(crate) fn storage_linked_to_core(world: &DynamicWorld, storage: &DynamicTile) -> bool {
    if !matches!(storage.block, 345 | 346) {
        return false;
    }
    let cores = crate::network::world::team_core_snapshot(world, storage.team);
    if !cores.is_empty() {
        return cores.iter().any(|core| {
            core.health > 0.0
                && crate::network::core_inventory::touches_core(&storage.occupied, core)
        });
    }
    // Some legacy maps provide the core only through base terrain.
    storage.team == 1
        && world.cores.is_empty()
        && storage.occupied.iter().any(|occupied| {
            (0..4).any(|rotation| {
                matches!(
                    base_block(world, offset_position(*occupied, rotation)),
                    339..=344
                )
            })
        })
}

pub(crate) fn simulate_unloaders(world: &DynamicWorld, delta_ticks: f32) -> bool {
    const UNLOAD_TIME: f32 = 60.0 / 11.0;
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block == 270)
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let ready = if let Some(mut unloader) = world.tiles.get_mut(&key) {
            unloader.transport_progress += delta_ticks;
            if unloader.transport_progress >= UNLOAD_TIME {
                unloader.transport_progress %= UNLOAD_TIME;
                true
            } else {
                false
            }
        } else {
            false
        };
        if !ready {
            continue;
        }
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        let neighbors: Vec<_> = (0..4)
            .map(|rotation| offset_position(key, rotation))
            .collect();
        let selected = configured_item(&snapshot.config);
        let start = selected.unwrap_or_else(|| (snapshot.stored_item + 1).rem_euclid(22));
        let candidates: Vec<_> = if selected.is_some() {
            vec![start]
        } else {
            (0..22)
                .map(|offset| (start + offset).rem_euclid(22))
                .collect()
        };
        let mut transferred = false;
        for item in candidates {
            for provider_position in &neighbors {
                let provider = dynamic_at(world, *provider_position);
                let provider_is_core = matches!(base_block(world, *provider_position), 339..=344);
                let available = if provider_is_core {
                    // The unloader pulls from ITS OWN team's core inventory.
                    items_for_team(world, snapshot.team)
                        .get(item as usize)
                        .is_some_and(|amount| *amount > 0)
                } else {
                    provider.as_ref().is_some_and(|tile| {
                        inventory_count(&tile.inventory, item) > 0
                            || (tile.stored_item == item && tile.stored_amount > 0)
                    })
                };
                if !available {
                    continue;
                }
                for receiver in &neighbors {
                    if receiver == provider_position
                        || (provider_is_core
                            && dynamic_at(world, *receiver)
                                .is_some_and(|tile| storage_linked_to_core(world, &tile)))
                    {
                        continue;
                    }
                    if !accept_logistics_item_from(world, *receiver, item, Some(key), 0) {
                        continue;
                    }
                    if provider_is_core {
                        if let Some(amount) =
                            items_for_team_mut(world, snapshot.team).get_mut(item as usize)
                        {
                            *amount -= 1;
                        }
                    } else if let Some(provider) = provider {
                        if let Some(mut tile) = world.tiles.get_mut(&provider.position) {
                            if !inventory_remove(&mut tile.inventory, item, 1)
                                && tile.stored_item == item
                                && tile.stored_amount > 0
                            {
                                tile.stored_amount -= 1;
                                if tile.stored_amount == 0 {
                                    tile.stored_item = -1;
                                }
                            }
                        }
                    }
                    if selected.is_none() {
                        if let Some(mut unloader) = world.tiles.get_mut(&key) {
                            unloader.stored_item = item;
                        }
                    }
                    transferred = true;
                    changed = true;
                    break;
                }
                if transferred {
                    break;
                }
            }
            if transferred {
                break;
            }
        }
        if !transferred {
            if let Some(mut unloader) = world.tiles.get_mut(&key) {
                unloader.transport_progress = UNLOAD_TIME;
            }
        }
    }
    changed
}

pub(crate) fn valid_mass_driver_link(world: &DynamicWorld, driver: &DynamicTile) -> Option<i32> {
    let target = configured_link(driver, world.width, world.height)?;
    let other = dynamic_at(world, target)?;
    let x = (driver.position >> 16) as i16 as f32;
    let y = driver.position as i16 as f32;
    let tx = (other.position >> 16) as i16 as f32;
    let ty = other.position as i16 as f32;
    (other.position != driver.position
        && other.block == 271
        && other.team == driver.team
        && (tx - x).hypot(ty - y) <= 55.0)
        .then_some(other.position)
}

pub(crate) fn mass_driver_state(world: &DynamicWorld, driver: &DynamicTile) -> u8 {
    // Official DriverState transitions (MassDriverBuild.updateTile, 158.1):
    // accepting (1) while the driver expects incoming items and has at least
    // minDistribute capacity; shooting (2) ONLY while a shot is firing
    // (rotation sweep + bolt flight); idle (0) otherwise. The legacy port
    // returned 2 whenever a link existed, so the client hid the launcher
    // sprite and never showed the idle/accepting animations.
    if !driver.mass_driver_waiting.is_empty() && 120 - inventory_total(&driver.inventory) >= 10 {
        1
    } else if valid_mass_driver_link(world, driver).is_some()
        && driver.production_progress > 100.0
        && !driver.inventory.is_empty()
    {
        // Recent shot: the cooldown (200 ticks) is still in its first half.
        2
    } else {
        0
    }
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
    match item {
        5 => Some((1.0, 1.0)),
        13 => Some((1.15, 1.0)),
        15 => Some((1.4, 3.0)),
        _ => None,
    }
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
    let recipe = match block {
        181 => FactoryRecipe {
            inputs: &[(5, 2)],
            output: (3, 1),
            craft_time: 90.0,
            capacity: 10,
        },
        183 => FactoryRecipe {
            inputs: &[(5, 1), (4, 2)],
            output: (9, 1),
            craft_time: 40.0,
            capacity: 10,
        },
        184 => FactoryRecipe {
            inputs: &[(5, 4), (4, 6), (15, 1)],
            output: (9, 8),
            craft_time: 90.0,
            capacity: 30,
        },
        185 => FactoryRecipe {
            inputs: &[(1, 1), (4, 1)],
            output: (2, 1),
            craft_time: 30.0,
            capacity: 10,
        },
        187 => FactoryRecipe {
            inputs: &[(7, 4), (4, 10)],
            output: (11, 1),
            craft_time: 120.0,
            capacity: 30,
        },
        188 => FactoryRecipe {
            inputs: &[(0, 3), (1, 4), (6, 2), (9, 3)],
            output: (12, 1),
            craft_time: 75.0,
            capacity: 20,
        },
        190 => FactoryRecipe {
            inputs: &[(5, 1), (1, 2), (4, 2)],
            output: (15, 1),
            craft_time: 80.0,
            capacity: 10,
        },
        191 => FactoryRecipe {
            inputs: &[(15, 1), (13, 1)],
            output: (14, 1),
            craft_time: 80.0,
            capacity: 10,
        },
        196 => FactoryRecipe {
            inputs: &[(8, 1)],
            output: (4, 1),
            craft_time: 40.0,
            capacity: 10,
        },
        _ => return None,
    };
    Some(recipe)
}

pub(crate) fn inventory_total(inventory: &[(i16, i32)]) -> i32 {
    inventory.iter().map(|(_, amount)| *amount).sum()
}

pub(crate) fn inventory_count(inventory: &[(i16, i32)], item: i16) -> i32 {
    inventory
        .iter()
        .find_map(|(stored, amount)| (*stored == item).then_some(*amount))
        .unwrap_or(0)
}

pub(crate) fn inventory_add(inventory: &mut Vec<(i16, i32)>, item: i16, amount: i32) {
    if let Some((_, stored)) = inventory.iter_mut().find(|(stored, _)| *stored == item) {
        *stored += amount;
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
        // DirectionBridgeBuild.findLink (DirectionBridge.java:252-260): the
        // reinforced bridge has NO config - it auto-links to the FIRST same
        // block/team tile along its rotation, distance 1..=range.
        for i in 1..=range {
            // Sign-safe step: positions pack x/y as i16 halves.
            let dx = [1i32, -1, 0, 0][usize::from(tile.rotation)];
            let dy = [0i32, 0, 1, -1][usize::from(tile.rotation)];
            let px = ((tile.position >> 16) as i16 as i32) + dx * i;
            let py = (tile.position as i16 as i32) + dy * i;
            let target = (px << 16) | (py as u16 as i32);
            if let Some(other) = dynamic_at(world, target) {
                if other.block == tile.block && other.team == tile.team {
                    return Some(target);
                }
            }
        }
        return None;
    }
    let target = configured_link(tile, world.width, world.height)?;
    if crate::network::buildings::bridge::distance(tile.position, target)? > range {
        return None;
    }
    let other = dynamic_at(world, target)?;
    (other.block == tile.block
        && other.team == tile.team
        && configured_link(&other, world.width, world.height) != Some(tile.position))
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
