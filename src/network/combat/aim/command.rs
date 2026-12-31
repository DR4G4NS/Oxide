//! A command can pursue one body while the individual weapons are
//! tracking different targets. The last completed displacement drives
//! lead calculations. Chassis movement only changes the following step.
mod preference;
use preference::Preference;
pub(crate) mod support;
pub(crate) mod wave;
use super::{mounts, predict, Point, Target};
use crate::{
    game::{
        angle_distance, arc_angle, arc_cos, arc_sin, bullet_catalog::bullet_collision,
        content::building_check_solid, mounts::weapon_mounts, unit_types::unit_stats, within,
    },
    network::{
        combat::{targeting, terrain_speed},
        outbound::FrameEmit,
        units::{
            collision, formation, steering, terrain, unit_is_grounded,
            unit_orders::{advance_unit_order, waypoint},
        },
        world::{DynamicWorld, EnemyUnit, ProjectileHit, UnitOrder},
    },
    state::weapons::{Command, Lock, Tracking},
};

#[derive(Clone, Copy)]
struct Sight {
    lock: Lock,
    target: Target,
}

fn velocity(world: &DynamicWorld, id: i32, dt: f32) -> Point {
    if dt <= 0. {
        return (0., 0.);
    }
    let v = collision::displacement(world, id);
    (v.0 / dt, v.1 / dt)
}

/// Coordinates and pooled bullets are Teamc targets without an attack
/// order. A fresh AI may reuse a mount's reference before its first scan.
fn retained(
    world: &DynamicWorld,
    team: u8,
    m: &mut crate::state::weapons::Mount,
    axis: Point,
    range: f32,
    dt: f32,
    keep: bool,
) -> Option<Target> {
    if m.logic_point.is_none() && m.logic_bullet.is_none() {
        return None;
    }
    if keep {
        if let Some((x, y)) = m.logic_point {
            let t = Target::position(x, y);
            if t.within(axis, range) {
                return Some(t);
            }
        }
        if let Some((sample, _)) = m
            .logic_bullet
            .and_then(|id| crate::state::destruction::BulletSample::read(world, id))
        {
            let mut t = Target::from_bullet(sample);
            if team != sample.team && t.within(axis, range) {
                if dt > 0. {
                    t.velocity = (t.velocity.0 / dt, t.velocity.1 / dt);
                }
                return Some(t);
            }
        }
    }
    m.logic_point = None;
    m.logic_bullet = None;
    None
}

impl Sight {
    fn get(world: &DynamicWorld, team: u8, lock: Lock, dt: f32) -> Option<Self> {
        let mut target = targeting::attack_lock(world, team, lock)?;
        if let ProjectileHit::Unit(id) | ProjectileHit::Player(id) = lock.hit {
            target.velocity = velocity(world, id, dt);
        }
        Some(Self { lock, target })
    }

    fn new(world: &DynamicWorld, team: u8, hit: ProjectileHit, dt: f32) -> Option<Self> {
        Self::get(world, team, targeting::lock_on(world, hit), dt)
    }

    fn ordered(world: &DynamicWorld, u: &EnemyUnit, order: &UnitOrder, dt: f32) -> Option<Self> {
        Self::new(world, u.team, Self::ordered_hit(world, order)?, dt)
    }

    fn ordered_hit(world: &DynamicWorld, order: &UnitOrder) -> Option<ProjectileHit> {
        let id = order.target_id;
        Some(match order.target_kind {
            2 if !world.enemies.contains_key(&id) && world.players.contains_key(&id) => {
                ProjectileHit::Player(id)
            }
            2 => ProjectileHit::Unit(id),
            1 if id != -1 => ProjectileHit::Building(id),
            _ => return None,
        })
    }

    fn destination(self, world: &DynamicWorld, u: &EnemyUnit, ram: bool) -> Point {
        if let ProjectileHit::Building(pos) | ProjectileHit::Core(_, pos) = self.lock.hit {
            if !ram
                && unit_is_grounded(u.elevation)
                && unit_stats(u.unit_type).is_some_and(|s| s.control_path_type != 2)
            {
                if let Some(b) = targeting::structure(world, self.lock.hit) {
                    let solid = world
                        .tiles
                        .get(&pos)
                        .map_or_else(|| building_check_solid(b.block, false), |t| t.check_solid());
                    if solid {
                        if let Some(edge) = waypoint::edge(world, u, pos, b.block) {
                            return edge;
                        }
                    }
                }
            }
        }
        self.target.point
    }
}

