//! Target dummy. The pedestal owns the configuration and a replaceable
//! tethered unit. Only that unit participates in projectile contacts.
use super::{construction::building_world_center, data::BuildingData};
use crate::{
    game::{arc_angle, unit_types::unit_stats},
    network::{
        codec::{Reads, Writes},
        outbound::FrameEmit,
        units::{integrate_world_velocity, spawn_unit_world, steering, tether},
        world::{DynamicTile, DynamicWorld, EnemyUnit},
    },
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Result};

pub(crate) const BLOCK: i16 = 419;
pub(crate) const UNIT: i16 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Dummy {
    pub(crate) id: i32,
    team: u8,
    boost: bool,
    armor: f32,
    reset: f32,
    size: f32,
}
impl Default for Dummy {
    fn default() -> Self {
        Self {
            id: -1,
            team: 0,
            boost: false,
            armor: 0.,
            reset: 120.,
            size: 12.,
        }
    }
}

impl Dummy {
    pub(crate) fn valid(&self, block: i16) -> bool {
        block == BLOCK
            && self.id >= -1
            && self.reset.is_finite()
            && (0.0..=100000.).contains(&self.armor)
            && (0.1..=240.).contains(&self.size)
    }
    pub(crate) fn get(t: &DynamicTile) -> Self {
        match t.building_data.as_deref() {
            Some(BuildingData::TargetDummy(d, _)) => *d,
            _ => Self::default(),
        }
    }
    pub(crate) fn config(self, t: &DynamicTile) -> Vec<u8> {
        let mut config = Vec::with_capacity(23);
        config.extend_from_slice(&[21, 0, 5]);
        for word in [
            i32::from(self.team != t.team),
            i32::from(self.boost),
            self.armor as i32,
            self.reset as i32,
            self.size.to_bits() as i32,
        ] {
            config.extend_from_slice(&word.to_be_bytes());
        }
        config
    }
    fn store(self, t: &mut DynamicTile) {
        t.config = self.config(t);
        let tally = Counter::get(t);
        t.building_data = Some(Box::new(BuildingData::TargetDummy(self, tally)));
    }
    fn set(&mut self, team: u8, wave: u8, bytes: &[u8]) {
        if !valid_config(bytes) {
            return;
        }
        let field = |i: usize| i32::from_be_bytes(bytes[i * 4 + 3..i * 4 + 7].try_into().unwrap());
        self.team = match (field(0), team == wave) {
            (1, false) => wave,
            (1, true) => team % 255 + 1,
            _ => team,
        };
        self.boost = field(1) == 1;
        self.armor = field(2).clamp(0, 100000) as f32;
        self.reset = field(3) as f32;
        self.size = f32::from_bits(field(4) as u32).clamp(0.1, 240.);
        if !self.size.is_finite() {
            self.size = 8.;
        }
    }
}

pub(crate) fn valid_config(bytes: &[u8]) -> bool {
    bytes.len() == 23 && bytes.starts_with(&[21, 0, 5])
}

pub(crate) fn configure(t: &mut DynamicTile, wave: u8, bytes: &[u8]) -> bool {
    let old = Dummy::get(t);
    let mut d = old;
    if d.team == 0 {
        d.team = t.team;
    }
    d.set(t.team, wave, bytes);
    d.store(t);
    old != d
}

pub(crate) fn write(out: &mut Vec<u8>, t: &DynamicTile) -> Result<()> {
    let d = Dummy::get(t);
    out.write_i(d.id)?;
    out.write_bool(d.boost)?;
    out.write_f(d.armor)?;
    out.write_f(d.reset)?;
    out.write_f(d.size)?;
    out.write_i(i32::from(d.team))
}

pub(crate) fn read(t: &mut DynamicTile, extra: &[u8]) -> Result<()> {
    let mut rd = Cursor::new(extra);
    let d = Dummy {
        id: rd.read_i()?,
        boost: rd.read_bool()?,
        armor: rd.read_f()?,
        reset: rd.read_f()?,
        size: rd.read_f()?,
        team: rd.read_i()? as u8,
    };
    if !d.valid(t.block) || rd.position() != extra.len() as u64 {
        return Err(super::distribution::invalid("bad target dummy body"));
    }
    d.store(t);
    Ok(())
}

/// The counters belong to the pedestal and survive unit replacement.
/// A hit holds a unit guard, so the unit borrows this handle instead of
/// looking up the building under that guard.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(from = "Meter", into = "Meter")]
pub struct Counter(std::sync::Arc<parking_lot::Mutex<Meter>>);

impl Counter {
    fn get(t: &DynamicTile) -> Self {
        match t.building_data.as_deref() {
            Some(BuildingData::TargetDummy(_, tally)) => tally.clone(),
            _ => Self::default(),
        }
    }
    pub(crate) fn read(&self) -> Meter {
        *self.0.lock()
    }
    pub(crate) fn hit(&self, damage: f32) {
        self.0.lock().hit(damage);
    }
}
impl From<Counter> for Meter {
    fn from(counter: Counter) -> Self {
        counter.read()
    }
}
impl From<Meter> for Counter {
    fn from(meter: Meter) -> Self {
        Self(std::sync::Arc::new(parking_lot::Mutex::new(meter)))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub(crate) struct Meter {
    pub(crate) size: f32,
    pub(crate) armor: f32,
    pub(crate) hits: i32,
    pub(crate) total: f32,
    pub(crate) time: f32,
    pub(crate) reset: f32,
    pub(crate) dps: f32,
    pub(crate) displayed_hits: i32,
    pub(crate) displayed_damage: f32,
    pub(crate) displayed_time: f32,
    last: f32,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            size: 12.,
            armor: 0.,
            hits: 0,
            total: 0.,
            time: 0.,
            reset: 120.,
            dps: 0.,
            displayed_hits: 0,
            displayed_damage: 0.,
            displayed_time: 0.,
            last: 0.,
        }
    }
}

