//! A line advances on a shared clock. The front building gets a chance
//! to leave before the one behind it moves. An explicit work stack keeps
//! long paths and cycles independent of the server thread's stack size.
use super::{base_block, data::BuildingData, dynamic_at};
use crate::{
    game::{
        arc_angle,
        building::payload,
        content::{block_size, building_check_solid},
        offset_degrees,
    },
    network::{
        economy::{
            building_center, can_create_unit, default_unit_command, front_accepts_payload,
            initialize_received_unit_payload,
            payload::{
                flight::LineTurn, launch_unit_payload, offset_position_by,
                payload_dump_world_clear, payload_fits_limit, push_output,
            },
        },
        outbound::FrameEmit,
        units::{default_unit_authority, fresh_command_order},
        wire::{encode::encode_unit_spawn_frame, encode_block_snapshot},
        world::{
            BuildingIdentity, CarriedPayload, DynamicTile, DynamicWorld, EnemyUnit, UnitAuthority,
        },
    },
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lane {
    step: i32,
    accepted: i32,
    animation: f32,
    previous: f32,
    current: f32,
    control: f32,
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            step: -1,
            accepted: -1,
            animation: 0.,
            previous: 0.,
            current: 0.,
            control: -1.,
        }
    }
}

fn router(id: i16) -> bool {
    matches!(id, 399 | 401)
}
/// Numeric control suspends automatic route selection for six seconds.
/// An item already in transit keeps the original entry side.
pub(crate) fn set_direction(t: &mut DynamicTile, direction: i32) {
    if router(t.block) {
        let mut lane = Lane::get(t);
        t.rotation = direction.rem_euclid(4) as u8;
        lane.control = 360.;
        lane.store(t);
    }
}

fn conveyor(id: i16) -> bool {
    matches!(id, 398..=401)
}

impl Lane {
    pub(crate) fn valid(&self, b: i16) -> bool {
        conveyor(b)
            && self.step >= -1
            && self.accepted >= -1
            && [self.animation, self.previous, self.current]
                .iter()
                .all(|v| (0.0..=1.0).contains(v))
            && self.control.is_finite()
            && self.control <= 360.
    }
    fn get(t: &DynamicTile) -> Self {
        match t.building_data.as_deref() {
            Some(BuildingData::Lane(s)) => s.clone(),
            _ => Self::default(),
        }
    }
    fn store(self, t: &mut DynamicTile) {
        t.building_data = Some(Box::new(BuildingData::Lane(self)));
    }
    fn position(&self, t: &DynamicTile) -> (f32, f32) {
        let f = self.animation;
        let (x, y) = building_center(t.position, t.block);
        let size = f32::from(block_size(t.block)) * 8.;
        let (dx, dy) = if f < 0.5 {
            offset_degrees(t.payload_rotation + 180., (0.5 - f) * size)
        } else {
            offset_degrees(f32::from(t.rotation) * 90., (f - 0.5) * size)
        };
        (x + dx, y + dy)
    }
    fn animate(&mut self, t: &mut DynamicTile, fract: f32, pending: bool) {
        if pending || t.payload.is_some() {
            if self.animation > fract {
                self.animation += (0.8 - self.animation) * 0.15;
            }
            self.animation = self.animation.max(fract);
            let pos = self.position(t);
            if let Some(CarriedPayload::Unit(u)) = t.payload.as_deref_mut() {
                let f = self.animation;
                let angle = f32::from(t.rotation) * 90.;
                (u.x, u.y) = pos;
                if matches!(u.entity_class, 4 | 17 | 19 | 32) {
                    u.mech_base_rotation.get_or_insert(u.rotation);
                }
                u.rotation = (t.payload_rotation
                    + ((angle - t.payload_rotation + 540.) % 360. - 180.) * f
                    + 360.)
                    % 360.;
            }
        }
    }
}

