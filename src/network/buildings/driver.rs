//! Rotating mass drivers. A shot has separate arrival and reservation
//! times. The bolt reaches the receiving barrel before the sender releases
//! its place in the queue.
use super::{data::BuildingData, distribution::invalid, router};
use crate::{
    game::{
        angle_distance, arc_angle,
        building::{driver, DriverStats},
        turn,
    },
    network::{
        codec::{Reads, Writes},
        economy::{
            configured_link, inventory_add, inventory_remove, inventory_total,
            valid_mass_driver_link,
        },
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{Cursor, Result},
};

pub(crate) const IDLE: u8 = 0;
pub(crate) const ACCEPTING: u8 = 1;
pub(crate) const SHOOTING: u8 = 2;

/// Only launches against the same receiver instance may deliver. The
/// driver holds 120 items in total, so one byte per content ID suffices.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Load {
    pub target: i32,
    pub generation: u64,
    pub items: [u8; 22],
}

impl Load {
    pub fn total(self) -> i32 {
        self.items.into_iter().map(i32::from).sum()
    }

    /// Land in content order. Material above twice the receiver capacity
    /// remains on the round and is scattered by the despawn callback.
    pub fn receive(&mut self, w: &DynamicWorld) -> bool {
        let Some(mut target) = w
            .tiles
            .get_mut(&self.target)
            .filter(|t| t.block == 271 && t.generation == self.generation)
        else {
            return false;
        };
        let mut room =
            (driver(271).unwrap().capacity * 2 - inventory_total(&target.inventory)).max(0);
        for (item, n) in self.items.iter_mut().enumerate() {
            let count = i32::from(*n).min(room);
            if count > 0 {
                inventory_add(&mut target.inventory, item as i16, count);
                room -= count;
                *n -= count as u8;
            }
        }
        let mut state = Driver::of(&target);
        state.reload = 1.;
        state.store(&mut target);
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Release {
    from: i32,
    generation: u64,
    delay: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Driver {
    pub(crate) phase: u8,
    pub(crate) reload: f32,
    efficiency: f32,
    dump_clock: f32,
    dump_cursor: u8,
    generations: Vec<(i32, u64)>,
    releases: Vec<Release>,
}

pub(crate) fn config(from: i32, link: i32) -> Result<Vec<u8>> {
    if link == -1 {
        return Ok(vec![0]);
    }
    let mut raw = vec![7];
    raw.write_i((link >> 16) - (from >> 16))?;
    raw.write_i(i32::from(link as i16) - i32::from(from as i16))?;
    Ok(raw)
}

pub(crate) fn read_tail(t: &mut DynamicTile, raw: &[u8]) -> Result<()> {
    let mut input = Cursor::new(raw);
    let link = input.read_i()?;
    let angle = input.read_f()?;
    let phase = input.read_b()?;
    if input.position() != raw.len() as u64 || !valid_angle(angle) || phase > SHOOTING {
        return Err(invalid("invalid mass driver state"));
    }
    t.config = config(t.position, link)?;
    t.mass_driver_rotation = angle;
    Driver {
        phase,
        ..Driver::default()
    }
    .store(t);
    Ok(())
}

/// A turn through north may leave one step outside [0,360) until the
/// following update. Do not wrap it in transit between server and client.
pub(crate) fn valid_angle(angle: f32) -> bool {
    (-5.0..=365.0).contains(&angle)
}

impl Driver {
    pub(crate) fn valid(&self, block: i16) -> bool {
        block == 271
            && self.phase <= SHOOTING
            && (0.0..=1.).contains(&self.reload)
            && (0.0..=1.).contains(&self.efficiency)
            && (0.0..1.).contains(&self.dump_clock)
            && self.dump_cursor < 12
            && self.generations.len() <= 64
            && self.releases.len() <= 64
            && self
                .releases
                .iter()
                .all(|r| r.from >= 0 && r.delay.is_finite() && r.delay >= 0.)
    }
    pub(crate) fn of(t: &DynamicTile) -> Self {
        match t.building_data.as_deref() {
            Some(BuildingData::Driver(d)) => d.clone(),
            _ => Self {
                phase: if t.mass_driver_waiting.is_empty() {
                    IDLE
                } else {
                    ACCEPTING
                },
                reload: (t.production_progress / driver(271).unwrap().reload).clamp(0., 1.),
                ..Self::default()
            },
        }
    }
    fn store(self, t: &mut DynamicTile) {
        t.production_progress = self.reload * driver(271).unwrap().reload;
        t.building_data = Some(Box::new(BuildingData::Driver(self)));
    }
    fn remove(&mut self, t: &mut DynamicTile, source: i32) {
        self.generations.retain(|&(p, _)| p != source);
        t.mass_driver_waiting.retain(|&p| p != source);
    }
    fn ready(&self, world: &DynamicWorld, at: i32, source: i32, spec: &DriverStats) -> bool {
        let Some(s) = world.tiles.get(&source).map(|s| s.clone()) else {
            return false;
        };
        s.block == 271
            && self
                .generations
                .iter()
                .all(|&(pos, g)| pos != source || s.generation == g)
            && Self::of(&s).efficiency > 0.
            && configured_link(&s, world.width, world.height) == Some(at)
            && distance(source, at) <= spec.range
    }
    fn release(&mut self, t: &mut DynamicTile, dt: f32) {
        let mut remaining = std::mem::take(&mut self.releases);
        remaining.retain_mut(|r| {
            r.delay -= dt;
            if r.delay > 0. {
                return true;
            }
            if self
                .generations
                .iter()
                .all(|&(p, g)| p != r.from || g == r.generation)
            {
                self.remove(t, r.from);
            }
            self.phase = IDLE;
            false
        });
        self.releases = remaining;
    }
    fn dump(&mut self, world: &DynamicWorld, t: &mut DynamicTile, dt: f32) {
        self.dump_clock += dt;
        let attempts = self.dump_clock as usize;
        self.dump_clock %= 1.;
        router::dump(world, t, &mut self.dump_cursor, attempts);
    }

    fn aim(
        &mut self,
        world: &DynamicWorld,
        t: &mut DynamicTile,
        link: i32,
        spec: &DriverStats,
    ) -> Option<Load> {
        if inventory_total(&t.inventory) < spec.minimum {
            return None;
        }
        let mut other = world.tiles.get_mut(&link).filter(|b| {
            b.block == t.block
                && b.team == t.team
                && spec.capacity - inventory_total(&b.inventory) >= spec.minimum
        })?;
        let mut receiver = Self::of(&other);
        if !other.mass_driver_waiting.contains(&t.position) {
            if other.mass_driver_waiting.len() >= 64 {
                return None;
            }
            other.mass_driver_waiting.push(t.position);
            receiver.generations.push((t.position, t.generation));
        }
        let mut launch = None;
        if self.reload <= 0.0001 {
            let angle = direction(t.position, link);
            t.mass_driver_rotation = turn(
                t.mass_driver_rotation,
                angle,
                spec.rotate_speed * self.efficiency,
            );
            if other.mass_driver_waiting.first() == Some(&t.position)
                && receiver.phase == ACCEPTING
                && angle_distance(t.mass_driver_rotation, angle) < 2.
                && angle_distance(other.mass_driver_rotation, angle + 180.) < 2.
            {
                launch = Some(self.launch(t, &other, &mut receiver, spec));
            }
        }
        receiver.store(&mut other);
        launch
    }

    fn launch(
        &mut self,
        t: &mut DynamicTile,
        other: &DynamicTile,
        receiver: &mut Self,
        spec: &DriverStats,
    ) -> Load {
        let scale = t.modifiers.time_scale;
        let speed = spec.bullet_speed * scale;
        let dist = distance(t.position, other.position);
        let delay = (dist / speed).min(spec.bullet_lifetime / scale);
        let mut items = [0u8; 22];
        // Fill the bolt in content order up to the outgoing capacity. A
        // receiver can temporarily hold two loads, including mixed output.
        t.inventory.sort_by_key(|e| e.0);
        let mut space = spec.capacity;
        for (id, n) in &mut t.inventory {
            if space <= 0 {
                break;
            }
            let Some(item) = items.get_mut(*id as usize) else {
                continue;
            };
            let count = (*n).min(space);
            if count > 0 {
                *item += count as u8;
                *n -= count;
                space -= count;
            }
        }
        t.inventory.retain(|e| e.1 > 0);
        receiver.releases.push(Release {
            from: t.position,
            generation: t.generation,
            delay,
        });
        self.reload = 1.;
        self.phase = IDLE;
        Load {
            target: other.position,
            generation: other.generation,
            items,
        }
    }

    fn tick(
        &mut self,
        world: &DynamicWorld,
        t: &mut DynamicTile,
        spec: &DriverStats,
        dt: f32,
        power: f32,
    ) -> Option<Load> {
        self.efficiency = if t.enabled { power.clamp(0., 1.) } else { 0. };
        let delta = dt * t.modifiers.time_scale;
        let link = valid_mass_driver_link(world, t);
        if let Some(pos) =
            link.filter(|p| configured_link(t, world.width, world.height) != Some(*p))
        {
            t.config = config(t.position, pos).unwrap_or_default();
        }
        self.reload = (self.reload - delta * self.efficiency / spec.reload).max(0.);
        if let Some(&source) = t.mass_driver_waiting.first() {
            if !self.ready(world, t.position, source, spec) {
                self.remove(t, source);
            }
        }
        let space = |b: &DynamicTile| {
            !b.mass_driver_waiting.is_empty()
                && spec.capacity - inventory_total(&b.inventory) >= spec.minimum
        };
        if self.phase == IDLE {
            if space(t) {
                self.phase = ACCEPTING;
            } else if link.is_some() {
                self.phase = SHOOTING;
            }
        }
        if self.phase != SHOOTING {
            self.dump(world, t, delta);
        }
        if self.efficiency <= 0. {
            return None;
        }
        match self.phase {
            ACCEPTING if space(t) => {
                let target = direction(t.position, t.mass_driver_waiting[0]);
                t.mass_driver_rotation = turn(
                    t.mass_driver_rotation,
                    target,
                    spec.rotate_speed * self.efficiency,
                );
            }
            SHOOTING if !space(t) && link.is_some() => {
                return self.aim(world, t, link.unwrap(), spec)
            }
            _ => self.phase = IDLE,
        }
        None
    }
}

fn relative(from: i32, to: i32) -> (f32, f32) {
    (
        ((to >> 16) - (from >> 16)) as f32 * 8.,
        (i32::from(to as i16) - i32::from(from as i16)) as f32 * 8.,
    )
}
pub(crate) fn direction(from: i32, to: i32) -> f32 {
    let (x, y) = relative(from, to);
    arc_angle(x, y)
}
pub(crate) fn distance(from: i32, to: i32) -> f32 {
    let (x, y) = relative(from, to);
    (x * x + y * y).sqrt()
}

/// Timed deliveries from checkpoints written before physical driver bolts.
fn land(t: &mut DynamicTile, spec: &DriverStats, dt: f32, old: usize) {
    let mut delivered = false;
    let mut capacity = (spec.capacity * 2 - inventory_total(&t.inventory)).max(0);
    let mut index = 0;
    t.mass_driver_incoming
        .retain_mut(|&mut (_, item, n, ref mut left)| {
            if index < old {
                *left -= dt;
            }
            index += 1;
            if *left > 0. {
                return true;
            }
            let count = capacity.min(n);
            if count > 0 {
                inventory_add(&mut t.inventory, item, count);
                capacity -= count;
            }
            delivered = true;
            false
        });
    if delivered {
        let mut state = Driver::of(t);
        state.reload = 1.;
        state.store(t);
    }
}

/// Delayed queue releases run before Groups.build. Preserve the previous
/// delivery list until the end of the pass for checkpoints with timed cargo.
#[derive(Default)]
pub(crate) struct Turns {
    legacy: Vec<(u64, i32, usize)>,
    changed: bool,
}

impl Turns {
    pub(crate) fn begin(world: &DynamicWorld, dt: f32) -> Self {
        let mut turns = Self::default();
        for mut t in world
            .tiles
            .iter_mut()
            .filter(|t| t.block == 271 && !t.modifiers.editor_placed)
        {
            if !t.mass_driver_incoming.is_empty() {
                turns
                    .legacy
                    .push((t.generation, t.position, t.mass_driver_incoming.len()));
            }
            if matches!(t.building_data.as_deref(),Some(BuildingData::Driver(s)) if !s.releases.is_empty())
            {
                let mut state = Driver::of(&t);
                state.release(&mut t, dt);
                state.store(&mut t);
                turns.changed = true;
            }
        }
        turns
    }
    pub(crate) fn finish(self, world: &DynamicWorld, dt: f32) -> bool {
        let spec = driver(271).unwrap();
        let mut changed = self.changed;
        for (generation, pos, count) in self.legacy {
            if let Some(mut t) = world.tiles.get_mut(&pos).filter(|q| {
                q.block == 271 && q.generation == generation && !q.mass_driver_incoming.is_empty()
            }) {
                land(&mut t, spec, dt, count);
                changed = true;
            }
        }
        changed
    }
}

pub(crate) fn update(world: &DynamicWorld, mut t: DynamicTile, dt: f32, power: f32) -> bool {
    let pos = t.position;
    let spec = driver(271).unwrap();
    let mut changed = false;
    let mut state = Driver::of(&t);
    let before = t.inventory.clone();
    let original = t.config.clone();
    let load = state.tick(world, &mut t, spec, dt, power);
    if let Some(mut live) = world
        .tiles
        .get_mut(&pos)
        .filter(|q| q.identity() == t.identity() && q.block == 271 && q.team == t.team)
    {
        changed |= live.mass_driver_rotation != t.mass_driver_rotation
            || live.mass_driver_waiting != t.mass_driver_waiting
            || state.reload > 0.
            || Driver::of(&live).phase != state.phase;
        live.mass_driver_rotation = t.mass_driver_rotation;
        live.mass_driver_waiting = t.mass_driver_waiting;
        if live.config == original {
            live.config = t.config;
        }
        if t.inventory != before {
            for (id, count) in before {
                let spent = count - crate::network::economy::inventory_count(&t.inventory, id);
                if spent > 0 {
                    inventory_remove(&mut live.inventory, id, spent);
                }
            }
            changed = true;
        }
        state.store(&mut live);
        let (team, scale) = (live.team, live.modifiers.time_scale);
        drop(live);
        if let Some(cargo) = load {
            crate::network::combat::bolts::launch(world, pos, team, scale, cargo);
        }
    }

    changed
}

/// Standalone driver pass for callers that advance only this family.
pub(crate) fn advance(world: &DynamicWorld, dt: f32, power: &HashMap<i32, f32>) -> bool {
    let turns = Turns::begin(world, dt);
    let mut order: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|q| q.block == 271)
        .map(|q| (q.generation, q.position))
        .collect();
    order.sort_unstable();
    let mut changed = false;
    for (generation, pos) in order {
        let Some(tile) = world
            .tiles
            .get(&pos)
            .filter(|t| t.block == 271 && t.generation == generation)
            .map(|t| t.clone())
        else {
            continue;
        };
        changed |= update(world, tile, dt, power.get(&pos).copied().unwrap_or(0.));
    }
    changed | turns.finish(world, dt)
}
