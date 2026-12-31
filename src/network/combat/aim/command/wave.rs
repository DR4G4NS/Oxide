//! Autonomous movement and targeting for waves. The mount commands are
//! computed at the pre-steering pivot. Ground units can then redirect their
//! *next* lock to a nearby core without redirecting this tick's shot.
mod fields;
mod flight;
mod ground;
use super::*;
use crate::{
    game::{
        content::block_stats,
        unit_types::{UnitStats, WaveAI},
    },
    network::{
        combat::{targeting::Structure, terrain_drag, unit_hit_size},
        units::{integrate_world_velocity, mining::UnitAvoidanceRequest, unit_avoidance_requests},
    },
    state::weapons::{Armament, WaveGuidance},
};
pub(super) use flight::flying_target;

use crate::network::combat::enemy::{NavigationClass, NavigationGrid};
use std::sync::Arc;

pub(crate) struct Lanes {
    fields: Vec<(u8, NavigationClass, Arc<NavigationGrid>)>,
    cores: Vec<Structure>,
    spawns: Vec<Point>,
    avoidance: Vec<UnitAvoidanceRequest>,
    default_team: u8,
    wave_team: u8,
    waves: bool,
    random: bool,
    capture: bool,
    pvp: bool,
    exclusion: f32,
}

impl Lanes {
    pub(crate) fn new(world: &DynamicWorld) -> Self {
        let mut cores = Vec::new();
        targeting::visit_cores(world, |c| {
            if c.health > 0. {
                cores.push(c);
            }
        });
        // Closest enemy core scans active teams, then each team's
        // own core list. Keep the insertion order within each team.
        world
            .strategy
            .core_order
            .sort_by_team(&mut cores, |c| c.team);
        let avoidance = unit_avoidance_requests(world);
        let spawns = world
            .enemy_spawns
            .read()
            .iter()
            .map(|&(x, y)| (f32::from(x) * 8., f32::from(y) * 8.))
            .collect();
        let rules = world.wave_rules.read();
        Self {
            fields: Vec::new(),
            cores,
            spawns,
            avoidance,
            default_team: rules.default_team,
            wave_team: rules.wave_team,
            waves: rules.waves_enabled,
            random: rules.random_wave_ai,
            capture: rules.core_capture,
            pvp: rules.pvp,
            exclusion: rules.drop_zone_radius,
        }
    }

    fn core(&self, u: &EnemyUnit, friendly: bool) -> Option<Sight> {
        self.cores
            .iter()
            .copied()
            .filter(|c| (c.team == u.team) == friendly)
            .min_by(|a, b| {
                distance2((u.x, u.y), a.target().point)
                    .total_cmp(&distance2((u.x, u.y), b.target().point))
            })
            .map(|b| Sight {
                lock: Lock {
                    hit: b.id(),
                    generation: 0,
                },
                target: b.target(),
            })
    }

    fn spawn(&self, u: &EnemyUnit) -> Option<Point> {
        self.spawns
            .iter()
            .copied()
            .min_by(|&a, &b| distance2((u.x, u.y), a).total_cmp(&distance2((u.x, u.y), b)))
    }
}

fn distance2(a: Point, b: Point) -> f32 {
    (a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1)
}

fn due(last: &mut f32, now: f32, locked: bool) -> bool {
    support::due(last, now, if locked { 90. } else { 40. })
}

fn acquire(
    search: &Search<'_>,
    stats: &UnitStats,
    tracking: &mut Tracking,
    now: f32,
) -> (bool, Option<Sight>) {
    let at = (search.unit.x, search.unit.y);
    let scan = due(&mut tracking.scan_time, now, tracking.main.is_some());
    let main = if !scan {
        search.recall_main(tracking, now)
    } else if search.flying_ai {
        flying_target(
            search,
            at,
            stats.max_range,
            stats.target_air,
            stats.target_ground,
        )
    } else {
        search.choose(at, stats.max_range, stats.target_air, stats.target_ground)
    };
    tracking.idle = if main.is_some() {
        0.
    } else {
        tracking.idle + search.dt
    };
    tracking.main = main.map(|t| t.lock);
    (scan, main)
}

