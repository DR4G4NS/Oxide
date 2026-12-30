//! Terrain extraction. A normal drill accumulates work per covered tile.
//! Burst drills advance once and release a complete batch. Beam drills draw
//! from the first solid wall in each lane. Crushers use the wall attribute.
use super::{
    accept_logistics_item_from, beam_drill_facing, dominant_drill_ore, erekir_drill_spec,
    heat::approach, inventory_add, inventory_count, inventory_remove, inventory_total,
    stored_liquid_amount,
};
use crate::game::{
    content::{block_navigation, block_stats},
    drilling::{drill, Drill},
    environment::environment,
    production::recipe,
};
use crate::network::{
    buildings::{
        base::set_liquid, construction::effective_block, data::BuildingData, router::neighbors,
    },
    world::{DynamicTile, DynamicWorld},
};
use serde::{Deserialize, Serialize};

pub(crate) fn floor(id: i16) -> bool {
    matches!(id, 325..=328 | 337 | 338)
}
pub(crate) fn handles(id: i16) -> bool {
    floor(id) || matches!(id, 333..=336)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cycle {
    pub efficiency: f32,
    pub optional: f32,
    dump_time: f32,
    boost_time: f32,
    cursor: usize,
}
impl Cycle {
    pub(crate) fn valid(self, block: i16) -> bool {
        handles(block)
            && (0. ..=1.).contains(&self.efficiency)
            && (0. ..=1.).contains(&self.optional)
            && self.boost_time.is_finite()
            && self.dump_time.is_finite()
            && self.cursor <= 20
    }
    pub(crate) fn get(t: &DynamicTile) -> Option<Self> {
        match t.building_data.as_deref() {
            Some(BuildingData::Drill(v)) => Some(*v),
            _ => None,
        }
    }
}

/// The original model kept the only stack in a separate slot. Materialize
/// it while processing. Mixed ores keep the full item module across updates.
fn restore_stack(t: &mut DynamicTile) {
    if t.inventory.is_empty() && t.stored_amount > 0 && t.stored_item >= 0 {
        t.inventory.push((t.stored_item, t.stored_amount));
    }
    t.stored_item = -1;
    t.stored_amount = 0;
}
fn wall_sum(w: &DynamicWorld, t: &DynamicTile) -> f32 {
    let size = i32::from(block_stats(t.block).size);
    let x = (t.position >> 16) - (size - 1) / 2;
    let y = i32::from(t.position as i16) - (size - 1) / 2;
    let attr = environment(t.block).wall_attribute;
    let mut sum = 0.;
    for i in 0..size {
        let (cx, cy) = match t.rotation % 4 {
            0 => (x + size, y + i),
            1 => (x + i, y + size),
            2 => (x - 1, y + i),
            _ => (x + i, y - 1),
        };
        if (0..w.width).contains(&cx) && (0..w.height).contains(&cy) {
            let b = effective_block(w, (cx << 16) | cy);
            if block_navigation(b).solid {
                sum += environment(b).value(attr);
            }
        }
    }
    sum
}

enum Site {
    Ore { item: i16, count: i32 },
    Wall(f32),
    Beam(Vec<(i32, i16)>),
}
impl Site {
    /// No deposit lies under a detached drill, even when its former
    /// position has ore. Burst and wall drills still test output space.
    fn detached(t: &DynamicTile) -> Self {
        if erekir_drill_spec(t.block).is_some() {
            Self::Beam(Vec::new())
        } else if floor(t.block) {
            Self::Ore { item: -1, count: 0 }
        } else {
            Self::Wall(0.)
        }
    }
    fn read(w: &DynamicWorld, t: &DynamicTile) -> Self {
        if let Some(spec) = erekir_drill_spec(t.block) {
            Self::Beam(beam_drill_facing(w, t, &spec))
        } else if floor(t.block) {
            let (item, _, count) =
                dominant_drill_ore(w, t, environment(t.block).tier).unwrap_or((-1, 0, 0));
            Self::Ore {
                item,
                count: count as i32,
            }
        } else {
            Self::Wall(wall_sum(w, t))
        }
    }
    fn wants(&self, t: &DynamicTile, s: &Drill) -> bool {
        let cap = block_stats(t.block).item_capacity;
        let total = if t.inventory.is_empty() {
            t.stored_amount
        } else {
            inventory_total(&t.inventory)
        };
        match self {
            Self::Ore { count, .. } if matches!(t.block, 337 | 338) => total <= cap - count,
            Self::Ore { count, .. } => total < cap && *count > 0,
            Self::Beam(lines) => total < cap && !lines.is_empty(),
            Self::Wall(_) => inventory_count(&t.inventory, s.output) < cap,
        }
    }
}
pub(super) fn ready_for_power(t: &DynamicTile, delta: f32) -> bool {
    let dt = delta * t.modifiers.time_scale;
    t.enabled
        && recipe(t.block).unwrap().liquids.iter().all(|&(id, rate)| {
            dt > 0.00000001 && stored_liquid_amount(t, id) > rate * dt * 0.0000001
        })
}
pub(super) fn carried_demand(t: &DynamicTile) -> bool {
    t.enabled && Site::detached(t).wants(t, drill(t.block).unwrap())
}
pub(super) fn wants_output(w: &DynamicWorld, t: &DynamicTile) -> bool {
    Site::read(w, t).wants(t, drill(t.block).unwrap())
}

pub(super) fn requests_power(w: &DynamicWorld, t: &DynamicTile) -> bool {
    wants_output(w, t) && (w.wave_rules.read().team_rule(t.team).cheat || ready_for_power(t, 1.))
}

fn sample(
    w: &DynamicWorld,
    t: &mut DynamicTile,
    c: &mut Cycle,
    dt: f32,
    status: f32,
    active: bool,
) {
    let b = block_stats(t.block);
    if b.has_power {
        t.power_stored = status;
    }
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let r = recipe(t.block).unwrap();
    let mut efficiency = f32::from(active && t.enabled);
    let mut optional = efficiency;
    if !cheat {
        if b.has_power {
            efficiency = efficiency.min(status);
        }
        let supplied = |(id, rate): (i16, f32)| {
            if dt <= 0.00000001 {
                0.
            } else {
                stored_liquid_amount(t, id) / (rate * dt)
            }
        };
        for &q in &r.liquids {
            efficiency = efficiency.min(supplied(q));
        }
        for &q in &r.optional {
            optional = optional.min(supplied(q));
        }
        let booster = drill(t.block).unwrap().booster;
        if booster >= 0 && inventory_count(&t.inventory, booster) == 0 {
            optional = 0.;
        }
        if efficiency > 0. {
            for &(id, rate) in r.liquids.iter().chain(&r.optional) {
                let n = stored_liquid_amount(t, id);
                set_liquid(t, id, (n - rate * (dt * efficiency)).max(0.));
            }
        }
    }
    c.efficiency = efficiency;
    c.optional = optional.min(efficiency);
}

fn timer(last: &mut f32, now: f32, delta: f32, period: f32) -> bool {
    if now == 0. {
        *last += delta;
        if *last < period {
            return false;
        }
        *last = 0.;
    } else {
        if now >= *last && now - *last < period {
            return false;
        }
        *last = now;
    }
    true
}

struct Output<'a> {
    world: &'a DynamicWorld,
    adjacent: Option<Vec<(i32, i16)>>,
}
impl Output<'_> {
    fn send(&mut self, t: &DynamicTile, c: &mut Cycle, item: i16) -> bool {
        let adj = self
            .adjacent
            .get_or_insert_with(|| neighbors(self.world, t));
        for _ in 0..adj.len() {
            let p = adj[c.cursor % adj.len()].0;
            c.cursor = (c.cursor + 1) % adj.len();
            if accept_logistics_item_from(self.world, p, item, Some(t.position), 0) {
                return true;
            }
        }
        false
    }
    fn offload(&mut self, t: &mut DynamicTile, c: &mut Cycle, item: i16) {
        crate::network::simulation::campaign::produced(self.world, t.team, 0, item, 1);
        if !self.send(t, c, item) {
            inventory_add(&mut t.inventory, item, 1);
        }
    }
    fn dump(&mut self, t: &mut DynamicTile, c: &mut Cycle, item: i16) {
        if item >= 0 && inventory_count(&t.inventory, item) > 0 && self.send(t, c, item) {
            inventory_remove(&mut t.inventory, item, 1);
        }
    }
    fn any(&mut self, t: &mut DynamicTile, c: &mut Cycle) {
        if t.inventory.is_empty() {
            return;
        }
        // Native dump() walks neighbors first and item IDs second. Lane
        // order can differ from ID order when a bore sees several ores.
        t.inventory.sort_unstable_by_key(|q| q.0);
        let adj = self
            .adjacent
            .get_or_insert_with(|| neighbors(self.world, t));
        for _ in 0..adj.len() {
            let pos = adj[c.cursor % adj.len()].0;
            c.cursor = (c.cursor + 1) % adj.len();
            if let Some(&(item, _)) = t.inventory.iter().find(|&&(id, n)| {
                n > 0 && accept_logistics_item_from(self.world, pos, id, Some(t.position), 0)
            }) {
                inventory_remove(&mut t.inventory, item, 1);
                return;
            }
        }
    }
}