/// Position at the end of the last turn, before the next Time.run.
pub(crate) fn cargo_center(t: &DynamicTile) -> (f32, f32) {
    Lane::get(t).position(t)
}

fn fraction(t: f32) -> f32 {
    let x = if t <= 0.5 { 2. * t } else { 2. * (t - 1.) };
    let p = (f64::from(x).powi(5) * 0.5) as f32;
    if t <= 0.5 {
        p
    } else {
        p + 1.
    }
}

pub(crate) fn accepts(tile: &DynamicTile, cargo: &CarriedPayload, direct: bool) -> bool {
    tile.payload.is_none()
        && (direct || tile.enabled && tile.payload_progress <= 5.)
        && payload(tile.block)
            .is_some_and(|p| p.move_time > 0. && payload_fits_limit(cargo, p.payload_limit))
}

fn side(dx: f32, dy: f32) -> u8 {
    if dx.abs() > dy.abs() {
        if dx > 0. {
            0
        } else {
            2
        }
    } else if dy > 0. {
        1
    } else {
        3
    }
}

pub(crate) fn receive(tile: &mut DynamicTile, source: Option<(f32, f32)>, time: f32) {
    let mut lane = Lane::get(tile);
    let duration = payload(tile.block).unwrap().move_time;
    lane.accepted = (time / duration) as i32;
    let (x, y) = building_center(tile.position, tile.block);
    let mut incoming = tile.rotation % 4;
    tile.payload_rotation = if let Some((sx, sy)) = source {
        incoming = side(x - sx, y - sy);
        arc_angle(x - sx, y - sy)
    } else {
        f32::from(incoming) * 90.
    };
    if router(tile.block) && lane.control < 0. {
        tile.stored_amount = i32::from(incoming) + 1;
    }
    lane.animation = 0.;
    lane.animate(tile, fraction(tile.payload_progress / duration), false);
    lane.store(tile);
}

fn forward(t: &DynamicTile) -> i32 {
    offset_position_by(
        t.position,
        t.rotation,
        i32::from(block_size(t.block)) / 2 + 1,
    )
}

/// At equal size the centres must be aligned. A bigger neighbour has
/// room to receive a path along any fully overlapping edge.
fn next(world: &DynamicWorld, t: &DynamicTile) -> Option<DynamicTile> {
    let b = dynamic_at(world, forward(t))?;
    let size = block_size(t.block);
    let other = block_size(b.block);
    if size == other {
        return (offset_position_by(t.position, t.rotation, size.into()) == b.position)
            .then_some(b);
    }
    let (x, y) = building_center(t.position, t.block);
    let (ox, oy) = building_center(b.position, b.block);
    let dx = if t.rotation.is_multiple_of(2) {
        y - oy
    } else {
        x - ox
    };
    (other > size && dx.abs() <= f32::from(other - size) * 4.).then_some(b)
}

fn blocked(world: &DynamicWorld, t: &DynamicTile, b: Option<&DynamicTile>) -> bool {
    if b.is_some_and(|q| {
        payload(q.block).is_some_and(|p| p.rotate) && q.rotation.wrapping_add(2) % 4 == t.rotation
    }) {
        return true;
    }
    let p = forward(t);
    let front = dynamic_at(world, p);
    let id = front
        .as_ref()
        .map_or_else(|| base_block(world, p), |b| b.block);
    !payload(id).is_some_and(|p| p.outputs_payload || p.accepts_payload)
        && front.map_or_else(|| building_check_solid(id, false), |b| b.check_solid())
}
fn matches(t: &DynamicTile, cargo: &CarriedPayload) -> bool {
    let sorted = match t.config.as_slice() {
        [5, kind, h, l] => Some((*kind, i16::from_be_bytes([*h, *l]))),
        _ => None,
    };
    let key = match cargo {
        CarriedPayload::Unit(u) => (6, u.unit_type),
        CarriedPayload::Build(b) => (1, b.tile.block),
    };
    (sorted == Some(key)) != payload(t.block).is_some_and(|s| s.invert)
}

