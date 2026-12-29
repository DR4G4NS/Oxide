//! Flying units can navigate to a remote production building and still
//! use the nearest in-range enemy for individual multi-target weapons.
#[cfg(test)]
mod choices;
use super::*;
use crate::network::{
    economy::{payload::drop_last, strategic},
    units::nearby::{order, Entry},
    world::CarriedPayload,
};

pub(super) fn available(world: &DynamicWorld, b: Structure) -> bool {
    if !block_stats(b.block).targetable {
        return false;
    }
    let tile = world.tiles.get(&b.pos).map(|t| t.clone());
    tile.is_none_or(|t| strategic::active(world, &t))
}

fn flagged(search: &Search<'_>, at: Point, flag: u8, active: bool) -> Option<Sight> {
    let world = search.world;
    let team = search.unit.team;
    if team == 0 || flag >= 32 {
        return None;
    }
    let capture = world.wave_rules.read().core_capture;
    let mut candidates = Vec::new();
    let mut collect = |b: Structure| {
        if (b.team != 0 || capture)
            && b.team != team
            && b.health > 0.
            && block_stats(b.block).flags & (1 << flag) != 0
        {
            candidates.push(b);
        }
    };
    if flag == 0 {
        targeting::visit_cores(world, &mut collect);
    } else {
        targeting::visit_structures(world, &mut collect);
    }
    // Visit callbacks may be holding a tile guard. Query inventories only
    // after completing the index scan.
    let b = candidates
        .into_iter()
        .filter(|&b| !active || available(world, b))
        .min_by(|a, b| {
            distance2(at, a.target().point)
                .total_cmp(&distance2(at, b.target().point))
                // BlockIndexer visits teams by ID. Within one flag, a
                // tie goes to the first registered building. Loaded
                // buildings have generation zero and enter in map order.
                .then(a.team.cmp(&b.team))
                .then_with(|| {
                    if flag == 0 {
                        // visit_cores already walks each ordered core list.
                        return std::cmp::Ordering::Equal;
                    }
                    let order = |s: &Structure| {
                        (
                            targeting::lock_on(world, s.id()).generation,
                            s.pos as i16,
                            s.pos >> 16,
                        )
                    };
                    order(a).cmp(&order(b))
                })
        })?;
    Some(Sight {
        lock: targeting::lock_on(world, b.id()),
        target: b.target(),
    })
}

pub(in super::super) fn flying_target(
    search: &Search<'_>,
    at: Point,
    range: f32,
    air: bool,
    ground: bool,
) -> Option<Sight> {
    let u = search.unit;
    let world = search.world;
    let core = flagged(search, at, 0, false);
    if core.is_some_and(|c| distance2(at, c.target.point) < range * range) {
        return core;
    }
    let (random, waves) = {
        let rules = world.wave_rules.read();
        (rules.random_wave_ai, rules.waves_enabled)
    };
    if random {
        // Seed per type and wave, even for each independent mount search.
        let base = if waves {
            world
                .game_state
                .wave
                .load(std::sync::atomic::Ordering::Relaxed) as i32
        } else {
            u.id
        };
        let mut rand = crate::engine::arc_rand::ArcRand::new(i64::from(
            base.wrapping_add(i32::from(u.unit_type)),
        ));
        const FLAGS: [u8; 9] = [0, 1, 2, 11, 4, 5, 6, 7, 9];
        for _ in 0..5 {
            let flag = FLAGS[rand.below(FLAGS.len() as u32) as usize];
            if let Some(t) = flagged(search, at, flag, true) {
                return Some(t);
            }
        }
        return search.choose(at, range, air, ground).or(core);
    }
    for byte in unit_stats(u.unit_type)?.target_flags.to_le_bytes() {
        let target = match byte {
            0 => break,
            255 => search.choose(at, range, air, ground),
            b if ground => flagged(search, at, b - 1, true),
            _ => None,
        };
        if target.is_some() {
            return target;
        }
    }
    core
}

pub(super) fn drop_passenger(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &EnemyUnit,
    s: &UnitStats,
    main: Option<Sight>,
) {
    if matches!(u.payloads.last(), Some(CarriedPayload::Unit(_)))
        && main.is_some_and(|t| {
            matches!(
                t.lock.hit,
                ProjectileHit::Core(..) | ProjectileHit::Building(_)
            ) && distance2((u.x, u.y), t.target.point) < (s.range + 1.).max(75.).powi(2)
        })
    {
        if let Some(attempt) = drop_last(world, u) {
            for frame in attempt.frames {
                out.broadcast(frame);
            }
        }
    }
}

/// The default AI backs away only while the aircraft still counts as
/// flying. During the last part of a descent it coasts inside the radius.
fn move_to(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    goal: Point,
    radius: f32,
    smooth: f32,
    dt: f32,
) {
    let keep = crate::network::units::unit_is_flying(u.elevation);
    steering::approach(world, u, goal, radius, smooth, keep, dt);
}

pub(super) fn fly(
    world: &DynamicWorld,
    lanes: &Lanes,
    u: &mut EnemyUnit,
    s: &UnitStats,
    main: Option<Sight>,
    away: &mut bool,
    dt: f32,
) {
    if let Some(t) = main {
        if s.circle_target {
            attack_circle(world, u, t.target, away, dt);
        } else {
            let (x, y) = t.target.point;
            move_to(world, u, (x, y), s.range * 0.8, 100., dt);
            steering::look(u, arc_angle(x - u.x, y - u.y), dt);
        }
    } else if lanes.waves && u.team == lanes.default_team {
        if let Some(p) = lanes.spawn(u) {
            move_to(world, u, p, lanes.exclusion + 130., 100., dt);
        }
    }
}

