//! Active fields fire from the owner's position after velocity and before
//! the controller can turn, bob in flight or choose a new target.
use super::*;
use crate::game::abilities::{ENERGY, SUPPRESSION};

pub(super) fn due(unit: &mut EnemyUnit, s: &FieldStats, dt: f32) -> bool {
    // Suppression's reload is the duration of the effect. Even a slow
    // Disrupt starts its next pulse after maxDelay.
    let period = if s.kind == SUPPRESSION {
        s.duration
    } else {
        s.reload
    };
    let timer = &mut unit
        .ability_runtime
        .get_or_insert_with(Default::default)
        .timer;
    *timer += dt;
    if *timer >= period {
        *timer = 0.;
        true
    } else {
        false
    }
}

pub(crate) fn after_motion(world: &DynamicWorld, out: &dyn FrameEmit, u: &mut EnemyUnit) {
    let Some(state) = u
        .ability_runtime
        .as_mut()
        .filter(|a| a.pulse == Pulse::Motion)
    else {
        return;
    };
    state.pulse = Pulse::Idle;
    let mut runtime = **state;
    let Some(s) = fields(u.unit_type)
        .iter()
        .find(|s| matches!(s.kind, ENERGY | SUPPRESSION | STATUS))
    else {
        return;
    };
    // A controller can work on a detached snapshot. Consume the live
    // trigger before a target's destruction or a transport changes slots.
    {
        let Some(mut live) = world
            .enemies
            .get_mut(&u.id)
            .filter(|v| v.unit_type == u.unit_type && v.health > 0.)
        else {
            return;
        };
        let Some(state) = live
            .ability_runtime
            .as_mut()
            .filter(|a| a.pulse == Pulse::Motion)
        else {
            return;
        };
        state.pulse = Pulse::Idle;
    }
    match s.kind {
        STATUS => {
            runtime.pulse(world, u, s);
            if let Some(live) = world.enemies.get(&u.id) {
                u.statuses.clone_from(&live.statuses);
                u.status_effect = live.status_effect;
                u.status_duration = live.status_duration;
            }
        }
        SUPPRESSION => {
            suppress_at(world, u, s);
        }
        ENERGY => {
            energy::pulse(world, out, u, s);
        }
        _ => {}
    }
}

pub(super) fn activations(
    world: &DynamicWorld,
    kind: u8,
    dt: f32,
) -> Vec<(EnemyUnit, &'static FieldStats)> {
    let mut result = vec![];
    for id in world.updating_unit_ids() {
        let Some(mut u) = world.enemies.get_mut(&id).filter(|u| u.health > 0.) else {
            continue;
        };
        if let Some(s) = crate::game::abilities::field(u.unit_type, kind) {
            if due(&mut u, s, dt) {
                result.push((u.clone(), s));
            }
        }
    }
    result
}

pub(crate) fn decay(world: &DynamicWorld, dt: f32) -> bool {
    let changed = !world.heal_suppression.is_empty();
    if changed {
        world.heal_suppression.retain(|_, t| {
            *t -= dt;
            *t >= 0.
        });
    }
    changed
}

fn suppress_at(world: &DynamicWorld, u: &EnemyUnit, s: &FieldStats) -> bool {
    use crate::game::content::block_placement;
    let mut changed = false;
    let (x, y) = center(u, s);
    let duration = s.reload + 1.;
    super::super::targeting::visit_structures(world, |b| {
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
    changed
}

pub(crate) fn suppress(world: &DynamicWorld, delta: f32) -> bool {
    let dt = delta.max(0.);
    let mut changed = decay(world, dt);
    for (u, s) in activations(world, SUPPRESSION, dt) {
        changed |= suppress_at(world, &u, s);
    }
    changed
}
