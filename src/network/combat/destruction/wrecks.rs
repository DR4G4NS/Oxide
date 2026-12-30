//! A dead aircraft stays in the collision index until UnitDestroy, including
//! the gap below flight altitude where neither air nor ground rounds hit.
//! Native reads can reset the death flag and restore its controller.
use super::super::damage::{apply_unit_armor, segment_hitbox_entry};
use super::{unit_movement, DynamicWorld, Wreck};
use crate::{game::bullet_catalog::BulletCollision, network::world::ProjectileHit};

use crate::state::destruction::FallingHitbox;
mod checkpoint;
#[cfg(test)]
mod restart;
pub(crate) use checkpoint::{restore_falls, saved_bodies};
type Point = (f32, f32);

impl Wreck {
    pub(crate) fn remains(&self) -> super::Remains {
        super::remains(&self.unit, self.unit.spawned_by_core)
    }
}

impl DynamicWorld {
    pub(in crate::network::combat) fn has_falling_unit(&self, id: i32) -> bool {
        self.game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .any(|w| w.unit.id == id)
    }

    /// Privileged writes use the same detached turn as the controller.
    /// Keep the last published frame visible while resolving a status or
    /// a campaign unlock. A property edit must not reorder other impacts.
    pub(crate) fn edit_falling_unit(
        &self,
        id: i32,
        out: &dyn super::FrameEmit,
        sets_health: bool,
        write: impl FnOnce(&mut super::EnemyUnit) -> bool,
    ) -> bool {
        let queue = &self.game_state.extras.destruction;
        let Some((index, mut flight)) = queue.lock().begin_fall_edit(id) else {
            return false;
        };
        let mut body = flight.snapshot();
        let changed = write(&mut body);
        let mut killed = false;
        if changed {
            if flight.controller_active && body.health > 0. {
                queue.lock().finish_descent(None);
                self.enemies.insert(id, body);
                return true;
            }
            killed = flight.controller_active && (sets_health || body.health < flight.health);
            if killed {
                flight.controller_active = false;
            }
            flight.health = body.health;
            flight.shield = body.shield;
            flight.vx = body.velocity_x;
            flight.vy = body.velocity_y;
            *flight.unit = body;
        }
        {
            let mut queue = queue.lock();
            queue.finish_descent(None);
            let index = index.min(queue.wrecks.len());
            queue.wrecks.insert(index, flight);
        }
        if killed {
            super::super::damage::announce_death(out, id);
        }
        changed
    }
}

fn hitbox(w: &Wreck) -> FallingHitbox {
    FallingHitbox {
        hittable: w.hittable,
        id: w.unit.id,
        team: w.unit.team,
        kind: w.unit.unit_type,
        position: (w.unit.x, w.unit.y),
        previous: w.previous,
        elevation: w.elevation,
    }
}

/// Groups.unit is an unordered sequence. A landing fills the vacated
/// slot with the last body, which is updated immediately at the same index.
/// Live controllers and falling aircraft must share this iteration: both
/// consume random draws and a crash sees the positions at that precise turn.
pub(crate) fn update_unit_group(
    world: &DynamicWorld,
    out: &dyn super::FrameEmit,
    dt: f32,
    mut live: impl FnMut(i32),
) -> bool {
    let queue = &world.game_state.extras.destruction;
    let editor = world.wave_rules.read_recursive().editor;
    let falling: Vec<_> = queue
        .lock()
        .wrecks
        .iter()
        .filter(|b| !editor || b.unit.spawned_by_core)
        .map(|b| b.unit.id)
        .collect();
    // Detached bodies come from fixtures and older snapshots. The live
    // cursor never holds a lock over a callback. An earlier pickup or
    // impact may move a later slot even when the carrier stays alive.
    let registered = world.unit_group_order.lock().iter().len();
    let mut missing = if registered == world.enemies.len()
        && falling.is_empty()
        && world.player_sessions.is_empty()
    {
        Vec::new()
    } else {
        world.enemies.iter().map(|e| *e.key()).collect::<Vec<_>>()
    };
    let detached = {
        let mut group = world.unit_group_order.lock();
        group.begin();
        missing.retain(|id| !group.contains(id));
        falling
            .iter()
            .copied()
            .filter(|id| !group.contains(id))
            .collect::<Vec<_>>()
    };
    let mut changed = false;
    for id in detached {
        changed |= advance_wreck(world, out, dt, id, false);
    }
    loop {
        let Some(id) = world.unit_group_order.lock().next_turn() else {
            break;
        };
        if world.enemies.contains_key(&id)
            || world
                .players
                .get(&id)
                .is_some_and(|p| !p.dead && p.health > 0.)
        {
            live(id);
        } else if !editor || falling.contains(&id) {
            changed |= advance_wreck(world, out, dt, id, false);
        }
    }
    missing.sort_unstable();
    for id in missing {
        live(id);
    }
    if changed {
        super::super::enemy::refresh_hostiles(world);
    }
    changed
}

