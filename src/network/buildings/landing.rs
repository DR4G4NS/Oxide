//! Landing pads store the selected item independently of an incoming shipment.
use super::{
    config,
    data::BuildingData,
    distribution::{invalid, selection},
};
use crate::engine::world_stream::entity_content::EntityContent;
use crate::{
    game::{
        building::{pad, PadStats},
        content::{block_stats, item_stats},
    },
    network::{
        codec::{Reads, Writes},
        economy::{
            continuous_liquid_efficiency, inventory_add, inventory_total, stored_liquid_amount,
        },
        outbound::FrameEmit,
        protocol::LANDING_PAD_LANDED_PACKET_ID,
        wire::encode::frame_generated_packet,
        world::{DynamicTile, DynamicWorld},
    },
};
pub(crate) mod carried;
mod shipping;
use serde::{Deserialize, Serialize};
pub(super) use shipping::retire;
#[cfg(test)]
use std::collections::HashMap;
use std::io::{Cursor, Result};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Landing {
    priority: i32,
    #[serde(default)]
    sample: Option<f32>,
    #[serde(default)]
    dump_clock: f32,
    #[serde(default)]
    cursor: u8,
    cooldown: f32,
    arriving: i16,
    timer: f32,
    liquid_removed: f32,
}
impl Landing {
    fn idle(priority: i32) -> Self {
        Self {
            priority,
            sample: None,
            dump_clock: 0.,
            cursor: 0,
            cooldown: 0.,
            arriving: -1,
            timer: 0.,
            liquid_removed: 0.,
        }
    }

    pub(crate) fn valid(&self) -> bool {
        (self.arriving == -1 || item_stats(self.arriving).is_some())
            && self.sample.is_none_or(|s| (0. ..=1.).contains(&s))
            && (0. ..1.).contains(&self.dump_clock)
            && (0. ..=1.).contains(&self.cooldown)
            && (0. ..1.).contains(&self.timer)
            && (0. ..=crate::game::building::pad(428).unwrap().amount)
                .contains(&self.liquid_removed)
    }
}

pub(crate) fn allowed(world: &DynamicWorld, team: u8, raw: &[u8]) -> bool {
    let rules = world.wave_rules.read();
    if !(rules.editor
        || rules.infinite_resources
        || rules.allow_edit_world_processors
        || rules.details.sector.is_some()
        || (team != rules.default_team && !rules.pvp && team != 0))
    {
        return false;
    }
    match config::selected_item(raw) {
        None => false,
        Some(None) => true,
        Some(Some(i)) => item_stats(i).is_some_and(|s| {
            !s.removed
                && (rules.details.sector.is_none() || shipping::unlocked(world, i))
                && match rules.planet.as_str() {
                    "serpulo" => s.serpulo,
                    "erekir" => s.erekir,
                    "sun" => s.sun,
                    _ => s.serpulo && s.erekir,
                }
        }),
    }
}

pub(crate) fn initialize(world: &DynamicWorld, position: i32, raw: &[u8]) {
    let Some((key, team)) = world
        .tiles
        .get(&position)
        .filter(|t| t.block == 428 && t.building_data.is_none())
        .map(|t| (t.identity(), t.team))
    else {
        return;
    };
    let ok = allowed(world, team, raw);
    let priority = world.game_state.extras.destruction.lock().rand.next_long() as i32;
    if let Some(mut t) = world
        .tiles
        .get_mut(&position)
        .filter(|t| t.identity() == key && t.block == 428)
    {
        t.building_data = Some(Box::new(BuildingData::Landing(Landing::idle(priority))));
        if !ok {
            t.config = vec![0];
        }
    }
}

pub(crate) fn read(
    t: &mut DynamicTile,
    raw: &[u8],
    revision: u8,
    ids: &EntityContent,
) -> Result<()> {
    let mut c = Cursor::new(raw);
    let item = selection(ids.item(c.read_s()?)?, config::CONTENT_ITEM)?;
    let mut state = Landing::idle(c.read_i()?);
    state.cooldown = c.read_f()?;
    if revision >= 1 {
        state.arriving = ids.item(c.read_s()?)?;
        state.timer = c.read_f()?;
        state.liquid_removed = c.read_f()?;
    }
    if !state.valid() || c.position() != raw.len() as u64 {
        return Err(invalid("invalid landing pad state"));
    }
    t.config = item;
    t.building_data = Some(Box::new(BuildingData::Landing(state)));
    Ok(())
}

