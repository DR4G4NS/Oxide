//! Unit support pulses and self-repair. Ability clocks start with the unit,
//! including when its controller changes in the middle of a reload.
use super::{unit_hit_size, world_to_tile};
use crate::{
    game::{
        abilities::{fields, FieldStats, LIQUID_REGEN, REGEN, REPAIR, SHIELD, STATUS},
        unit_types::{unit_stats, UnitStats},
        within,
    },
    network::{
        outbound::FrameEmit,
        units::{apply_status_in_world, nearby, StatusContainer},
        world::{DynamicWorld, EnemyUnit},
    },
};
use serde::{Deserialize, Serialize};

pub(super) mod barriers;

/// Creation runs before SpawnGroup can overwrite the resulting shield.
pub(crate) fn initial_shield(world: &DynamicWorld, kind: i16, team: u8) -> f32 {
    let hp = unit_stats(kind).map_or(0., |s| s.initial_shield);
    if hp > 0.
        && world.game_state.simulation_version == crate::compat_target::SimulationVersion::Previous
    {
        hp * super::unit_health_rule(world, team)
    } else {
        hp
    }
}

/// LiquidExplodeAbility deposits before later abilities construct any children.
/// Puddle creation consumes the same random stream as those constructors.
fn spill_on_death(world: &DynamicWorld, out: &dyn FrameEmit, u: &EnemyUnit, stats: &UnitStats) {
    use crate::engine::simplex::simplex_raw2d_seeded;
    let size = unit_hit_size(u.unit_type);
    let radius = ((size / 8. * stats.death_rad_scale) as i32).max(1);
    let magnitude = size / stats.death_noise_mag;
    let scale = f64::from(1. / stats.death_noise_scl);
    let (cx, cy) = (world_to_tile(u.x), world_to_tile(u.y));
    for dx in -radius..=radius {
        for dy in -radius..=radius {
            let (x, y) = (cx + dx, cy + dy);
            if x < 0 || y < 0 || x >= world.width() || y >= world.height() {
                continue;
            }
            let nx = f64::from(x) * scale;
            let ny = f64::from(y) * scale;
            let low = simplex_raw2d_seeded(0, nx, ny) + 1.;
            let high = simplex_raw2d_seeded(0, nx * 2., ny * 2.) + 1.;
            let noise = ((low + 0.5 * high) / 3.) as f32;
            let distance2 = (dx * dx + dy * dy) as f32;
            if distance2 <= (radius * radius) as f32 - noise * magnitude * magnitude {
                let falloff = (1. - distance2.sqrt() / radius as f32) * stats.death_amount_scale;
                let pos = (x << 16) | y;
                crate::network::buildings::spills::deposit(
                    world,
                    out,
                    pos,
                    pos,
                    stats.death_liquid,
                    stats.death_amount * falloff,
                );
            }
        }
    }
}

/// Each child has its own radius, direction and AI timers. Release the RNG
/// lock before construction because UnitType.create also samples the stream.
pub(super) fn spawn_on_death(world: &DynamicWorld, out: &dyn FrameEmit, parent: &EnemyUnit) {
    let Some(stats) = unit_stats(parent.unit_type) else {
        return;
    };
    if stats.death_liquid >= 0 {
        spill_on_death(world, out, parent, stats);
    }
    if stats.death_spawn < 0 {
        return;
    }
    let mut additions = super::limits::Additions::new(world, parent.team, stats.death_spawn);
    let count = stats.death_count
        + world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .below(stats.death_extra + 1);
    for _ in 0..count {
        let (dx, dy) = {
            let mut state = world.game_state.extras.destruction.lock();
            let r = state.rand.next_float() * stats.death_spread;
            let a = state.rand.next_float() * std::f32::consts::TAU;
            (crate::game::arc_cos(a) * r, crate::game::arc_sin(a) * r)
        };
        let Some(id) = crate::network::units::spawn_unit_world(
            world,
            stats.death_spawn,
            parent.team,
            parent.x + dx,
            parent.y + dy,
            0.,
        ) else {
            continue;
        };
        additions.added(world, out, id);
        let heading = if stats.death_facing {
            crate::game::arc_angle(dx, dy)
        } else {
            parent.rotation + world.game_state.extras.destruction.lock().rand.range(5.)
        };
        if let Some(mut u) = world.enemies.get_mut(&id) {
            u.rotation = heading;
        }
    }
}