impl Meter {
    pub(crate) fn hit(&mut self, damage: f32) {
        self.reset = 0.;
        self.total += damage;
        self.hits = self.hits.wrapping_add(1);
    }
    fn tick(&mut self, d: Dummy, dt: f32, now: f32) {
        self.size = d.size;
        self.armor = d.armor;
        self.time += dt;
        self.reset += dt;
        if now < self.last || now - self.last >= 20. {
            self.last = now;
            self.dps = self.total / self.time * 60.;
            self.displayed_hits = self.hits;
            self.displayed_damage = self.total;
            self.displayed_time = self.time / 60.;
        }
        if self.reset >= d.reset {
            self.total = 0.;
            self.time = 0.;
            self.dps = 0.;
            self.hits = 0;
        }
    }
}

fn pull(u: &mut EnemyUnit, home: (f32, f32), dt: f32) {
    let dx = home.0 - u.x;
    let dy = home.1 - u.y;
    let len = (dx * dx + dy * dy).sqrt();
    let (x, y) = steering::scale((dx, dy), len * 0.33);
    u.velocity_x += x;
    u.velocity_y += y;
    if u.velocity_x * u.velocity_x + u.velocity_y * u.velocity_y >= 0.01 {
        steering::look(u, arc_angle(u.velocity_x, u.velocity_y), dt);
    }
}

/// The unit moves during Groups.unit. Only the pedestal pulls it back,
/// so other units can observe the velocity before the pull.
pub(crate) fn motion(w: &DynamicWorld, out: &dyn FrameEmit, mut u: EnemyUnit, dt: f32) {
    let drag = crate::network::combat::terrain_drag(w, &u);
    integrate_world_velocity(w, out, &mut u, dt, drag);
    if let Some(mut live) = w.enemies.get_mut(&u.id).filter(|a| a.unit_type == UNIT) {
        live.x = u.x;
        live.y = u.y;
        live.velocity_x = u.velocity_x;
        live.velocity_y = u.velocity_y;
        live.elevation = u.elevation;
    }
}

pub(crate) fn update(w: &DynamicWorld, out: &dyn FrameEmit, pad: &DynamicTile, dt: f32) -> bool {
    let now = *w.game_state.simulation_time.read();
    let mut d = Dummy::get(pad);
    if d.team == 0 {
        d.team = pad.team;
        if pad.building_data.is_none() {
            d.set(pad.team, w.wave_rules.read().wave_team, &pad.config);
        }
    }
    let pos = pad.position;
    let home = building_world_center(pos, BLOCK);
    let created = d.id < 0 || !tether::claim(w, pad, d.id, UNIT);
    if created {
        let Some(id) = spawn_unit_world(w, UNIT, pad.team, home.0, home.1, 90.) else {
            return false;
        };
        d.id = id;
        if !tether::claim(w, pad, id, UNIT) {
            w.enemies.remove(&id);
            w.unregister_unit_group(id);
            return false;
        }
    }
    let Some(mut u) = w.enemies.get(&d.id).map(|u| u.clone()) else {
        return false;
    };
    let boost = d.boost || crate::network::units::terrain::solid_under(w, &u);
    let stats = unit_stats(UNIT).unwrap();
    u.elevation = if boost {
        (u.elevation + stats.rise_speed * dt).min(1.)
    } else {
        (u.elevation - stats.descent_speed * dt).max(0.)
    };
    pull(&mut u, home, dt);
    let mut counter = Counter::get(pad);
    if created || d != Dummy::get(pad) {
        let applied = w
            .tiles
            .get_mut(&pos)
            .filter(|t| t.identity() == pad.identity() && t.block == BLOCK && t.team == pad.team)
            .is_some_and(|mut t| {
                let mut current = Dummy::get(&t);
                if current.team == 0 {
                    current = d;
                }
                current.id = d.id;
                current.store(&mut t);
                counter = Counter::get(&t);
                true
            });
        if !applied {
            if created {
                w.enemies.remove(&d.id);
                w.unregister_unit_group(d.id);
            }
            return false;
        }
    }
    {
        let Some(mut live) = w.enemies.get_mut(&d.id).filter(|a| a.unit_type == UNIT) else {
            return false;
        };
        let Some(link) = live.tether.as_mut() else {
            return false;
        };
        counter.0.lock().tick(d, dt, now);
        link.dummy = Some(counter);
        live.team = d.team;
        live.velocity_x = u.velocity_x;
        live.velocity_y = u.velocity_y;
        live.rotation = u.rotation;
        live.elevation = u.elevation;
    }
    if created {
        tether::announce(out, pos, d.id);
    }
    true
}

#[cfg(test)]
pub(crate) fn advance(w: &DynamicWorld, out: &dyn FrameEmit, dt: f32) -> bool {
    let mut pads = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == BLOCK)
        .map(|t| t.clone())
        .collect::<Vec<_>>();
    pads.sort_by_key(|t| (t.generation, t.position));
    let mut changed = false;
    for pad in pads {
        changed |= update(w, out, &pad, dt.max(0.));
    }
    changed
}