pub(crate) fn write(out: &mut Vec<u8>, t: &DynamicTile) -> Result<()> {
    let state = Landing::of(t);
    out.write_s(config::selected_item(&t.config).flatten().unwrap_or(-1))?;
    out.write_i(state.priority)?;
    out.write_f(state.cooldown)?;
    out.write_s(state.arriving)?;
    out.write_f(state.timer)?;
    out.write_f(state.liquid_removed)
}

pub(crate) fn read_launch(t: &mut DynamicTile, tail: &[u8]) -> Result<()> {
    let counter = f32::from_be_bytes(
        tail.try_into()
            .map_err(|_| invalid("launch counter width"))?,
    );
    if !counter.is_finite() || counter < 0. {
        return Err(invalid("invalid launch counter"));
    }
    t.production_progress = counter;
    Ok(())
}

pub(crate) fn progress(t: &DynamicTile) -> f32 {
    pad(t.block).map_or(0., |s| (t.production_progress / s.duration).clamp(0., 1.))
}

pub(crate) fn requests_power(t: &DynamicTile) -> bool {
    pad(t.block).is_some_and(|s| {
        t.enabled
            && t.production_progress < s.duration
            && (s.liquid < 0 || stored_liquid_amount(t, s.liquid) > 0.)
    })
}

fn launch_efficiency(t: &DynamicTile, s: &PadStats, dt: f32, power: f32) -> f32 {
    if !t.enabled || t.production_progress >= s.duration {
        return 0.;
    }
    let available = power.clamp(0., 1.);
    if s.liquid < 0 {
        available
    } else if dt <= 1e-8 {
        0.
    } else {
        available.min(continuous_liquid_efficiency(t, s.liquid, s.amount, dt))
    }
}

fn supplied(t: &DynamicTile, s: &PadStats) -> f32 {
    f32::from(t.enabled && stored_liquid_amount(t, s.liquid) >= s.amount)
}

/// Snapshots use the efficiency seen at the start of the update. The
/// last drop of water or oil might have been consumed since then.
pub(crate) fn sample(t: &DynamicTile, power: f32) -> f32 {
    let Some(s) = pad(t.block) else { return 0. };
    match t.building_data.as_deref() {
        Some(BuildingData::LaunchEfficiency(n)) => *n,
        Some(BuildingData::Landing(a)) => a.sample.unwrap_or_else(|| supplied(t, s)),
        _ if t.block == 428 => supplied(t, s),
        _ => launch_efficiency(t, s, t.modifiers.time_scale, power),
    }
}

fn remove(t: &mut DynamicTile, liquid: i16, n: f32) {
    if n > 0. {
        let next = (stored_liquid_amount(t, liquid) - n).max(0.);
        super::base::set_liquid(t, liquid, next);
    }
}

fn launch(t: &mut DynamicTile, s: &PadStats, dt: f32, power: f32) -> (bool, Vec<(i16, i32)>) {
    let scaled = dt * t.modifiers.time_scale;
    let active = launch_efficiency(t, s, scaled, power);
    let mut changed =
        !matches!(t.building_data.as_deref(),Some(BuildingData::LaunchEfficiency(e)) if *e==active);
    if changed {
        t.building_data = Some(Box::new(BuildingData::LaunchEfficiency(active)));
    }
    if active > 0. {
        let work = active * scaled;
        remove(t, s.liquid, s.amount * work);
        t.production_progress += work;
        changed = true;
    }
    // A charged pad can fire when the last item arrives without using
    // further power. Custom games also create the timed payload.
    if t.production_progress >= s.duration
        && inventory_total(&t.inventory) >= block_stats(t.block).item_capacity
    {
        t.production_progress = 0.;
        return (true, std::mem::take(&mut t.inventory));
    }
    (changed, Vec::new())
}