fn cycle(w: &DynamicWorld, t: &mut DynamicTile, delta: f32, status: f32, site: Site) -> Cycle {
    let spec = drill(t.block).unwrap();
    let stats = block_stats(t.block);
    let mut c = Cycle::get(t).unwrap_or_default();
    restore_stack(t);
    let wants = site.wants(t, spec);
    let scale = t.modifiers.time_scale;
    let dt = delta * scale;
    let now = *w.game_state.simulation_time.read();
    sample(w, t, &mut c, dt, status, wants);
    let boosted = 1. + (spec.boost - 1.) * c.optional;
    let mut output = Output {
        world: w,
        adjacent: t.modifiers.carried.is_some().then(Vec::new),
    };
    let burst = matches!(t.block, 337 | 338);
    let dump = !matches!(site,Site::Ore{item:-1,..} if burst)
        && timer(
            &mut c.dump_time,
            now,
            delta,
            recipe(t.block).unwrap().dump_time / scale,
        );
    match site {
        Site::Ore { item, count } => {
            if dump {
                if item >= 0 && inventory_count(&t.inventory, item) > 0 {
                    output.dump(t, &mut c, item);
                } else {
                    output.any(t, &mut c);
                }
            }
            if item >= 0 {
                let delay = spec.delay(item);
                let active = c.efficiency > 0.
                    && inventory_total(&t.inventory)
                        <= stats.item_capacity - if burst { count } else { 1 };
                let speed = boosted * c.efficiency;
                let target = if !active {
                    0.
                } else if burst {
                    t.production_progress / delay
                } else {
                    speed
                };
                let warm = if burst {
                    0.01
                } else {
                    environment(t.block).drill_warmup
                };
                t.transport_progress = approach(t.transport_progress, target, warm * delta);
                if active {
                    // Regular drills sample the warmup effect even on a
                    // headless world. BurstDrill gates its effects on visibility.
                    if !burst {
                        let effect = if t.block == 328 { 0.03f32 } else { 0.02f32 };
                        w.game_state
                            .extras
                            .destruction
                            .lock()
                            .rand
                            .effect_delta(f64::from(effect * t.transport_progress), delta);
                    }
                    t.production_progress += if burst {
                        dt * speed
                    } else {
                        dt * count as f32 * speed * t.transport_progress
                    };
                    if t.production_progress >= delay {
                        let n = if burst {
                            count
                        } else {
                            (t.production_progress / delay) as i32
                        };
                        // An imported map can start with an enormous progress
                        // value. Keep the per-tick routing work bounded, leaving
                        // any excess in the output stack for subsequent dumps.
                        let routed = n.min(4096);
                        for _ in 0..routed {
                            output.offload(t, &mut c, item);
                        }
                        if n > routed {
                            let room = i32::MAX - inventory_total(&t.inventory);
                            inventory_add(&mut t.inventory, item, (n - routed).min(room));
                        }
                        t.production_progress %= delay;
                    }
                }
            }
        }
        Site::Beam(lines) => {
            t.production_progress = approach(
                t.production_progress,
                f32::from(c.efficiency > 0.),
                delta * (1. / 60.),
            );
            let ore = lines.first().map_or(-1, |&(_, id)| id);
            let delay = if lines.iter().all(|&(_, id)| id == ore) {
                spec.delay(ore)
            } else {
                spec.base
            };
            t.transport_progress += dt * c.efficiency * boosted;
            if t.transport_progress >= delay {
                for (_, id) in lines {
                    if inventory_total(&t.inventory) < stats.item_capacity {
                        crate::network::simulation::campaign::produced(w, t.team, 0, id, 1);
                        inventory_add(&mut t.inventory, id, 1);
                    }
                }
                t.transport_progress %= delay;
            }
            if dump {
                output.any(t, &mut c);
            }
        }
        Site::Wall(attr) => {
            t.transport_progress = approach(
                t.transport_progress,
                f32::from(c.efficiency > 0.),
                delta * (1. / 40.),
            );
            let fuel = spec.booster >= 0 && inventory_count(&t.inventory, spec.booster) > 0;
            let speed = attr * boosted * if fuel { spec.item_speed } else { 1. };
            if fuel
                && speed * c.efficiency > 0.
                && timer(&mut c.boost_time, now, delta, spec.item_time / scale)
            {
                inventory_remove(&mut t.inventory, spec.booster, 1);
            }
            if wants {
                t.production_progress += dt * c.efficiency * speed;
                if t.production_progress >= spec.base {
                    output.offload(t, &mut c, spec.output);
                    t.production_progress %= spec.base;
                }
            }
            if dump {
                output.dump(t, &mut c, spec.output);
            }
        }
    }
    if floor(t.block) && t.inventory.len() == 1 {
        (t.stored_item, t.stored_amount) = t.inventory.pop().unwrap();
    }
    c
}

