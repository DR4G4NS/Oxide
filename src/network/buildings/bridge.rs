//! An item bridge has a staging inventory at each end. Only the unpowered
//! variant carries a second, timestamped queue. Liquid bridges share the
//! link, warmup and activity flags but carry liquid in their own module.
use super::{
    buffer::{Buffer, Format},
    construction::dynamic_at,
    data::BuildingData,
    distribution::invalid,
};
use crate::{
    game::building::{transport, TransportStats},
    network::{
        codec::{Reads, Writes},
        economy::{
            accept_logistics_item_from, aligned_direction as direction, configured_link,
            conveyor_facing_edge, inventory_add, inventory_remove, inventory_total,
            offset_position, valid_bridge_link,
        },
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Result};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bridge {
    warmup: f32,
    incoming: Vec<i32>,
    moved: bool,
    previous_moved: bool,
    linked: bool,
    buffered: Buffer,
    counter: f32,
    dump_accum: f32,
    dump_index: u8,
    take_index: i16,
    last_check: f32,
    last_poll: f32,
    #[serde(skip)]
    sample: Option<f32>,
    #[serde(skip)]
    clock: f32,
    #[serde(skip)]
    last_time: f32,
}

fn stats(block: i16) -> &'static TransportStats {
    transport(block).expect("bridge content")
}

impl Bridge {
    pub(crate) fn valid(&self, block: i16) -> bool {
        matches!(block, 262 | 263 | 293 | 294)
            && (0.0..=1.).contains(&self.warmup)
            && self.incoming.len() <= 127
            && self.buffered.valid(Format::Bridge, stats(block).buffer)
            && self.counter.is_finite()
            && (0.0..2.).contains(&self.counter)
            && (0.0..1.).contains(&self.dump_accum)
            && (0..=22).contains(&self.take_index)
            && self.last_check.is_finite()
            && self.last_poll.is_finite()
    }

    fn new(block: i16) -> Self {
        Self {
            warmup: 0.,
            incoming: vec![],
            moved: false,
            previous_moved: false,
            linked: false,
            buffered: Buffer::new(stats(block).buffer),
            counter: 0.,
            dump_accum: 0.,
            dump_index: 0,
            take_index: 0,
            last_check: 0.,
            last_poll: 0.,
            sample: None,
            clock: 0.,
            last_time: 0.,
        }
    }
    fn current(t: &DynamicTile) -> Option<&Self> {
        if let Some(BuildingData::Bridge(state)) = t.building_data.as_deref() {
            Some(state)
        } else {
            None
        }
    }
    fn store(self, t: &mut DynamicTile) {
        if let Some(BuildingData::Bridge(old)) = t.building_data.as_deref_mut() {
            *old = self;
        } else {
            t.building_data = Some(Box::new(BuildingData::Bridge(self)));
        }
    }

    /// Pre-160.9 JSON stored in-flight items in the conveyor field. The
    /// counter on those tiles was a mirror of the queue, not a second stack.
    fn recover(t: &mut DynamicTile, now: f32) -> Self {
        let mut state = Self::new(t.block);
        if matches!(t.block, 262 | 263) {
            let s = stats(t.block);
            if !t.conveyor_items.is_empty() {
                for (id, y) in std::mem::take(&mut t.conveyor_items) {
                    if crate::game::content::item_stats(id).is_none() {
                        continue;
                    }
                    if s.buffer > 0 {
                        let fraction = if y.is_finite() { y.clamp(0., 1.) } else { 0. };
                        state
                            .buffered
                            .push(Format::Bridge, id, now - s.speed * fraction);
                    } else if inventory_total(&t.inventory) < s.capacity {
                        inventory_add(&mut t.inventory, id, 1);
                    }
                }
            } else if t.inventory.is_empty()
                && crate::game::content::item_stats(t.stored_item).is_some()
            {
                inventory_add(
                    &mut t.inventory,
                    t.stored_item,
                    t.stored_amount.clamp(0, s.capacity),
                );
            }
            t.stored_item = -1;
            t.stored_amount = 0;
            t.transport_progress = 0.;
        }
        state
    }
    fn take(t: &mut DynamicTile, now: f32) -> Self {
        if let Some(BuildingData::Bridge(b)) = t.building_data.take().map(|x| *x) {
            b
        } else {
            Self::recover(t, now)
        }
    }

