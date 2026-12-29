//! Two payload launchers share the same state machine. Only the barrel
//! travel time uses local time scale. Tracking uses efficiency per update,
//! and the delay between a shot and receiver recoil uses global time.
use super::{
    driver::{self, ACCEPTING, IDLE, SHOOTING},
    payload::{Launcher, Motion},
};
use crate::{
    game::{
        angle_distance,
        building::{driver as spec, DriverStats},
        offset_degrees, turn,
    },
    network::{
        economy::{
            apply_move_in, building_center, configured_link, move_out_payload,
            payload::flight::LineTurn, valid_payload_mass_driver_link,
        },
        outbound::FrameEmit,
        world::{CarriedPayload, DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

impl Launcher {
    fn retain_head(&mut self, world: &DynamicWorld, t: &DynamicTile, s: &DriverStats) {
        let Some(&(pos, generation)) = self.queue.first() else {
            return;
        };
        let ok=world.tiles.get(&pos).is_some_and(|b|{
            b.generation==generation && b.block==t.block && b.team==t.team
                && configured_link(&b,world.width,world.height)==Some(t.position)
                && driver::distance(pos,t.position)<=s.range
                && b.building_data.as_deref().is_some_and(|data|{
                    matches!(data,super::data::BuildingData::Payload(p) if p.launcher.as_ref().is_some_and(|state|state.efficiency>0.))
                })
        });
        if !ok {
            self.queue.remove(0);
        }
    }

    fn reserve(
        &mut self,
        world: &DynamicWorld,
        t: &mut DynamicTile,
        s: &DriverStats,
        link: i32,
        work: f32,
    ) {
        let Some(mut target) = world
            .tiles
            .get_mut(&link)
            .filter(|b| b.block == t.block && b.team == t.team && b.payload.is_none())
        else {
            return;
        };
        let mut data = Motion::get(&target);
        let other = data.launcher.get_or_insert_with(Default::default);
        let source = (t.position, t.generation);
        if !other.queue.contains(&source) {
            other.queue.push(source);
        }
        if self.reload <= 0. {
            let desired = driver::direction(t.position, link);
            self.angle = turn(self.angle, desired, s.rotate_speed * self.efficiency);
            if other.queue.first() == Some(&source)
                && other.phase == ACCEPTING
                && other.reload <= 0.
                && angle_distance(self.angle, desired) < 1.
                && angle_distance(other.angle, desired + 180.) < 1.
            {
                self.charge += work;
                self.charging = true;
                if self.charge >= s.charge_time {
                    let (x, y) = offset_degrees(self.angle, s.translation);
                    target.payload = t.payload.take();
                    target.payload_rotation = self.angle;
                    data.x = -x;
                    data.y = -y;
                    other.length = s.translation;
                    other.loaded = true;
                    other.delay = s.delay;
                    let (dx, dy) = offset_degrees(other.angle, other.length);
                    data.cargo_offset = Some((dx, dy));
                    if let Some(CarriedPayload::Unit(u)) = target.payload.as_deref_mut() {
                        let (x, y) = building_center(link, t.block);
                        u.x = x + dx;
                        u.y = y + dy;
                        u.rotation = self.angle;
                    }
                    other.queue.remove(0);
                    other.phase = IDLE;
                    self.length = 0.;
                    self.loaded = false;
                    self.phase = IDLE;
                    self.reload = 1.;
                }
            }
        }
        data.store(&mut target);
    }

    fn advance_barrel(&mut self, t: &mut DynamicTile, s: &DriverStats, delta: f32) -> bool {
        t.payload_rotation = turn(
            t.payload_rotation,
            self.angle,
            s.payload_rotate_speed * delta,
        );
        if self.loaded {
            let end = s.translation - self.reload * s.knockback;
            self.length = (self.length + s.payload_speed * delta).min(end);
            self.length >= end
        } else {
            if apply_move_in(t, delta) {
                self.length = 0.;
                self.loaded = true;
            }
            false
        }
    }

    fn tick(&mut self, world: &DynamicWorld, t: &mut DynamicTile, dt: f32, power: f32) -> bool {
        let s = spec(t.block).expect("payload driver");
        self.efficiency = if t.enabled { power.clamp(0., 1.) } else { 0. };
        let delta = dt * t.modifiers.time_scale;
        let work = self.efficiency * delta;
        let link = valid_payload_mass_driver_link(world, t);
        if let Some(p) = link.filter(|&p| configured_link(t, world.width, world.height) != Some(p))
        {
            t.config = driver::config(t.position, p).unwrap_or_default();
        }
        if !self.charging {
            self.charge = (self.charge - dt * 10.).max(0.);
        }
        self.charging = false;
        if self.delay > 0. {
            self.delay -= dt;
            if self.delay <= 0. {
                self.reload = 1.;
            }
        }
        self.reload = (self.reload - work / s.reload).max(0.);
        self.retain_head(world, t, s);
        let incoming = !self.queue.is_empty() && t.payload.is_none();
        if self.phase == IDLE {
            if incoming {
                self.phase = ACCEPTING;
            } else if link.is_some() {
                self.phase = SHOOTING;
            }
        }
        let mut output = false;
        if self.phase != SHOOTING && t.payload.is_some() {
            if self.loaded {
                self.length -= s.payload_speed * delta;
                if self.length <= 0. {
                    self.loaded = false;
                    let mut motion = Motion::get(t);
                    (motion.x, motion.y) = (0., 0.);
                    motion.store(t);
                    t.payload_rotation = turn(
                        t.payload_rotation,
                        self.angle + 180.,
                        s.payload_rotate_speed * delta,
                    );
                }
            } else {
                output = self.delay <= 0.;
            }
        }
        if self.efficiency > 0. {
            match self.phase {
                ACCEPTING if incoming => {
                    let desired = driver::direction(t.position, self.queue[0].0);
                    self.angle = turn(self.angle, desired, s.rotate_speed * self.efficiency);
                }
                SHOOTING if !incoming && link.is_some() => {
                    if self.advance_barrel(t, s, delta) && t.payload.is_some() {
                        self.reserve(world, t, s, link.unwrap(), work);
                    }
                }
                _ => self.phase = IDLE,
            }
        }
        output
    }
}

pub(crate) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut order: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|q| matches!(q.block, 402 | 403))
        .map(|q| (q.generation, q.position))
        .collect();
    order.sort_unstable();
    let mut changed = false;
    for (generation, pos) in order {
        let Some(t) = world
            .tiles
            .get(&pos)
            .filter(|q| q.generation == generation && matches!(q.block, 402 | 403))
            .map(|q| q.clone())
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
    let pos = t.position;
    let before = Motion::get(&t);
    let center = before.center(&t);
    let mut state = before.launcher.unwrap_or_default();
    let work = LineTurn::step(world, out, &mut t.payload, dt, center);
    let output = state.tick(world, &mut t, dt, energy);
    let mut motion = Motion::get(&t);
    motion.launcher = Some(state);
    let delta = t.modifiers.time_scale * dt;
    if let Some(mut live) = world
        .tiles
        .get_mut(&pos)
        .filter(|b| b.identity() == t.identity() && b.block == t.block && b.team == t.team)
    {
        changed |= live.payload.is_some()
            || live.payload_rotation != t.payload_rotation
            || live.config != t.config
            || Motion::get(&live) != motion;
        live.config = t.config;
        live.payload_rotation = t.payload_rotation;
        live.payload = t.payload;
        motion.store(&mut live);
        drop(live);
        work.commit(world, out);
    }
    if output {
        changed |= move_out_payload(world, out, pos, delta);
    }
    changed
}
