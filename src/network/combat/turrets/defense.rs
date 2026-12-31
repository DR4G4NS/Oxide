//! Tractor and point-defense buildings rotate independently of the tile.
//! Consumption observes the previous lock. A new search may still run when
//! a building is idle or unpowered.
use crate::game::{arc_angle, bullet_catalog::bullet_stats, turrets::SupportStats, within};
use crate::network::{
    buildings::{
        construction::building_world_center,
        turret::{TurretState, TurretTarget},
    },
    combat::{
        aim::Target,
        avatar, damage,
        mounts::{angle_distance, defense::intercept, turn},
        projectiles::fire_damage_rule,
        targeting,
    },
    economy::projectile_position,
    outbound::FrameEmit,
    world::{DynamicTile, DynamicWorld, ProjectileHit, UnitAuthority},
};

type Point = (f32, f32);

struct Tower<'a> {
    world: &'a DynamicWorld,
    out: &'a dyn FrameEmit,
    spec: &'a SupportStats,
    at: Point,
    team: u8,
    scale: f32,
    delta: f32,
    state: TurretState,
}

impl Tower<'_> {
    fn aim(&mut self, point: Point) -> bool {
        let dest = arc_angle(point.0 - self.at.0, point.1 - self.at.1);
        self.state.control.aim = point;
        self.state.rotation = turn(self.state.rotation, dest, self.spec.turn * self.delta);
        angle_distance(self.state.rotation, dest) <= self.spec.cone
    }

    fn point_defense(&mut self, search: bool, reload: &mut f32) {
        let s = self.spec;
        if search {
            // Spatial queries use an axis-aligned square. The circular
            // range check happens after locking the nearest bullet.
            self.state.control.threat =
                super::super::contacts::closest(self.world, self.team, self.at, s.range);
        }
        let Some(id) = self.state.control.threat else {
            return;
        };
        let Some((point, team, kind)) = self
            .world
            .projectiles
            .get(&id)
            .map(|p| (projectile_position(&p), p.team, p.bullet_id))
        else {
            self.state.control.threat = None;
            return;
        };
        if team == self.team
            || !within(self.at.0, self.at.1, point.0, point.1, s.range)
            || !bullet_stats(kind).is_some_and(|b| b.hittable)
        {
            return;
        }
        *reload += self.delta;
        if self.aim(point) && *reload >= s.reload {
            self.state.control.fired = true;
            intercept(
                self.world,
                self.out,
                id,
                s.damage * fire_damage_rule(self.world, self.team, true),
            );
            *reload = 0.0;
        }
    }

    fn tractor(&mut self, search: bool, delta: f32) {
        let s = self.spec;
        if search {
            self.state.control.target =
                targeting::enemy_unit(self.world, self.team, s.air, s.ground, |u, _, t| {
                    let (dx, dy) = (u.x - self.at.0, u.y - self.at.1);
                    let size = t.radius * 2.0;
                    let d2 = dx * dx + dy * dy - size * size;
                    (d2 < s.range * s.range).then_some(d2)
                })
                .map(TurretTarget::Body);
        }
        let Some(TurretTarget::Body(hit)) = self.state.control.target else {
            return;
        };
        let Some(target) = targeting::locked(self.world, self.team, hit) else {
            return;
        };
        if self.state.control.efficiency <= 0.02
            || !target.within(self.at, s.range)
            || !target.matches(s.air, s.ground)
            || !self.aim(target.point)
        {
            return;
        }
        self.state.control.fired = true;
        let amount = s.damage
            * self.state.control.efficiency
            * self.scale
            * fire_damage_rule(self.world, self.team, true)
            * delta;
        let (dx, dy) = (self.at.0 - target.point.0, self.at.1 - target.point.1);
        let d2 = dx * dx + dy * dy;
        let limit = (s.force + (1.0 - d2.sqrt() / s.range) * s.scaled_force) * self.delta;
        let ratio = if d2 > limit * limit {
            (limit * limit / d2).sqrt()
        } else {
            1.0
        };
        let size = target.radius * 2.0;
        let mass = size * size * std::f32::consts::PI;
        let (vx, vy) = (dx * ratio / mass, dy * ratio / mass);
        match hit {
            ProjectileHit::Unit(id) => {
                damage::damage_armored_unit(self.world, self.out, id, amount, 0., -1, 0.);
                if let Some(mut u) = self.world.enemies.get_mut(&id) {
                    u.velocity_x += vx;
                    u.velocity_y += vy;
                    if matches!(u.authority, UnitAuthority::Player { .. }) {
                        u.x += vx;
                        u.y += vy;
                    }
                }
            }
            ProjectileHit::Player(id) => {
                avatar::damage_avatar(self.world, self.out, id, amount, 0., -1, 0.);
                if let Some(mut session) = self.world.player_sessions.get_mut(&id) {
                    session.velocity_x += vx;
                    session.velocity_y += vy;
                    session.x += vx;
                    session.y += vy;
                }
                if let Some(mut p) = self.world.players.get_mut(&id) {
                    p.x += vx;
                    p.y += vy;
                }
            }
            _ => {}
        }
    }
}