fn releasable(world: &DynamicWorld, t: &DynamicTile) -> Option<EnemyUnit> {
    let CarriedPayload::Unit(unit) = t.payload.as_deref()? else {
        return None;
    };
    (can_create_unit(world, unit.team, unit.unit_type)
        && payload_dump_world_clear(world, unit, unit.x, unit.y))
    .then(|| unit.clone())
}

fn discharge(world: &DynamicWorld, mut unit: EnemyUnit) -> Option<Vec<u8>> {
    if unit.live_output() {
        launch_unit_payload(world, &mut unit);
        return if unit.move_output(world, true) {
            encode_unit_spawn_frame(world, &unit).ok()
        } else {
            None
        };
    }
    let previous = unit.id;
    // Unloading preserves the passenger ID. A legacy save can contain
    // missing or reused IDs, which must never evict an active body.
    if previous <= 0
        || world.strategy.synced.occupied(previous)
        || world.enemies.contains_key(&previous)
    {
        unit.id = world.next_entity_id();
    }
    launch_unit_payload(world, &mut unit);
    crate::network::combat::guidance::released(world, previous, &unit);
    if !matches!(unit.authority, UnitAuthority::Logic { .. }) {
        unit.authority = default_unit_authority(world, &unit);
    }
    let mut order = unit
        .stored_order
        .take()
        .map(|o| *o)
        .unwrap_or_else(|| fresh_command_order(unit.id, default_unit_command(unit.unit_type)));
    order.unit_id = unit.id;
    world.unit_orders.insert(unit.id, order);
    world.register_unit_group(unit.id);
    world.publish_passenger(unit.clone());
    encode_unit_spawn_frame(world, &unit).ok()
}

/// PayloadBlock and PayloadConveyor both attempt to unload before the
/// old footprint is cleared. Removal paths publish through the frame queue.
pub(super) fn removed(world: &DynamicWorld, t: &DynamicTile) {
    if super::payload::processing_payload(t) {
        return;
    }
    if let Some(frame) = releasable(world, t).and_then(|unit| discharge(world, unit)) {
        world.game_state.extras.queue_call(frame);
    }
}

fn release(world: &DynamicWorld, out: &dyn FrameEmit, t: &DynamicTile) -> bool {
    let Some(unit) = releasable(world, t) else {
        return false;
    };
    let Some(snapshot) = world
        .tiles
        .get_mut(&t.position)
        .filter(|b| b.identity() == t.identity())
        .and_then(|mut b| {
            b.payload.take()?;
            Some(b.clone())
        })
    else {
        return false;
    };
    if let Some(frame) = discharge(world, unit) {
        out.broadcast(frame);
    }
    if let Ok(Some(frame)) = encode_block_snapshot(world, &snapshot, &Default::default()) {
        out.broadcast(frame);
    }
    true
}

fn may_transfer(world: &DynamicWorld, to: &DynamicTile, from: &DynamicTile, probe: bool) -> bool {
    let Some(cargo) = from.payload.as_deref() else {
        return false;
    };
    from.team == to.team
        && if conveyor(to.block) {
            accepts(to, cargo, probe)
        } else {
            front_accepts_payload(world, to, if probe { to } else { from }, cargo)
        }
}

pub(crate) fn transfer(
    world: &DynamicWorld,
    from: &DynamicTile,
    to: &DynamicTile,
    time: f32,
) -> bool {
    if !may_transfer(world, to, from, false) {
        return false;
    }
    let Some(cargo) = world
        .tiles
        .get_mut(&from.position)
        .filter(|b| b.identity() == from.identity())
        .and_then(|mut b| b.payload.take())
    else {
        return false;
    };
    let (sx, sy) = building_center(from.position, from.block);
    if let Some(mut b) = world
        .tiles
        .get_mut(&to.position)
        .filter(|b| b.identity() == to.identity() && b.payload.is_none())
    {
        b.payload = Some(cargo);
        if conveyor(b.block) {
            receive(&mut b, Some((sx, sy)), time);
        } else {
            b.payload_progress = 0.;
            initialize_received_unit_payload(&mut b, sx, sy, from.payload_rotation);
        }
        return true;
    }
    if let Some(mut original) = world
        .tiles
        .get_mut(&from.position)
        .filter(|b| b.identity() == from.identity() && b.payload.is_none())
    {
        original.payload = Some(cargo);
    }
    false
}

