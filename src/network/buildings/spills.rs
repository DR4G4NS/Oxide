//! World-aware deposits for conduit leaks, liquid spills and puddle spread.
//! Floor contact is resolved before looking for an existing puddle.

use super::puddles::{ignite, liquid_temperature, puddle_world_center, reacts_with_fire};
use crate::game::content::{block_navigation, block_stats, liquid_stats};
use crate::network::combat::{fireball, floor_at_tile, navigation_index};
use crate::network::outbound::FrameEmit;
use crate::network::world::DynamicWorld;

fn roll(world: &DynamicWorld, chance: f64) -> bool {
    chance >= 1.0
        || f64::from(world.game_state.extras.destruction.lock().rand.next_float()) < chance
}

fn reaction(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    pos: i32,
    center: (f32, f32),
    base: i16,
    liquid: i16,
    amount: f32,
) {
    if reacts_with_fire(base, liquid) {
        ignite(world, pos);
        if roll(world, 0.006 * f64::from(amount)) {
            fireball(world, out, center.0, center.1);
        }
    } else if liquid_temperature(base) > 0.7 && liquid_temperature(liquid) < 0.55 {
        roll(world, f64::from(0.5 * amount));
    } else if liquid_temperature(liquid) > 0.7 && liquid_temperature(base) < 0.55 {
        roll(world, f64::from(0.8 * amount));
    }
}

pub(crate) fn deposit(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    pos: i32,
    source: i32,
    liquid: i16,
    amount: f32,
) -> bool {
    let x = pos >> 16;
    let y = i32::from(pos as i16);
    if amount <= 0.0 || !amount.is_finite() || navigation_index(world, x, y).is_none() {
        return false;
    }
    let Some(fluid) = liquid_stats(liquid) else {
        return false;
    };
    let (heat, env) = {
        let rules = world.wave_rules.read();
        (rules.attribute("heat"), rules.env)
    };
    if heat >= fluid.boil_point {
        // The vapor emission test also runs on headless servers.
        world.game_state.extras.destruction.lock().rand.next_float();
        return false;
    }
    if env & 2 != 0 {
        // Space drops are non-colliding visual particles. Preserve the draws
        // for their direction, speed, lifetime and random angle offset.
        let mut queue = world.game_state.extras.destruction.lock();
        if queue.rand.next_float() < 0.11 && pos != source {
            for _ in 0..4 {
                queue.rand.next_float();
            }
        }
        return false;
    }
    let floor = floor_at_tile(world, x, y);
    let stats = block_stats(floor);
    let (sx, sy) = puddle_world_center(source);
    let mid = |(px, py): (f32, f32)| ((px + sx) * 0.5, (py + sy) * 0.5);
    let base = stats.liquid_drop;
    if stats.is_liquid && (0..32).contains(&base) && fluid.can_stay_on & (1 << base) == 0 {
        reaction(
            world,
            out,
            pos,
            mid(puddle_world_center(pos)),
            base,
            liquid,
            amount,
        );
        return false;
    }
    if block_navigation(floor).solid {
        return false;
    }
    let previous = world
        .puddles
        .puddles
        .get(&pos)
        .map(|p| (p.liquid, p.center));
    match previous {
        Some((other, center)) if other != liquid => {
            reaction(world, out, pos, mid(center), other, liquid, amount)
        }
        None => {
            // Generated Puddle initializes effectTime and lastRipple.
            let mut queue = world.game_state.extras.destruction.lock();
            queue.rand.next_float();
            queue.rand.next_float();
        }
        _ => {}
    }
    world.puddles.add_liquid(pos, source, liquid, amount, false)
}

type Pending = std::collections::VecDeque<(i32, i32)>;

/// LiquidModule access uses the primary slot for simple tanks and the
/// corresponding entry for buildings storing several liquids.
fn supply(tile: &crate::network::world::DynamicTile, kind: i16) -> f32 {
    if !block_stats(tile.block).has_liquids {
        return 0.0;
    }
    if tile.stored_liquid == kind {
        tile.liquid_amount
    } else {
        tile.liquid_inventory
            .iter()
            .find(|(id, _)| *id == kind)
            .map_or(0.0, |p| p.1)
    }
}