/// Returns true for a live Crawler that has reached detonation range.
/// Destruction still uses the shared death-weapon path, including disarm.
pub(crate) fn drive(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    lanes: &mut Lanes,
    mut u: EnemyUnit,
    dt: f32,
) -> bool {
    // The physical worker can still have a plan after LogicAI unbinds.
    // BuilderAI and falling bodies already advanced it on their own turn.
    crate::network::simulation::units::builder::passive_work(world, out, &mut u, dt);
    update(world, out, lanes, &mut u, dt, false, None)
}

/// The native save restores the provider even when the aircraft has
/// negative health. It already moved once under the wreck's own drag.
pub(super) fn descending(world: &DynamicWorld, out: &dyn FrameEmit, u: &mut EnemyUnit, dt: f32) {
    let Some(stats) = unit_stats(u.unit_type) else {
        return;
    };
    match stats.wave_ai {
        WaveAI::Builder
            if !crate::network::units::controller::builder_uses_wave_ai(world, u.team) =>
        {
            crate::network::simulation::units::builder::descending(world, out, u, dt);
        }
        WaveAI::Flying | WaveAI::FlyingFollow | WaveAI::Defender | WaveAI::Builder => {
            update(world, out, &mut Lanes::new(world), u, dt, true, None);
        }
        WaveAI::Cargo => {
            steering::visuals(world, u, None, dt);
            crate::network::units::cargo::descending(world, out, u, dt);
        }
        WaveAI::No => {}
        _ => steering::visuals(world, u, None, dt),
    }
}

/// A saved CommandAI may still delegate to BuilderAI on the wave team.
/// Its fallback depends on flight capability, even for an Oct whose
/// normal wave provider is DefenderAI. Keep the outer command intact.
pub(crate) fn command_worker(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    lanes: Option<&mut Lanes>,
    unit: &mut EnemyUnit,
    dt: f32,
    descending: bool,
) {
    let ai = if crate::game::content::unit_movement(unit.unit_type).flying {
        WaveAI::Flying
    } else {
        WaveAI::Ground
    };
    let mut local;
    let lanes = match lanes {
        Some(lanes) => lanes,
        None => {
            local = Lanes::new(world);
            &mut local
        }
    };
    update(world, out, lanes, unit, dt, descending, Some(ai));
}

fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    lanes: &mut Lanes,
    u: &mut EnemyUnit,
    dt: f32,
    descending: bool,
    fallback: Option<WaveAI>,
) -> bool {
    let Some(stats) = unit_stats(u.unit_type) else {
        return false;
    };
    let ai = match fallback.unwrap_or(stats.wave_ai) {
        WaveAI::Cargo | WaveAI::Assembler | WaveAI::Missile | WaveAI::No => return false,
        WaveAI::FlyingFollow if lanes.pvp || lanes.wave_team != u.team => WaveAI::Flying,
        WaveAI::Builder => WaveAI::Flying,
        other => other,
    };
    let states = &world.game_state.extras.weapons;
    let (mut tracking, mut guidance, mut away) = states
        .get(&u.id)
        .filter(|w| w.kind == u.unit_type)
        .map(|w| (w.tracking, w.guidance, w.turning_away))
        .unwrap_or_default();
    let now = *world.game_state.simulation_time.read();
    if !guidance.initialized {
        guidance.initialized = true;
        tracking = Tracking {
            // A BuilderAI creates its fallback on the first update. Its
            // search interval starts there, even late in a running match.
            scan_time: if fallback.is_some() || stats.wave_ai == WaveAI::Builder {
                let mut effects = world.game_state.extras.destruction.lock();
                let phase = effects.rand.next_float() * 40.;
                effects.rand.next_float();
                now - phase
            } else {
                now + 1.
            },
            ..Default::default()
        };
        away = false;
    }
    if matches!(ai, WaveAI::Ground | WaveAI::Hug | WaveAI::Suicide) {
        lanes.prepare(world, u);
    }
    if !descending {
        let drag = terrain_drag(world, u);
        integrate_world_velocity(world, out, u, dt, drag);
        crate::network::units::terrain::resolve_footfalls(world, out, u.id, u.team, stats);
        if !crate::network::units::terrain::ensure_passable(world, out, u) {
            return false;
        }
    }
    if ai == WaveAI::FlyingFollow
        && flight::should_face(world, u, &guidance, tracking.main, stats, dt)
    {
        crate::network::units::update_flight_wobble(u, now, dt);
    } else if ai != WaveAI::Suicide {
        steering::visuals(world, u, None, dt);
    }
    let mut view = u.clone();
    (view.velocity_x, view.velocity_y) = velocity(world, u.id, dt);
    let search = Search {
        world,
        unit: &view,
        dt,
        attack: None,
        building: false,
        flying_ai: matches!(ai, WaveAI::Flying | WaveAI::FlyingFollow),
    };
    let (scan, main) = if stats.mounts > 0 && !matches!(ai, WaveAI::Suicide | WaveAI::Defender) {
        acquire(&search, stats, &mut tracking, now)
    } else {
        (false, None)
    };
    let mut override_core = None;
    let mut suicide = None;
    let mut unload = main;
    match ai {
        WaveAI::Flying => flight::fly(world, lanes, u, stats, main, &mut away, dt),
        WaveAI::FlyingFollow => flight::follow(world, u, stats, main, &mut guidance, now, dt),
        WaveAI::Defender => {
            unload = flight::defend(world, lanes, u, &mut tracking, &mut guidance, now, dt);
        }
        WaveAI::Suicide => {
            suicide = Some(ground::suicide(
                &search,
                lanes,
                u,
                stats,
                &mut tracking,
                now,
            ));
        }
        WaveAI::Ground | WaveAI::Hug => {
            override_core = ground::advance(&search, lanes, u, stats, main, &mut guidance);
            if let Some(t) = override_core {
                tracking.main = Some(t.lock);
            }
        }
        _ => unreachable!(),
    }
    if !descending {
        waypoint::commit(world, u);
    }
    if matches!(ai, WaveAI::Flying | WaveAI::Defender | WaveAI::FlyingFollow) {
        // Unload at the new location but with the heading from before
        // updateMovement turns the carrier towards its target.
        flight::drop_passenger(world, out, &view, stats, unload);
    }
    if !matches!(ai, WaveAI::Suicide | WaveAI::Defender) {
        search.fire(out, u, scan, main, false, &mut tracking);
    }
    if !descending && !world.enemies.contains_key(&u.id) {
        return false;
    }
    let mut w = states
        .entry(u.id)
        .or_insert_with(|| Armament::new(u.unit_type));
    if w.kind != u.unit_type {
        *w = Armament::new(u.unit_type);
    }
    w.tracking = tracking;
    w.guidance = guidance;
    w.turning_away = away;
    if let Some(trigger) = suicide {
        // SuicideAI toggles the weapon controls before the disarm check
        // decides whether the weapon actually fires.
        for (mount, weapon) in w.mounts.iter_mut().zip(weapon_mounts(u.unit_type)) {
            if weapon.controllable {
                mount.command.rotate = trigger.rotate;
                mount.command.shoot = trigger.shoot;
            }
        }
        return trigger.shoot && crate::network::combat::unit_combat::unit_can_shoot(u);
    }
    if let Some(core) = override_core {
        for (mount, weapon) in w.mounts.iter_mut().zip(weapon_mounts(u.unit_type)) {
            if weapon.controllable && bullet_collision(weapon.bullet).ground {
                mount.lock = Some(core.lock);
            }
        }
    }
    false
}

/// Exercise a complete first controller tick with the team's real choices,
/// including core range checks, fallback flags, and retained mount state.
#[cfg(test)]
pub(crate) fn first_target(world: &DynamicWorld, mut u: EnemyUnit) -> Option<ProjectileHit> {
    *world.game_state.simulation_time.write() = 1001.;
    u.elevation = if crate::game::content::unit_movement(u.unit_type).flying {
        1.
    } else {
        0.
    };
    let id = u.id;
    world.enemies.insert(id, u.clone());
    world.register_unit_group(id);
    let mut lanes = Lanes::new(world);
    drive(world, &crate::network::outbound::NOOP, &mut lanes, u, 1.);
    world
        .game_state
        .extras
        .weapons
        .get(&id)?
        .tracking
        .main
        .map(|l| l.hit)
}
