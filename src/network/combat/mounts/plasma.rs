//! The four Navanax plasma mounts acquire and retain separate targets.
//! They run under manual, logic and AI control even if the EMP is idle.
use super::*;
use crate::network::combat::{aim, targeting};
use crate::network::world::ProjectileHit;

fn acquire(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    w: &MountStats,
    at: Point,
) -> Option<ProjectileHit> {
    let collision = bullet_collision(w.bullet);
    let range = w.range + w.shoot_y.abs();
    if let Some((id, _)) =
        aim::acquire_at(world, unit.team, at, range, collision.air, collision.ground)
    {
        return Some(if world.players.contains_key(&id) {
            ProjectileHit::Player(id)
        } else {
            ProjectileHit::Unit(id)
        });
    }
    if !collision.ground {
        return None;
    }
    let under = crate::game::unit_types::unit_stats(unit.unit_type)?.target_under_blocks;
    targeting::find_building(world, unit.team, at, range, false, under).map(|s| s.id())
}

fn target(world: &DynamicWorld, team: u8, hit: ProjectileHit) -> Option<aim::Target> {
    match hit {
        ProjectileHit::Unit(id) => world
            .enemies
            .get(&id)
            .filter(|u| u.team != team && u.health > 0.0)
            .map(|u| aim::Target::unit(&u)),
        ProjectileHit::Player(id) => super::super::avatar::body(world, id)
            .filter(|u| u.team != team)
            .as_ref()
            .map(aim::Target::unit),
        _ => targeting::structure(world, hit)
            .filter(|s| s.team != team)
            .map(|s| s.target()),
    }
}

pub(in crate::network::combat) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
) -> bool {
    let mut units: Vec<_> = world
        .enemies
        .iter()
        .filter(|u| u.unit_type == 34 && u.health > 0.0)
        .map(|u| u.id)
        .collect();
    units.sort_unstable();
    let states = &world.game_state.extras.weapons;
    let mut changed = false;
    for id in units {
        let Some(u) = world.enemies.get(&id).map(|u| u.clone()) else {
            continue;
        };
        let mut state = states
            .get(&id)
            .filter(|s| s.kind == u.unit_type)
            .map(|s| s.clone())
            .unwrap_or_else(|| Armament::new(u.unit_type));
        let can = super::super::unit_can_shoot(&u);
        let mut locks = u.navanax_lasers.clone();
        for (lock, w) in locks.iter_mut().zip(
            weapon_mounts(u.unit_type)
                .iter()
                .filter(|w| w.auto_target && w.continuous),
        ) {
            let at = axis(&u, w);
            let i = usize::from(w.index);
            let m = &mut state.mounts[i];
            m.rotation = lock.rotation;
            m.reload = lock.reload;
            m.retarget = lock.retarget - delta;
            if m.retarget <= 0.0 {
                lock.target = acquire(world, &u, w, at);
                m.retarget = if lock.target.is_some() {
                    w.target_switch_interval
                } else {
                    w.target_interval
                };
            }
            let aim = lock
                .target
                .and_then(|hit| target(world, u.team, hit))
                .filter(|t| t.within(at, w.range + w.shoot_y.abs()));
            if aim.is_none() {
                lock.target = None;
            }
            let shoot = can && aim.is_some();
            let command = Command {
                shoot,
                rotate: shoot,
                aim: aim.map_or(m.command.aim, |t| {
                    aim::predict(world.game_state.simulation_version, &u, t, w.bullet)
                }),
            };
            m.continuous = lock.beam;
            let ready = trigger(
                world,
                &mut state.mounts,
                w,
                &u,
                command,
                delta,
                u.velocity_x.hypot(u.velocity_y),
            );
            let m = &mut state.mounts[i];
            if m.continuous.is_some() {
                follow_muzzle(world, &u, w, m);
            }
            if ready {
                let mut batch = Vec::new();
                rounds(id, m, w, |r| batch.push(r));
                for r in batch {
                    changed |= fire(world, out, &u, m, w, r);
                }
            }
            lock.reload = m.reload;
            lock.rotation = m.rotation;
            lock.retarget = m.retarget;
            lock.beam = m.continuous;
        }
        if let Some(mut live) = world.enemies.get_mut(&id) {
            live.navanax_lasers = locks;
            drop(live);
            states.insert(id, state);
        }
    }
    changed
}
