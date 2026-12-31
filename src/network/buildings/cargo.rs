//! The Building stack API has a distinct admission test from an incoming
//! belt. Unit drops and player transfers share capacity checks and storage.
use super::{bridge, conveyor, turret};
use crate::{
    game::content::{block_requirements, block_stats, item_stats},
    network::{
        economy::{
            constructor_item_capacity, inventory_add, inventory_count, inventory_remove,
            inventory_total, is_plain_conveyor, reconstructor_item_capacity,
            unit_factory_item_capacity, unit_factory_recipe, valid_mass_driver_link,
        },
        world::{BuildingIdentity, DynamicTile, DynamicWorld},
    },
};

fn scaled_cost(world: &DynamicWorld, team: u8, count: i32) -> i32 {
    let r = world.wave_rules.read();
    let scale = r.unit_cost_multiplier.max(0.) * r.team_rule(team).unit_cost_multiplier;
    (count as f32 * scale.max(0.)).round() as i32
}

/// getMaximumAccepted is also used to compare load fractions, even
/// for materials that cannot currently enter through a belt.
pub(crate) fn item_limit(world: &DynamicWorld, t: &DynamicTile, id: i16) -> i32 {
    match t.block {
        377..=379 | 386..=388 => {
            scaled_cost(world, t.team, unit_factory_item_capacity(t.block, id))
        }
        380..=383 | 389..=392 => {
            scaled_cost(world, t.team, reconstructor_item_capacity(t.block, id))
        }
        406 | 407 => constructor_item_capacity(t.block, &t.config, id),
        super::accelerator::BLOCK => {
            let required = block_requirements(super::accelerator::CORE)
                .iter()
                .find(|e| e.0 == id as usize)
                .map_or(0, |e| e.1);
            required
                + if t.production_progress >= 1. {
                    block_stats(super::accelerator::CORE).item_capacity
                } else {
                    0
                }
        }
        _ => block_stats(t.block).item_capacity,
    }
}

/// Return the per-item maximum once acceptItem would succeed. Some
/// buildings first test the shared total, then apply a per-item stack cap.
fn maximum(world: &DynamicWorld, t: &DynamicTile, id: i16) -> i32 {
    let stats = block_stats(t.block);
    let cap = stats.item_capacity;
    if !stats.has_items || !(0..22).contains(&id) {
        return 0;
    }
    match t.block {
        262 | 263 | 271 | 281 | 408 | 426 | 427 => {
            if inventory_total(&t.inventory) >= cap
                || (crate::game::building::pad(t.block).is_some_and(|s| !s.mixed)
                    && t.inventory.iter().any(|&(item, n)| item != id && n > 0))
            {
                0
            } else {
                cap
            }
        }
        345..=348 => cap,
        377..=379 | 386..=388 => {
            if !unit_factory_recipe(t.block, &t.config)
                .is_some_and(|p| p.requirements.iter().any(|&(v, _)| v == id))
            {
                return 0;
            }
            item_limit(world, t, id)
        }
        380..=383 | 389..=392 | 406 | 407 | 429 => item_limit(world, t, id),
        _ if stats.item_filter & (1 << id) != 0 => cap,
        _ => 0,
    }
}

pub(crate) fn add_inputs(
    world: &DynamicWorld,
    t: &mut DynamicTile,
    id: i16,
    requested: i32,
) -> i32 {
    if requested <= 0 || item_stats(id).is_none() {
        return 0;
    }
    if let Some(s) = crate::game::turrets::turret(t.block) {
        let Some(a) = turret::item_ammo(t.block, id) else {
            return 0;
        };
        let count = requested.min(((f32::from(s.max_ammo) - t.ammo_units) / a.multiplier) as i32);
        return (0..count).take_while(|_| turret::insert(t, id)).count() as i32;
    }
    let cap = maximum(world, t, id);
    let take = requested
        .min(cap.saturating_sub(inventory_count(&t.inventory, id)))
        .max(0);
    if take > 0 {
        inventory_add(&mut t.inventory, id, take);
    }
    take
}

fn materialize(t: &mut DynamicTile) {
    if !t.conveyor_items.is_empty() {
        return;
    }
    if t.inventory.is_empty() && t.stored_item >= 0 && t.stored_amount > 0 {
        t.inventory.push((t.stored_item, t.stored_amount));
    }
    super::distribution::restore_inventory(t);
}

