//! Surface contact for grounded units. The supporting tiles depend on the
//! movement component. Only walkers, tanks and crawlers need per-unit state.

use crate::game::content::{block_navigation, block_stats, building_check_solid, unit_movement};
use crate::game::unit_types::{unit_stats, UnitStats};
use crate::network::combat::{floor_at_tile, kill_enemy, navigation_index, world_to_tile};
use crate::network::outbound::FrameEmit;
use crate::network::world::{DynamicWorld, EnemyUnit};
use crate::state::game_state::{ContactPhase, GroundContact};

use super::{floor_id_under_unit, unit_is_grounded};

/// Resolve the footprint of a live building before consulting the original
/// static block. The result contains the block ID and its live solidity.
/// An explicit tombstone overrides the original map.
pub(super) fn surface_block(world: &DynamicWorld, x: i32, y: i32) -> Option<(i16, bool)> {
    let index = navigation_index(world, x, y)?;
    let position = (x << 16) | y;
    let origin = world
        .tile_footprint
        .get(&position)
        .map(|p| *p)
        .unwrap_or(position);
    if let Some(tile) = world.tiles.get(&origin) {
        return Some(if tile.health > 0.0 {
            (tile.block, tile.check_solid())
        } else {
            (0, false)
        });
    }
    // Only a map origin can have a base_buildings entry. Worlds created
    // without the template index still need the direct lookup.
    if world
        .strategy
        .base_origins
        .as_ref()
        .is_none_or(|index| index.get(&position) == Some(&position))
    {
        if let Some(base) = world.base_buildings.get(&position) {
            let block = if base.health > 0. { base.block } else { 0 };
            return Some((block, building_check_solid(block, false)));
        }
    }
    let block = world.base_blocks.get(index).copied().unwrap_or_default();
    // Map buildings only store their live state at the origin. Destruction
    // writes a single tombstone, including for the rest of a large footprint.
    if block > 0
        && block_stats(block).size > 1
        && !world.base_centers.get(index).copied().unwrap_or(false)
    {
        let root = crate::network::buildings::construction::base_origin(world, position);
        if root != position && world.tiles.get(&root).is_some_and(|tile| tile.block == 0) {
            return Some((0, false));
        }
    }
    Some((block, building_check_solid(block, false)))
}

pub(super) fn exposed(world: &DynamicWorld, x: i32, y: i32) -> bool {
    surface_block(world, x, y).is_some_and(|(block, _)| block == 0)
}

/// A covered floor and a neutral floor give the same movement result.
/// Always read editor overrides, but resolve the footprint only for
/// non-neutral floors. Contacts still need the actual floor ID.
pub(crate) fn movement_floor(world: &DynamicWorld, x: f32, y: f32) -> i16 {
    let (tx, ty) = (world_to_tile(x), world_to_tile(y));
    let floor = floor_at_tile(world, tx, ty);
    if crate::game::content::modifies_motion(floor) && exposed(world, tx, ty) {
        floor
    } else {
        0
    }
}

/// Geometry.circle clips to the map bounds for wave core clearance.
pub(crate) fn solid_tile(world: &DynamicWorld, x: i32, y: i32) -> bool {
    surface_block(world, x, y)
        .is_some_and(|(_, solid)| solid || block_navigation(floor_at_tile(world, x, y)).solid)
}

/// Movement collisions cannot separate a stationary body from a tile
/// replaced underneath it. Boost-capable units lift off immediately.
/// The bounds check owns positions outside the map.
pub(crate) fn ensure_passable(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    body: &mut EnemyUnit,
) -> bool {
    use crate::network::combat::collision_position_passable;
    if collision_position_passable(world, body, body.x, body.y)
        || navigation_index(world, world_to_tile(body.x), world_to_tile(body.y)).is_none()
    {
        return true;
    }
    if unit_stats(body.unit_type).is_some_and(|s| s.can_boost) {
        // Autonomous steering commits the local copy at the end of the tick.
        body.elevation = 1.;
        if let Some(mut live) = world.enemies.get_mut(&body.id) {
            live.elevation = 1.;
        }
        true
    } else {
        kill_enemy(world, out, body.id);
        false
    }
}