enum Job {
    Tick(BuildingIdentity),
    Finish(BuildingIdentity),
    Complete(BuildingIdentity),
    Send(BuildingIdentity, BuildingIdentity),
    Pick(BuildingIdentity, u8),
    Inspect(BuildingIdentity, u8),
}

struct Sweep<'a> {
    world: &'a DynamicWorld,
    out: &'a dyn FrameEmit,
    now: f32,
    delta: f32,
    jobs: Vec<Job>,
    changed: bool,
    handoffs: std::collections::HashSet<BuildingIdentity>,
}

impl Sweep<'_> {
    fn snapshot(&self, id: BuildingIdentity) -> Option<DynamicTile> {
        self.world
            .tiles
            .get(&id.position)
            .filter(|b| b.identity() == id)
            .map(|b| b.clone())
    }

    fn advance_cargo(&mut self, id: BuildingIdentity) {
        let Some((mut next, center, cargo, block, team)) = self
            .world
            .tiles
            .get(&id.position)
            .filter(|t| t.identity() == id && conveyor(t.block))
            .and_then(|t| {
                let CarriedPayload::Build(b) = t.payload.as_deref()? else {
                    return None;
                };
                Some((
                    t.payload.clone(),
                    cargo_center(&t),
                    b.tile.identity(),
                    b.tile.block,
                    b.tile.team,
                ))
            })
        else {
            return;
        };
        let work = LineTurn::step(self.world, self.out, &mut next, self.delta, center);
        let Some(mut live) = self.world.tiles.get_mut(&id.position).filter(|t| {
            t.identity() == id
                && matches!(t.payload.as_deref(),Some(CarriedPayload::Build(b))
                if b.tile.identity()==cargo && b.tile.block==block && b.tile.team==team)
        }) else {
            return;
        };
        live.payload = next;
        drop(live);
        self.changed = true;
        work.commit(self.world, self.out);
    }

    fn tick(&mut self, id: BuildingIdentity) {
        self.advance_cargo(id);
        let Some(mut t) = self
            .world
            .tiles
            .get_mut(&id.position)
            .filter(|b| b.identity() == id && conveyor(b.block))
        else {
            return;
        };
        let mut lane = Lane::get(&t);
        let duration = payload(t.block).unwrap().move_time;
        let step = (self.now / duration) as i32;
        let old = lane.step;
        if router(t.block) {
            self.jobs.push(Job::Finish(id));
        }
        if t.enabled {
            lane.previous = lane.current;
            lane.current = fraction(t.payload_progress / duration);
            if lane.previous > lane.current {
                lane.previous = 0.;
            }
            t.payload_progress = self.now % duration;
            if step > old {
                lane.step = step;
            }
        }
        let f = fraction(t.payload_progress / duration);
        lane.animate(&mut t, f, self.handoffs.contains(&id));
        if let Some(CarriedPayload::Unit(view)) = t.payload.as_deref() {
            if view.live_output() && !view.move_output(self.world, false) {
                t.payload = None;
                self.changed = true;
            }
        }
        let can_send = old >= 0 && lane.accepted != step;
        let active = t.enabled && t.payload.is_some();
        self.changed |= active || old != lane.step;
        lane.store(&mut t);
        if !active {
            return;
        }
        let ratio = t.payload_progress / duration;
        if step <= old && ratio <= 0.55 {
            return;
        }
        let tile = t.clone();
        drop(t);
        let front = next(self.world, &tile);
        if front.is_none() && ratio > 0.55 {
            if let Some(cargo) = tile.payload.as_deref() {
                push_output(self.world, cargo, Lane::get(&tile).position(&tile), ratio);
            }
        }
        if step <= old {
            return;
        }
        if can_send {
            if let Some(q) = front {
                self.jobs.push(Job::Send(id, q.identity()));
                if conveyor(q.block) {
                    self.jobs.push(Job::Tick(q.identity()));
                } else if crate::network::economy::is_unit_payload_block(q.block) {
                    // The receiver takes a tile step before testing
                    // acceptance. Send re-reads both identities afterward.
                    self.changed |= crate::network::economy::production_before_offer(
                        self.world, self.out, q, self.delta,
                    );
                }
                return;
            }
            if !blocked(self.world, &tile, None) && release(self.world, self.out, &tile) {
                return;
            }
        }
        if router(tile.block) {
            self.jobs.push(Job::Pick(id, 0));
        }
    }

    fn select(&mut self, id: BuildingIdentity, attempt: u8) {
        let Some(mut tile) = self.snapshot(id).filter(|t| router(t.block)) else {
            return;
        };
        let Some(cargo) = tile.payload.as_deref() else {
            return;
        };
        if Lane::get(&tile).control > 0. {
            return;
        }
        let input = u8::try_from(tile.stored_amount.saturating_sub(1)).unwrap_or(0) % 4;
        let sorted = matches(&tile, cargo);
        if sorted {
            tile.rotation = input;
        } else {
            tile.rotation = tile.rotation.wrapping_add(1) % 4;
            if matches!(tile.config.as_slice(), [5, _, _, _]) && tile.rotation == input {
                tile.rotation += 1;
            }
        }
        if let Some(mut live) = self
            .world
            .tiles
            .get_mut(&id.position)
            .filter(|b| b.identity() == id)
        {
            self.changed |= live.rotation != tile.rotation;
            live.rotation = tile.rotation;
        }
        if !sorted {
            if attempt < 3 {
                self.jobs.push(Job::Inspect(id, attempt + 1));
            }
            if let Some(b) = next(self.world, &tile).filter(|b| matches!(b.block, 398 | 400)) {
                self.jobs.push(Job::Tick(b.identity()));
            }
        }
    }

    fn run(mut self) -> bool {
        while let Some(job) = self.jobs.pop() {
            match job {
                Job::Tick(id) => self.tick(id),
                Job::Complete(id) => {
                    self.handoffs.remove(&id);
                }
                Job::Finish(id) => {
                    if let Some(mut tile) = self
                        .world
                        .tiles
                        .get_mut(&id.position)
                        .filter(|b| b.identity() == id)
                    {
                        if let Some(BuildingData::Lane(lane)) = tile.building_data.as_deref_mut() {
                            lane.control = (lane.control - self.delta).max(-1.);
                        }
                    }
                }
                Job::Send(id, to) => {
                    let Some(t) = self.snapshot(id) else {
                        continue;
                    };
                    if let Some(b) = self
                        .snapshot(to)
                        .filter(|b| transfer(self.world, &t, b, self.now))
                    {
                        self.changed = true;
                        if router(b.block) {
                            // The router can inspect its sender before handlePayload
                            // returns. Track the occupied slot until selection ends,
                            // while the real cargo already belongs to the receiver.
                            self.handoffs.insert(id);
                            self.jobs.push(Job::Complete(id));
                            self.jobs.push(Job::Pick(to, 0));
                        }
                    } else if router(t.block) {
                        self.jobs.push(Job::Pick(id, 0));
                    }
                }
                Job::Pick(id, n) => self.select(id, n),
                Job::Inspect(id, n) => {
                    let Some(t) = self.snapshot(id) else {
                        continue;
                    };
                    let ok = next(self.world, &t).is_some_and(|b| {
                        !self.handoffs.contains(&b.identity())
                            && !blocked(self.world, &t, Some(&b))
                            && may_transfer(self.world, &b, &t, true)
                    });
                    if !ok {
                        self.jobs.push(Job::Pick(id, n));
                    }
                }
            }
        }
        self.changed
    }
}