fn use_supply(world: &DynamicWorld, pos: i32, kind: i16, maximum: f32, remove: f32) -> f32 {
    let Some(owner) = super::dynamic_at(world, pos).map(|b| b.position) else {
        return 0.0;
    };
    let Some(mut t) = world.tiles.get_mut(&owner) else {
        return 0.0;
    };
    let stored = supply(&t, kind);
    if stored <= 0.0001 {
        return 0.0;
    }
    let amount = stored.min(maximum);
    let left = (stored - amount * remove).max(0.0);
    if t.stored_liquid == kind {
        t.liquid_amount = left;
    }
    if let Some((_, v)) = t.liquid_inventory.iter_mut().find(|(id, _)| *id == kind) {
        *v = left;
    }
    amount
}

/// CellLiquid converts adjacent water and draws from each occupied building
/// tile independently. Never hold either tile while depositing into another.
fn convert(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    pos: i32,
    kind: i16,
    delta: f32,
    pending: &mut Pending,
    health: &mut std::collections::HashMap<i32, f32>,
) {
    let Some(stats) = liquid_stats(kind).filter(|s| s.spread_target >= 0) else {
        return;
    };
    if !world.wave_rules.read().fires_enabled {
        return;
    }
    let Some(initial) = world.puddles.puddles.get(&pos).map(|p| p.amount) else {
        return;
    };
    let full = super::puddles::PUDDLE_MAX_LIQUID;
    let ratio = (initial / full).clamp(0.0, 1.0);
    let scale = ratio * ratio;
    let limit = stats.max_spread * delta * scale;
    let target = stats.spread_target;
    let near = super::puddles::neighbors(pos);
    let mut add = |dest, source, amount| {
        let fresh = !world.puddles.puddles.contains_key(&dest);
        if deposit(world, out, dest, source, kind, amount) && fresh {
            if let Some(entry) = world.puddles.puddles.get(&dest) {
                pending.push_back((entry.entity_id, dest));
            }
        }
    };
    for dest in near.into_iter().chain([pos]) {
        let amount = use_supply(world, dest, target, limit, stats.remove_scaling);
        if amount > 0.0 {
            add(dest, dest, amount * stats.spread_conversion);
        }
    }
    if let Some(t) = super::dynamic_at(world, pos) {
        let remaining = supply(&t, target);
        if remaining > 0.0001 && stats.spread_damage > 0.0 {
            let amount = (remaining * stats.spread_conversion).min(stats.max_spread * delta) * 0.5;
            for source in near {
                if navigation_index(world, source >> 16, i32::from(source as i16)).is_some() {
                    add(pos, source, amount);
                }
            }
            if let Some((gone, hp)) = crate::network::combat::damage_building(
                world,
                t.position,
                stats.spread_damage * delta * scale,
            ) {
                if gone {
                    health.remove(&t.position);
                    if let Ok(frame) =
                        crate::network::wire::encode_build_destroyed_frame(t.position)
                    {
                        out.broadcast(frame);
                    }
                } else {
                    crate::network::wire::coalesce_build_health(health, t.position, hp);
                }
            }
        }
    }
    for dest in near {
        let Some(mut other) = world.puddles.puddles.get_mut(&dest) else {
            continue;
        };
        if other.liquid != target {
            continue;
        }
        let volume = other.amount.min(limit.max(other.amount * 0.25 * scale));
        other.amount -= volume;
        let replace = other.amount <= full / 3.0;
        drop(other);
        if let Some(mut here) = world.puddles.puddles.get_mut(&pos) {
            here.amount += volume;
        }
        if replace {
            world.puddles.puddles.remove(&dest);
            add(dest, pos, volume.max(full / 3.0));
        }
    }
}

pub(crate) fn tick(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
    health: &mut std::collections::HashMap<i32, f32>,
) -> bool {
    world.puddles.tick_with(
        delta,
        |pos, source, liquid, amount| deposit(world, out, pos, source, liquid, amount),
        |pos, liquid, pending| convert(world, out, pos, liquid, delta, pending, health),
    )
}
