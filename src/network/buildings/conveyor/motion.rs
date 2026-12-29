//! UnitComp applies a belt's impulse after movement and before AI steering.
use super::{Belt, CONVEYOR_ITEM_SPACE};
use crate::{
    game::{content::block_stats, unit_types::unit_stats},
    network::{
        buildings::{construction::dynamic_at, stack},
        combat::world_to_tile,
        economy::{conveyor_rotates, normalized_conveyor_items, offset_position},
        units::unit_is_grounded,
        world::{DynamicTile, DynamicWorld, EnemyUnit},
    },
};

fn bend(w: &DynamicWorld, t: &DynamicTile) -> bool {
    // A single side inlet without a rear inlet forms a corner. On a
    // corner the queue starts blocking units 0.3 tiles earlier.
    let feeds = |direction: u8| {
        let Some(other) = dynamic_at(
            w,
            offset_position(t.position, t.rotation.wrapping_add(direction)),
        ) else {
            return false;
        };
        if other.team != t.team || !block_stats(other.block).output_items {
            return false;
        }
        let directional = if stack::is_stack(other.block) {
            stack::state(w, &other) != stack::UNLOAD
        } else {
            conveyor_rotates(other.block) && !matches!(other.block, 274..=276 | 280)
        };
        !directional || offset_position(other.position, other.rotation) == t.position
    };
    !feeds(2) && (feeds(1) != feeds(3))
}

impl Belt {
    pub(crate) fn clog(&mut self, w: &DynamicWorld, t: &DynamicTile, delta: f32) {
        let blocked = self.minimum < CONVEYOR_ITEM_SPACE
            || (self.minimum < CONVEYOR_ITEM_SPACE + 0.3 && bend(w, t));
        self.accumulate_clog(blocked, delta);
    }

    pub(crate) fn accumulate_clog(&mut self, blocked: bool, delta: f32) {
        self.clog_heat = if blocked {
            (self.clog_heat + (1. / 60.) * delta).min(1.)
        } else {
            0.
        };
    }
}

pub(crate) fn push(w: &DynamicWorld, u: &mut EnemyUnit, dt: f32) {
    if !unit_is_grounded(u.elevation) || unit_stats(u.unit_type).is_none_or(|s| s.hovering) {
        return;
    }
    let x = world_to_tile(u.x);
    let y = world_to_tile(u.y);
    if !(0..w.width).contains(&x) || !(0..w.height).contains(&y) {
        return;
    }
    let pos = (x << 16) | y;
    let Some(t) = w.tiles.get(&pos).filter(|t| t.enabled) else {
        return;
    };
    let Some(spec) =
        crate::game::building::transport_version(t.block, w.game_state.simulation_version)
            .filter(|q| q.push_units)
    else {
        return;
    };
    let belt = Belt::live(&t);
    if belt.is_some_and(|q| q.clog_heat > 0.5) {
        return;
    }
    let count = if belt.is_some() {
        t.conveyor_items.len()
    } else {
        normalized_conveyor_items(&t).len()
    };
    let (age, dir, scale) = (t.generation, t.rotation % 4, t.modifiers.time_scale);
    drop(t);
    w.game_state.extras.buildings.lock().wake(pos, age);
    if count as f32 * CONVEYOR_ITEM_SPACE >= 0.9 {
        return;
    }

    let forward = spec.speed * 8. * 55.;
    let center = |d: f32| {
        if d.abs() < 1. {
            0.
        } else {
            (d / 3.).clamp(-0.1, 0.1)
        }
    };
    let (fx, fy) = match dir {
        0 => (forward, center(y as f32 * 8. - u.y)),
        1 => (center(x as f32 * 8. - u.x), forward),
        2 => (-forward, center(y as f32 * 8. - u.y)),
        _ => (center(x as f32 * 8. - u.x), -forward),
    };
    let hit = u.hit_size();
    let mass = hit * hit * std::f32::consts::PI;
    let elapsed = dt * scale;
    u.velocity_x += fx * elapsed / mass;
    u.velocity_y += fy * elapsed / mass;
}
