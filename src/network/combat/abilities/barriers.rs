//! Interceptions are part of the owner's ability update. This lets one
//! shield reflect a shot into another before the bullet group advances.
use super::{
    nearby, unit_hit_size, unit_stats, within, ControlledUnit, DynamicWorld, EnemyUnit, FrameEmit,
};
use crate::{
    game::{
        abilities::BarrierStats,
        angle_distance, arc_angle, arc_cos, arc_sin,
        bullet_catalog::{bullet_collision, bullet_stats},
        unit_types::unit_missile_spec,
    },
    network::{
        combat::{
            contacts, damage,
            projectiles::{absorb, fire_damage_rule},
            unit_health_rule,
        },
        economy::lerp_delta,
        units::collision,
    },
};
type Point = (f32, f32);

struct Shield {
    source: i32,
    team: u8,
    origin: Point,
    angle: f32,
    radius: f32,
    hp: f32,
    scale: f32,
    stats: &'static BarrierStats,
}

impl Shield {
    fn tick(
        u: &mut EnemyUnit,
        s: &'static BarrierStats,
        scale: f32,
        dt: f32,
        previous: bool,
    ) -> Self {
        let arc = s.sides == 0;
        let state = u.ability_runtime.get_or_insert_with(Default::default);
        // 160.5 scales the pool and latches the broken state before regen.
        // 160.9 scales absorbed damage and latches it after regen.
        let old_pool = !arc && previous;
        let max = if arc || previous {
            s.maximum * scale
        } else {
            s.maximum
        };
        let hp = if arc {
            let slot = s.slot as usize;
            if u.ability_data.len() <= slot {
                u.ability_data.resize(slot + 1, 0.);
                u.ability_data[slot] = max;
            }
            &mut u.ability_data[slot]
        } else {
            &mut u.shield
        };
        // Force fields apply the cooldown on the first broken update.
        // Arcs charge it at impact instead. Excess damage stays as debt.
        if !arc && state.active && *hp <= 0. {
            *hp -= s.cooldown * s.regen;
        }
        let was_active = *hp > 0.;
        if *hp < max {
            *hp += s.regen * dt;
        }
        state.active = if old_pool { was_active } else { *hp > 0. };
        state.radius_scale = if *hp > 0. {
            lerp_delta(state.radius_scale, 1., 0.06, dt)
        } else if arc {
            lerp_delta(state.radius_scale, 0., 0.11, dt)
        } else {
            0.
        };
        let r = (u.rotation - 90.).to_radians();
        let (sin, cos) = (arc_sin(r), arc_cos(r));
        Self {
            source: u.id,
            team: u.team,
            origin: (u.x + (s.x * cos - s.y * sin), u.y + (s.x * sin + s.y * cos)),
            angle: s.rotation + if arc { u.rotation } else { 0. },
            radius: s.radius * if arc { 1. } else { state.radius_scale },
            hp: *hp,
            scale: if old_pool { 1. } else { scale },
            stats: s,
        }
    }

    fn polygon(&self, point: Point) -> bool {
        crate::game::inside_regular_polygon(
            self.origin,
            self.radius,
            self.stats.sides,
            self.angle,
            point,
        )
    }

    fn intersects(&self, (x, y): Point, (dx, dy): Point, size: f32) -> bool {
        let (cx, cy) = self.origin;
        let reach = self.radius + self.stats.width;
        if (x - cx).abs() >= reach + size * 0.5 || (y - cy).abs() >= reach + size * 0.5 {
            return false;
        }
        if self.stats.sides > 0 {
            return self.polygon((x, y));
        }
        let inner = self.radius - self.stats.width;
        let faces = |tx: f32, ty: f32| {
            angle_distance(arc_angle(tx - cx, ty - cy), self.angle) <= self.stats.angle / 2.
        };
        !(within(x, y, cx, cy, inner) && within(x - dx, y - dy, cx, cy, inner))
            && (within(x, y, cx, cy, reach) || within(x + dx, y + dy, cx, cy, reach))
            && (faces(x, y) || faces(x + dx, y + dy))
    }