    fn take_item(&mut self, t: &mut DynamicTile) -> Option<i16> {
        let id = t
            .inventory
            .iter()
            .filter(|(_, n)| *n > 0)
            .map(|&(id, _)| id)
            .min_by_key(|&id| (id - self.take_index).rem_euclid(22))?;
        self.take_index = id + 1;
        inventory_remove(&mut t.inventory, id, 1);
        Some(id)
    }

    fn interval(last: &mut f32, clock: f32, delay: f32) -> bool {
        if clock < *last || clock - *last >= delay {
            *last = clock;
            true
        } else {
            false
        }
    }

    fn begin(&mut self, t: &DynamicTile, now: f32, dt: f32, power: f32) -> f32 {
        self.clock = if self.last_time == now {
            self.clock + dt
        } else {
            now
        };
        self.last_time = now;
        let efficiency = if t.enabled && self.linked {
            power.clamp(0., 1.)
        } else {
            0.
        };
        self.sample = Some(efficiency);
        if t.enabled && Self::interval(&mut self.last_check, self.clock, 30.) {
            self.previous_moved = self.moved;
            self.moved = false;
        }
        efficiency
    }

    fn refresh(&mut self, world: &DynamicWorld, t: &DynamicTile, now: f32) -> Option<i32> {
        let mut i = 0;
        while i < self.incoming.len() {
            let p = self.incoming[i];
            if dynamic_at(world, p).is_some_and(|b| {
                b.team == t.team
                    && b.block == t.block
                    && configured_link(&b, world.width, world.height) == Some(t.position)
                    && distance(t.position, p).is_some_and(|v| v <= stats(t.block).range)
            }) {
                i += 1;
            } else {
                self.incoming.swap_remove(i);
            }
        }
        let target = valid_bridge_link(world, t, stats(t.block).range);
        self.linked = target.is_some();
        if let Some(pos) = target {
            if let Some(mut other) = world.tiles.get_mut(&pos).filter(|b| b.block == t.block) {
                let mut state = Self::take(&mut other, now);
                if state.incoming.len() < 127 && !state.incoming.contains(&t.position) {
                    state.incoming.push(t.position);
                }
                state.store(&mut other);
            }
        }
        target
    }

    fn update_item(
        &mut self,
        t: &mut DynamicTile,
        world: &DynamicWorld,
        to: i32,
        dt: f32,
        efficiency: f32,
    ) {
        let s = stats(t.block);
        let scale = t.modifiers.time_scale;
        let origin = t.position;
        let send = |id| accept_logistics_item_from(world, to, id, Some(origin), 0);
        if s.buffer > 0 {
            if self.buffered.len() < s.buffer {
                if let Some(id) = self.take_item(t) {
                    self.buffered.push(Format::Bridge, id, self.clock);
                }
            }
            if Self::interval(&mut self.last_poll, self.clock, 4. / scale) {
                if let Some(id) = self
                    .buffered
                    .ready(Format::Bridge, self.clock, s.speed / scale)
                {
                    if send(id) {
                        self.buffered.pop();
                        self.moved = true;
                    }
                }
            }
        } else {
            self.counter += efficiency * (dt * scale);
            // An oversized simulation step can cover many periods. Once
            // every available type has failed there can be no new capacity.
            let mut attempts = 0;
            while self.counter >= s.transport_time {
                if let Some(id) = self.take_item(t) {
                    if send(id) {
                        self.moved = true;
                    } else {
                        inventory_add(&mut t.inventory, id, 1);
                    }
                } else {
                    self.counter %= s.transport_time;
                    break;
                }
                self.counter -= s.transport_time;
                attempts += 1;
                if attempts >= 64 {
                    self.counter %= s.transport_time;
                    break;
                }
            }
        }
    }