pub(crate) fn solid_under(world: &DynamicWorld, u: &EnemyUnit) -> bool {
    let (x, y) = (world_to_tile(u.x), world_to_tile(u.y));
    surface_block(world, x, y)
        .is_none_or(|(_, solid)| solid || block_navigation(floor_at_tile(world, x, y)).solid)
}

/// The footprint used for landing is narrower than the body's full
/// hitbox. Reuse the spatial partition across all attempts in the frame.
pub(crate) struct Landings {
    entries: Vec<super::nearby::Entry<i32>>,
    index: super::nearby::Index,
    hits: Vec<usize>,
}
impl Landings {
    pub(crate) fn new(world: &DynamicWorld) -> Self {
        let entries: Vec<_> = world
            .enemies
            .iter()
            .map(|u| super::nearby::Entry {
                x: u.x,
                y: u.y,
                size: unit_movement(u.unit_type).hit_size,
                value: u.id,
            })
            .collect();
        let index = super::nearby::Index::physics(world, &entries);
        Self {
            entries,
            index,
            hits: vec![],
        }
    }
    pub(crate) fn occupied(&mut self, world: &DynamicWorld, u: &EnemyUnit) -> bool {
        let query = super::nearby::Entry {
            x: u.x,
            y: u.y,
            size: unit_movement(u.unit_type).hit_size * 0.7,
            value: u.id,
        };
        self.hits.clear();
        self.index.intersect(&self.entries, &query, &mut self.hits);
        self.hits.iter().any(|&i| {
            let id = self.entries[i].value;
            id != u.id
                && world
                    .enemies
                    .get(&id)
                    .is_some_and(|other| unit_is_grounded(other.elevation))
        })
    }
}

/// A command or processor changes elevation before the weapons test
/// firing permission. Build the landing index on the first descent.
#[derive(Default)]
pub(crate) struct LandingPass(Option<Landings>);

impl LandingPass {
    pub(crate) fn next_elevation(
        &mut self,
        world: &DynamicWorld,
        unit: &EnemyUnit,
        boost: bool,
        dt: f32,
    ) -> f32 {
        let Some((_, rise, descent)) = crate::network::combat::boost_properties(unit.unit_type)
        else {
            return unit.elevation;
        };
        let should_rise = boost
            || solid_under(world, unit)
            || unit.elevation >= 0.09
                && self
                    .0
                    .get_or_insert_with(|| Landings::new(world))
                    .occupied(world, unit);
        if should_rise {
            (unit.elevation + rise * dt.max(0.)).min(1.)
        } else {
            (unit.elevation - descent * dt.max(0.)).max(0.)
        }
    }
}

/// resetLegs chooses a new stride both on entry and on unloading.
pub(super) fn initial_stride(world: &DynamicWorld, u: &EnemyUnit, distance: f32, unloaded: bool) {
    if let Some(body) = Body::sample(u) {
        let mut contact = body.first_contact(unloaded);
        contact.distance = distance;
        world
            .game_state
            .extras
            .ground_contacts
            .insert(u.id, contact);
    }
}

/// Treads and crawling segments sample the surrounding tiles after
/// velocity integration and before the controller chooses its next speed.
pub(super) fn sample_chassis(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    delta: f32,
) {
    if unit_stats(unit.unit_type).is_some_and(|s| s.tank || s.crawl || s.leg_count > 0) {
        if let Some(body) = Body::sample(unit) {
            body.supporting_floor(world, out, delta, ContactPhase::Integrated);
        }
    }
    sample_walk(world, unit);
}

pub(crate) fn sample_walk(world: &DynamicWorld, unit: &EnemyUnit) {
    if unit_is_grounded(unit.elevation)
        && unit_stats(unit.unit_type).is_some_and(|s| s.walk_sound && !s.hovering)
    {
        walk_sound(world, unit.id, unit_movement(unit.unit_type).hit_size);
    }
}

