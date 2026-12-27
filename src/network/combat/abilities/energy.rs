//! The energy field ranks damaged friends and foes in one list. Each
//! individual arc is re-routed if a hostile absorber lies on its path.
use super::{
    activations, center, nearby, unit_stats, within, DynamicWorld, EnemyUnit, FieldStats, FrameEmit,
};
use crate::{
    game::{
        abilities::ENERGY,
        content::{block_placement, block_stats},
    },
    network::{
        combat::{
            avatar, damage,
            targeting::{self, Structure},
            unit_combat::effective_unit_damage_multiplier,
            unit_hit_size,
        },
        units::mining::heal_direct,
        wire::encode_build_health_update_frame,
        world::{ControlledUnit, ProjectileHit},
    },
};

#[derive(Clone, Copy)]
struct Hit {
    point: (f32, f32),
    key: ProjectileHit,
    team: u8,
    max: f32,
    same_type: bool,
}

impl From<Structure> for Hit {
    fn from(b: Structure) -> Self {
        Self {
            point: b.target().point,
            key: b.id(),
            team: b.team,
            max: b.max_health,
            same_type: false,
        }
    }
}

fn targets(world: &DynamicWorld, u: &EnemyUnit, s: &FieldStats, at: (f32, f32)) -> Vec<Hit> {
    let mut units = Vec::new();
    let mut record =
        |hit: ProjectileHit, team: u8, kind: i16, point: (f32, f32), hp: f32, cargo: bool| {
            let Some(stats) = unit_stats(kind) else {
                return;
            };
            if hp <= 0. || !(stats.targetable || stats.vulnerable_with_payloads && cargo) {
                return;
            }
            let value = Hit {
                point,
                key: hit,
                team,
                max: stats.health,
                same_type: kind == u.unit_type,
            };
            let eligible =
                hit != ProjectileHit::Unit(u.id) && (team != u.team || hp < stats.health - 0.001);
            units.push(nearby::Entry {
                x: point.0,
                y: point.1,
                size: unit_hit_size(kind),
                value: eligible.then_some(value),
            });
        };
    for id in world.active_unit_ids() {
        if let Some(t) = world.enemies.get(&id) {
            record(
                ProjectileHit::Unit(id),
                t.team,
                t.unit_type,
                (t.x, t.y),
                t.health,
                !t.payloads.is_empty(),
            );
        }
    }
    let mut players: Vec<_> = world
        .players
        .iter()
        .filter(|t| !t.dead)
        .map(|t| {
            (
                t.unit_id,
                t.team,
                crate::network::combat::avatar::core_ship_type(world, &t),
                t.x,
                t.y,
                t.health,
                !t.payloads.is_empty(),
            )
        })
        .collect();
    players.sort_by_key(|p| p.0);
    for (id, team, kind, x, y, hp, cargo) in players {
        if world
            .player_sessions
            .get(&id)
            .is_some_and(|p| p.controlled_unit != ControlledUnit::Core)
        {
            continue;
        }

        record(ProjectileHit::Player(id), team, kind, (x, y), hp, cargo);
    }
    let mut targets: Vec<_> = nearby::order(world, units)
        .into_iter()
        .filter(|t| within(at.0, at.1, t.x, t.y, s.range + t.size * 0.5))
        .filter_map(|t| t.value)
        .collect();
    let capture = world.wave_rules.read().core_capture;
    let mut buildings = vec![];
    targeting::visit_structures(world, |b| {
        if b.block <= 0
            || b.health <= 0.
            || b.team == 0 && !capture
            || block_placement(b.block).privileged
        {
            return;
        }
        let t = b.target();
        if (b.team != u.team && block_stats(b.block).targetable || b.health < b.max_health - 0.001)
            && within(at.0, at.1, t.point.0, t.point.1, s.range + t.radius)
        {
            buildings.push(b);
        }
    });
    buildings.sort_by_key(|b| (b.team, b.pos));
    targets.extend(buildings.into_iter().map(Hit::from));
    let rank = |h: &Hit| {
        let dx = h.point.0 - at.0;
        let dy = h.point.1 - at.1;
        dx * dx + dy * dy
    };
    targets.sort_by(|a, b| rank(a).total_cmp(&rank(b)));
    targets.truncate(s.limit as usize);
    targets
}

fn heal(world: &DynamicWorld, out: &dyn FrameEmit, t: Hit, s: &FieldStats) -> bool {
    let amount = s.percent / 100. * t.max * if t.same_type { s.same_type } else { 1. };
    let apply = |health: &mut f32| {
        if *health <= 0. || *health >= t.max - 0.001 {
            return false;
        }
        *health = (*health + amount).min(t.max);
        true
    };
    let (pos, hp) = match t.key {
        ProjectileHit::Unit(id) => {
            return world
                .enemies
                .get_mut(&id)
                .filter(|p| p.team == t.team)
                .is_some_and(|mut u| apply(&mut u.health))
        }
        ProjectileHit::Player(id) => {
            return world
                .players
                .get_mut(&id)
                .filter(|p| p.team == t.team && !p.dead)
                .is_some_and(|mut u| apply(&mut u.health))
        }
        ProjectileHit::Core(team, pos) => (pos, damage::heal_core_at(world, team, pos, amount)),
        ProjectileHit::Building(pos) => (pos, heal_direct(world, pos, t.team, amount)),
    };
    let Some(hp) = hp else {
        return false;
    };
    if let Ok(frame) = encode_build_health_update_frame(&[(pos, hp)]) {
        out.broadcast(frame);
    }
    true
}

fn attack(world: &DynamicWorld, out: &dyn FrameEmit, t: Hit, s: &FieldStats, damage: f32) -> bool {
    match t.key {
        ProjectileHit::Unit(id) => {
            damage::damage_armored_unit(world, out, id, damage, 1., s.status, s.duration) > 0.
        }
        ProjectileHit::Player(id) => {
            let value = avatar::body(world, id).map_or(damage, |body| {
                damage::apply_incoming_unit_damage_in_world(world, &body, damage, 1.)
            });
            damage::damage_player(world, out, id, value, s.status, s.duration)
        }
        ProjectileHit::Building(pos) => {
            damage::apply_enemy_direct_damage(world, out, Some(pos), false, damage)
        }
        ProjectileHit::Core(team, pos) => damage::damage_core_at(world, out, team, pos, damage),
    }
}

pub fn advance(world: &DynamicWorld, out: &dyn FrameEmit, dt: f32) -> bool {
    let mut changed = false;
    for (u, s) in activations(world, ENERGY, dt.max(0.)) {
        let at = center(&u, s);
        let multiplier = {
            let rules = world.wave_rules.read();
            rules.unit_damage_multiplier * rules.team_rule(u.team).unit_damage_multiplier
        };
        let damage = s.amount * multiplier * effective_unit_damage_multiplier(&u);
        for target in targets(world, &u, s, at) {
            let actual = damage::first_absorber(world, u.team, at, target.point)
                .and_then(|pos| targeting::at_tile(world, pos))
                .map_or(target, Hit::from);
            changed |= if actual.team == u.team {
                heal(world, out, actual, s)
            } else {
                attack(world, out, actual, s, damage)
            };
        }
    }
    changed
}