struct Search<'a> {
    world: &'a DynamicWorld,
    unit: &'a EnemyUnit,
    attack: Option<Preference>,
    building: bool,
    flying_ai: bool,
    dt: f32,
}

impl Search<'_> {
    fn choose(&self, at: Point, range: f32, air: bool, ground: bool) -> Option<Sight> {
        if let Some(preference) = self.attack.filter(|t| t.near(at, range)) {
            return preference.choose(air, ground);
        }
        let u = self.unit;
        let hit = self.choose_unit(at, range, air, ground);
        let hit = hit.or_else(|| {
            if !ground {
                return None;
            }
            let under = unit_stats(u.unit_type)?.target_under_blocks;
            targeting::find_building(self.world, u.team, at, range, false, under).map(|b| b.id())
        })?;
        Sight::new(self.world, u.team, hit, self.dt)
    }

    fn choose_unit(&self, at: Point, range: f32, air: bool, ground: bool) -> Option<ProjectileHit> {
        targeting::closest_unit(self.world, self.unit.team, at, range, air, ground)
    }

    fn recall(&self, lock: Option<Lock>) -> Option<Sight> {
        Sight::get(self.world, self.unit.team, lock?, self.dt)
    }

    fn recall_main(&self, tracking: &mut Tracking, now: f32) -> Option<Sight> {
        let sight = self.recall(tracking.main);
        if sight.is_none()
            && tracking
                .main
                .is_some_and(|lock| !targeting::lock_present(self.world, lock))
        {
            // Only an invalid body resets the search interval. A carrier
            // can unload and regain targetability before the next scan.
            tracking.scan_time = now + 1.;
        }
        sight
    }

    fn scan(&self, tracking: &mut Tracking, order: &UnitOrder) -> (bool, Option<Sight>) {
        let u = self.unit;
        let Some(s) = unit_stats(u.unit_type).filter(|s| s.mounts != 0) else {
            return (false, None);
        };
        let now = *self.world.game_state.simulation_time.read();
        let interval = if self.attack.is_some() { 10. } else { 20. };
        let scan = now < tracking.scan_time || now - tracking.scan_time >= interval;
        let origin = (u.x, u.y);
        let main = if scan {
            tracking.scan_time = now;
            let nearby = self.attack.filter(|t| t.near(origin, s.max_range));
            if let Some(Preference::Removed(Some(t))) = nearby {
                // Only an air/ground match would be selected and then
                // fail the validity check, forcing a search next turn.
                if t.matches(s.target_air, s.target_ground) {
                    tracking.scan_time = now + 1.;
                }
            }
            if s.auto_find_target
                || order.stances & (1 << 3) != 0
                || order.target_x.is_none()
                || nearby.is_some()
            {
                self.choose(origin, s.max_range, s.target_air, s.target_ground)
            } else {
                None
            }
        } else {
            self.recall_main(tracking, now)
        };
        tracking.main = main.map(|t| t.lock);
        tracking.idle = if main.is_some() {
            0.
        } else {
            tracking.idle + self.dt
        };
        (scan, main)
    }

    fn fire(
        &self,
        out: &dyn FrameEmit,
        body: &EnemyUnit,
        scan: bool,
        main: Option<Sight>,
        hold: bool,
        tracking: &mut Tracking,
    ) -> bool {
        let idle = tracking.idle;
        let view = self.unit;
        let Some(s) = unit_stats(view.unit_type) else {
            return false;
        };
        let mut aim = None;
        let mut shooting = false;
        let changed = mounts::update_with(
            self.world,
            out,
            body,
            self.dt,
            mounts::Shooter::Local,
            |w, m| {
                if !w.ai_controllable || w.no_attack {
                    return Command {
                        aim: m.command.aim,
                        ..Default::default()
                    };
                }
                let axis = mounts::axis(view, w);
                let sight = if s.single_target {
                    main
                } else {
                    let mask = bullet_collision(w.bullet);
                    let chosen = if !scan {
                        self.recall(m.lock)
                    } else if self.flying_ai {
                        wave::flying_target(self, axis, w.range, mask.air, mask.ground)
                            .filter(|t| t.target.within(axis, w.range))
                            .or_else(|| self.choose(axis, w.range, mask.air, mask.ground))
                    } else {
                        self.choose(axis, w.range, mask.air, mask.ground)
                    };
                    chosen.filter(|t| t.target.within(axis, w.range))
                };
                m.lock = sight.map(|t| t.lock);
                m.idle = idle;
                let prior = retained(
                    self.world,
                    view.team,
                    m,
                    axis,
                    w.range,
                    self.dt,
                    !s.single_target && !scan,
                );
                if let Some(t) = sight.map(|s| s.target).or(prior) {
                    let point =
                        predict(self.world.game_state.simulation_version, view, t, w.bullet);
                    let rotate = (!self.building && t.within(axis, w.range))
                        || (s.auto_drop_bombs
                            && targeting::bomber_target(self.world, view, &mut tracking.bomber));
                    if rotate {
                        aim = Some(point);
                    }
                    shooting |= rotate && !hold;
                    Command {
                        aim: point,
                        rotate,
                        shoot: rotate && !hold,
                    }
                } else {
                    let rotate = idle >= 300. && angle_distance(m.rotation, w.base_rotation) > 0.01;
                    let aim = if rotate {
                        // Vec2.trns rotates in radians. Angles.trnsx's
                        // degree lookup can select a different sine bin.
                        mounts::translate(axis, view.rotation + w.base_rotation, 5., 0.)
                    } else {
                        m.command.aim
                    };
                    Command {
                        aim,
                        rotate,
                        shoot: false,
                    }
                }
            },
        );
        if let Some(aim) = aim {
            self.world.weapon_aims.insert((false, view.id), aim);
        }
        changed || shooting
    }
}