/// Footstep pitch is sampled on headless servers too. UnitComp uses the
/// previous physics displacement, including pushes and blocked movement.
fn walk_sound(world: &DynamicWorld, id: i32, hit: f32) {
    let mut motion = world.game_state.extras.unit_motion.lock();
    let Some(m) = motion.get_mut(&id) else {
        return;
    };
    if std::mem::replace(&mut m.splash_sampled, true) {
        return;
    }
    m.splash_distance += (m.delta.0 * m.delta.0 + m.delta.1 * m.delta.1).sqrt();
    if m.splash_distance >= 7. + hit / 8. {
        m.splash_distance = 0.;
        drop(motion);
        world.game_state.extras.destruction.lock().rand.next_float();
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Body {
    id: i32,
    team: u8,
    disarmed: bool,
    can_drown: bool,
    walk_sound: bool,
    x: f32,
    y: f32,
    rotation: f32,
    moving: bool,
    hit: f32,
    speed_multiplier: f32,
    stats: &'static UnitStats,
}

impl Body {
    fn sample(unit: &EnemyUnit) -> Option<Self> {
        use super::StatusContainer;
        let stats = unit_stats(unit.unit_type)?;
        let grounded = stats.can_drown && unit_is_grounded(unit.elevation);
        if !grounded
            && unit.drown_progress == 0.0
            && !stats.tank
            && !stats.crawl
            && stats.leg_count == 0
        {
            return None;
        }
        Some(Self {
            id: unit.id,
            team: unit.team,
            can_drown: grounded,
            walk_sound: unit_is_grounded(unit.elevation) && stats.walk_sound && !stats.hovering,
            disarmed: (stats.leg_splash_damage > 0. || stats.tank)
                && unit.status_aggregate().disarmed,
            x: unit.x,
            y: unit.y,
            rotation: unit.rotation,
            moving: unit.velocity_x * unit.velocity_x + unit.velocity_y * unit.velocity_y >= 0.01,
            hit: unit_movement(unit.unit_type).hit_size,
            speed_multiplier: if stats.leg_continuous || stats.tank {
                unit.status_aggregate().speed
            } else {
                1.0
            },
            stats,
        })
    }

    fn supporting_floor(
        &self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        delta: f32,
        phase: ContactPhase,
    ) -> i16 {
        let stats = self.stats;
        if stats.tank || stats.crawl || stats.leg_count != 0 {
            let contacts = &world.game_state.extras.ground_contacts;
            // Sampling may inspect many tiles. Hold no map guard during the scan.
            let mut contact = contacts
                .remove(&self.id)
                .map(|(_, state)| state)
                .unwrap_or_else(|| {
                    let mut initial = *self;
                    if stats.leg_count != 0 {
                        if let Some(m) = world.game_state.extras.unit_motion.lock().get(&self.id) {
                            (initial.x, initial.y) = m.position;
                        }
                    }
                    initial.first_contact(false)
                });
            // Full frames prepare the contacts before steering. Standalone
            // movement integrations still need one terrain pass per step.
            let prior = std::mem::replace(&mut contact.phase, phase);
            if matches!(
                (prior, phase),
                (ContactPhase::Prepared, ContactPhase::Integrated)
                    | (ContactPhase::Integrated, ContactPhase::Idle)
            ) {
                let deep = contact.deep_floor;
                contacts.insert(self.id, contact);
                return deep;
            }
            if stats.leg_count != 0 {
                self.step_legs(world, &mut contact, delta);
            } else if stats.tank || self.moving {
                self.track_contact(world, out, &mut contact, delta);
            }
            contact.x = self.x;
            contact.y = self.y;
            let deep = contact.deep_floor;
            contacts.insert(self.id, contact);
            return deep;
        }
        let floor = floor_id_under_unit(world, self.x, self.y);
        if stats.mech && self.hit >= 12.0 && block_navigation(floor).deep {
            let (x, y) = (world_to_tile(self.x), world_to_tile(self.y));
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if !block_navigation(floor_at_tile(world, x + dx, y + dy)).deep {
                        return 0;
                    }
                }
            }
        }
        floor
    }

    fn first_contact(&self, unloaded: bool) -> GroundContact {
        let base_angle = if self.stats.lock_leg_base {
            self.rotation
        } else {
            0.0
        };
        // A just-unloaded walker starts with its feet tucked in. Only
        // the initial spread changes, not the range of its first stride.
        let reach = if unloaded { 1. } else { self.stats.leg_length };
        let feet = (0..self.stats.leg_count)
            .map(|index| {
                let (pivot, angle) = self.leg_geometry(index, base_angle);
                add(pivot, polar(angle, reach))
            })
            .collect();
        GroundContact {
            phase: ContactPhase::Idle,
            slowdown: 1.0,
            deep_floor: 0,
            x: self.x,
            y: self.y,
            base_angle,
            // Phase is transient and independent for each walker.
            distance: if self.stats.leg_count == 0 {
                0.0
            } else {
                crate::engine::arc_rand::ArcRand::new(i64::from(self.id)).next_float() * 100.0
            },
            step_offset: (0.0, 0.0),
            feet,
            foot_groups: vec![0; usize::from(self.stats.leg_count)],
            footfalls: Vec::new(),
            tracks_changed: false,
        }
    }

    fn track_contact(
        &self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        state: &mut GroundContact,
        delta: f32,
    ) {
        let crawl = self.stats.crawl;
        let extent = if crawl {
            self.hit / 4.0
        } else {
            self.hit * 0.75 / 8.0
        } as i32;
        let (cx, cy) = (world_to_tile(self.x), world_to_tile(self.y));
        // A tracked chassis can keep applying pressure while its wheels
        // turn against a wall. Use last tick's accepted movement command
        // as well as the measured displacement, even when speed is zero.
        let drive = self.stats.tank
            && !self.disarmed
            && world
                .game_state
                .extras
                .unit_motion
                .lock()
                .get(&self.id)
                .is_some_and(|m| {
                    m.previous_walk || m.delta.0 * m.delta.0 + m.delta.1 * m.delta.1 >= 0.0001
                });
        // The body is a snapshot and the contact was removed from its map.
        // Apply each hit immediately. A later cell in this scan can be part
        // of the same building and must observe its destruction.
        let crush = |pos, damage| crate::network::combat::crush(world, out, self.team, pos, damage);
        state.tracks_changed = false;
        if self.stats.crush_fragile && !self.disarmed {
            for (dx, dy) in [
                (1, 0),
                (1, 1),
                (0, 1),
                (-1, 1),
                (-1, 0),
                (-1, -1),
                (0, -1),
                (1, -1),
            ] {
                let (x, y) = (cx + dx, cy + dy);
                if surface_block(world, x, y)
                    .is_some_and(|(block, _)| block_stats(block).crush_fragile)
                {
                    state.tracks_changed |= crush((x << 16) | y, 1_000_000_000.);
                }
            }
        }
        let mut total = 0;
        let mut deep = 0;
        let mut solid = 0;
        state.deep_floor = 0;
        for dx in -extent..=extent {
            for dy in -extent..=extent {
                // CrawlComp compares squared distance with the unsquared extent.
                if crawl && dx * dx + dy * dy > extent {
                    continue;
                }
                total += 1;
                let (x, y) = (cx + dx, cy + dy);
                let Some((block, blocked)) = surface_block(world, x, y) else {
                    solid += 1;
                    continue;
                };
                if block > 0
                    && self.stats.crush_damage > 0.
                    && (crawl || drive && dx.abs().max(dy.abs()) < extent)
                {
                    let mut damage = self.stats.crush_damage * delta;
                    if !crawl {
                        damage *= block_stats(block).crush_damage_multiplier;
                    }
                    if crawl || !block_stats(block).unit_move_breakable {
                        damage *= crate::network::combat::unit_damage_rule(world, self.team);
                        if !crawl {
                            damage *= (self.speed_multiplier - 1.) / 5. + 1.;
                        }
                        if damage > 0. && block_stats(block).has_building {
                            state.tracks_changed |= crush((x << 16) | y, damage);
                        }
                    } else {
                        crate::network::buildings::construction::break_prop(
                            world,
                            out,
                            (x << 16) | y,
                            Some((self.id, self.team)),
                        );
                        state.tracks_changed = true;
                    }
                }
                if crawl {
                    // Crawl dust rolls once per in-bounds tile even on a
                    // headless server. Later unit and weapon RNG depends on it.
                    world.game_state.extras.destruction.lock().rand.next_float();
                }
                let floor = floor_at_tile(world, x, y);
                if blocked || block_navigation(floor).solid {
                    solid += 1;
                }
                if block_navigation(floor).deep {
                    deep += 1;
                    state.deep_floor = floor;
                }
            }
        }
        if (crawl && deep * 4 < total * 3) || (!crawl && deep < total) {
            state.deep_floor = 0;
        }
        let fraction =
            (solid as f32 / total as f32 / self.stats.crawl_slowdown_frac).clamp(0.0, 1.0);
        let blend = if crawl {
            (fraction * delta).min(1.0)
        } else {
            fraction
        };
        state.slowdown = 1.0 + (self.stats.crawl_slowdown - 1.0) * blend;
    }

    fn leg_geometry(&self, index: u8, rotation: f32) -> ((f32, f32), f32) {
        let s = self.stats;
        let gap = 360.0 / f32::from(s.leg_count);
        let mut angle = rotation + gap * f32::from(index) + gap * 0.5;
        let mut pivot = polar(angle, s.leg_base_offset);
        if s.leg_straightness > 0.0 {
            let side = if index < s.leg_count / 2 { 1.0 } else { -1.0 };
            let (dx, dy) = polar(angle - rotation, s.leg_base_offset);
            let dy = dy.signum() * s.leg_base_offset * s.leg_straight_length;
            let a = rotation.to_radians();
            let (sin, cos) = (crate::game::arc_sin(a), crate::game::arc_cos(a));
            let straight = (dx * cos - dy * sin, dx * sin + dy * cos);
            pivot = blend(pivot, straight, s.base_leg_straightness);
            let delta = (side * 90. + rotation - angle + 360. + 180.) % 360. - 180.;
            angle = (angle + delta * s.leg_straightness + 360.) % 360.;
        }
        (add((self.x, self.y), pivot), angle)
    }

    fn step_legs(&self, world: &DynamicWorld, state: &mut GroundContact, delta: f32) {
        let s = self.stats;
        state.footfalls.clear();
        // HitboxComp samples the completed frame before velocity is applied.
        // Terrain-only callers may supply positions without a motion sample.
        let (dx, dy) = world
            .game_state
            .extras
            .unit_motion
            .lock()
            .get(&self.id)
            .map_or((self.x - state.x, self.y - state.y), |m| m.delta);
        let distance = (dx * dx + dy * dy).sqrt();
        let direction = crate::game::arc_angle(dx, dy);
        if s.lock_leg_base {
            state.base_angle = self.rotation;
        } else if distance > 0.001 {
            state.base_angle = crate::game::turn(state.base_angle, direction, s.rotate_speed);
        }
        let groups = (s.leg_count / s.leg_groups.max(1)).max(2);
        let stride = s.leg_length / 1.6 / (f32::from(groups) * 0.5) * s.leg_move_space;
        state.distance += if s.leg_continuous {
            s.speed * self.speed_multiplier * delta
        } else {
            distance
        };
        let advance = if self.moving {
            polar(direction, stride * 0.85 * s.leg_forward_scale)
        } else {
            (0.0, 0.0)
        };
        state.step_offset = blend(state.step_offset, advance, (0.1 * delta).min(1.0));
        let mut all_deep = block_navigation(floor_id_under_unit(world, self.x, self.y)).deep;
        let mut last = 0;
        for (i, foot) in state.feet.iter_mut().enumerate() {
            let (pivot, angle) = self.leg_geometry(i as u8, state.base_angle);
            let constrain = |point: (f32, f32)| {
                let (x, y) = (point.0 - pivot.0, point.1 - pivot.1);
                let len2 = x * x + y * y;
                let min = s.leg_min_length * s.leg_length;
                let max = s.leg_max_length * s.leg_length;
                let factor = if len2 > max * max {
                    (max * max / len2).sqrt()
                } else if len2 > 0. && len2 < min * min {
                    (min * min / len2).sqrt()
                } else {
                    1.
                };
                add(pivot, (x * factor, y * factor))
            };
            *foot = constrain(*foot);
            last = floor_at_tile(world, world_to_tile(foot.0), world_to_tile(foot.1));
            all_deep &= block_navigation(last).deep;
            let phase = (state.distance + i as f32 * s.leg_pair_offset) / stride;
            let group = (phase as usize % usize::from(groups)) as u8;
            let prior = std::mem::replace(&mut state.foot_groups[i], group);
            let own = i as u8 % groups;
            if group != prior
                && prior == own
                && (self.moving || !s.leg_continuous)
                && s.leg_splash_damage > 0.
                && !self.disarmed
            {
                state.footfalls.push(*foot);
            }
            if own == group {
                let target = add(
                    add(pivot, polar(angle, s.leg_length * s.leg_length_scale)),
                    state.step_offset,
                );
                *foot = blend(*foot, target, (phase.fract() * delta).min(1.0));
            }
            *foot = constrain(*foot);
        }
        state.deep_floor = if all_deep { last } else { 0 };
    }
}