impl Landing {
    fn of(t: &DynamicTile) -> Self {
        match t.building_data.as_deref() {
            Some(BuildingData::Landing(a)) => a.clone(),
            Some(BuildingData::LandingPriority(p)) => Self::idle(*p),
            _ => Self::idle(0),
        }
    }

    /// Descent follows global time even when power or logic changes.
    /// Consume the exact remainder on touchdown, including fractional frames.
    fn descend(&mut self, t: &mut DynamicTile, s: &PadStats, dt: f32) {
        self.timer += dt / s.duration;
        let amount = (s.amount / s.duration * dt).min(s.amount - self.liquid_removed);
        self.liquid_removed += amount;
        remove(t, s.liquid, amount);
        if self.timer >= 1. {
            remove(t, s.liquid, s.amount - self.liquid_removed);
            let capacity = block_stats(t.block).item_capacity;
            t.inventory.retain(|&(id, _)| id != self.arriving);
            t.inventory.push((self.arriving, capacity));
            t.inventory.sort_unstable_by_key(|p| p.0);
            self.arriving = -1;
            self.timer = 0.;
        }
    }

    fn update(&mut self, t: &mut DynamicTile, s: &PadStats, dt: f32) -> usize {
        self.sample = Some(supplied(t, s));
        if self.arriving >= 0 {
            self.descend(t, s, dt);
        }
        let scaled = dt * t.modifiers.time_scale;
        if self.arriving < 0 {
            self.cooldown = (self.cooldown - scaled / s.cooldown).clamp(0., 1.);
        }
        if t.inventory.is_empty() {
            return 0;
        }
        self.dump_clock += scaled;
        let attempts = self.dump_clock as usize;
        self.dump_clock %= 1.;
        attempts
    }

    fn ready(&self, t: &DynamicTile) -> Option<i16> {
        if self.arriving >= 0
            || self.cooldown > 0.
            || self.sample != Some(1.)
            || inventory_total(&t.inventory) != 0
        {
            return None;
        }
        config::selected_item(&t.config).flatten()
    }

    fn begin_descent(&mut self, item: i16) {
        self.cooldown = 1.;
        self.arriving = item;
        self.timer = 0.;
        self.liquid_removed = 0.;
    }
}

fn receipt(world: &DynamicWorld, team: u8, item: i16) {
    let amount = block_stats(428).item_capacity;
    crate::network::simulation::campaign::produced(world, team, 0, item, amount);
    if let Some(f) = world.game_state.extras.campaign.lock().freight() {
        f.receive(item, amount);
    }
}

fn notify(out: &dyn FrameEmit, pos: i32) {
    if let Ok(frame) =
        frame_generated_packet(LANDING_PAD_LANDED_PACKET_ID, &pos.to_be_bytes(), false)
    {
        out.broadcast(frame);
    }
}

fn reserve(t: &mut DynamicTile, attempts: usize) -> DynamicTile {
    let mut batch = t.clone();
    let maximum = i32::try_from(attempts).unwrap_or(i32::MAX);
    for ((_, available), (_, n)) in t.inventory.iter_mut().zip(&mut batch.inventory) {
        *n = (*n).min(maximum);
        *available -= *n;
    }
    t.inventory.retain(|&(_, n)| n > 0);
    batch
}

fn release(world: &DynamicWorld, team: u8, at: (f32, f32), mut cargo: Vec<(i16, i32)>) {
    cargo.retain(|(_, n)| *n > 0);
    cargo.sort_unstable_by_key(|(item, _)| *item);
    // Launch sound pitch shares the random stream.
    world.game_state.extras.destruction.lock().rand.next_float();
    crate::network::simulation::campaign::add_launch(
        world,
        crate::state::launch::Flight {
            id: world.next_entity_id(),
            team,
            cargo,
            at,
            lifetime: 120.,
            elapsed: 0.,
            smoke_at: 0.,
        },
    );
}