pub(crate) fn mirror_stack(t: &mut DynamicTile) {
    t.stored_amount = t.conveyor_items.len() as i32;
    t.stored_item = t.conveyor_items.first().map_or(-1, |e| e.0);
    if t.stored_amount == 0 {
        t.stack_link = -1;
    }
}

pub(crate) fn stack(t: &mut DynamicTile, id: i16, requested: i32) -> i32 {
    materialize(t);
    if t.conveyor_items.iter().any(|v| v.0 != id) {
        return 0;
    }
    let cap = block_stats(t.block).item_capacity;
    let n = requested.min((cap - t.conveyor_items.len() as i32).max(0));
    if n > 0 {
        if t.conveyor_items.is_empty() {
            t.stack_link = t.position;
        }
        t.conveyor_items
            .extend(std::iter::repeat_n((id, 0.), n as usize));
        mirror_stack(t);
    }
    n
}

pub(crate) fn deposit(
    world: &DynamicWorld,
    target: BuildingIdentity,
    block: i16,
    team: u8,
    id: i16,
    requested: i32,
) -> i32 {
    let key = target.position;
    if requested <= 0 || item_stats(id).is_none() {
        return 0;
    }
    let current = |q: &DynamicTile| q.identity() == target && q.block == block && q.team == team;
    let Some(snapshot) = world
        .tiles
        .get(&key)
        .filter(|q| current(q))
        .map(|q| q.clone())
    else {
        return 0;
    };
    let allowed = match snapshot.block {
        262 | 263 => bridge::accepts(world, &snapshot, key),
        271 => valid_mass_driver_link(world, &snapshot).is_some(),
        277 => super::duct::allows_stack(world, &snapshot),
        261 | 264..=270 | 273..=276 | 278 | 280 => false,
        _ => true,
    };
    if !allowed {
        return 0;
    }
    let Some(mut t) = world.tiles.get_mut(&key).filter(|t| current(t)) else {
        return 0;
    };
    match t.block {
        b if is_plain_conveyor(b) => conveyor::deposit_on_belt(&mut t, id, requested),
        259 | 279 => stack(&mut t, id, requested),
        272 => {
            // The self-facing direction of acceptStack is -1, making the
            // non-armored front-side exclusion depend on the rotation.
            if t.rotation == 1 || t.stored_amount > 0 {
                return 0;
            }
            t.stored_item = id;
            t.stored_amount = 1;
            1
        }
        277 => add_bridge_stack(&mut t, id, requested),
        282 => {
            let remaining =
                (block_stats(t.block).item_capacity - inventory_total(&t.inventory)).max(0);
            let n = requested.min(remaining);
            if n > 0 {
                inventory_add(&mut t.inventory, id, n);
            }
            n
        }
        _ => add_inputs(world, &mut t, id, requested),
    }
}

fn add_bridge_stack(t: &mut DynamicTile, id: i16, requested: i32) -> i32 {
    let cap = block_stats(t.block).item_capacity;
    if inventory_total(&t.inventory) >= cap {
        return 0;
    }
    let n = (cap - inventory_count(&t.inventory, id)).clamp(0, requested);
    if n > 0 {
        inventory_add(&mut t.inventory, id, n);
    }
    n
}

/// ItemTurret's active ammunition is a view of the magazine and cannot be
/// removed by the Building API. Only ordinary inventory slots can be taken.
pub(crate) fn withdraw(t: &mut DynamicTile, id: i16, requested: i32) -> i32 {
    if requested <= 0 || item_stats(id).is_none() || crate::game::turrets::turret(t.block).is_some()
    {
        return 0;
    }
    if is_plain_conveyor(t.block) {
        return conveyor::withdraw(t, id, requested);
    }
    if matches!(t.block, 259 | 279) {
        materialize(t);
        let mut n = 0;
        t.conveyor_items.retain(|e| {
            if e.0 == id && n < requested {
                n += 1;
                false
            } else {
                true
            }
        });
        mirror_stack(t);
        return n;
    }
    let count = inventory_count(&t.inventory, id).clamp(0, requested);
    if count > 0 && inventory_remove(&mut t.inventory, id, count) {
        return count;
    }
    if matches!(t.block,266|267|272..=276|325..=328|337|338) && t.stored_item == id {
        let n = t.stored_amount.clamp(0, requested);
        t.stored_amount -= n;
        if t.stored_amount == 0 {
            t.stored_item = -1;
        }
        return n;
    }
    0
}