fn polar(angle: f32, length: f32) -> (f32, f32) {
    let rad = angle.to_radians();
    (
        crate::game::arc_cos(rad) * length,
        crate::game::arc_sin(rad) * length,
    )
}

fn add(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    (a.0 + b.0, a.1 + b.1)
}

fn blend(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 * (1.0 - t) + b.0 * t, a.1 * (1.0 - t) + b.1 * t)
}

/// Flush contacts after integration, before aiming or deflecting units.
/// Draining the list prevents a second hit during the later floor pass.
pub(crate) fn resolve_footfalls(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    team: u8,
    stats: &UnitStats,
) -> bool {
    let mut changed = false;
    if stats.crush_fragile || stats.crush_damage > 0. {
        changed = world
            .game_state
            .extras
            .ground_contacts
            .get_mut(&id)
            .is_some_and(|mut c| std::mem::take(&mut c.tracks_changed));
    }
    if stats.leg_splash_damage > 0. {
        let steps = world
            .game_state
            .extras
            .ground_contacts
            .get_mut(&id)
            .map(|mut c| std::mem::take(&mut c.footfalls))
            .unwrap_or_default();
        for point in steps {
            crate::network::combat::footfall(world, out, team, point, stats);
            let x = world_to_tile(point.0);
            let y = world_to_tile(point.1);
            if navigation_index(world, x, y).is_some() {
                crate::network::buildings::construction::break_prop(
                    world,
                    out,
                    (x << 16) | (y & 0xffff),
                    Some((id, team)),
                );
            }
            changed = true;
        }
    }
    changed
}