/// Vanilla units have at most one active timed field. A force or arc
/// shield on the same unit has independent state.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Runtime {
    pub(super) timer: f32,
    unchanged: f32,
    missing: f32,
    previous: f32,
    pub(super) active: bool,
    pub(super) radius_scale: f32,
    #[serde(skip)]
    pulse: Pulse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pulse {
    #[default]
    Idle,
    Pending,
    Applied,
}

#[derive(Clone, Copy)]
struct Target {
    id: i32,
    core: bool,
    kind: i16,
    distance2: f32,
    hp: f32,
    max: f32,
}

impl Target {
    fn collect(world: &DynamicWorld, owner: &EnemyUnit, s: &FieldStats) -> Vec<Self> {
        let mut entries = nearby::allied_health(world, owner.team);
        // Unit.update moves the emitter before its pulse. Allies after it
        // in Groups.unit have not moved yet. For the post-movement repair
        // and shield pass use their actual positions at the physics sample.
        // Extrapolation from velocity misses collision responses.
        if matches!(s.kind, REPAIR | SHIELD) {
            if let Some(at) = entries
                .iter()
                .position(|e| !e.value.core && e.value.id == owner.id)
            {
                let motion = world.game_state.extras.unit_motion.lock();
                for entry in &mut entries[at + 1..] {
                    if let Some(sample) = motion.get(&entry.value.id).filter(|_| !entry.value.core)
                    {
                        (entry.x, entry.y) = sample.position;
                    }
                }
            }
        }
        let maximum = if s.limit >= 0 {
            s.limit as usize + 2
        } else {
            usize::MAX
        };
        // Healthy and distant units still participate in the subdivisions.
        let candidates = if s.limit >= 0 {
            // Team trees are built before movement. Query the old branches
            // using the current hitboxes, including earlier movers that
            // crossed a split before this capped heal.
            let mut sampled = entries.clone();
            {
                let motion = world.game_state.extras.unit_motion.lock();
                for entry in &mut sampled {
                    if let Some(sample) = motion.get(&entry.value.id).filter(|_| !entry.value.core)
                    {
                        (entry.x, entry.y) = sample.position;
                    }
                }
            }
            let index = nearby::Index::team(world, &sampled);
            let mut selected = Vec::new();
            let rect = [
                owner.x - s.range,
                owner.y - s.range,
                s.range * 2.,
                s.range * 2.,
            ];
            index.visit_rect(&entries, rect, &mut |t| selected.push(*t));
            selected
        } else {
            entries
        };
        candidates
            .into_iter()
            .filter(|t| within(owner.x, owner.y, t.x, t.y, s.range + t.size * 0.5))
            .map(|t| {
                let unit = t.value;
                let dx = t.x - owner.x;
                let dy = t.y - owner.y;
                Self {
                    id: unit.id,
                    core: unit.core,
                    kind: unit.kind,
                    distance2: dx * dx + dy * dy,
                    hp: unit.hp,
                    max: unit.max,
                }
            })
            .filter(|t| s.kind != REPAIR || t.hp < t.max - 0.001)
            .take(maximum)
            .collect()
    }

    fn gain(self, owner: i16, s: &FieldStats) -> f32 {
        if self.kind == owner {
            s.same_type
        } else {
            1.
        }
    }

