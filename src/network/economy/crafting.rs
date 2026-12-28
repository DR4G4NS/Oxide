//! Generic and attribute crafters. Progress is a fraction in vanilla. Rounding
//! it to elapsed ticks on each step changes the tick of the next output.
use super::{
    accept_liquid_from, accept_logistics_item_from, attributes, dump_liquid_offer, inventory_add,
    inventory_count, inventory_remove, liquid_capacity, resolve_liquid_destination,
    same_liquid_amount, stored_liquid_amount,
};
use crate::{
    game::{
        content::block_stats,
        environment::environment,
        production::{recipe, Recipe},
    },
    network::{
        buildings::{
            base::set_liquid, construction::dynamic_at, data::BuildingData, router::neighbors,
        },
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{Error, ErrorKind, Result},
};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Craft {
    pub progress: f32,
    pub warmup: f32,
    pub efficiency: f32,
    #[serde(default)]
    pub heat: f32,
    residual: f32,
    clock: f32,
    cursor: usize,
}
impl Craft {
    pub(crate) fn valid(&self, id: i16) -> bool {
        handles(id)
            && self.progress.is_finite()
            && (0. ..=1.).contains(&self.warmup)
            && self.heat.is_finite()
            && self.heat >= 0.
            && self.efficiency.is_finite()
            && self.efficiency >= 0.
            && self.residual.is_finite()
            && (0. ..1.).contains(&self.residual)
            && self.clock.is_finite()
            && self.clock >= 0.
            && self.cursor <= 64
    }
    pub(crate) fn get(t: &DynamicTile) -> Option<Self> {
        match t.building_data.as_deref() {
            Some(BuildingData::Craft(c)) => Some(*c),
            _ => None,
        }
    }
    fn store(self, t: &mut DynamicTile) {
        t.production_progress = self.progress * block_stats(t.block).craft_time;
        if block_stats(t.block).heat_output > 0. {
            t.output_liquid_amount = self.heat;
            t.mass_driver_rotation = self.heat;
        }
        t.building_data = Some(Box::new(BuildingData::Craft(self)));
    }
}

/// Old checkpoints used 80 ticks for phase heaters, cyanogen synthesizers
/// and heat reactors. Native tails already use fractions.
pub(crate) fn legacy_progress(t: &DynamicTile) -> f32 {
    let ticks = match t.block {
        205 | 213 | 215 => 80.,
        _ => block_stats(t.block).craft_time.max(0.0001),
    };
    t.production_progress / ticks
}

pub(crate) fn read_tail(tile: &mut DynamicTile, extra: &[u8]) -> Result<()> {
    let producer = block_stats(tile.block).heat_output > 0.;
    let need = if tile.block == 330 || producer { 12 } else { 8 };
    if extra.len() < need {
        return Err(Error::new(ErrorKind::UnexpectedEof, "short crafter body"));
    }
    let c = Craft {
        progress: f32::from_be_bytes(extra[..4].try_into().unwrap()),
        warmup: f32::from_be_bytes(extra[4..8].try_into().unwrap()),
        heat: if producer {
            f32::from_be_bytes(extra[8..12].try_into().unwrap())
        } else {
            0.
        },
        ..Default::default()
    };
    if !c.valid(tile.block) {
        return Err(Error::new(ErrorKind::InvalidData, "invalid crafter body"));
    }
    c.store(tile);
    Ok(())
}

pub(crate) fn dry(id: i16) -> bool {
    matches!(id, 181 | 183..=185 | 187 | 188 | 190 | 191 | 196)
}
pub(crate) fn wet(id: i16) -> bool {
    matches!(id, 182 | 186 | 189 | 192 | 195 | 197 | 211 | 330 | 332)
}
pub(crate) fn handles(id: i16) -> bool {
    dry(id) || wet(id) || matches!(id,199..=205|210|212..=215)
}

struct Boost {
    speed: f32,
    output: f32,
    consumption: f32,
}
fn boost(world: &DynamicWorld, t: &DynamicTile) -> Boost {
    let e = environment(t.block);
    if e.attribute < 0 {
        return Boost {
            speed: 1.,
            output: 1.,
            consumption: 1.,
        };
    }
    // AttributeCrafter.pickedUp clears the floor contribution.
    let sum = if t.modifiers.carried.is_some() {
        0.
    } else {
        attributes::sum(world, t, e.attribute)
    };
    let ambient = attributes::ambient(world, e.attribute);
    let mult = |scale: f32| e.base + e.maximum.min(scale * sum) + ambient;
    let speed = mult(e.boost);
    Boost {
        speed,
        output: if e.output > 0. { mult(e.output) } else { 1. },
        consumption: if e.scale_consumption { speed } else { 1. },
    }
}

fn heat_scale(r: &Recipe, heat: f32) -> f32 {
    let over = (heat - r.heat).max(0.);
    ((heat / r.heat).clamp(0., 1.) + over / r.heat * r.overheat).min(r.maximum)
}

pub(super) fn consumption_scale(w: &DynamicWorld, t: &DynamicTile, r: &Recipe) -> f32 {
    if r.heat > 0. {
        heat_scale(r, Craft::get(t).map_or(0., |c| c.heat))
    } else {
        boost(w, t).consumption
    }
}

fn can_produce(t: &DynamicTile, r: &Recipe, output: f32) -> bool {
    let b = block_stats(t.block);
    if !t.enabled
        || r.products.iter().any(|&(id, n)| {
            inventory_count(&t.inventory, id) as f32 + n as f32 * output > b.item_capacity as f32
        })
    {
        return false;
    }
    if !r.ignore_full && !r.fluids.is_empty() {
        let full =
            |&(id, _, _): &(i16, f32, i8)| stored_liquid_amount(t, id) >= b.liquid_capacity - 0.001;
        if r.fluids.iter().all(full) || !r.dump_extra && r.fluids.iter().any(full) {
            return false;
        }
    }
    true
}
fn inputs(t: &DynamicTile, r: &Recipe) -> bool {
    r.items
        .iter()
        .all(|&(id, n)| inventory_count(&t.inventory, id) >= n)
}

pub(super) fn supplied(t: &DynamicTile) -> bool {
    let r = recipe(t.block).expect("crafter recipe");
    inputs(t, r)
        && r.liquids
            .iter()
            .all(|&(id, _)| stored_liquid_amount(t, id) > 0.)
}

/// A full output stops power demand immediately. Input availability
/// was sampled separately at the start of the previous consumption pass.
pub(super) fn wants_output(w: &DynamicWorld, t: &DynamicTile) -> bool {
    let r = recipe(t.block).expect("crafter recipe");
    (r.heat <= 0. || Craft::get(t).is_some_and(|c| c.heat > 0.))
        && can_produce(t, r, boost(w, t).output)
}

pub(super) fn requests_power(w: &DynamicWorld, t: &DynamicTile) -> bool {
    wants_output(w, t) && (w.wave_rules.read().team_rule(t.team).cheat || supplied(t))
}

fn fraction(t: &DynamicTile, r: &Recipe, dt: f32, multiplier: f32) -> f32 {
    if r.ignore_full || r.fluids.is_empty() {
        return 1.;
    }
    let capacity = block_stats(t.block).liquid_capacity;
    let mut min = 1f32;
    let mut max = 0f32;
    for &(id, rate, _) in &r.fluids {
        let scale = (capacity - stored_liquid_amount(t, id)) / (rate * multiplier * dt);
        min = min.min(scale);
        max = max.max(scale);
    }
    if r.dump_extra {
        max.min(1.)
    } else {
        min
    }
}

pub(super) fn feed(t: &mut DynamicTile, id: i16, offer: f32) -> f32 {
    let stats = block_stats(t.block);
    if !(0..32).contains(&id) || stats.liquid_filter & (1 << id) == 0 {
        return 0.;
    }
    restore_legacy(t);
    let n = stored_liquid_amount(t, id);
    let accepted = offer.min(stats.liquid_capacity - n).max(0.);
    if accepted > 0. {
        set_liquid(t, id, n + accepted);
    }
    accepted
}

fn restore_legacy(t: &mut DynamicTile) {
    if t.block == 189 && t.output_liquid_amount > 0. && stored_liquid_amount(t, 3) == 0. {
        let amount = t.output_liquid_amount;
        set_liquid(t, 3, amount);
    }
}

fn send_item(w: &DynamicWorld, key: i32, c: &mut Craft, adj: &[(i32, i16)], item: i16) -> bool {
    for _ in 0..adj.len() {
        let p = adj[c.cursor % adj.len()].0;
        c.cursor = (c.cursor + 1) % adj.len();
        if accept_logistics_item_from(w, p, item, Some(key), 0) {
            return true;
        }
    }
    false
}

pub(crate) fn dump_liquid(
    w: &DynamicWorld,
    t: &mut DynamicTile,
    cursor: usize,
    adj: &[(i32, i16)],
    id: i16,
) -> bool {
    let initial = stored_liquid_amount(t, id);
    if initial <= 0.0001 {
        return false;
    }
    crate::network::simulation::campaign::produced(w, t.team, 4, id, 1);
    let direction = recipe(t.block)
        .and_then(|r| r.fluids.iter().find(|p| p.0 == id))
        .map_or(-1, |p| p.2);
    let mut remaining = initial;
    let cap = block_stats(t.block).liquid_capacity;
    for i in 0..adj.len() {
        let next = adj[(i + cursor) % adj.len()].0;
        if direction >= 0
            && !dynamic_at(w, next).is_some_and(|other| {
                super::heat::relative(t, &other) == ((direction as u8 + t.rotation) % 4)
            })
        {
            continue;
        }
        let dest = resolve_liquid_destination(w, t.position, next, id);
        let Some(other) =
            dynamic_at(w, dest).filter(|q| q.position != t.position && q.team == t.team)
        else {
            continue;
        };
        let Some(other_cap) = liquid_capacity(other.block) else {
            continue;
        };
        let amount = dump_liquid_offer(
            remaining,
            cap,
            same_liquid_amount(&other, id),
            other_cap,
            2.,
        );
        if amount > 0. {
            remaining -= accept_liquid_from(w, Some(t.position), dest, id, amount);
        }
    }
    if initial == remaining {
        return false;
    }
    set_liquid(t, id, remaining.max(0.));
    true
}

pub(super) fn advance(
    w: &DynamicWorld,
    mut t: DynamicTile,
    delta: f32,
    power: f32,
    received: f32,
) -> bool {
    let (c, changed) = cycle(w, &mut t, delta, power, received);
    let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|q| q.identity() == t.identity())
    else {
        return false;
    };
    if block_stats(t.block).has_power {
        live.power_stored = t.power_stored;
    }
    if t.block == 189 {
        live.output_liquid_amount = t.output_liquid_amount;
    }
    live.inventory = t.inventory;
    live.liquid_inventory = t.liquid_inventory;
    live.stored_liquid = t.stored_liquid;
    live.liquid_amount = t.liquid_amount;
    c.store(&mut live);
    changed
}