impl Body {
    pub(crate) fn at(unit: &EnemyUnit, at: (f32, f32)) -> Option<Self> {
        let mut body = Self::sample(unit)?;
        (body.x, body.y) = at;
        Some(body)
    }

    /// No unit reference may survive a crushing hit or footfall.
    pub(crate) fn contact(
        &self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        dt: f32,
        live: bool,
    ) -> (f32, bool) {
        let phase = if live {
            ContactPhase::Prepared
        } else {
            ContactPhase::Idle
        };
        let floor = self.supporting_floor(world, out, dt, phase);
        if self.walk_sound {
            walk_sound(world, self.id, self.hit);
        }
        let changed = resolve_footfalls(world, out, self.id, self.team, self.stats);
        let floor = block_stats(floor);
        let amount = if self.can_drown && floor.is_liquid && floor.drown_time > 0. {
            // UnitComp samples the splash chance even on a headless host.
            world.game_state.extras.destruction.lock().rand.next_float();
            dt / (self.hit / 8. * self.stats.drown_time_multiplier * floor.drown_time)
        } else {
            -dt / 50.
        };
        (amount, changed)
    }

    pub(crate) fn adjust_drowning(&self, unit: &mut EnemyUnit, amount: f32) -> bool {
        unit.drown_progress = (unit.drown_progress + amount).clamp(0., 1.);
        amount > 0. && unit.drown_progress >= 0.999 && self.stats.killable
    }
}

/// Component fixtures may supply the chassis movement separately.
#[cfg(test)]
pub(crate) fn simulate_drowning(world: &DynamicWorld, out: &dyn FrameEmit, dt: f32) {
    for id in world.updating_unit_ids() {
        let Some(body) = world
            .enemies
            .get(&id)
            .filter(|u| u.health > 0.)
            .and_then(|u| Body::sample(&u))
        else {
            continue;
        };
        let (amount, _) = body.contact(world, out, dt, false);
        let drowned = world
            .enemies
            .get_mut(&id)
            .is_some_and(|mut u| body.adjust_drowning(&mut u, amount));
        if drowned {
            kill_enemy(world, out, id);
        }
    }
}
