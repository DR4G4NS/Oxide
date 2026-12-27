//! Autonomous point defense. The bullet group is indexed before the unit
//! update, so every mount sees the same candidate positions for one tick.
use super::*;
use crate::game::within;
use crate::network::economy::projectile_position;

use super::super::contacts;

fn track(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    w: &MountStats,
    m: &mut Mount,
    delta: f32,
    can: bool,
) -> Command {
    let at = axis(unit, w);
    m.retarget -= delta;
    if m.retarget <= 0.0 {
        m.target = contacts::closest(world, unit.team, at, w.range);
        m.retarget = if m.target.is_some() {
            w.target_switch_interval
        } else {
            w.target_interval
        };
    }
    let tracked = m
        .target
        .and_then(|id| contacts::lookup(world, id))
        .filter(|b| {
            b.team != unit.team
                && within(unit.x, unit.y, b.at.0, b.at.1, w.range)
                && bullet_stats(b.kind).is_some_and(|s| s.hittable)
        });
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
            b.at.0,
            b.at.1,
            w.range + w.shoot_y.abs() + bullet_collision(b.kind).hit_size * 0.5,
        );
    Command {
        aim: b.at,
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
        if let Some(p) = contacts::intercept(world, id, false) {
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
            let command = track(world, &u, w, &mut state.mounts[i], delta, can);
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