    fn reflect(
        &self,
        world: &DynamicWorld,
        id: i32,
        mut p: crate::state::physics::BulletContact,
    ) -> bool {
        let (vx, vy) = p.velocity;
        if (vx * vx + vy * vy).sqrt() < 0.1 {
            return false;
        }
        p.at.0 -= vx;
        p.at.1 -= vy;
        let (mut nx, mut ny) = (p.at.0 - self.origin.0, p.at.1 - self.origin.1);
        let distance = (nx * nx + ny * ny).sqrt();
        if distance > 0.0001 {
            nx /= distance;
            ny /= distance;
        }
        let projection = vx * nx + vy * ny;
        let (rx, ry) = (vx - 2. * projection * nx, vy - 2. * projection * ny);
        let component = rx * nx + ry * ny;
        let rebound =
            |v: f32, n: f32| component * n + (v - component * n) * self.stats.reflect_speed;
        p.velocity = (rebound(rx, nx), rebound(ry, ny));
        p.team = self.team;
        if let Some(mut live) = world.projectiles.get_mut(&id) {
            let age = live.total_ticks * self.stats.reflect_time;
            let Some(m) = live.motion.as_mut() else {
                return false;
            };
            (m.x, m.y) = p.at;
            (m.vx, m.vy) = p.velocity;
            m.age = age;
            if self.stats.reflect_building > 0. {
                m.building_multiplier = Some(self.stats.reflect_building);
            }
            live.remaining_ticks = live.total_ticks - age;
            live.team = self.team;
            live.shooter_id = self.source;
            live.source_position = None;
        } else {
            contacts::record(world, id, p);
        }
        true
    }

    fn intercept(&mut self, world: &DynamicWorld, out: &dyn FrameEmit, id: i32) {
        let Some(p) = contacts::lookup(world, id).filter(|p| p.team != self.team) else {
            return;
        };
        let Some(stats) = bullet_stats(p.kind).filter(|b| b.absorbable) else {
            return;
        };
        if !self.intersects(p.at, p.delta, bullet_collision(p.kind).hit_size) {
            return;
        }
        let s = self.stats;
        let cost = p.damage * stats.shield_damage_multiplier;
        if s.sides > 0 {
            self.hp -= cost / self.scale;
        } else {
            if self.hp <= p.damage {
                self.hp -= s.cooldown * s.regen;
            }
            self.hp -= cost;
        }
        let reflected = s.deflect >= 1. && stats.reflectable && self.reflect(world, id, p);
        if !reflected {
            if let Some(live) = contacts::intercept(world, id, true) {
                absorb(world, out, &live, p.at);
            }
        }
        // Both hit and deflection choose a random pitch, including headless runs.
        world.game_state.extras.destruction.lock().rand.next_float();
    }
}

impl Shield {
    fn push(&self, world: &DynamicWorld, u: &mut EnemyUnit, dt: f32) -> bool {
        let dx = u.x - self.origin.0;
        let dy = u.y - self.origin.1;
        let distance = (dx * dx + dy * dy).sqrt();
        let depth = self.radius + self.stats.width - distance;
        if depth <= 0. || distance == 0. {
            return false;
        }
        if angle_distance(arc_angle(-dx, -dy), arc_angle(u.velocity_x, u.velocity_y)) < 90. {
            u.velocity_x = 0.;
            u.velocity_y = 0.;
        }
        let extent = depth + 0.01;
        let ratio = (extent * extent / (dx * dx + dy * dy)).sqrt();
        (u.x, u.y) = collision::slide(world, u, dx * ratio, dy * ratio);
        if 0.3 * dt * dt < 1. {
            world.game_state.extras.destruction.lock().rand.next_float();
        }
        true
    }