pub(in crate::network::combat) fn sample_fall(world: &DynamicWorld, dt: f32) {
    // Engine trails and smoke sample the same Arc generator as hazards.
    let mut state = world.game_state.extras.destruction.lock();
    if f64::from(state.rand.next_float()) < 0.1 * f64::from(dt) {
        state.rand.next_float();
        state.rand.next_float();
    }
    if f64::from(state.rand.next_float()) < 0.2 * f64::from(dt) {
        for _ in 0..4 {
            state.rand.next_float();
        }
    }
}

/// UnitComp still samples the descent effects after a fatal status,
/// drowning or sector capture. A grounded unit has already exploded:
/// the later UnitDestroy call only retires its ID on clients.
pub(crate) fn finish_fatal_turn(
    world: &DynamicWorld,
    out: &dyn super::FrameEmit,
    id: i32,
    kind: i16,
    elevation: f32,
    dt: f32,
) {
    let Some(stats) = super::unit_stats(kind) else {
        return;
    };
    if unit_movement(kind).flying && stats.create_wreck {
        advance_wreck(world, out, dt, id, true);
    } else {
        sample_fall(world, dt);
        if elevation - stats.fall_speed * dt < 0.001 {
            if let Ok(frame) = super::frame_generated_packet(
                super::UNIT_DESTROY_PACKET_ID,
                &id.to_be_bytes(),
                false,
            ) {
                out.broadcast(frame);
            }
        }
    }
}