/// Make a pass over a target, then turn back once a same-layer unit
/// clears the turn radius. The turn is independent of weapon range.
pub(super) fn attack_circle(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    target: Target,
    away: &mut bool,
    dt: f32,
) {
    let Some(s) = unit_stats(u.unit_type) else {
        return;
    };
    let (dx, dy) = (target.point.0 - u.x, target.point.1 - u.y);
    let distance = (dx * dx + dy * dy).sqrt();
    let speed = terrain_speed(world, u);
    let mut vector = (dx, dy);
    let same = target.flying() && crate::network::units::unit_is_flying(u.elevation);
    if same && *away {
        let (x, y) = steering::scale(vector, speed);
        steering::apply(world, u, (-x, -y), dt);
        if distance >= s.circle_target_radius * 0.5 + target.radius * 2. * 0.7 {
            *away = false;
        }
        return;
    }
    if same && distance < target.radius * 2. * 0.7 + 30. {
        *away = true;
    }
    let direct = arc_angle(dx, dy);
    let heading = arc_angle(u.velocity_x, u.velocity_y);
    let angle = if angle_distance(direct, u.rotation) > 70. && distance < s.circle_target_radius {
        Some(heading)
    } else if s.omni_movement {
        Some(crate::game::turn(heading, direct, 6.))
    } else {
        None
    };
    if let Some(angle) = angle {
        let radians = angle.to_radians();
        vector = (arc_cos(radians) * distance, arc_sin(radians) * distance);
    }
    steering::apply(world, u, steering::scale(vector, speed), dt);
}

fn face(world: &DynamicWorld, view: &EnemyUnit, u: &mut EnemyUnit, main: Option<Sight>, dt: f32) {
    let Some(s) = unit_stats(u.unit_type).filter(|s| s.omni_movement || s.mech) else {
        return;
    };
    if let Some(t) = main.filter(|t| s.face_target && t.target.within((u.x, u.y), s.max_range)) {
        if let Some(w) = weapon_mounts(u.unit_type).first() {
            let aim = predict(
                world.game_state.simulation_version,
                view,
                t.target,
                w.bullet,
            );
            steering::look(u, arc_angle(aim.0 - u.x, aim.1 - u.y), dt);
            return;
        }
    }
    if u.velocity_x * u.velocity_x + u.velocity_y * u.velocity_y >= 0.01 {
        steering::look(u, arc_angle(u.velocity_x, u.velocity_y), dt);
    }
}

