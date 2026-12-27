//! Autonomous point defense. The bullet group is indexed before the unit
//! update, so every mount sees the same candidate positions for one tick.
use super::*;
use crate::game::within;
use crate::network::economy::projectile_position;

#[derive(Clone, Copy)]
struct Threat {
    id: i32,
    team: u8,
    point: Point,
    radius: f32,
}

impl Threat {
    fn distance(&self, p: Point) -> f32 {
        let dx = p.0 - self.point.0;
        let dy = p.1 - self.point.1;
        dx * dx + dy * dy
    }
}

fn track(
    group: &[Threat],
    unit: &EnemyUnit,
    w: &MountStats,
    m: &mut Mount,
    delta: f32,
    can: bool,
) -> Command {
    let at = axis(unit, w);
    m.retarget -= delta;
    if m.retarget <= 0.0 {
        let nearest = group
            .iter()
            .filter(|b| {
                let limit = w.range + b.radius;
                b.team != unit.team
                    && (b.point.0 - at.0).abs() < limit
                    && (b.point.1 - at.1).abs() < limit
            })
            .min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
        m.target = nearest.map(|b| b.id);
        m.retarget = if nearest.is_some() {
            w.target_switch_interval
        } else {
            w.target_interval
        };
    }
    let tracked = m
        .target
        .and_then(|id| group.binary_search_by_key(&id, |b| b.id).ok())
        .map(|idx| group[idx])
        .filter(|b| b.team != unit.team && within(unit.x, unit.y, b.point.0, b.point.1, w.range));
    let Some(b) = tracked else {
        m.target = None;
        return Command {
            aim: m.command.aim,
            ..Command::default()
        };
    };
    let shoot = can
        && within(
            at.0,
            at.1,
            b.point.0,
            b.point.1,
            w.range + w.shoot_y.abs() + b.radius,
        );
    Command {
        aim: b.point,
        shoot,
        rotate: shoot,
    }
}

pub(in crate::network::combat) fn intercept(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    damage: f32,
) {
    let destroyed = world.projectiles.get_mut(&id).is_some_and(|mut p| {
        if p.damage > damage {
            p.damage -= damage;
            false
        } else {
            true
        }
    });
    if destroyed {
        if let Some(p) = super::super::flight_order::Group::intercept(world, id) {
            let at = projectile_position(&p);
            super::super::projectiles::despawn(world, out, &p, at);
            super::super::secondary::on_remove(world, out, &p, at, false);
        }
    }
    // The weapon's shot pitch advances Arc's global RNG even when headless.
    world.game_state.extras.destruction.lock().rand.next_float();
}

pub fn update(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let ids: Vec<_> = world
        .active_unit_ids()
        .into_iter()
        .filter(|id| {
            world
                .enemies
                .get(id)
                .is_some_and(|u| weapon_mounts(u.unit_type).iter().any(|w| w.point_defense))
        })
        .collect();
    if ids.is_empty() {
        return false;
    }
    let mut group: Vec<_> = world
        .projectiles
        .iter()
        .filter_map(|p| {
            let stats = bullet_stats(p.bullet_id)?;
            stats.hittable.then(|| Threat {
                id: *p.key(),
                team: p.team,
                point: projectile_position(&p),
                radius: bullet_collision(p.bullet_id).hit_size * 0.5,
            })
        })
        .collect();
    group.sort_unstable_by_key(|b| b.id);
    let mut changed = false;
    let states = &world.game_state.extras.weapons;
    let delta = delta.max(0.0);
    for id in ids {
        let Some(u) = world.enemies.get(&id).map(|u| u.clone()) else {
            continue;
        };
        let mut state = states
            .get(&id)
            .filter(|s| s.kind == u.unit_type)
            .map(|s| s.clone())
            .unwrap_or_else(|| Armament::new(u.unit_type));
        let can = super::super::unit_can_shoot(&u);
        let speed = u.velocity_x.hypot(u.velocity_y);
        let scale = Owner {
            missile: None,
            team: u.team,
            unit: id,
            building: None,
        }
        .multiplier(world);
        for w in weapon_mounts(u.unit_type)
            .iter()
            .filter(|w| w.point_defense)
        {
            let i = usize::from(w.index);
            let command = track(&group, &u, w, &mut state.mounts[i], delta, can);
            if trigger(world, &mut state.mounts, w, &u, command, delta, speed) {
                if let (Some(target), Some(stats)) =
                    (state.mounts[i].target, bullet_stats(w.bullet))
                {
                    intercept(world, out, target, stats.damage * scale);
                    changed = true;
                }
            }
        }
        if world.enemies.contains_key(&id) {
            states.insert(id, state);
        }
    }
    changed
}
