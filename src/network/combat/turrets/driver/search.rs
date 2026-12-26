use super::*;
use crate::game::unit_types::{unit_missile_lifetime, unit_stats, unit_target_priority};
use std::collections::HashMap;

fn fire_target(pos: i32) -> Target {
    Target::position(
        f32::from((pos >> 16) as i16) * 8.0,
        f32::from(pos as i16) * 8.0,
    )
}

fn cluster(unit: &EnemyUnit) -> (u8, i32, i32) {
    (
        unit.team,
        (unit.x / 70.0).floor() as i32,
        (unit.y / 70.0).floor() as i32,
    )
}

impl Gun<'_> {
    pub(super) fn resolve(&self, id: TurretTarget) -> Option<Target> {
        match id {
            TurretTarget::Body(hit) => targeting::locked(self.world, self.tile.team, hit),
            TurretTarget::Fire(pos) => self.world.puddles.has_fire(pos).then(|| fire_target(pos)),
        }
    }

    fn fire_target(&self) -> Option<TurretTarget> {
        let l = liquid_stats(self.tile.stored_liquid)?;
        if !self.stats.extinguish || l.flammability >= 0.1 || l.temperature > 0.5 {
            return None;
        }
        self.world
            .puddles
            .fire_snapshot()
            .into_iter()
            .filter_map(|(p, f)| {
                if f.time >= f.lifetime {
                    return None;
                }
                let (x, y) = fire_target(p).point;
                let d = (x - self.origin.0).hypot(y - self.origin.1);
                if d > self.stats.range
                    || targeting::at_tile(self.world, p)
                        .is_some_and(|b| b.team != self.tile.team || b.pos == self.tile.position)
                {
                    return None;
                }
                Some((d, p))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
            .map(|(_, p)| TurretTarget::Fire(p))
    }

    fn enemy(&self, a: Ammo, range: f32) -> Option<ProjectileHit> {
        let s = self.stats;
        let rank = if a.priority != 0 {
            a.priority
        } else {
            s.priority
        };
        let mut counts = HashMap::<_, i32>::new();
        if rank == 2 {
            for u in self.world.enemies.iter() {
                if !Target::unit(&u).flying && u.health > 0.0 {
                    *counts.entry(cluster(&u)).or_default() += 1;
                }
            }
        }
        let mut best: Option<(f32, f32, i32, ProjectileHit)> = None;
        let mut consider = |u: &EnemyUnit, hit: ProjectileHit| {
            if u.team == self.tile.team || u.team == 0 || u.health <= 0.0 {
                return;
            }
            let Some(body) = unit_stats(u.unit_type) else {
                return;
            };
            if !(body.targetable || body.vulnerable_with_payloads && !u.payloads.is_empty()) {
                return;
            }
            let target = Target::unit(u);
            if !(if target.flying { s.air } else { s.ground }) || !target.within(self.origin, range)
            {
                return;
            }
            if s.ground && !a.missiles && unit_missile_lifetime(u.unit_type).is_some() {
                return;
            }
            let dx = u.x - self.origin.0;
            let dy = u.y - self.origin.1;
            let d2 = dx * dx + dy * dy;
            let cost = match rank {
                1 => -body.health + d2 / 6400.0,
                2 => -(counts.get(&cluster(u)).copied().unwrap_or(0) as f32) + d2.sqrt() * 0.003,
                _ => d2,
            };
            let priority = unit_target_priority(u.unit_type);
            if best.is_none_or(|(prev, old, id, _)| {
                priority > prev || (priority == prev && (cost, u.id) < (old, id))
            }) {
                best = Some((priority, cost, u.id, hit));
            }
        };
        for u in self.world.enemies.iter() {
            consider(&u, ProjectileHit::Unit(u.id));
        }
        if s.air {
            let players: Vec<_> = self
                .world
                .players
                .iter()
                .filter(|p| !p.dead && p.team != self.tile.team)
                .map(|p| p.unit_id)
                .collect();
            for id in players {
                if let Some(u) = crate::network::combat::avatar::body(self.world, id) {
                    consider(&u, ProjectileHit::Player(id));
                }
            }
        }
        best.map(|v| v.3).or_else(|| {
            if !(s.ground && s.blocks && a.blocks) {
                return None;
            }
            targeting::find_building(
                self.world,
                self.tile.team,
                self.origin,
                range,
                false,
                s.under_blocks,
            )
            .map(|s| s.id())
        })
    }

    pub(super) fn acquire(&self, a: Ammo) -> Option<TurretTarget> {
        if self.tile.team == 0 {
            return None;
        }
        if let Some(target) = self.fire_target() {
            return Some(target);
        }
        let s = self.stats;
        let range = s.range + a.range_change;
        self.enemy(a, range)
            .or_else(|| {
                if s.tracking_range <= s.range {
                    return None;
                }
                self.enemy(a, range + s.tracking_range - s.range)
            })
            .map(TurretTarget::Body)
    }

    pub(super) fn manual(&mut self) -> Option<Manual> {
        if let Some(p) = controlling_session_for_building(self.world, self.tile.position) {
            if player_team(self.world, &p) != self.tile.team {
                return None;
            }
            return Some(Manual {
                point: (p.mouse_x, p.mouse_y),
                unit: -1,
                shoot: p.shooting && p.last_shot.elapsed() <= std::time::Duration::from_millis(500),
                player: true,
            });
        }
        let (x, y, shoot, unit) = self.tile.logic_control?;
        if self.control.logic_time <= 0.0 {
            self.control.logic_time = 120.0;
        }
        Some(Manual {
            point: (x, y),
            unit,
            shoot: shoot > 0.0,
            player: false,
        })
    }

    pub(super) fn intent(
        &self,
        m: Option<Manual>,
        target: Option<Target>,
        a: Ammo,
    ) -> Option<(Point, bool)> {
        let s = self.stats;
        let (target, shoot) = if let Some(m) = m {
            if m.unit < 0 {
                return (m.point.0.is_finite() && m.point.1.is_finite())
                    .then_some((m.point, m.shoot));
            }
            (Target::lookup(self.world, m.unit)?, m.shoot)
        } else {
            let target = target?;
            let x = target.point.0 - self.origin.0;
            let y = target.point.1 - self.origin.1;
            (
                target,
                x.hypot(y) < s.range + a.range_change + target.radius * 2.0 / 1.9,
            )
        };
        let speed = bullet_stats(a.bullet)?.speed;
        let mut point = target.point;
        if s.predict && speed >= 0.01 {
            let shift = if s.accurate_delay && !s.turn_charging {
                s.charge / self.delta
            } else {
                0.0
            };
            let offset = (
                point.0 + target.velocity.0 * shift,
                point.1 + target.velocity.1 * shift,
            );
            point = aim::lead(
                self.origin,
                offset,
                (
                    target.velocity.0 / self.delta,
                    target.velocity.1 / self.delta,
                ),
                speed,
            );
            if point == (0.0, 0.0) {
                point = target.point;
            }
        }
        Some((point, shoot))
    }
}
