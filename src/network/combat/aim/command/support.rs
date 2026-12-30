//! Command controllers for units that work on allied buildings.
use super::*;
use crate::state::weapons::Support;

/// Damaged tiles are ordered by center distance, independent of footprint
/// and attack priority. Ignore construction only after selecting a tile.
fn repair_site(world: &DynamicWorld, u: &EnemyUnit) -> Option<Point> {
    let mut nearest: Option<(f32, i32, i16, Point)> = None;
    targeting::visit_structures(world, |s| {
        if s.team != u.team || s.block <= 0 || s.health <= 0. || s.health >= s.max_health - 0.0001 {
            return;
        }
        let at = s.target().point;
        let d = (at.0 - u.x).powi(2) + (at.1 - u.y).powi(2);
        if nearest.is_none_or(|(best, key, ..)| (d, s.pos) < (best, key)) {
            nearest = Some((d, s.pos, s.block, at));
        }
    });
    let (_, _, block, at) = nearest?;
    (!crate::network::buildings::construction::is_construct_block(block)).then_some(at)
}

pub(crate) fn due(last: &mut f32, now: f32, interval: f32) -> bool {
    if now < *last || now - *last >= interval {
        *last = now;
        true
    } else {
        false
    }
}

fn core_flee_distance(u: &EnemyUnit) -> f32 {
    if matches!(u.unit_type, 58..=60) {
        500.
    } else {
        400.
    }
}

/// Units.nearEnemy queries axis-aligned unit hitboxes and the range squares
/// of attacking buildings. Passive structures do not block a new plan.
pub(crate) fn threatened_site(world: &DynamicWorld, u: &EnemyUnit, at: Point) -> bool {
    let half = core_flee_distance(u) / 2.;
    let overlaps =
        |x: f32, y: f32, r: f32| (at.0 - x).abs() < half + r && (at.1 - y).abs() < half + r;
    if world.enemies.iter().any(|v| {
        v.team != 0 && v.team != u.team && v.health > 0. && overlaps(v.x, v.y, v.hit_size() / 2.)
    }) {
        return true;
    }
    if world.players.iter().any(|p| {
        p.team != 0 && p.team != u.team && !p.dead && {
            let kind = crate::network::combat::avatar::core_ship_type(world, &p);
            overlaps(p.x, p.y, crate::network::combat::unit_hit_size(kind) / 2.)
        }
    }) {
        return true;
    }
    let mut blocked = false;
    targeting::visit_structures(world, |s| {
        if !blocked && s.team != 0 && s.team != u.team && s.health > 0. {
            let range = crate::game::content::block_stats(s.block).attack_range;
            if range > 0. {
                let (x, y) = s.target().point;
                blocked = overlaps(x, y, range);
            }
        }
    });
    blocked
}

pub(crate) fn retreat(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    state: &mut Support,
    now: f32,
    dt: f32,
    building: bool,
) -> bool {
    let core = building
        && crate::game::unit_types::unit_stats(u.unit_type)
            .is_some_and(|s| s.wave_ai == crate::game::unit_types::WaveAI::Builder)
        && !crate::network::units::unit_uses_command_ai(Some(world), u);
    let (flee, delay, radius) = if core {
        (core_flee_distance(u), 0., 110.)
    } else if building {
        (370., 120., 110.)
    } else {
        (310., 180., 160.)
    };
    if due(&mut state.danger_time, now, 40.) {
        state.threatened = Search {
            world,
            unit: u,
            attack: None,
            flying_ai: false,
            building: false,
            dt,
        }
        .choose((u.x, u.y), flee, true, true)
        .is_some();
    }
    state.retreat += dt;
    if state.threatened && state.retreat >= delay {
        if core {
            u.build_plans.clear();
        }
        if let Some((_, x, y)) = crate::network::units::mining::nearest_mining_core(world, u) {
            if !within(u.x, u.y, x, y, radius) {
                steering::approach(world, u, (x, y), radius, 100., u.elevation >= 0.09, dt);
                return true;
            }
        }
    }
    false
}