pub(crate) fn pick(world: &DynamicWorld, out: &dyn FrameEmit, t: &DynamicTile, delta: f32) {
    if router(t.block) {
        let now = *world.game_state.simulation_time.read();
        Sweep {
            world,
            out,
            now,
            delta,
            jobs: vec![Job::Pick(t.identity(), 0)],
            changed: false,
            handoffs: Default::default(),
        }
        .run();
    }
}

/// UnitComp samples only the building underneath a grounded, non-hovering
/// unit. Applying this once after all line updates also covers empty belts.
pub(super) fn move_passengers(world: &DynamicWorld) -> bool {
    use crate::network::{
        combat::enemy::world_to_tile,
        units::{collision::slide, unit_receives_floor_status},
    };
    let ids: Vec<_> = world
        .enemies
        .iter()
        .filter(|u| unit_receives_floor_status(u.unit_type, u.elevation))
        .map(|u| (*u.key(), u.x, u.y))
        .collect();
    let mut changed = false;
    for (id, x, y) in ids {
        let pos = (world_to_tile(x) << 16) | (world_to_tile(y) & 0xffff);
        let Some(t) = dynamic_at(world, pos).filter(|t| t.enabled && conveyor(t.block)) else {
            continue;
        };
        let Some(stats) = payload(t.block).filter(|p| p.push_units) else {
            continue;
        };
        let lane = Lane::get(&t);
        if lane.previous == 0. || lane.current == lane.previous {
            continue;
        }
        let Some(snapshot) = world
            .enemies
            .get(&id)
            .filter(|u| u.x == x && u.y == y)
            .map(|u| u.clone())
        else {
            continue;
        };
        let step = (lane.current - lane.previous) * f32::from(block_size(t.block)) * 8.;
        let (dx, dy) = offset_degrees(f32::from(t.rotation) * 90., step * stats.move_force);
        let hit = snapshot.hit_size();
        let inv = 1. / (hit * hit * std::f32::consts::PI).max(201.);
        let (nx, ny) = slide(world, &snapshot, dx * inv, dy * inv);
        if let Some(mut live) = world.enemies.get_mut(&id).filter(|u| u.x == x && u.y == y) {
            live.x = nx;
            live.y = ny;
        } else {
            continue;
        }
        changed = true;
    }
    changed
}

// A send can recursively advance the destination's tile. Finish all jobs
// for that handoff before the live cursor goes on to the next building.
pub(super) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    id: BuildingIdentity,
    delta: f32,
) -> bool {
    Sweep {
        world,
        out,
        now: *world.game_state.simulation_time.read(),
        delta,
        jobs: vec![Job::Tick(id)],
        changed: false,
        handoffs: Default::default(),
    }
    .run()
}

pub(crate) fn advance(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let now = *world.game_state.simulation_time.read();
    let mut ids: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|b| conveyor(b.block))
        .map(|b| b.identity())
        .collect();
    ids.sort_unstable_by_key(|id| (id.generation, id.position));
    if ids.is_empty() {
        return false;
    }
    let jobs = ids.into_iter().rev().map(Job::Tick).collect();
    let changed = Sweep {
        world,
        out,
        now,
        delta,
        jobs,
        changed: false,
        handoffs: Default::default(),
    }
    .run();
    move_passengers(world) || changed
}

#[cfg(test)]
pub(crate) fn clocks(t: &DynamicTile) -> (i32, i32, f32, f32, f32) {
    let b = Lane::get(t);
    (b.step, b.accepted, b.animation, b.previous, b.current)
}
