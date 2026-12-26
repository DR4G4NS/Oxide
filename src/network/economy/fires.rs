//! FireComp has two clocks. Its update accounts for weather and fuel,
//! then TimedComp advances once more and expires the entity.

use crate::game::content::{block_stats, item_stats, unit_movement};
use crate::game::status::STATUS_BURNING;
use crate::game::unit_types::unit_stats;
use crate::network::buildings::{dynamic_at, puddles::*};
use crate::network::combat::{
    apply_incoming_unit_damage_in_world, base_building_at, damage_building, fireball,
    floor_at_tile, kill_enemy, navigation_index, unit_immune_to_status,
};
use crate::network::outbound::FrameEmit;
use crate::network::world::{DynamicTile, DynamicWorld};
use std::collections::VecDeque;

fn stock(block: i16, items: &[(i16, i32)]) -> f32 {
    let stats = block_stats(block);
    if !stats.has_items {
        return 0.0;
    }
    let sum = items
        .iter()
        .map(|&(id, n)| item_stats(id).map_or(0.0, |v| v.flammability * n as f32))
        .sum::<f32>();
    let cap = stats.item_capacity as f32;
    sum / cap.max(1.0) * (cap / 2.4).clamp(1.0, 3.0)
}

fn fuel(tile: &DynamicTile) -> f32 {
    let stats = block_stats(tile.block);
    let items = if tile.inventory.is_empty() && tile.stored_amount > 0 {
        stock(tile.block, &[(tile.stored_item, tile.stored_amount)])
    } else {
        stock(tile.block, &tile.inventory)
    };
    if !stats.has_liquids {
        return items;
    }
    let mut fluids = 0.0;
    for &(id, amount) in &tile.liquid_inventory {
        if id != tile.stored_liquid {
            fluids += liquid_flammability(id) * amount / 1.6;
        }
    }
    if tile.stored_liquid >= 0 {
        fluids += liquid_flammability(tile.stored_liquid) * tile.liquid_amount / 1.6;
    }
    let cap = stats.liquid_capacity;
    items + fluids / cap.max(1.0) * (cap / 30.0).clamp(1.0, 2.0)
}

/// The liquid under an air tile counts even without a puddle. Walls and
/// other placed blocks cover that floor. A large building has one owner.
fn tile_fuel(world: &DynamicWorld, position: i32) -> (Option<i32>, f32) {
    if let Some(t) = dynamic_at(world, position) {
        if t.block != 0 && t.health > 0.0 {
            return (Some(t.position), fuel(&t));
        }
    } else if let Some(b) = base_building_at(world, position) {
        if b.block != 0 && b.health > 0.0 {
            return (Some(b.position), stock(b.block, &b.inventory));
        }
    } else if super::base_block_at(world, position).is_some_and(|b| b != 0) {
        return (None, 0.0);
    }
    let floor = floor_at_tile(world, position >> 16, position as i16 as i32);
    (None, liquid_flammability(block_stats(floor).liquid_drop))
}

fn burn_units(world: &DynamicWorld, out: &dyn FrameEmit, tile: i32) {
    let (x, y) = puddle_world_center(tile);
    let mut dead = vec![];
    for mut unit in world.enemies.iter_mut() {
        if unit.health <= 0.0
            || unit.elevation >= 0.09
            || unit_immune_to_status(unit.unit_type, STATUS_BURNING)
        {
            continue;
        }
        if unit_stats(unit.unit_type).is_some_and(|s| {
            !s.hittable && (!s.vulnerable_with_payloads || unit.payloads.is_empty())
        }) {
            continue;
        }
        let size = unit_movement(unit.unit_type).hit_size;
        if !axis_aligned_overlap(x, y, 16.0, unit.x, unit.y, size) {
            continue;
        }
        let amount = apply_incoming_unit_damage_in_world(world, &unit, FIRE_UNIT_DAMAGE, 1.0);
        let shield = unit.shield.min(amount).max(0.0);
        unit.shield -= shield;
        unit.health -= amount - shield;
        crate::network::units::apply_status_in_world(
            &mut *unit,
            world,
            STATUS_BURNING,
            FIRE_BURNING_DURATION,
        );
        if unit.health <= 0.0 {
            dead.push(unit.id);
        }
    }
    for id in dead {
        kill_enemy(world, out, id);
    }
}