/// A CommandAI delegates repair, rebuilding and assistance to another
/// controller. Only a change of command constructs that controller and
/// initializes its two intervals. The mounts stay on the unit.
pub(crate) fn work_command(world: &DynamicWorld, u: &EnemyUnit, command: u8) {
    let weapons = &world.game_state.extras.weapons;
    if !(1..=3).contains(&command) {
        if unit_stats(u.unit_type).is_none_or(|s| s.commands & 0b1110 == 0) {
            return;
        }
        if let Some(mut state) = weapons.get_mut(&u.id) {
            state.work_command = None;
        }
        return;
    }
    if weapons
        .get(&u.id)
        .is_some_and(|w| w.work_command == Some(command))
    {
        return;
    }
    let now = *world.game_state.simulation_time.read();
    let (phase, secondary) = crate::network::units::controller_intervals(world);
    if matches!(command, 2 | 3) {
        crate::network::simulation::units::builder::delegate(world, u, command, now - secondary);
    }
    let mut w = weapons
        .entry(u.id)
        .or_insert_with(|| crate::state::weapons::Armament::new(u.unit_type));
    w.work_command = Some(command);
    // A fresh BuilderAI does not inherit the old delegate's flight target.
    if matches!(command, 2 | 3) {
        w.guidance = Default::default();
    }
    w.tracking = Tracking {
        scan_time: now - phase,
        ..Default::default()
    };
    w.support = Support {
        scan_time: now - phase,
        ..Default::default()
    };
}

/// A repair order uses a single acquisition timer. The damaged-tile
/// search resets it before the ordinary combat scan could become due.
/// The target point survives healing and removal up to the next scan.
pub(crate) fn repair(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    snapshot: &EnemyUnit,
    order: &UnitOrder,
    dt: f32,
) -> bool {
    let mut u = snapshot.clone();
    waypoint::begin(world, out, &mut u, dt);
    let active = repair_work(world, out, &mut u, order, dt, false);
    active
        || (u.x, u.y, u.velocity_x, u.velocity_y)
            != (
                snapshot.x,
                snapshot.y,
                snapshot.velocity_x,
                snapshot.velocity_y,
            )
}

pub(super) fn repair_work(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    order: &UnitOrder,
    dt: f32,
    descending: bool,
) -> bool {
    let Some(stats) = unit_stats(u.unit_type) else {
        return false;
    };
    let weapons = &world.game_state.extras.weapons;
    let mut state = weapons
        .get(&u.id)
        .filter(|w| w.kind == u.unit_type)
        .map(|w| w.support)
        .unwrap_or_default();
    let now = *world.game_state.simulation_time.read();
    if due(&mut state.scan_time, now, 15.) {
        state.goal = repair_site(world, u);
    }
    let hold = order.stances & (1 << 6) != 0;
    let mut aim = None;
    if let Some((x, y)) = state.goal {
        state.retreat = 0.;
        if within(u.x, u.y, x, y, stats.range) {
            let point = super::super::pointer(u, (x, y));
            world.weapon_aims.insert((false, u.id), point);
            aim = Some(point);
        }
        if !hold {
            let radius = stats.range * 0.65;
            if stats.circle_target {
                attack_circle(world, u, Target::position(x, y), &mut false, dt);
            } else if !within(u.x, u.y, x, y, radius) {
                steering::approach(world, u, (x, y), radius, 100., true, dt);
            }
        }
        if !stats.circle_target {
            let rotation = arc_angle(x - u.x, y - u.y);
            steering::look(u, rotation, dt);
        }
    } else {
        state.idle += dt;
        if hold {
            state.retreat = 0.;
        } else {
            retreat(world, u, &mut state, now, dt, false);
        }
    }
    if !descending {
        waypoint::commit(world, u);
    }
    // With no damaged building, RepairAI still lets existing weapon
    // targets update the aim before it releases the firing trigger.
    let mut prior_aim = None;
    let fired = mounts::update_with(world, out, u, dt, mounts::Shooter::Local, |w, m| {
        let inherited =
            if state.goal.is_none() && w.ai_controllable && !w.no_attack && !stats.single_target {
                let axis = mounts::axis(u, w);
                let sight = m
                    .lock
                    .and_then(|lock| Sight::get(world, u.team, lock, dt))
                    .filter(|s| s.target.within(axis, w.range));
                m.lock = sight.map(|s| s.lock);
                let other = retained(world, u.team, m, axis, w.range, dt, true);
                sight.map(|s| s.target).or(other).map(|t| {
                    super::super::predict_step(
                        world.game_state.simulation_version,
                        u,
                        t,
                        w.bullet,
                        (velocity(world, u.id, dt), 1.),
                    )
                })
            } else {
                None
            };
        let point = if let Some(p) = aim {
            p
        } else if let Some(p) = inherited {
            prior_aim = Some(p);
            p
        } else if state.goal.is_none()
            && state.idle >= 300.
            && angle_distance(m.rotation, w.base_rotation) > 0.01
        {
            let axis = mounts::axis(u, w);
            let offset = crate::game::offset_degrees(u.rotation + w.base_rotation, 5.);
            (axis.0 + offset.0, axis.1 + offset.1)
        } else {
            m.command.aim
        };
        Command {
            aim: point,
            shoot: aim.is_some(),
            rotate: aim.is_some(),
        }
    });
    if let Some(p) = prior_aim {
        world.weapon_aims.insert((false, u.id), p);
    }
    if let Some(mut w) = weapons.get_mut(&u.id) {
        w.support = state;
    }
    fired || state.goal.is_some()
}

