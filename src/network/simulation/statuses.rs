//! StatusComp and UnitComp run in the same group slot. A pulse from an
//! earlier owner is already present when a later recipient ticks statuses.
use crate::network::{
    combat::{abilities, kill_enemy, limits},
    economy::encode_unit_despawn_frame_legacy,
    outbound::FrameEmit,
    units::{
        activity, controller::unit_is_player_controlled, detach_unit_control, terrain,
        tick_after_motion, tick_unit_statuses_with_floor,
    },
    world::DynamicWorld,
};

pub(super) struct StatusTicks<'a> {
    world: &'a DynamicWorld,
    out: &'a dyn FrameEmit,
    env: i32,
    garrison: Option<[bool; 256]>,
    dt: f32,
    posted: Vec<limits::Posted>,
    changed: bool,
}

impl<'a> StatusTicks<'a> {
    pub(super) fn new(world: &'a DynamicWorld, out: &'a dyn FrameEmit, dt: f32) -> Self {
        Self {
            world,
            out,
            env: world.wave_rules.read().env,
            garrison: super::campaign::garrison(world),
            dt,
            posted: Vec::new(),
            changed: false,
        }
    }

    /// Return true when the controller and mounts may still execute.
    pub(super) fn turn(&mut self, id: i32, live: bool) -> bool {
        let Self {
            world,
            out,
            dt,
            env,
            ..
        } = *self;
        let Some(mut unit) = world.enemies.get_mut(&id) else {
            if live {
                self.changed |= crate::network::combat::avatar::tick_status(world, out, id, dt);
            }
            return true;
        };
        self.changed |= if live {
            tick_after_motion(&mut unit, world, dt)
        } else {
            tick_unit_statuses_with_floor(&mut unit, world, dt)
        };
        if unit.health <= 0. {
            drop(unit);
            kill_enemy(world, out, id);
            self.changed = true;
            return false;
        }
        if live
            && self
                .garrison
                .as_ref()
                .is_some_and(|keep| !keep[usize::from(unit.team)])
            && crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| s.killable)
        {
            drop(unit);
            kill_enemy(world, out, id);
            // The descent is part of this same UnitComp turn. A ground
            // unit already left the group and has no wreck to advance.
            crate::network::combat::advance_wreck(world, out, dt, id);
            self.changed = true;
            return false;
        }
        if limits::unsupported(unit.unit_type, env) {
            // Grounded units are destroyed immediately. A posted call will
            // remove an incompatible aircraft at the end of the group.
            terrain::sample_walk(world, &unit);
            let landed = crate::game::unit_types::unit_stats(unit.unit_type)
                .is_some_and(|s| unit.elevation - s.fall_speed * dt < 0.001);
            drop(unit);
            self.posted.push(limits::reject(world, out, id, landed, dt));
            return false;
        }
        if unit.spawned_by_core && !unit_is_player_controlled(world, id) {
            // A core avatar restored without its player despawns silently.
            drop(unit);
            if world.enemies.remove(&id).is_some() {
                world.unregister_unit_group(id);
                detach_unit_control(world, id);
                if let Ok(frame) = encode_unit_despawn_frame_legacy(id) {
                    out.broadcast(frame);
                }
                self.changed = true;
            }
            return false;
        }
        abilities::prepare_pulse(&mut unit, live.then_some(dt));
        let kind = unit.unit_type;
        let resumed = unit.restored_activity.as_ref().map(|_| unit.clone());
        drop(unit);
        if let Some(snapshot) = resumed {
            self.changed |= activity::advance(world, &snapshot, dt);
        }
        if !live {
            abilities::status_field(world, id, kind, dt);
        }
        true
    }

    pub(super) fn finish(self) -> bool {
        limits::environment(self.world, self.out, self.env, self.posted, self.dt) || self.changed
    }
}

pub fn simulate_enemy_statuses(world: &DynamicWorld, out: &dyn FrameEmit, dt: f32) -> bool {
    let mut ticks = StatusTicks::new(world, out, dt);
    let mut active = world.updating_unit_ids();
    let mut index = 0;
    while index < active.len() {
        let id = active[index];
        if !ticks.turn(id, false) && !world.enemies.contains_key(&id) {
            active.swap_remove(index);
        } else {
            index += 1;
        }
    }
    ticks.finish()
}