pub(super) fn step(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut tile: DynamicTile,
    spec: &SupportStats,
    delta: f32,
    power: f32,
) -> bool {
    if delta <= 0. || !delta.is_finite() {
        return false;
    }
    let power = power.clamp(0., 1.);
    let center = building_world_center(tile.position, tile.block);
    let state = update(world, out, &mut tile, spec, delta, power, center);
    let Some(mut live) = world.tiles.get_mut(&tile.position) else {
        return state.control.fired;
    };
    if live.identity() != tile.identity() || live.block != tile.block || live.team != tile.team {
        return state.control.fired;
    }
    let changed = state.control.fired
        || live.power_stored != power
        || live.production_progress != tile.production_progress
        || live.turret.as_ref().is_none_or(|previous| {
            previous.rotation != state.rotation
                || previous.control.efficiency != state.control.efficiency
        });
    live.turret = Some(Box::new(state));
    live.production_progress = tile.production_progress;
    live.power_stored = power;
    changed
}

/// Support weapons see the same bullet index in the hold as on the grid.
/// Consumption still follows the target from the preceding update.
pub(crate) fn carried_defense(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    tile: &mut DynamicTile,
    spec: &SupportStats,
    delta: f32,
    center: Point,
) -> (f32, f32) {
    let state = update(world, out, tile, spec, delta, tile.power_stored, center);
    let reading = (state.control.efficiency, state.control.optional_efficiency);
    tile.turret = Some(Box::new(state));
    reading
}

fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    tile: &mut DynamicTile,
    spec: &SupportStats,
    delta: f32,
    power: f32,
    at: Point,
) -> TurretState {
    let scale = tile.modifiers.time_scale;
    let mut state = *tile.turret.take().unwrap_or_default();
    let c = &mut state.control;
    c.potential = if !tile.enabled {
        0.
    } else if world.wave_rules.read().team_rule(tile.team).cheat {
        1.
    } else {
        power
    };
    c.efficiency = if c.threat.is_some() || c.target.is_some() {
        c.potential
    } else {
        0.
    };
    c.optional_efficiency = c.efficiency;
    c.fired = false;
    let now = *world.game_state.simulation_time.read();
    let search = now - c.last_search >= spec.retarget || now < c.last_search;
    if search {
        c.last_search = now;
    }
    let mut tower = Tower {
        world,
        out,
        spec,
        at,
        team: tile.team,
        scale,
        delta: c.efficiency * (delta * scale),
        state,
    };
    if spec.point_defense {
        tower.point_defense(search, &mut tile.production_progress);
    } else {
        tower.tractor(search, delta);
    }
    let mut state = tower.state;
    state.control.shooting = state.control.fired;
    state
}