/// Builders can track a hostile unit while working. Firing resumes when
/// their current plan leaves the queue. The tracking timer is independent
/// of both rebuild selection and retreat.
pub(crate) struct Defense {
    view: EnemyUnit,
    main: Option<Sight>,
    tracking: Tracking,
    can_fire: bool,
    scan: bool,
    dt: f32,
}

impl Defense {
    pub(crate) fn prepare(
        world: &DynamicWorld,
        u: &EnemyUnit,
        now: f32,
        dt: f32,
        automatic: bool,
    ) -> Self {
        let mut view = u.clone();
        // Repair-only builders still acquire a main target. Only aiming
        // and firing depend on BuilderAI.shouldShoot. PrebuildAI and
        // MinerAI inherit the default predicate even with a queued plan.
        let stats = unit_stats(u.unit_type).filter(|s| s.mounts != 0);
        let can_fire =
            automatic || (view.build_plans.is_empty() && stats.is_some_and(|s| s.can_attack));
        (view.velocity_x, view.velocity_y) = velocity(world, u.id, dt);
        let search = Search {
            world,
            unit: &view,
            dt,
            attack: None,
            flying_ai: false,
            building: !can_fire,
        };
        let mut tracking = world
            .game_state
            .extras
            .weapons
            .get(&u.id)
            .filter(|w| w.kind == u.unit_type)
            .map(|w| w.tracking)
            .unwrap_or(Tracking {
                scan_time: now,
                ..Default::default()
            });
        let interval = if tracking.main.is_some() { 90. } else { 40. };
        let scan = due(&mut tracking.scan_time, now, interval);
        let main = if scan {
            stats
                .and_then(|s| search.choose((u.x, u.y), s.max_range, s.target_air, s.target_ground))
        } else {
            search.recall_main(&mut tracking, now)
        };
        tracking.main = main.map(|v| v.lock);
        tracking.idle = if main.is_some() {
            0.
        } else {
            tracking.idle + dt
        };
        Self {
            view,
            main,
            tracking,
            can_fire,
            scan,
            dt,
        }
    }

    pub(crate) fn face(&self, u: &mut EnemyUnit) -> bool {
        if let Some(t) = self.main.filter(|_| self.can_fire) {
            let (x, y) = t.target.point;
            let heading = arc_angle(x - u.x, y - u.y);
            steering::look(u, heading, self.dt);
            true
        } else {
            false
        }
    }

    pub(crate) fn fire(
        mut self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        u: &EnemyUnit,
        hold: bool,
    ) -> bool {
        let search = Search {
            world,
            unit: &self.view,
            attack: None,
            flying_ai: false,
            building: !self.can_fire,
            dt: self.dt,
        };
        let changed = search.fire(out, u, self.scan, self.main, hold, &mut self.tracking);
        if let Some(mut w) = world.game_state.extras.weapons.get_mut(&u.id) {
            w.tracking = self.tracking;
        }
        changed
    }
}