    fn dump(&mut self, t: &mut DynamicTile, world: &DynamicWorld, dt: f32) {
        let tries = if t.block == 262 {
            1
        } else {
            self.dump_accum += dt * t.modifiers.time_scale;
            let tries = self.dump_accum as usize;
            self.dump_accum %= 1.;
            tries.min(stats(t.block).capacity as usize)
        };
        if t.inventory.is_empty() || tries == 0 {
            return;
        }
        let mut candidates = vec![];
        for dir in 0..4u8 {
            let pos = offset_position(t.position, dir);
            if dynamic_at(world, pos).is_some_and(|b| b.team == t.team)
                || crate::network::world::core_team_at_position(world, pos) == Some(t.team)
            {
                candidates.push((dir, pos));
            }
        }
        if candidates.is_empty() {
            return;
        }
        t.inventory.sort_unstable_by_key(|v| v.0);
        for _ in 0..tries {
            let mut done = false;
            for _ in 0..candidates.len() {
                let i = usize::from(self.dump_index) % candidates.len();
                let (dir, pos) = candidates[i];
                self.dump_index = ((i + 1) % candidates.len()) as u8;
                if self
                    .incoming
                    .iter()
                    .any(|&p| direction(t.position, p) == Some(dir))
                {
                    continue;
                }
                if let Some(id) = t.inventory.iter().find_map(|&(id, n)| {
                    (n > 0 && accept_logistics_item_from(world, pos, id, Some(t.position), 0))
                        .then_some(id)
                }) {
                    inventory_remove(&mut t.inventory, id, 1);
                    done = true;
                    break;
                }
            }
            if !done || t.inventory.is_empty() {
                break;
            }
        }
    }
}

pub(crate) fn distance(from: i32, to: i32) -> Option<i32> {
    let dx = ((to >> 16) - (from >> 16)).abs();
    let dy = (i32::from(to as i16) - i32::from(from as i16)).abs();
    ((dx == 0) != (dy == 0)).then_some(dx + dy)
}

pub(crate) fn consumes_power(t: &DynamicTile) -> bool {
    t.enabled && Bridge::current(t).is_some_and(|b| b.linked)
}

pub(crate) fn accepts(world: &DynamicWorld, t: &DynamicTile, from: i32) -> bool {
    let Some(src) = dynamic_at(world, from) else {
        return false;
    };
    if src.team != t.team {
        return false;
    }
    let range = stats(t.block).range;
    if src.block == t.block && valid_bridge_link(world, &src, range) == Some(t.position) {
        return true;
    }
    let Some(link) = valid_bridge_link(world, t, range) else {
        return false;
    };
    let edge = conveyor_facing_edge(&src, t.position).unwrap_or(src.position);
    direction(t.position, link) != direction(t.position, edge)
}

pub(crate) fn accept_item(
    world: &DynamicWorld,
    t: &DynamicTile,
    from: Option<i32>,
    id: i16,
) -> bool {
    if !from.is_some_and(|p| accepts(world, t, p)) {
        return false;
    }
    let now = *world.game_state.simulation_time.read();
    let Some(mut live) = world
        .tiles
        .get_mut(&t.position)
        .filter(|b| b.block == t.block)
    else {
        return false;
    };
    if Bridge::current(&live).is_none() {
        let state = Bridge::recover(&mut live, now);
        state.store(&mut live);
    }
    if inventory_total(&live.inventory) >= stats(t.block).capacity {
        return false;
    }
    inventory_add(&mut live.inventory, id, 1);
    true
}

pub(crate) fn advance(world: &DynamicWorld, mut t: DynamicTile, dt: f32, power: f32) -> bool {
    let now = *world.game_state.simulation_time.read();
    let mut state = Bridge::take(&mut t, now);
    let eff = state.begin(
        &t,
        now,
        dt,
        if matches!(t.block, 262 | 293) {
            1.
        } else {
            power
        },
    );
    if t.enabled {
        if let Some(to) = state.refresh(world, &t, now) {
            let step = (1. / 30.) * dt;
            state.warmup = if state.warmup < eff {
                (state.warmup + step).min(eff)
            } else {
                (state.warmup - step).max(eff)
            };
            if matches!(t.block, 262 | 263) {
                state.update_item(&mut t, world, to, dt, eff);
            }
        } else {
            state.warmup = 0.;
            if matches!(t.block, 262 | 263) {
                state.dump(&mut t, world, dt);
            }
        }
    }
    if let Some(mut live) = world
        .tiles
        .get_mut(&t.position)
        .filter(|b| b.block == t.block && b.generation == t.generation)
    {
        if matches!(t.block, 262 | 263) {
            live.inventory = t.inventory;
            live.stored_item = -1;
            live.stored_amount = 0;
            live.conveyor_items.clear();
            live.transport_progress = 0.;
        }
        state.store(&mut live);
        true
    } else {
        false
    }
}