fn spread(world: &DynamicWorld, tile: i32, pending: &mut VecDeque<i32>) {
    let dir = world.game_state.extras.destruction.lock().rand.below(4) as usize;
    let (dx, dy) = [(1, 0), (0, 1), (-1, 0), (0, -1)][dir];
    let (x, y) = ((tile >> 16) + dx, i32::from(tile as i16) + dy);
    if navigation_index(world, x, y).is_none() {
        return;
    }
    let pos = (x << 16) | y;
    let fresh = !world.puddles.fires.contains_key(&pos);
    if ignite(world, pos) && fresh {
        pending.push_back(pos);
    }
}

fn water_attribute(world: &DynamicWorld) -> f32 {
    let base = world.wave_rules.read().attribute("water");
    let weather = world.game_state.extras.weather.read();
    weather
        .iter()
        .filter(|w| w.remaining > 0.0)
        .map(|w| {
            let value = match w.weather_id {
                1 => 0.2,
                2 => -0.1,
                4 => 0.05,
                _ => 0.0,
            };
            value * w.intensity
        })
        .fold(base, |sum, value| sum + value)
}

/// Return building damage for the same coalesced health updates as weapons.
pub(crate) fn simulate_fires(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
) -> (bool, Vec<(i32, f32)>, Vec<i32>) {
    let mut health = Vec::new();
    let mut destroyed = Vec::new();
    if world.puddles.fires.is_empty() || delta <= 0.0 || !delta.is_finite() {
        return (false, health, destroyed);
    }
    let mut keys: Vec<_> = world
        .puddles
        .fires
        .iter()
        .map(|e| (e.entity_id, *e.key()))
        .collect();
    keys.sort_unstable();
    let mut pending: VecDeque<_> = keys.into_iter().map(|(_, key)| key).collect();
    let rate = 1.0 + (water_attribute(world) * 10.0).max(0.0);
    while let Some(tile) = pending.pop_front() {
        let (building, material) = tile_fuel(world, tile);
        let Some(mut fire) = world.puddles.fires.get_mut(&tile) else {
            continue;
        };
        fire.time += delta * rate;
        if fire.time >= fire.lifetime || !fire.time.is_finite() {
            drop(fire);
            world.puddles.fires.remove(&tile);
            continue;
        }
        let fuel = material + fire.puddle_flammability;
        if building.is_some() {
            fire.lifetime += (fuel / 8.0).clamp(0.0, 0.6) * delta;
        } else if fuel <= 0.0 {
            fire.time += delta * 8.0;
        }
        if fuel > 1.0 {
            fire.spread_timer += delta * (fuel / 5.0).clamp(0.3, 2.0);
        }
        if fuel > 0.0 {
            fire.fireball_timer += delta * (fuel / 10.0).clamp(0.0, 0.5);
        }
        let spreading = fuel > 1.0 && fire.spread_timer >= FIRE_SPREAD_DELAY;
        let emitting = fuel > 0.0 && fire.fireball_timer >= FIRE_FIREBALL_DELAY;
        if spreading {
            fire.spread_timer = 0.0;
        }
        if emitting {
            fire.fireball_timer = 0.0;
        }
        fire.damage_timer += delta;
        let pulse = fire.damage_timer >= FIRE_DAMAGE_DELAY;
        if pulse {
            fire.damage_timer = 0.0;
        }
        fire.time = (fire.time + delta).min(fire.lifetime);
        let expired = fire.time >= fire.lifetime;
        drop(fire);
        if spreading {
            spread(world, tile, &mut pending);
        }
        if emitting {
            let (x, y) = puddle_world_center(tile);
            fireball(world, out, x, y);
        }
        if pulse {
            let flammability = world
                .puddles
                .puddles
                .get(&tile)
                .map_or(0.0, |p| liquid_flammability(p.liquid) * p.amount / 3.0);
            if let Some(mut f) = world.puddles.fires.get_mut(&tile) {
                f.puddle_flammability = flammability;
            }
            if let Some(pos) = building {
                if let Some((gone, hp)) = damage_building(world, pos, FIRE_TILE_DAMAGE) {
                    if gone {
                        destroyed.push(pos);
                    } else {
                        health.push((pos, hp));
                    }
                }
            }
            burn_units(world, out, tile);
        }
        if expired {
            world.puddles.fires.remove(&tile);
        }
    }
    (true, health, destroyed)
}