    fn apply(self, world: &DynamicWorld, owner: &EnemyUnit, s: &FieldStats) -> bool {
        let apply = |unit: &mut dyn StatusContainer| {
            let (hp, shield) = unit.status_vitals();
            match s.kind {
                REPAIR if *hp < self.max - 0.001 => {
                    *hp = (*hp
                        + (s.amount + s.percent / 100. * self.max) * self.gain(owner.unit_type, s))
                    .min(self.max);
                }
                SHIELD if *shield < s.maximum => {
                    *shield = (*shield + s.amount).min(s.maximum);
                }
                STATUS => apply_status_in_world(unit, world, s.status, s.duration),
                _ => return false,
            }
            true
        };
        if self.core {
            world
                .players
                .get_mut(&self.id)
                .filter(|t| t.team == owner.team && !t.dead && t.health > 0.)
                .is_some_and(|mut t| apply(&mut *t))
        } else {
            world
                .enemies
                .get_mut(&self.id)
                .filter(|t| t.team == owner.team && t.health > 0. && t.unit_type == self.kind)
                .is_some_and(|mut t| apply(&mut *t))
        }
    }
}

impl Runtime {
    fn ready(&mut self, s: &FieldStats, dt: f32) -> bool {
        self.timer += dt;
        if s.smart && self.missing > 0. && self.previous >= self.missing {
            self.unchanged += dt;
        } else {
            self.unchanged = 0.;
        }
        self.timer >= s.reload
    }

    /// Short scans for small wounds avoid spending the full reload.
    /// A stable group of injured units eventually gets the pulse anyway.
    fn needs_heal(&mut self, s: &FieldStats, owner: i16, targets: &[Target]) -> bool {
        if !s.smart {
            return true;
        }
        self.previous = self.missing;
        self.missing = 0.;
        if targets.is_empty() {
            self.timer = 0.;
            return false;
        }
        let mut pool = 0.;
        let mut weights = 0.;
        let mut critical = false;
        for target in targets {
            self.missing += target.max - target.hp;
            pool += target.max;
            weights += target.gain(owner, s);
            critical |= target.hp / target.max < s.threshold;
        }
        let count = targets.len() as f32;
        let budget = if s.limit >= 0 { s.limit as f32 } else { count };
        let per_target = s.amount + s.percent / 100. * pool * (weights / count);
        let pressure = (self.missing * 0.7 + self.missing / budget * 0.3) / s.strength / per_target;
        if pressure >= 1. || critical || self.unchanged >= s.downtime {
            return true;
        }
        self.timer = if s.reload >= 2. * s.interval {
            s.reload - s.interval
        } else {
            s.interval
        };
        false
    }

    fn pulse(&mut self, world: &DynamicWorld, owner: &EnemyUnit, s: &FieldStats) {
        let mut targets = Target::collect(world, owner, s);
        if s.kind == REPAIR && !self.needs_heal(s, owner.unit_type, &targets) {
            return;
        }
        if s.limit >= 0 {
            let priority = |t: &Target| {
                t.distance2
                    + if s.same_type < 1. && t.kind == owner.unit_type {
                        6400.
                    } else {
                        0.
                    }
            };
            targets.sort_by(|a, b| priority(a).total_cmp(&priority(b)));
            targets.truncate(s.limit as usize);
        }
        let mut applied = false;
        for t in targets {
            applied |= t.apply(world, owner, s);
        }
        // Even on headless servers sound pitch draws from the shared
        // random stream before a mount can fire in this frame.
        if applied && matches!(s.kind, SHIELD | REPAIR) {
            world.game_state.extras.destruction.lock().rand.next_float();
        }
        if applied || s.kind != REPAIR {
            self.timer = 0.;
        }
    }
}

fn restore(world: &DynamicWorld, u: &mut EnemyUnit, s: &FieldStats, dt: f32) {
    let Some(info) = unit_stats(u.unit_type) else {
        return;
    };
    if s.kind == REGEN {
        u.health = (u.health + (info.health * s.percent / 100. + s.amount) * dt).min(info.health);
        return;
    }
    if u.health >= info.health - 0.001 || u.elevation >= 0.09 {
        return;
    }
    let (x, y) = (world_to_tile(u.x), world_to_tile(u.y));
    let radius = ((unit_hit_size(u.unit_type) / 8. * 0.6) as i32).max(1);
    let mut found = false;
    for dx in -radius..=radius {
        for dy in -radius..=radius {
            if dx * dx + dy * dy > radius * radius {
                continue;
            }
            let (tx, ty) = (x + dx, y + dy);
            if !(0..world.width).contains(&tx) || !(0..world.height).contains(&ty) {
                continue;
            }
            let pos = (tx << 16) | ty;
            if let Some(mut puddle) = world
                .puddles
                .puddles
                .get_mut(&pos)
                .filter(|p| p.liquid == s.liquid)
            {
                found = true;
                let taken = puddle.amount.min(s.drain * dt).max(0.);
                puddle.amount -= taken;
                u.health = (u.health + taken * s.amount).min(info.health);
            }
        }
    }
    // The effect itself is local to clients. Its chance and the two
    // coordinates still advance the shared stream on a headless host.
    if found {
        let mut effects = world.game_state.extras.destruction.lock();
        if f64::from(effects.rand.next_float()) < f64::from(0.4_f32) * f64::from(dt) {
            effects.rand.next_float();
            effects.rand.next_float();
        }
    }
}