pub(crate) fn in_flight(
    world: &DynamicWorld,
    t: &mut DynamicTile,
    dt: f32,
    at: (f32, f32),
) -> (f32, bool) {
    let Some(spec) = pad(t.block) else {
        return (0., false);
    };
    let (busy, cargo) = launch(t, spec, dt, t.power_stored);
    if !cargo.is_empty() {
        release(world, t.team, at, cargo);
    }
    (sample(t, t.power_stored), busy)
}

/// The first LandingPadBuild in Groups.build resolves the previous
/// frame's requests. Later pads may append new requests for the next one.
#[derive(Default)]
pub(crate) struct Turns {
    queue: Option<shipping::Queue>,
    started: bool,
}

impl Turns {
    pub(crate) fn update(
        &mut self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        tile: &DynamicTile,
        dt: f32,
        power: f32,
    ) -> bool {
        let (pos, generation, block) = (tile.position, tile.generation, tile.block);
        let owner = if block == 428 {
            let rules = world.wave_rules.read();
            rules.details.sector.as_ref().map(|_| rules.default_team)
        } else {
            None
        };
        if let Some(owner) = owner.filter(|_| !self.started) {
            self.started = true;
            self.queue = shipping::Queue::advance(world, out, dt, owner, None);
        }
        let Some(s) = pad(block) else {
            return false;
        };
        let Some(mut live) = world
            .tiles
            .get_mut(&pos)
            .filter(|t| t.block == block && t.generation == generation)
        else {
            return false;
        };
        if block != 428 {
            let (busy, payload) = launch(&mut live, s, dt, power);
            if !payload.is_empty() {
                let team = live.team;
                drop(live);
                release(
                    world,
                    team,
                    super::construction::building_world_center(pos, block),
                    payload,
                );
            }
            return busy;
        }
        let mut state = Landing::of(&live);
        if state.arriving < 0
            && state.cooldown <= 0.
            && live.inventory.is_empty()
            && (supplied(&live, s) == 0. || config::selected_item(&live.config).flatten().is_none())
        {
            let sample = supplied(&live, s);
            if state.sample != Some(sample) {
                state.sample = Some(sample);
                live.building_data = Some(Box::new(BuildingData::Landing(state)));
                return true;
            }
            return false;
        }
        let arrival = state.arriving;
        let team = live.team;
        let attempts = state.update(&mut live, s, dt);
        if arrival >= 0 && state.arriving < 0 && Some(team) == owner {
            receipt(world, team, arrival);
        }
        if attempts > 0 {
            // Reserve one candidate per item and attempt while locked. This
            // prevents a simultaneous withdrawal from spending the same item.
            let mut cargo = reserve(&mut live, attempts);
            drop(live);
            super::router::dump(world, &mut cargo, &mut state.cursor, attempts);
            let Some(current) = world.tiles.get_mut(&pos).filter(|b| {
                b.identity() == cargo.identity() && b.block == block && b.team == cargo.team
            }) else {
                return true;
            };
            live = current;
            for (id, n) in cargo.inventory {
                inventory_add(&mut live.inventory, id, n);
            }
        }
        let mut landed = false;
        let mut reserve = None;
        if let Some(item) = state.ready(&live) {
            if Some(team) != owner {
                state.begin_descent(item);
                landed = true;
            } else if let Some(queue) = &self.queue {
                reserve = Some((queue, item));
            }
        }
        live.building_data = Some(Box::new(BuildingData::Landing(state)));
        drop(live);
        if let Some((queue, item)) = reserve {
            queue.request(world, pos, generation, item);
        }
        if arrival >= 0 {
            // The headless descent makes a cooling-effect roll on every
            // update including touchdown. It shares the global Arc RNG.
            world.game_state.extras.destruction.lock().rand.next_float();
        }
        if landed {
            notify(out, pos);
        }
        true
    }
}

#[cfg(test)]
pub(crate) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut pads: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed && matches!(t.block, 426..=428))
        .map(|t| t.clone())
        .collect();
    pads.sort_unstable_by_key(|t| (t.generation, t.position));
    let mut turns = Turns::default();
    let mut changed = false;
    for tile in pads {
        let energy = power.get(&tile.position).copied().unwrap_or(0.);
        changed |= turns.update(world, out, &tile, dt, energy);
    }
    changed
}