fn advance_wreck(
    world: &DynamicWorld,
    out: &dyn super::FrameEmit,
    dt: f32,
    id: i32,
    status_applied: bool,
) -> bool {
    use crate::network::units::StatusContainer;
    let queue = &world.game_state.extras.destruction;
    let Some(mut w) = queue.lock().begin_descent(id) else {
        return false;
    };
    let Some(stats) = super::unit_stats(w.unit.unit_type) else {
        queue.lock().finish_descent(None);
        return false;
    };
    w.previous = (w.unit.x, w.unit.y);
    w.unit.x += w.vx * dt;
    w.unit.y += w.vy * dt;
    if !w.unit.payloads.is_empty() {
        let pose = (w.unit.x, w.unit.y, w.unit.rotation);
        crate::network::economy::payload::flight::update(
            world,
            out,
            &mut w.unit.payloads,
            pose,
            dt,
        );
    }
    let friction = (1. - w.drag * dt).max(0.);
    w.vx *= friction;
    w.vy *= friction;
    w.drag = 0.01;
    w.unit.elevation = w.elevation;
    // The live turn that triggered a death already ran this pass.
    // Subsequent turns continue to consume durations in entry order.
    // Even an empty pass fixes the multipliers for this turn. A processor
    // writing an effect later sees the new duration at once, but its
    // modifiers take effect only on the next turn.
    if !status_applied {
        w.unit.health = w.health;
        w.unit.shield = w.shield;
        let kind = w.unit.unit_type;
        let rule = super::super::unit_health_rule(world, w.unit.team);
        let status = w.unit.tick_status_damage(dt, kind, rule);
        w.health = w.unit.health;
        w.shield = w.unit.shield;
        w.health_multiplier = w.unit.status_aggregate().health;
        w.armor = super::super::unit_effective_armor(&w.unit);
        if status.lethal && w.controller_active {
            w.controller_active = false;
            super::super::damage::announce_death(out, id);
        }
    }
    if stats.mine_tier >= 0 {
        crate::network::units::mining::falling_work(world, &mut w.unit, dt);
    }
    if stats.build_speed > 0. {
        crate::network::simulation::units::builder::body_work(world, out, &mut w.unit, dt);
    }
    (w.unit.velocity_x, w.unit.velocity_y) = (w.vx, w.vy);
    if stats.bounded {
        crate::network::units::bound_chassis(world, &mut w.unit, dt);
    }
    super::super::abilities::barriers::falling(world, out, &mut w, dt);
    // Death stops targeting, but a falling carrier is still hittable.
    // The impulse changes its next move, before a restored AI can steer.
    crate::network::units::repel_from_spawns(world, &mut w.unit, dt, false);
    (w.vx, w.vy) = (w.unit.velocity_x, w.unit.velocity_y);
    // A controller restored from MSAV can heal its hull above zero
    // before UnitComp decides to descend. Complete this turn's fields
    // and steering, then move it back to the live list for the next tick.
    let recovered = w.controller_active && w.health > 0.;
    if !recovered {
        sample_fall(world, dt);
        w.elevation -= stats.fall_speed * dt;
    }
    let landed = !recovered
        && (w.elevation < 0.001 || w.health <= -stats.health * stats.wreck_health_multiplier);
    let orphan = w.orphan
        || w.tether.is_some_and(|(pos, generation)| {
            world.tiles.get(&pos).is_none_or(|t| {
                t.generation != generation
                    || t.team != w.unit.team
                    || t.block == 0
                    || t.health <= 0.
            })
        });
    if !landed && !orphan {
        // A native read resets the transient death flag. Its controller
        // runs after the payload, shield and descent steps.
        w.unit.elevation = w.elevation;
        w.unit.velocity_x = w.vx;
        w.unit.velocity_y = w.vy;
        if w.controller_active {
            if matches!(
                w.unit.authority,
                crate::network::world::UnitAuthority::Logic { .. }
            ) {
                crate::network::units::descending_logic(world, out, &mut w.unit, dt);
            } else {
                super::super::aim::command::descending(world, out, &mut w.unit, dt);
            }
            w.vx = w.unit.velocity_x;
            w.vy = w.unit.velocity_y;
        } else {
            super::super::mounts::descending(world, out, &w.unit, dt);
        }
        if recovered {
            let restored = w.snapshot();
            queue.lock().finish_descent(None);
            world.enemies.insert(id, restored);
            return true;
        }
        queue.lock().finish_descent(Some(w));
        return false;
    }
    {
        let mut state = queue.lock();
        state.finish_descent(None);
        state.landed.push(hitbox(&w));
    }
    if landed {
        super::destroy(world, out, w.remains(), true);
    } else {
        let mut payload = vec![2];
        payload.extend_from_slice(&w.unit.id.to_be_bytes());
        if let Ok(frame) = super::frame_generated_packet(
            crate::network::protocol::UNIT_DESPAWN_PACKET_ID,
            &payload,
            false,
        ) {
            out.broadcast(frame);
        }
    }
    world
        .game_state
        .extras
        .pending_mined_items
        .lock()
        .retain(|item| item.unit_id != w.unit.id);
    world.unit_orders.remove(&w.unit.id);
    world.weapon_aims.remove(&(false, w.unit.id));
    world.unregister_unit_group(w.unit.id);
    true
}

