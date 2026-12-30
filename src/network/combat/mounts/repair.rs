//! Independent RepairBeamWeapon mounts. Unit beams search on an interval.
//! Manual building beams snap to a damaged tile along the current aim ray.
use super::*;
use crate::network::{
    buildings::power::raycast_tiles,
    combat::{
        aim::Target, avatar, damage::heal_core_at, enemy_max_health, targeting, unit_can_shoot,
        unit_hit_size, world_to_tile,
    },
    units::mining::heal_building_for_team,
    world::ProjectileHit,
};

fn injured(source: &EnemyUnit, ally: &EnemyUnit) -> bool {
    source.id != ally.id
        && source.team == ally.team
        && ally.health > 0.0
        && ally.health < enemy_max_health(ally) - 0.001
}

fn search(world: &DynamicWorld, source: &EnemyUnit, at: Point, range: f32) -> Option<i32> {
    let mut best = None;
    let mut consider = |ally: &EnemyUnit| {
        if injured(source, ally) && Target::unit(ally).within(at, range) {
            let (dx, dy) = (ally.x - at.0, ally.y - at.1);
            let key = (dx * dx + dy * dy, ally.id);
            if best.is_none_or(|prev| key < prev) {
                best = Some(key);
            }
        }
    };
    for unit in world.enemies.iter() {
        consider(&unit);
    }
    let players: Vec<_> = world
        .players
        .iter()
        .filter(|p| p.team == source.team && !p.dead)
        .map(|p| p.unit_id)
        .collect();
    for id in players {
        if let Some(unit) = avatar::body(world, id) {
            consider(&unit);
        }
    }
    best.map(|(_, id)| id)
}

fn lock(
    world: &DynamicWorld,
    source: &EnemyUnit,
    w: &MountStats,
    m: &mut Mount,
    delta: f32,
) -> Command {
    let origin = axis(source, w);
    m.retarget -= delta;
    if m.retarget <= 0.0 {
        m.target = search(world, source, origin, w.range);
        m.retarget = if m.target.is_some() {
            w.target_switch_interval
        } else {
            w.target_interval
        };
    }
    let unit = m
        .target
        .and_then(|id| {
            world
                .enemies
                .get(&id)
                .map(|u| u.clone())
                .or_else(|| avatar::body(world, id))
        })
        .filter(|ally| {
            injured(source, ally)
                && crate::game::within(
                    ally.x,
                    ally.y,
                    source.x,
                    source.y,
                    w.range + unit_hit_size(source.unit_type) * 0.5,
                )
        });
    let Some(ally) = unit else {
        m.target = None;
        return Command {
            aim: m.command.aim,
            ..Command::default()
        };
    };
    let shoot =
        unit_can_shoot(source) && Target::unit(&ally).within(origin, w.range + w.shoot_y.abs());
    Command {
        aim: (ally.x, ally.y),
        shoot,
        rotate: shoot,
    }
}

fn heal_unit(world: &DynamicWorld, id: i32, amount: f32) -> bool {
    if let Some(mut u) = world.enemies.get_mut(&id) {
        let hp = u.health;
        u.health = (hp + amount).min(enemy_max_health(&u));
        return u.health > hp;
    }
    let Some(view) = avatar::body(world, id) else {
        return false;
    };
    if let Some(mut u) = world.players.get_mut(&id) {
        let hp = u.health;
        u.health = (hp + amount).min(enemy_max_health(&view));
        return u.health > hp;
    }
    false
}

fn snap(
    world: &DynamicWorld,
    team: u8,
    from: Point,
    w: &MountStats,
    m: &mut Mount,
) -> Option<targeting::Structure> {
    let end = if m.command.shoot {
        m.command.aim
    } else {
        m.repair_end
    };
    let (dx, dy) = (end.0 - from.0, end.1 - from.1);
    let length = (dx * dx + dy * dy).sqrt();
    let scale = if length > w.range {
        w.range / length
    } else {
        1.0
    };
    let to = (from.0 + dx * scale, from.1 + dy * scale);
    m.repair_end = to;
    let pack = |(x, y): Point| (world_to_tile(x) << 16) | i32::from(world_to_tile(y) as u16);
    let mut hit = None;
    raycast_tiles(pack(from), pack(to), |pos| {
        let Some(s) = targeting::at_tile(world, pos) else {
            return false;
        };
        if s.team != team || s.health <= 0.0 || s.health >= s.max_health - 0.001 {
            return false;
        }
        m.repair_end = (
            f32::from((pos >> 16) as i16) * 8.0,
            f32::from(pos as i16) * 8.0,
        );
        hit = Some(s);
        true
    });
    hit
}