fn choose_ally(world: &DynamicWorld, u: &EnemyUnit, defender: bool) -> Option<i32> {
    let s = unit_stats(u.unit_type)?;
    let range = 400f32.max(if defender { s.max_range } else { s.range });
    let mut candidates = Vec::new();
    let mut consider = |t: &EnemyUnit| {
        if t.team != u.team || t.health <= 0. {
            return;
        }
        let Some(b) = unit_stats(t.unit_type) else {
            return;
        };
        let allowed = t.unit_type != u.unit_type
            && if defender {
                b.player_controllable
                    && (b.targetable || b.vulnerable_with_payloads && !t.payloads.is_empty())
            } else {
                b.wave_ai != WaveAI::FlyingFollow
                    || !matches!(t.authority, crate::network::world::UnitAuthority::DefaultAi)
            };
        candidates.push(Entry {
            x: t.x,
            y: t.y,
            size: t.hit_size(),
            value: (t.id, allowed, b.health),
        });
    };
    for id in world.active_unit_ids() {
        if let Some(t) = world.enemies.get(&id) {
            consider(&t);
        }
    }
    let ids: Vec<_> = world
        .players
        .iter()
        .filter(|p| !p.dead && p.team == u.team)
        .map(|p| p.unit_id)
        .collect();
    for id in ids {
        if let Some(t) = crate::network::combat::avatar::body(world, id) {
            consider(&t);
        }
    }
    let mut result = None;
    let mut best = f32::INFINITY;
    for t in order(world, candidates) {
        let (id, allowed, health) = t.value;
        let d = distance2((t.x, t.y), (u.x, u.y));
        let cost = -health + d / 6400.;
        if allowed && d < (range + t.size * 0.5).powi(2) && cost < best {
            result = Some(id);
            best = cost;
        }
    }
    result
}

fn escort(world: &DynamicWorld, u: &mut EnemyUnit, goal: Target, dt: f32) {
    let distance = goal.radius * 1.1 + u.hit_size() * 0.5 + 15.;
    move_to(world, u, goal.point, distance, 50., dt);
}

pub(super) fn should_face(
    world: &DynamicWorld,
    u: &EnemyUnit,
    g: &WaveGuidance,
    lock: Option<Lock>,
    s: &UnitStats,
    dt: f32,
) -> bool {
    lock.and_then(|l| Sight::get(world, u.team, l, dt))
        .is_some_and(|t| {
            g.leader.is_none() || distance2((u.x, u.y), t.target.point) < s.max_range * s.max_range
        })
}

// The controller retains a reference between periodic searches. Losing
// the referenced unit does not immediately switch to the enemy core.
fn ally_pose(world: &DynamicWorld, g: &mut WaveGuidance, id: i32) -> Option<Target> {
    if let Some(t) = Target::lookup(world, id) {
        g.last_ally = Some((id, t.point, t.radius));
        return Some(t);
    }
    let (_, last, radius) = g.last_ally.filter(|(seen, ..)| *seen == id)?;
    let effects = world.game_state.extras.destruction.lock();
    let point = effects
        .visible_falls()
        .find(|w| w.unit.id == id)
        .map(|w| (w.unit.x, w.unit.y))
        .or_else(|| {
            effects
                .landed
                .iter()
                .find(|w| w.id == id)
                .map(|w| w.position)
        })
        .or_else(|| {
            effects
                .final_positions
                .iter()
                .find_map(|map| map.get(&id).copied())
        })
        .unwrap_or(last);
    g.last_ally = Some((id, point, radius));
    Some(Target {
        radius,
        ..Target::position(point.0, point.1)
    })
}

pub(super) fn follow(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    s: &UnitStats,
    main: Option<Sight>,
    g: &mut WaveGuidance,
    now: f32,
    dt: f32,
) {
    let leader = g.leader.and_then(|id| ally_pose(world, g, id));
    if let Some(t) = leader {
        escort(world, u, t, dt);
    } else if let Some(t) = main {
        move_to(world, u, t.target.point, 80., 100., dt);
    }
    let facing = main
        .filter(|t| {
            leader.is_none() || distance2((u.x, u.y), t.target.point) < s.max_range * s.max_range
        })
        .map(|t| t.target)
        .or(leader);
    if let Some(t) = facing {
        steering::look(u, arc_angle(t.point.0 - u.x, t.point.1 - u.y), dt);
    }
    if support::due(&mut g.follow_scan, now, 30.) {
        g.leader = choose_ally(world, u, false);
        g.last_ally = g
            .leader
            .and_then(|id| Target::lookup(world, id).map(|t| (id, t.point, t.radius)));
    }
}

pub(super) fn defend(
    world: &DynamicWorld,
    lanes: &Lanes,
    u: &mut EnemyUnit,
    tracking: &mut Tracking,
    guidance: &mut WaveGuidance,
    now: f32,
    dt: f32,
) -> Option<Sight> {
    if due(&mut tracking.scan_time, now, tracking.main.is_some()) {
        tracking.main = choose_ally(world, u, true)
            .map(|id| Lock {
                hit: ProjectileHit::Unit(id),
                generation: 0,
            })
            .or_else(|| {
                lanes
                    .core(u, true)
                    .or_else(|| {
                        if lanes.waves && u.team == lanes.wave_team {
                            lanes.core(u, false)
                        } else {
                            None
                        }
                    })
                    .map(|t| t.lock)
            });
    }
    let lock = tracking.main?;
    let t = match lock.hit {
        ProjectileHit::Unit(id) | ProjectileHit::Player(id) => ally_pose(world, guidance, id)?,
        hit => targeting::structure(world, hit)?.target(),
    };
    escort(world, u, t, dt);
    steering::look(u, arc_angle(t.point.0 - u.x, t.point.1 - u.y), dt);
    Some(Sight { lock, target: t })
}
