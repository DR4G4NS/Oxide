//! Payload material transfer. Input is advanced to centre first. Item
//! transfers sample the global timer, fluids and energy use effective delta.
use super::{base, cargo, payload::Motion, router, turret};
use crate::{
    game::{
        building::{payload, PayloadStats},
        content::{block_stats, BlockStats},
        turrets,
    },
    network::{
        economy::{
            apply_move_in, inventory_add, inventory_count, inventory_remove, inventory_total,
            move_out_payload, payload::flight::LineTurn, stored_liquid_amount,
        },
        outbound::FrameEmit,
        world::{CarriedPayload, DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

pub(crate) fn accepts(id: i16, cargo: &CarriedPayload) -> bool {
    let Some(spec) = payload(id) else {
        return false;
    };
    let CarriedPayload::Build(b) = cargo else {
        return false;
    };
    let s = block_stats(b.tile.block);
    f32::from(s.size) <= spec.payload_limit
        && (s.has_items && s.unloadable && s.item_capacity >= 10
            || s.has_liquids && s.liquid_capacity >= 10.
            || s.buffered_power)
}

pub(crate) fn should_export(t: &DynamicTile) -> bool {
    let Some(CarriedPayload::Build(b)) = t.payload.as_deref() else {
        return false;
    };
    let item = &b.tile;
    let s = block_stats(item.block);
    if t.block == 409 {
        return (!s.has_items || inventory_total(&item.inventory) == 0)
            && (!s.has_liquids || item.liquid_amount <= 0.011)
            && (!s.buffered_power || base::battery_status(item) <= 1.0e-7);
    }
    t.production_progress >= 1.
        || s.has_liquids
            && t.liquid_amount >= 0.1
            && item.liquid_amount >= s.liquid_capacity - 0.001
        || s.has_items
            && s.separate_item_capacity
            && t.inventory
                .iter()
                .any(|&(id, n)| n > 0 && inventory_count(&item.inventory, id) >= s.item_capacity)
        || s.buffered_power && base::battery_status(item) >= 1.
}

fn take_items(
    world: &DynamicWorld,
    t: &mut DynamicTile,
    item: &mut DynamicTile,
    s: BlockStats,
    rate: i32,
) {
    let mut accepted = false;
    for _ in 0..rate {
        let mut chosen = None;
        for id in 0i16..22 {
            if inventory_count(&t.inventory, id) == 0 {
                continue;
            }
            if cargo::add_inputs(world, item, id, 1) > 0 {
                chosen = Some(id);
                break;
            }
            if s.separate_item_capacity || s.item_filter & (1 << id) != 0 {
                t.production_progress = 1.;
                break;
            }
        }
        let Some(id) = chosen else {
            break;
        };
        inventory_remove(&mut t.inventory, id, 1);
        accepted = true;
    }
    if !accepted {
        t.production_progress = 1.;
    }
}

fn give_items(t: &mut DynamicTile, item: &mut DynamicTile, rate: i32) {
    let mut left = rate.min(block_stats(t.block).item_capacity - inventory_total(&t.inventory));
    for id in 0i16..22 {
        if left <= 0 {
            break;
        }
        let n = inventory_count(&item.inventory, id).min(left);
        if n > 0 {
            inventory_remove(&mut item.inventory, id, n);
            inventory_add(&mut t.inventory, id, n);
            left -= n;
        }
    }
}

fn liquid_ok(t: &DynamicTile, id: i16, s: BlockStats) -> bool {
    if let Some(turret) = turrets::turret(t.block) {
        return turret::accepts_liquid(t, turret, id);
    }
    if matches!(t.block,286..=291|296|299..=301|408) {
        return t.stored_liquid == id || t.liquid_amount < 0.2;
    }
    t.block == 415 || (0..32).contains(&id) && s.liquid_filter & (1 << id) != 0
}

fn pour(t: &mut DynamicTile, item: &mut DynamicTile, s: BlockStats, flow: f32) {
    let id = t.stored_liquid;
    if !liquid_ok(item, id, s) {
        t.production_progress = 1.;
        return;
    }
    let current = stored_liquid_amount(item, id);
    let amount = flow
        .min(s.liquid_capacity - current)
        .min(t.liquid_amount)
        .max(0.);
    if item.block != 415 {
        turret::set_liquid(item, id, current + amount);
    }
    turret::set_liquid(t, id, t.liquid_amount - amount);
}

fn drain(t: &mut DynamicTile, item: &mut DynamicTile, flow: f32) {
    if item.liquid_amount < 0.01 || item.stored_liquid != t.stored_liquid && t.liquid_amount > 0.2 {
        return;
    }
    let amount = flow
        .min(block_stats(t.block).liquid_capacity - t.liquid_amount)
        .min(item.liquid_amount)
        .max(0.);
    let id = item.stored_liquid;
    let current = stored_liquid_amount(t, id);
    turret::set_liquid(t, id, current + amount);
    turret::set_liquid(item, id, item.liquid_amount - amount);
}

struct Clock {
    now: f32,
    work: f32,
    efficiency: f32,
    power: f32,
}
impl Clock {
    fn process(&self, world: &DynamicWorld, t: &mut DynamicTile, spec: &PayloadStats) {
        let Some(mut held) = t.payload.take() else {
            return;
        };
        let CarriedPayload::Build(b) = held.as_mut() else {
            t.payload = Some(held);
            return;
        };
        let item = &mut b.tile;
        let s = block_stats(item.block);
        let load = t.block == 408;
        let can_move = if load {
            inventory_total(&t.inventory) > 0
        } else {
            inventory_total(&t.inventory) < block_stats(t.block).item_capacity
        };
        if s.has_items && can_move && self.efficiency > 0.01 {
            let mut state = Motion::get(t);
            if self.now < state.last_item
                || self.now - state.last_item >= spec.load_time / self.efficiency
            {
                state.last_item = self.now;
                state.store(t);
                if load {
                    take_items(world, t, item, s, spec.item_rate);
                } else {
                    give_items(t, item, spec.item_rate);
                }
            }
        }
        if s.has_liquids {
            let flow = spec.liquid_rate * self.work;
            if !load {
                drain(t, item, flow);
            } else if t.liquid_amount >= 0.001 {
                pour(t, item, s, flow);
            }
        }
        if s.buffered_power {
            let status = base::battery_status(item);
            let cap = s.power_capacity;
            if load {
                let energy =
                    (self.power * (spec.base_power + spec.power_rate) - spec.base_power).max(0.);
                let next = status + energy / cap * self.work;
                if next >= 1. {
                    t.production_progress = 1.;
                }
                base::read_battery(item, next.clamp(0., 1.));
            } else {
                let energy = (spec.power_rate * self.work).min(status * cap);
                t.output_liquid_amount = energy;
                base::read_battery(item, status - energy / cap);
            }
        }
        // The inner Building was updated. Emit a fresh writeAll on demand.
        b.sync.clear();
        b.version = s.revision;
        t.payload = Some(held);
    }
}

pub(crate) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|b| matches!(b.block, 408 | 409))
        .map(|t| t.identity())
        .collect();
    keys.sort_unstable_by_key(|k| (k.generation, k.position));
    let mut changed = false;
    for key in keys {
        let Some(t) = world
            .tiles
            .get(&key.position)
            .filter(|t| t.identity() == key && matches!(t.block, 408 | 409))
            .map(|t| t.clone())
        else {
            continue;
        };
        let energy = power.get(&t.position).copied().unwrap_or_default();
        changed |= update(world, out, t, dt, energy);
    }
    changed
}

pub(super) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut t: DynamicTile,
    dt: f32,
    energy: f32,
) -> bool {
    let mut changed = false;
    let key = t.identity();
    let now = *world.game_state.simulation_time.read();
    let idle = t.payload.is_none() && t.inventory.is_empty() && t.output_liquid_amount == 0.;
    if idle && (t.block != 409 || t.liquid_amount <= 0.0001) {
        return false;
    }
    let spec = payload(t.block).unwrap();
    let supply = energy.clamp(0., 1.);
    let efficiency = if t.enabled && t.payload.is_some() {
        supply
    } else {
        0.
    };
    let delta = dt * t.modifiers.time_scale;
    let clock = Clock {
        now,
        work: delta * efficiency,
        efficiency,
        power: supply,
    };
    let pending = LineTurn::slider(world, out, &mut t, dt);
    let leaving = should_export(&t);
    t.output_liquid_amount = 0.;
    if !leaving && apply_move_in(&mut t, delta) {
        clock.process(world, &mut t, spec);
    }
    let mut state = Motion::get(&t);
    state.sample = Some(efficiency);
    if t.block == 409 {
        // Unload and offer the new liquid on the same update. Remaining
        // liquid keeps flowing after the container leaves the building.
        let liquid = t.stored_liquid;
        if liquid >= 0 && t.liquid_amount > 0.0001 {
            let neighbors = router::neighbors(world, &t);
            let transferred = crate::network::economy::crafting::dump_liquid(
                world,
                &mut t,
                usize::from(state.dump_cursor),
                &neighbors,
                liquid,
            );
            if idle && !transferred {
                return false;
            }
        }
        state.dump_clock += delta * spec.offload_speed as f32;
        let attempts = state.dump_clock as usize;
        state.dump_clock %= 1.;
        router::dump(world, &mut t, &mut state.dump_cursor, attempts);
    }
    if let Some(mut live) = world
        .tiles
        .get_mut(&key.position)
        .filter(|q| q.identity() == key && q.team == t.team && q.block == t.block)
    {
        live.payload = t.payload;
        live.payload_rotation = t.payload_rotation;
        live.production_progress = t.production_progress;
        live.output_liquid_amount = t.output_liquid_amount;
        live.inventory = t.inventory;
        live.liquid_inventory = t.liquid_inventory;
        live.stored_liquid = t.stored_liquid;
        live.liquid_amount = t.liquid_amount;
        state.store(&mut live);
        drop(live);
        pending.commit(world, out);
        changed = true;
    }
    if leaving {
        move_out_payload(world, out, key.position, delta);
    }
    changed
}