/// Landing and retirement remove an aircraft from the next index.
pub(in crate::network::combat) fn physics_bodies(world: &DynamicWorld) -> Vec<FallingHitbox> {
    let state = world.game_state.extras.destruction.lock();
    state
        .wrecks
        .iter()
        .map(hitbox)
        .chain(state.landed.iter().copied())
        .collect()
}

pub(in crate::network::combat) fn contacts(
    world: &DynamicWorld,
    team: u8,
    from: Point,
    to: Point,
    collision: BulletCollision,
    targets: &mut Vec<(f32, ProjectileHit)>,
) {
    let state = world.game_state.extras.destruction.lock();
    for w in state.wrecks.iter().filter(|w| w.hittable).map(hitbox) {
        if w.team == team
            || !(collision.air && w.elevation >= 0.09 || collision.ground && w.elevation < 0.001)
        {
            continue;
        }
        let (x, y) = w.position;
        let half = (unit_movement(w.kind).hit_size + collision.hit_size) * 0.5;
        let t = segment_hitbox_entry(from, to, (x, y), half);
        if let Some(t) = t {
            targets.push((t, ProjectileHit::Unit(w.id)));
        }
    }
}

pub(in crate::network::combat) fn impulse(
    world: &DynamicWorld,
    id: i32,
    velocity: impl FnOnce(i16, f32, f32) -> Option<Point>,
) {
    let mut state = world.game_state.extras.destruction.lock();
    if let Some(w) = state.wrecks.iter_mut().find(|w| w.unit.id == id) {
        if let Some((dx, dy)) = velocity(w.unit.unit_type, w.unit.x, w.unit.y) {
            w.vx += dx;
            w.vy += dy;
        }
    }
}

fn apply(w: &mut Wreck, damage: f32, armor: f32, rule: f32) {
    let armored = apply_unit_armor(damage, w.armor * armor);
    let amount = crate::network::units::scaled_damage(armored, w.health_multiplier, rule);
    let used = w.shield.max(0.).min(amount);
    w.shield -= used;
    w.health -= amount - used;
    if amount > used {
        w.controller_active = false;
    }
}

pub(in crate::network::combat) fn damage(world: &DynamicWorld, id: i32, amount: f32, armor: f32) {
    let rules = world.wave_rules.read();
    let mut state = world.game_state.extras.destruction.lock();
    if let Some(w) = state.wrecks.iter_mut().find(|w| w.unit.id == id) {
        let rule =
            rules.unit_health_multiplier * rules.team_rule(w.unit.team).unit_health_multiplier;
        apply(w, amount, armor, rule);
    }
}

pub(in crate::network::combat) fn splash(
    world: &DynamicWorld,
    ignore: Option<u8>,
    at: Point,
    radius: f32,
    armor: f32,
    scale: impl Fn(f32, f32, f32) -> Option<f32>,
) -> bool {
    let rules = world.wave_rules.read();
    let mut state = world.game_state.extras.destruction.lock();
    let mut changed = false;
    for w in &mut state.wrecks {
        if Some(w.unit.team) == ignore || w.elevation < 0.09 || !w.hittable {
            continue;
        }
        let size = unit_movement(w.unit.unit_type).hit_size;
        let Some(amount) = scale(w.unit.x, w.unit.y, size) else {
            continue;
        };
        let rule =
            rules.unit_health_multiplier * rules.team_rule(w.unit.team).unit_health_multiplier;
        apply(w, amount, armor, rule);
        let dx = w.unit.x - at.0;
        let dy = w.unit.y - at.1;
        let d2 = dx * dx + dy * dy;
        if d2 > 0. && size > 0. && radius > 0. {
            let momentum = (1. - d2.sqrt() / radius) * 2. / (size * size * std::f32::consts::PI);
            let k = (momentum * momentum / d2).sqrt();
            w.vx += dx * k;
            w.vy += dy * k;
        }
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests;