pub(crate) fn can_flow(t: &DynamicTile, to: Option<i32>) -> bool {
    if !t.enabled {
        return false;
    }
    let Some(state) = Bridge::current(t) else {
        return false;
    };
    if state.linked {
        return state.warmup >= 0.25;
    }
    to.is_none_or(|p| {
        !state
            .incoming
            .iter()
            .any(|&src| direction(t.position, src) == direction(t.position, p))
    })
}

pub(crate) fn mark_flow(t: &mut DynamicTile, amount: f32) {
    if let Some(BuildingData::Bridge(state)) = t.building_data.as_deref_mut() {
        if state.linked && amount > 0.05 {
            state.moved = true;
        }
    }
}

pub(crate) fn read_tail(t: &mut DynamicTile, raw: &[u8], revision: u8) -> Result<()> {
    let mut input = Cursor::new(raw);
    let mut state = Bridge::new(t.block);
    let link = input.read_i()?;
    state.warmup = input.read_f()?;
    let n = input.read_b()?;
    if n > 127 {
        return Err(invalid("invalid incoming bridge count"));
    }
    for _ in 0..n {
        state.incoming.push(input.read_i()?);
    }
    if revision >= 1 {
        state.moved = input.read_bool()?;
        state.previous_moved = state.moved;
    }
    let cap = stats(t.block).buffer;
    if cap > 0 {
        state.buffered = Buffer::read(&mut input, Format::Bridge, cap, false)?;
    }
    if input.position() != raw.len() as u64 || !state.valid(t.block) {
        return Err(invalid("invalid bridge body"));
    }
    let mut config = vec![0];
    if link != -1 {
        config[0] = 7;
        config.write_i((link >> 16) - (t.position >> 16))?;
        config.write_i(i32::from(link as i16) - i32::from(t.position as i16))?;
    }
    t.config = config;
    state.store(t);
    Ok(())
}

pub(crate) fn write_sync(
    out: &mut Vec<u8>,
    t: &DynamicTile,
    power: &std::collections::HashMap<i32, f32>,
    world: Option<&DynamicWorld>,
) -> Result<()> {
    let (width, height) = world.map_or((i32::from(i16::MAX) + 1, i32::from(i16::MAX) + 1), |w| {
        (w.width, w.height)
    });
    let now = world.map_or(0., |w| *w.game_state.simulation_time.read());
    let legacy;
    let mut migrated;
    let (t, state) = if let Some(state) = Bridge::current(t) {
        (t, state)
    } else {
        migrated = t.clone();
        legacy = Bridge::recover(&mut migrated, now);
        (&migrated, &legacy)
    };
    if !state.valid(t.block) {
        return Err(invalid("invalid bridge state"));
    }
    let has_power = matches!(t.block, 263 | 294);
    let has_items = matches!(t.block, 262 | 263);
    let link = configured_link(t, width, height).unwrap_or(-1);
    let supply = if has_power {
        power
            .get(&t.position)
            .copied()
            .unwrap_or(t.power_stored)
            .clamp(0., 1.)
    } else {
        1.
    };
    let active = state.sample.unwrap_or_else(|| {
        if world.map_or(link != -1, |w| {
            valid_bridge_link(w, t, stats(t.block).range).is_some()
        }) {
            supply
        } else {
            0.
        }
    });
    super::base::header(
        out,
        t,
        8 | if has_items { 1 } else { 4 } | if has_power { 2 } else { 0 },
    )?;
    if has_items {
        let mut items = t.inventory.clone();
        items.retain(|&(id, n)| n > 0 && crate::game::content::item_stats(id).is_some());
        items.sort_unstable_by_key(|v| v.0);
        out.write_s(items.len() as i16)?;
        for (id, n) in items {
            out.write_s(id)?;
            out.write_i(n)?;
        }
    }
    if has_power {
        super::snapshot::write_power_module(out, t, supply)?;
    }
    if !has_items {
        super::snapshot::write_liquid_module(out, t)?;
    }
    super::base::finish(out, t, (active * 255.) as u8, 255)?;
    out.write_i(link)?;
    out.write_f(state.warmup)?;
    out.write_b(state.incoming.len() as u8)?;
    for &src in &state.incoming {
        out.write_i(src)?;
    }
    out.write_bool(state.moved || state.previous_moved)?;
    if t.block == 262 {
        state.buffered.write(out)?;
    }
    Ok(())
}