/// Only the target retained at the end of the previous update may take
/// over a move command. A patrolling unit remembers its interrupted leg.
fn pursue(world: &DynamicWorld, u: &EnemyUnit, order: &mut UnitOrder, lock: Option<Lock>, dt: f32) {
    use crate::network::{
        units::{acquire_command_control, MAX_COMMAND_QUEUE_SIZE},
        world::UnitOrderTarget,
    };
    let patrol = order.stances & (1 << 3) != 0;
    if order.stances & (1 << 2) == 0
        || order.target_kind != 0
        || (!patrol && order.target_x.is_some())
    {
        return;
    }
    let Some(t) = lock.and_then(|lock| Sight::get(world, u.team, lock, dt)) else {
        return;
    };
    let (kind, id) = match t.lock.hit {
        ProjectileHit::Player(id) | ProjectileHit::Unit(id) => (2, id),
        ProjectileHit::Building(p) | ProjectileHit::Core(_, p) => (1, p),
    };
    let Some(mut o) = world.unit_orders.get_mut(&u.id).filter(|o| {
        matches!(o.command, 0 | 5..=9)
            && o.target_kind == 0
            && o.target_x == order.target_x
            && o.target_y == order.target_y
    }) else {
        return;
    };
    if patrol && o.queue.len() < MAX_COMMAND_QUEUE_SIZE {
        if let Some((x, y)) = o.target_x.zip(o.target_y) {
            o.queue.push(UnitOrderTarget {
                kind: 0,
                id: -1,
                x,
                y,
            });
        }
    }
    o.target_kind = kind;
    o.target_id = id;
    o.target_x = Some(t.target.point.0);
    o.target_y = Some(t.target.point.1);
    *order = o.clone();
    drop(o);
    acquire_command_control(world, u.id);
}

pub(crate) fn drive(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut snapshot: EnemyUnit,
    order: UnitOrder,
    dt: f32,
    landings: &mut terrain::LandingPass,
) -> bool {
    steer(world, out, &mut snapshot, order, dt, Some(landings))
}

/// An enemy that happens to be nearby does not cancel the boost.
/// Only the explicit attack target or the current patrol lock can do so.
pub(crate) fn wants_boost(world: &DynamicWorld, u: &EnemyUnit, main: Option<Lock>) -> bool {
    let Some((command, stances, hit)) = world
        .unit_orders
        .get(&u.id)
        .map(|o| (o.command, o.stances, Sight::ordered_hit(world, &o)))
    else {
        return false;
    };
    if command != 5 && stances & (1 << 5) == 0 {
        return false;
    }
    let Some(stats) = unit_stats(u.unit_type) else {
        return false;
    };
    let close = |t: Target| within(u.x, u.y, t.point.0, t.point.1, stats.max_range);
    let attacking = hit
        .and_then(|h| targeting::attack_target(world, u.team, h))
        .is_some_and(close);
    let patrol = stances & (1 << 3) != 0
        && main
            .and_then(|l| targeting::attack_lock(world, u.team, l))
            .is_some_and(close);
    !attacking && !patrol
}

/// Falling bodies have already moved, applied drag and updated their
/// altitude. Keep them out of the live table during controller updates.
pub(in crate::network::combat) fn descending(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &mut EnemyUnit,
    dt: f32,
) {
    if !crate::network::units::unit_uses_command_ai(Some(world), unit) {
        return wave::descending(world, out, unit, dt);
    }
    use crate::network::{
        simulation::units::{builder, miner},
        units::unit_orders,
    };
    let order = unit_orders::current_order(world, unit);
    support::work_command(world, unit, order.command);
    match order.command {
        1 => {
            steering::visuals(world, unit, None, dt);
            support::repair_work(world, out, unit, &order, dt, true);
        }
        2 | 3 if crate::network::units::controller::builder_uses_wave_ai(world, unit.team) => {
            wave::command_worker(world, out, None, unit, dt, true);
        }
        2 | 3 => builder::descending_command(world, out, unit, order.command, dt),
        4 => miner::descending(world, out, unit, dt),
        _ => {
            steering::visuals(world, unit, None, dt);
            steer(world, out, unit, order, dt, None);
        }
    }
}