fn advance_field(world: &DynamicWorld, id: i32, s: &FieldStats, dt: f32, before_mounts: bool) {
    let kind = s.unit;
    let Some(mut u) = world
        .enemies
        .get_mut(&id)
        .filter(|t| t.health > 0. && t.unit_type == kind)
    else {
        return;
    };
    match s.kind {
        REGEN | LIQUID_REGEN => restore(world, &mut u, s, dt),
        REPAIR | SHIELD | STATUS => {
            let state = u.ability_runtime.get_or_insert_with(Default::default);
            if before_mounts {
                if state.pulse != Pulse::Pending {
                    return;
                }
                state.pulse = Pulse::Applied;
            } else if matches!(s.kind, REPAIR | SHIELD) {
                // Units without an active mount pass still run their timer.
                if std::mem::take(&mut state.pulse) == Pulse::Applied {
                    return;
                }
            }
            if !state.ready(s, dt) {
                return;
            }
            let mut state = **state;
            let owner = u.clone();
            drop(u);
            state.pulse(world, &owner, s);
            if let Some(mut u) = world.enemies.get_mut(&id).filter(|t| t.unit_type == kind) {
                u.ability_runtime = Some(Box::new(state));
            }
        }
        _ => {}
    }
}

// Unit.update checks timed fields after motion, before the weapons on
// that same unit. A successful pulse consumes sound pitch randomness,
// so waiting for all weapons to fire also changes later shot angles.
pub(crate) fn prepare_pulse(unit: &mut EnemyUnit) {
    if fields(unit.unit_type)
        .iter()
        .any(|s| matches!(s.kind, REPAIR | SHIELD))
    {
        unit.ability_runtime
            .get_or_insert_with(Default::default)
            .pulse = Pulse::Pending;
    }
}

pub(super) fn before_mounts(world: &DynamicWorld, out: &dyn FrameEmit, unit: &EnemyUnit, dt: f32) {
    // Removing a shell replaces its group slot with the last live shot.
    // An Oct between two gunners therefore acts before the second shot
    // is launched. The fallback pass covers units without a controller.
    if let Some(s) = crate::game::abilities::barrier(unit.unit_type) {
        let first = world
            .game_state
            .extras
            .bullet_frame
            .lock()
            .as_mut()
            .is_some_and(|frame| frame.barriers.insert(unit.id));
        if first {
            let ids = super::contacts::order(world);
            barriers::update(world, out, unit.id, s, &ids, dt);
        }
    }
    let Some(runtime) = unit.ability_runtime.as_deref() else {
        return;
    };
    if runtime.pulse != Pulse::Pending {
        return;
    }
    if let Some(s) = fields(unit.unit_type)
        .iter()
        .find(|s| matches!(s.kind, REPAIR | SHIELD))
    {
        advance_field(world, unit.id, s, dt, true);
    }
}

/// A pulse is visible to units whose StatusComp has yet to run. Its owner
/// and earlier allies keep their cached multipliers until the next tick.
pub(crate) fn status_field(world: &DynamicWorld, id: i32, kind: i16, dt: f32) {
    if let Some(s) = crate::game::abilities::field(kind, STATUS) {
        advance_field(world, id, s, dt, false);
    }
}

#[cfg(test)]
pub(crate) fn after_statuses(world: &DynamicWorld, out: &dyn FrameEmit, dt: f32) {
    for id in world.active_unit_ids() {
        finish_turn(world, out, id, dt);
    }
}