fn building(
    world: &DynamicWorld,
    u: &EnemyUnit,
    w: &MountStats,
    m: &mut Mount,
    delta: f32,
) -> bool {
    // Idle mounts keep their last endpoint, clamped to the moving pivot.
    let from = axis(u, w);
    let hit = snap(world, u.team, from, w, m);
    m.target = hit.map(|s| s.pos);
    let (x, y) = m.command.aim;
    let active = m.command.shoot
        && (w.rotate
            || angle_distance(arc_angle(x - from.0, y - from.1), u.rotation) <= w.shoot_cone);
    ramp(m, active, delta);
    let Some(s) = hit.filter(|_| active) else {
        return false;
    };
    let strength = m.repair_strength * delta;
    let mut amount =
        w.repair_speed * strength + w.fraction_repair_speed * strength * s.max_health / 100.0;
    let now = *world.game_state.simulation_time.read();
    if world
        .building_last_damage
        .get(&s.pos)
        .is_some_and(|t| *t + 300.0 >= now)
    {
        amount *= w.recent_damage_multiplier;
    }
    let health = match s.id() {
        ProjectileHit::Core(team, pos) => heal_core_at(world, team, pos, amount),
        _ => heal_building_for_team(world, s.pos, s.team, 0.0, amount),
    };
    health.is_some()
}

fn ramp(m: &mut Mount, active: bool, delta: f32) {
    let target = if active { 1.0 } else { 0.0 };
    m.repair_strength += (target - m.repair_strength) * (delta * 0.2).clamp(0.0, 1.0);
}

pub(crate) fn update(
    world: &DynamicWorld,
    u: &EnemyUnit,
    input: Option<Command>,
    delta: f32,
) -> bool {
    advance(world, u, delta, input.map_or(Beam::Auto, Beam::Pilot))
}

enum Beam {
    Auto,
    Pilot(Command),
    Latched,
}

pub(super) fn descending(world: &DynamicWorld, u: &EnemyUnit, delta: f32) {
    advance(world, u, delta, Beam::Latched);
}

fn advance(world: &DynamicWorld, u: &EnemyUnit, delta: f32, input: Beam) -> bool {
    let stats = weapon_mounts(u.unit_type);
    let mut beams = stats
        .iter()
        .filter(|w| w.repair_beam && w.controllable != matches!(input, Beam::Auto))
        .peekable();
    if beams.peek().is_none() {
        return false;
    }
    let states = &world.game_state.extras.weapons;
    let mut state = states
        .get(&u.id)
        .filter(|s| s.kind == u.unit_type)
        .map(|s| s.clone())
        .unwrap_or_else(|| Armament::new(u.unit_type));
    let mut changed = false;
    let delta = delta.max(0.0);
    for w in beams {
        let i = usize::from(w.index);
        let cmd = match input {
            Beam::Auto => lock(world, u, w, &mut state.mounts[i], delta),
            Beam::Pilot(cmd) => cmd,
            Beam::Latched => state.mounts[i].command,
        };
        trigger(
            world,
            &mut state.mounts,
            w,
            u,
            cmd,
            delta,
            u.velocity_x.hypot(u.velocity_y),
        );
        let m = &mut state.mounts[i];
        if w.target_units && w.auto_target {
            ramp(m, m.target.is_some(), delta);
            if let Some(id) = m.target.filter(|_| m.command.shoot) {
                changed |= heal_unit(world, id, w.repair_speed * m.repair_strength * delta);
            }
        } else if w.target_buildings && !w.auto_target {
            changed |= building(world, u, w, m, delta);
        }
    }
    states.insert(u.id, state);
    changed
}