    fn repel(&mut self, world: &DynamicWorld, out: &dyn FrameEmit, dt: f32) {
        let mut teams = std::collections::BTreeMap::<u8, Vec<_>>::new();
        for id in world.active_unit_ids() {
            if let Some(u) = world
                .enemies
                .get(&id)
                .filter(|u| u.team != self.team && u.health > 0.)
            {
                teams.entry(u.team).or_default().push(nearby::Entry {
                    x: u.x,
                    y: u.y,
                    size: unit_hit_size(u.unit_type),
                    value: (id, false),
                });
            }
        }
        let mut players: Vec<_> = world
            .players
            .iter()
            .filter(|u| !u.dead && u.team != self.team && u.health > 0.)
            .map(|u| {
                (
                    u.unit_id,
                    u.x,
                    u.y,
                    u.team,
                    crate::network::combat::avatar::core_ship_type(world, &u),
                )
            })
            .collect();
        players.sort_by_key(|p| p.0);
        for (id, x, y, team, kind) in players {
            if world
                .player_sessions
                .get(&id)
                .is_some_and(|s| s.controlled_unit != ControlledUnit::Core)
            {
                continue;
            }
            let size = unit_hit_size(kind);
            teams.entry(team).or_default().push(nearby::Entry {
                x,
                y,
                size,
                value: (id, true),
            });
        }
        for units in teams.into_values() {
            for e in nearby::order(world, units) {
                if self.hp <= 0. {
                    return;
                }
                let (id, core) = e.value;
                if !self.intersects((e.x, e.y), collision::displacement(world, id), e.size) {
                    continue;
                }
                if core {
                    let Some(mut u) = crate::network::combat::avatar::body(world, id) else {
                        continue;
                    };
                    if !unit_stats(u.unit_type).is_some_and(|s| s.targetable)
                        || !self.push(world, &mut u, dt)
                    {
                        continue;
                    }
                    if let Some(mut session) = world
                        .player_sessions
                        .get_mut(&id)
                        .filter(|s| s.controlled_unit == ControlledUnit::Core)
                    {
                        session.x = u.x;
                        session.y = u.y;
                        session.velocity_x = u.velocity_x;
                        session.velocity_y = u.velocity_y;
                    }
                    if let Some(mut p) = world.players.get_mut(&id) {
                        p.x = u.x;
                        p.y = u.y;
                    }
                    continue;
                }
                let Some(mut u) = world.enemies.get_mut(&id) else {
                    continue;
                };
                if !unit_stats(u.unit_type).is_some_and(|s| {
                    s.targetable || s.vulnerable_with_payloads && !u.payloads.is_empty()
                }) {
                    continue;
                }
                if self.stats.missile_damage >= 0. && unit_missile_spec(u.unit_type).is_some() {
                    let (team, hp) = (u.team, u.health);
                    drop(u);
                    if damage::safe_death(world, out, id) {
                        self.hp -=
                            hp * self.stats.missile_damage * fire_damage_rule(world, team, false);
                    }
                } else {
                    self.push(world, &mut u, dt);
                }
            }
        }
    }
}

pub(super) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    s: &'static BarrierStats,
    shots: &[nearby::Entry<i32>],
    dt: f32,
) {
    let mut shield = {
        let Some(mut u) = world
            .enemies
            .get_mut(&id)
            .filter(|u| u.unit_type == s.unit && u.health > 0.)
        else {
            return;
        };
        let health = unit_health_rule(world, u.team);
        Shield::tick(
            &mut u,
            s,
            health,
            dt,
            world.game_state.simulation_version
                == crate::compat_target::SimulationVersion::Previous,
        )
    };
    if shield.hp <= 0. {
        return;
    }
    let initial = shield.hp;
    scan(world, out, &mut shield, shots, dt);
    if initial != shield.hp {
        if let Some(mut u) = world.enemies.get_mut(&id).filter(|u| u.unit_type == s.unit) {
            if s.sides > 0 {
                u.shield = shield.hp;
            } else if let Some(data) = u.ability_data.get_mut(s.slot as usize) {
                *data = shield.hp;
            }
        }
    }
}

fn scan(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    shield: &mut Shield,
    shots: &[nearby::Entry<i32>],
    dt: f32,
) {
    let s = shield.stats;
    let shots = if world.projectiles.is_empty() {
        &[]
    } else {
        shots
    };
    for shot in shots {
        if shield.hp <= 0. {
            break;
        }
        let reach = shield.radius + s.width + shot.size * 0.5;
        if (shot.x - shield.origin.0).abs() < reach && (shot.y - shield.origin.1).abs() < reach {
            shield.intercept(world, out, shot.value);
        }
    }
    if s.sides == 0 && shield.hp > 0. {
        shield.repel(world, out, dt);
    }
}

/// The force field ability updates before the altitude check on a dying Oct.
pub(in crate::network::combat) fn falling(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    w: &mut crate::state::destruction::Wreck,
    dt: f32,
) {
    let Some(stats) = crate::game::abilities::barrier(w.unit.kind).filter(|s| s.sides > 0) else {
        return;
    };
    let mut body = EnemyUnit {
        id: w.unit.id,
        team: w.unit.team,
        unit_type: w.unit.kind,
        x: w.unit.x,
        y: w.unit.y,
        shield: w.shield,
        ability_runtime: Some(Box::new(super::Runtime {
            active: w.field_active,
            radius_scale: w.field_scale,
            ..Default::default()
        })),
        ..Default::default()
    };
    let mut field = Shield::tick(
        &mut body,
        stats,
        unit_health_rule(world, w.unit.team),
        dt,
        world.game_state.simulation_version == crate::compat_target::SimulationVersion::Previous,
    );
    if field.hp > 0. && !world.projectiles.is_empty() {
        scan(world, out, &mut field, &contacts::order(world), dt);
    }
    w.shield = field.hp;
    if let Some(state) = body.ability_runtime {
        w.field_active = state.active;
        w.field_scale = state.radius_scale;
    }
}