pub(crate) fn advance(world: &DynamicWorld, out: &dyn FrameEmit, dt: f32) {
    for id in world.active_unit_ids() {
        update(world, out, id, dt, true);
    }
}

/// Complete the support abilities for this body at its new coordinates.
/// A mount pass may already have applied its barrier or timed pulse.
pub(crate) fn finish_turn(world: &DynamicWorld, out: &dyn FrameEmit, id: i32, dt: f32) {
    update(world, out, id, dt, false);
}

fn update(world: &DynamicWorld, out: &dyn FrameEmit, id: i32, dt: f32, include_status: bool) {
    let Some(kind) = world
        .enemies
        .get(&id)
        .filter(|u| u.health > 0.)
        .map(|u| u.unit_type)
    else {
        return;
    };
    if matches!(kind, 8 | 30 | 32) {
        let view = world.enemies.get(&id).map(|u| u.clone());
        if let Some(u) = view {
            super::mounts::repair::update(world, out, &u, None, dt);
        }
        return;
    }
    if let Some(s) = crate::game::abilities::barrier(kind) {
        let first = world
            .game_state
            .extras
            .bullet_frame
            .lock()
            .as_mut()
            .is_none_or(|frame| frame.barriers.insert(id));
        if first {
            let ids = super::contacts::order(world);
            barriers::update(world, out, id, s, &ids, dt);
        }
    }
    for s in fields(kind) {
        if s.kind != STATUS || include_status {
            advance_field(world, id, s, dt, false);
        }
    }
}

/// Rotate the local offset around the unit before the field is queried.
fn center(u: &EnemyUnit, s: &FieldStats) -> (f32, f32) {
    let angle = (u.rotation - 90.) * (std::f32::consts::PI / 180.);
    let (sin, cos) = (crate::game::arc_sin(angle), crate::game::arc_cos(angle));
    (u.x + (s.x * cos - s.y * sin), u.y + (s.x * sin + s.y * cos))
}

fn activations(world: &DynamicWorld, kind: u8, dt: f32) -> Vec<(EnemyUnit, &'static FieldStats)> {
    use crate::game::abilities::{field, SUPPRESSION};
    let mut result = vec![];
    for id in world.updating_unit_ids() {
        let Some(s) = world
            .enemies
            .get(&id)
            .filter(|u| u.health > 0.)
            .and_then(|u| field(u.unit_type, kind))
        else {
            continue;
        };
        let Some(mut u) = world.enemies.get_mut(&id).filter(|u| u.unit_type == s.unit) else {
            continue;
        };
        // Suppression's reload describes effect duration. Its pulse period
        // is the maximum delay, including on the slow Disrupt emitter.
        let period = if kind == SUPPRESSION {
            s.duration
        } else {
            s.reload
        };
        let timer = &mut u.ability_runtime.get_or_insert_with(Default::default).timer;
        *timer += dt;
        if *timer >= period {
            *timer = 0.;
            result.push((u.clone(), s));
        }
    }
    result
}

pub(crate) fn suppress(world: &DynamicWorld, delta: f32) -> bool {
    use crate::game::{abilities::SUPPRESSION, content::block_placement};
    let dt = delta.max(0.);
    let mut changed = !world.heal_suppression.is_empty();
    world.heal_suppression.retain(|_, t| {
        *t -= dt;
        *t >= 0.
    });
    for (u, s) in activations(world, SUPPRESSION, dt) {
        let (x, y) = center(&u, s);
        let duration = s.reload + 1.;
        super::targeting::visit_structures(world, |b| {
            if b.block <= 0 || u.team == b.team || block_placement(b.block).privileged {
                return;
            }
            let t = b.target();
            if within(x, y, t.point.0, t.point.1, s.range + t.radius) {
                world
                    .heal_suppression
                    .entry(b.pos)
                    .and_modify(|time| *time = time.max(duration))
                    .or_insert(duration);
                changed = true;
            }
        });
    }
    changed
}

pub(crate) mod energy;

#[cfg(test)]
mod tests;