pub(super) fn in_flight(w: &DynamicWorld, t: &mut DynamicTile, delta: f32) -> (f32, f32) {
    let c = cycle(w, t, delta, t.power_stored, Site::detached(t));
    t.building_data = Some(Box::new(BuildingData::Drill(c)));
    (c.efficiency, c.optional)
}

pub(super) fn advance(w: &DynamicWorld, mut t: DynamicTile, delta: f32, status: f32) -> bool {
    let site = Site::read(w, &t);
    let c = cycle(w, &mut t, delta, status, site);
    let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|q| q.identity() == t.identity())
    else {
        return false;
    };
    let changed = live.production_progress != t.production_progress
        || live.transport_progress != t.transport_progress
        || live.stored_item != t.stored_item
        || live.stored_amount != t.stored_amount
        || live.inventory != t.inventory
        || live.liquid_inventory != t.liquid_inventory
        || live.power_stored != t.power_stored
        || Cycle::get(&live) != Some(c);
    live.production_progress = t.production_progress;
    live.transport_progress = t.transport_progress;
    live.power_stored = t.power_stored;
    live.inventory = t.inventory;
    live.stored_item = t.stored_item;
    live.stored_amount = t.stored_amount;
    live.liquid_inventory = t.liquid_inventory;
    live.liquid_amount = t.liquid_amount;
    live.stored_liquid = t.stored_liquid;
    live.building_data = Some(Box::new(BuildingData::Drill(c)));
    changed
}

pub(crate) fn read_tail(t: &mut DynamicTile, bytes: &[u8], revision: u8) -> std::io::Result<()> {
    use crate::network::codec::Reads;
    let (progress, warmup) = if revision == 0 {
        (0., 0.)
    } else {
        let mut r = std::io::Cursor::new(bytes);
        (r.read_f()?, r.read_f()?)
    };
    let beam = matches!(t.block, 335 | 336);
    if !progress.is_finite()
        || progress < 0.
        || !warmup.is_finite()
        || warmup < 0.
        || beam && warmup > 1.
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid drill state",
        ));
    }
    (t.production_progress, t.transport_progress) = if beam {
        (warmup, progress)
    } else {
        (progress, warmup)
    };
    Ok(())
}