fn finish(world: &DynamicWorld, out: &dyn FrameEmit, order: &UnitOrder) {
    if order.command == 9 {
        crate::network::simulation::payloads::transfer(world, out, order);
    } else {
        advance_unit_order(world, order.unit_id);
    }
}

fn steer(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    mut order: UnitOrder,
    dt: f32,
    landings: Option<&mut terrain::LandingPass>,
) -> bool {
    let descending = landings.is_none();
    let Some(s) = unit_stats(u.unit_type) else {
        return false;
    };
    let weapons = &world.game_state.extras.weapons;
    let (mut tracking, mut away) = weapons
        .get(&u.id)
        .filter(|w| w.kind == u.unit_type)
        .map(|w| (w.tracking, w.turning_away))
        .unwrap_or_default();
    let before = (u.x, u.y, u.velocity_x, u.velocity_y, u.rotation);
    pursue(world, u, &mut order, tracking.main, dt);
    let stepped = if descending {
        false
    } else {
        if waypoint::prepare(world, out, u, &mut order, dt) {
            return true;
        }
        crate::network::units::terrain::resolve_footfalls(world, out, u.id, u.team, s)
    };
    let mut view = u.clone();
    (view.velocity_x, view.velocity_y) = velocity(world, u.id, dt);
    let mut attack = Sight::ordered(world, u, &order, dt);
    // Older orders can name a friendly payload receiver by building ID.
    // Treat it as a destination, like the snapped position sent by clients.
    let receiver = order.command == 5
        && order.target_kind == 1
        && order.target_x.is_some()
        && order.target_y.is_some()
        && targeting::structure(world, ProjectileHit::Building(order.target_id))
            .is_some_and(|b| b.team == u.team && b.health > 0.);
    let preference = Preference::at_search(world, &order, attack, &mut tracking);
    let search = Search {
        world,
        unit: &view,
        attack: preference.filter(|_| !receiver),
        flying_ai: false,
        building: false,
        dt,
    };
    let (scan, main) = search.scan(&mut tracking, &order);
    let invalid = order.target_kind != 0 && attack.is_none() && !receiver;
    if invalid
        || (order.target_x.is_none()
            && attack.is_none()
            && (!order.queue.is_empty() || order.command == 9))
    {
        if invalid {
            // Never enqueue the former location of a destroyed attack
            // target as a new patrol waypoint.
            if let Some(mut live) = world
                .unit_orders
                .get_mut(&u.id)
                .filter(|o| o.target_id == order.target_id && o.target_kind == order.target_kind)
            {
                if live.command == 9 {
                    // A loop can wait for cargo before advancing the queue.
                    // The expired attack must still disappear this tick.
                    crate::network::units::clear_order_active_target(&mut live);
                } else {
                    live.target_x = None;
                    live.target_y = None;
                }
            }
        }
        finish(world, out, &order);
        if let Some(live) = world.unit_orders.get(&u.id) {
            order = live.clone();
        }
        attack = Sight::ordered(world, u, &order, dt);
    }
    let ram = order.stances & (1 << 4) != 0;
    let hold = order.stances & (1 << 1) != 0;
    let destination = if let Some(t) = attack {
        let shared = t.destination(world, u, ram);
        if let Some(mut live) = world
            .unit_orders
            .get_mut(&u.id)
            .filter(|o| o.target_id == order.target_id && o.target_kind == order.target_kind)
        {
            live.target_x = Some(shared.0);
            live.target_y = Some(shared.1);
        }
        Some(shared)
    } else {
        order.target_x.zip(order.target_y)
    };
    if let Some(shared) = destination {
        let (goal, at_receiver, accepts) = if order.command == 5 {
            waypoint::receiver(world, u, &order, shared)
        } else {
            (formation::destination(world, u.id, shared), false, false)
        };
        let waiting = at_receiver
            || order.command == 5 && within(u.x, u.y, goal.0, goal.1, 4.)
            || order.command == 9 && within(u.x, u.y, goal.0, goal.1, 10.);
        let engage = s.range - 10.;
        let within_target = |r| {
            attack.is_some_and(|t| within(view.x, view.y, t.target.point.0, t.target.point.1, r))
        };
        let engaged = !ram && within_target(engage);
        let grounded = unit_is_grounded(u.elevation);
        let patrol_stop = order.stances & (1 << 3) != 0
            && order.stances & (1 << 2) == 0
            && !s.circle_target
            && main.is_some_and(|t| {
                within(
                    view.x,
                    view.y,
                    t.target.point.0,
                    t.target.point.1,
                    s.range - 2.,
                )
            });
        let centered = !s.circle_target
            && match attack {
                Some(t)
                    if matches!(
                        t.lock.hit,
                        ProjectileHit::Building(_) | ProjectileHit::Core(..)
                    ) =>
                {
                    within_target(t.target.radius * 0.9)
                }
                _ => order.command != 5 && waypoint::over_building(world, u, shared),
            };
        let (point, moving, arrive, unreachable) = if grounded && engaged {
            (goal, true, order.queue.is_empty(), false)
        } else {
            waypoint::route(
                world,
                u,
                &order,
                goal,
                if order.command == 5 { goal } else { shared },
                !waiting && !patrol_stop && !centered,
            )
        };
        let defending = crate::network::combat::rts::defense(world, &order);
        let rejected = grounded
            && !engaged
            && !ram
            && crate::network::combat::rts::reject_path(world, u, &order, goal, unreachable);
        let mut facing = main;
        if !rejected && moving {
            if let Some(t) = attack.filter(|_| s.circle_target) {
                tracking.main = Some(t.lock);
                facing = Some(t);
                attack_circle(world, u, t.target, &mut away, dt);
            } else {
                let radius = if engaged || (!grounded && !ram && attack.is_some()) {
                    engage
                } else {
                    0.
                };
                let smooth = if u.elevation >= 0.09 { 40. } else { 100. };
                steering::toward(
                    world,
                    u,
                    point,
                    steering::Approach {
                        radius,
                        smooth,
                        keep: false,
                        arrive: arrive || order.command == 9,
                    },
                    dt,
                );
            }
        }
        if !rejected {
            use crate::state::strategy::Defense;
            let reached =
                matches!(defending, Some(Defense::Target(..))) && within_target(engage - 1.);
            if reached {
                // Switch to the last approach waypoint after an interceptor
                // gets in range. A normal offensive order keeps tracking.
                if let Some(mut live) = world.unit_orders.get_mut(&u.id).filter(|o| {
                    o.target_kind == order.target_kind && o.target_id == order.target_id
                }) {
                    live.target_kind = 0;
                    live.target_id = -1;
                }
            }
            if u.elevation >= 0.09
                && moving
                && (!s.circle_target || s.omni_movement)
                && (reached || !within_target(s.range))
            {
                let angle = arc_angle(goal.0 - u.x, goal.1 - u.y);
                steering::look(u, angle, dt);
            } else {
                face(world, &view, u, facing, dt);
            }
            let covered = matches!(defending, Some(Defense::Position(..)))
                && within(u.x, u.y, goal.0, goal.1, engage * 0.9);
            let exact = order.command == 7 && order.queue.is_empty();
            if (covered || (attack.is_none() || reached) && waypoint::at_goal(u, goal, exact))
                && !(accepts && order.queue.is_empty())
            {
                // A loop drops cargo from the pose after wobble and facing.
                if order.command == 9 && !descending {
                    waypoint::commit(world, u);
                }
                finish(world, out, &order);
            }
        }
    } else if let Some(t) = main {
        if s.circle_target && !hold {
            attack_circle(world, u, t.target, &mut away, dt);
        } else {
            face(world, &view, u, main, dt);
        }
    }
    let old_height = u.elevation;
    if let Some(index) = landings {
        if s.can_boost {
            let request = wants_boost(world, u, tracking.main);
            u.elevation = index.next_elevation(world, u, request, dt);
        }
        waypoint::commit(world, u);
    }
    let fired = search.fire(out, u, scan, main, hold, &mut tracking);
    if let Some(mut w) = weapons.get_mut(&u.id) {
        w.tracking = tracking;
        w.turning_away = away;
    }
    stepped
        || invalid
        || destination.is_some()
        || main.is_some()
        || fired
        || u.elevation != old_height
        || before != (u.x, u.y, u.velocity_x, u.velocity_y, u.rotation)
}