pub(super) fn in_flight(w: &DynamicWorld, t: &mut DynamicTile, delta: f32) -> (f32, bool) {
    let (c, changed) = cycle(w, t, delta, t.power_stored, 0.);
    c.store(t);
    (c.efficiency, changed)
}

fn cycle(
    w: &DynamicWorld,
    t: &mut DynamicTile,
    delta: f32,
    power: f32,
    received: f32,
) -> (Craft, bool) {
    let b = block_stats(t.block);
    let r = recipe(t.block).expect("crafter recipe");
    let mut c = Craft::get(t).unwrap_or_else(|| Craft {
        progress: legacy_progress(t),
        heat: if b.heat_output > 0. {
            super::heat::legacy(t)
        } else {
            0.
        },
        ..Default::default()
    });
    let before = c;
    let mut scale = boost(w, t);
    if r.heat > 0. {
        scale.consumption = heat_scale(r, c.heat);
    }
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let dt = delta * t.modifiers.time_scale;
    restore_legacy(t);
    let mut eff = if b.has_power && !cheat {
        power.clamp(0., 1.)
    } else {
        1.
    };
    if !can_produce(t, r, scale.output) || !cheat && !inputs(t, r) {
        eff = 0.;
    } else if !cheat {
        for &(id, amount) in &r.liquids {
            let scaled = dt * scale.consumption;
            eff = if scaled <= 0.00000001 {
                0.
            } else {
                eff.min(stored_liquid_amount(t, id) / (amount * scaled))
            };
        }
    }
    // Consumption samples the last heat reading. The new reading affects
    // warmup immediately and sets the scale for the following update.
    let mut warm_target = 1.;
    if r.heat > 0. {
        eff *= scale.consumption;
        c.heat = received;
        warm_target = (received / r.heat).clamp(0., 1.);
    }
    if b.heat_output > 0. {
        c.heat = super::heat::approach(c.heat, b.heat_output * eff, b.heat_rate * dt * delta);
    }
    c.efficiency = eff;
    c.clock += delta;
    let mut changed = false;
    if eff > 0. {
        let effective = dt * eff;
        if !cheat {
            for &(id, amount) in &r.liquids {
                let left = stored_liquid_amount(t, id) - amount * effective;
                set_liquid(t, id, left.max(0.));
            }
        }
        let fullness = fraction(t, r, effective, scale.output);
        c.progress += 1. / b.craft_time * effective * fullness * scale.speed;
        c.warmup = super::heat::approach(c.warmup, warm_target, r.warmup * delta);
        let inc = effective * fullness * scale.speed;
        for &(id, amount, _) in &r.fluids {
            let n = stored_liquid_amount(t, id);
            set_liquid(t, id, n + (amount * inc).min(b.liquid_capacity - n));
        }
    } else if t.enabled || !b.no_update_disabled {
        c.warmup = (c.warmup - r.warmup * delta).max(0.);
    }
    let craft = c.progress >= 1.;
    let dump = c.clock >= r.dump_time / t.modifiers.time_scale;
    let move_items = craft
        || dump
            && r.products
                .iter()
                .any(|&(id, _)| inventory_count(&t.inventory, id) > 0);
    let adj = if t.modifiers.carried.is_none()
        && (move_items
            || r.fluids
                .iter()
                .any(|&(id, _, _)| stored_liquid_amount(t, id) > 0.0001))
    {
        neighbors(w, t)
    } else {
        vec![]
    };
    if craft {
        for &(item, n) in &r.items {
            let take = inventory_count(&t.inventory, item).min(n);
            if take > 0 {
                inventory_remove(&mut t.inventory, item, take);
            }
        }
        for &(item, n) in &r.products {
            c.residual += n as f32 * scale.output;
            let count = c.residual.floor();
            c.residual -= count;
            if count >= 1. && b.item_capacity > 0 {
                crate::network::simulation::campaign::produced(
                    w,
                    t.team,
                    0,
                    item,
                    (count as i32).min(b.item_capacity),
                );
            }
            for _ in 0..(count as i32).min(b.item_capacity) {
                if !send_item(w, t.position, &mut c, &adj, item) {
                    inventory_add(&mut t.inventory, item, 1);
                }
            }
        }
        c.progress %= 1.;
        changed = true;
    }
    if dump {
        c.clock = 0.;
        for &(id, n) in &r.products {
            let count = ((n as f32 * scale.output).round() as i32).clamp(1, b.item_capacity.max(1));
            for _ in 0..count {
                if inventory_count(&t.inventory, id) <= 0
                    || !send_item(w, t.position, &mut c, &adj, id)
                {
                    break;
                }
                inventory_remove(&mut t.inventory, id, 1);
                changed = true;
            }
        }
    }
    for &(id, _, _) in &r.fluids {
        changed |= dump_liquid(w, t, c.cursor, &adj, id);
    }
    if b.has_power {
        t.power_stored = power.clamp(0., 1.);
    }
    if t.block == 189 {
        t.output_liquid_amount = stored_liquid_amount(t, 3);
        // Older saves expose only water in the input slot and mirror the
        // cryofluid separately. LiquidModule still contains both entries.
        t.liquid_amount = stored_liquid_amount(t, 0);
        t.stored_liquid = if t.liquid_amount > 0. { 0 } else { -1 };
    }
    (
        c,
        changed
            || eff > 0.
            || c.warmup != before.warmup
            || before.efficiency != eff
            || before.heat != c.heat,
    )
}

pub(super) fn run(
    w: &DynamicWorld,
    delta: f32,
    power: &HashMap<i32, f32>,
    select: fn(i16) -> bool,
) -> bool {
    let mut tiles: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| select(t.block))
        .map(|t| (t.generation, t.position))
        .collect();
    tiles.sort_unstable();
    let mut changed = false;
    for (generation, key) in tiles {
        let Some(t) = w
            .tiles
            .get(&key)
            .filter(|t| t.generation == generation && select(t.block))
            .map(|t| t.clone())
        else {
            continue;
        };
        changed |= advance(w, t, delta, power.get(&key).copied().unwrap_or(1.), 0.);
    }
    changed
}
