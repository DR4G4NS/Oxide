//! Repair and overdrive pulses use the same power and heat update as their
//! network state. A target's footprint contributes half its width to range.
use super::building_heal_suppressed;
use crate::game::{
    building::{projector, ProjectorStats},
    content::{block_health, block_placement, block_size},
    within,
};
use crate::network::{
    buildings::{
        construction::building_world_center,
        projector as state,
        snapshot::{dynamic_tile_health, is_core_block},
    },
    combat::heal_core_at,
    world::{team_core_snapshot, DynamicTile, DynamicWorld},
};
#[cfg(test)]
use std::collections::HashMap;

#[cfg(test)]
fn mender_spec(block: i16) -> Option<&'static ProjectorStats> {
    projector(block).filter(|s| s.mender)
}

struct Pulse {
    at: (f32, f32),
    team: u8,
    range: f32,
    efficiency: f32,
    strength: f32,
}

impl Pulse {
    fn covers(&self, pos: i32, block: i16) -> bool {
        if block <= 0 || block_placement(block).privileged {
            return false;
        }
        let (x, y) = building_world_center(pos, block);
        within(
            self.at.0,
            self.at.1,
            x,
            y,
            self.range + f32::from(block_size(block)) * 4.,
        )
    }
    fn heal(&self, max: f32) -> f32 {
        max * self.strength / 100. * self.efficiency
    }

    fn mend(&self, world: &DynamicWorld) {
        let mut any = false;
        for mut tile in world.tiles.iter_mut() {
            if tile.team != self.team
                || is_core_block(tile.block)
                || !self.covers(tile.position, tile.block)
                || building_heal_suppressed(world, tile.position, tile.block)
            {
                continue;
            }
            let max = block_health(tile.block);
            let hp = dynamic_tile_health(&tile);
            if hp < max - 0.001 {
                any = true;
                tile.health = (hp + self.heal(max)).min(max);
                world.strategy.health.mark_building(tile.position);
            }
        }
        // Map buildings are mirrored in the auxiliary base registry. Older
        // checkpoints can also contain buildings only in that registry.
        let keys: Vec<_> = world
            .base_buildings
            .iter()
            .filter(|b| {
                b.team == self.team
                    && !is_core_block(b.block)
                    && b.health < block_health(b.block) - 0.001
                    && self.covers(b.position, b.block)
            })
            .map(|b| b.position)
            .collect();
        for pos in keys {
            if world.tiles.contains_key(&pos) {
                continue;
            }
            if let Some(mut b) = world.base_buildings.get_mut(&pos) {
                if building_heal_suppressed(world, pos, b.block) {
                    continue;
                }
                let max = block_health(b.block);
                b.health = (b.health + self.heal(max)).min(max);
                any = true;
                world.strategy.health.mark_building(pos);
            }
        }
        let cores = team_core_snapshot(world, self.team);
        let mut heal_core = |pos, block, max| {
            if self.covers(pos, block) {
                any |= heal_core_at(world, self.team, pos, self.heal(max)).is_some();
            }
        };
        if cores.is_empty() && self.team == 1 {
            heal_core(world.core_position, 339, world.core_max_health);
        }
        for core in cores {
            heal_core(core.position, core.block, core.max_health);
        }
        if any {
            world.game_state.extras.destruction.lock().rand.next_float();
        }
    }

    fn boost(&self, world: &DynamicWorld, duration: f32) {
        for mut t in world.tiles.iter_mut() {
            if t.team == self.team
                && self.covers(t.position, t.block)
                && crate::game::content::block_stats(t.block).can_overdrive
            {
                t.modifiers
                    .apply_boost(self.strength * self.efficiency, duration);
            }
        }
    }
}

fn pulse(
    world: &DynamicWorld,
    key: i32,
    spec: &ProjectorStats,
    delta: f32,
    power: f32,
) -> Option<Pulse> {
    let suppressed = spec.mender && building_heal_suppressed(world, key, spec.block);
    let now = *world.game_state.simulation_time.read();
    let mut tile = world
        .tiles
        .get_mut(&key)
        .filter(|t| t.block == spec.block)?;
    sample(world, &mut tile, spec, delta, power, now, suppressed)
}

fn sample(
    world: &DynamicWorld,
    tile: &mut DynamicTile,
    spec: &ProjectorStats,
    delta: f32,
    power: f32,
    now: f32,
    suppressed: bool,
) -> Option<Pulse> {
    let cheat = world.wave_rules.read().team_rule(tile.team).cheat;
    state::initialize(tile, &world.game_state);
    if suppressed {
        let mut source = world.game_state.extras.destruction.lock();
        if f64::from(source.rand.next_float()) < 0.03 * f64::from(delta) {
            source.rand.next_float();
            source.rand.next_float();
        }
    }
    let (phase, efficiency) = state::update(tile, spec, delta, power, now, cheat, suppressed)?;
    Some(Pulse {
        at: building_world_center(tile.position, spec.block),
        team: tile.team,
        range: spec.range + phase * spec.phase_range_boost,
        efficiency,
        strength: spec.strength + phase * spec.phase_boost,
    })
}

pub(crate) fn in_flight(
    w: &DynamicWorld,
    t: &mut DynamicTile,
    spec: &ProjectorStats,
    delta: f32,
    center: (f32, f32),
) -> (f32, f32) {
    let now = *w.game_state.simulation_time.read();
    if let Some(mut p) = sample(w, t, spec, delta, t.power_stored, now, false) {
        p.at = center;
        p.fire(w, spec);
    }
    state::Projector::of(t).consumption.unwrap_or_default()
}

impl Pulse {
    fn fire(&self, w: &DynamicWorld, spec: &ProjectorStats) {
        if spec.mender {
            self.mend(w);
        } else {
            self.boost(w, spec.reload + 1.);
        }
    }
}

/// Run the pulse immediately, so subsequent buildings observe it in
/// this frame and earlier buildings keep their completed update.
pub(crate) fn advance(
    world: &DynamicWorld,
    key: i32,
    spec: &ProjectorStats,
    delta: f32,
    power: f32,
) {
    if let Some(p) = pulse(world, key, spec, delta, power) {
        p.fire(world, spec);
    }
}

#[cfg(test)]
pub(crate) fn simulate_menders(
    world: &DynamicWorld,
    delta: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter_map(|t| mender_spec(t.block).map(|s| (t.position, s)))
        .collect();
    keys.sort_unstable_by_key(|(key, _)| *key);
    let changed = !keys.is_empty();
    for (key, s) in keys {
        advance(
            world,
            key,
            s,
            delta,
            power.get(&key).copied().unwrap_or_default(),
        );
    }
    changed
}

#[cfg(test)]
pub(crate) fn simulate_overdrives(
    world: &DynamicWorld,
    delta: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut changed = false;
    let mut keys = Vec::new();
    for mut tile in world.tiles.iter_mut() {
        if tile.modifiers.editor_placed {
            continue;
        }
        if tile.modifiers.time_scale != 1. || tile.modifiers.remaining_ticks > 0. {
            tile.modifiers.update(delta);
            changed = true;
        }
        if let Some(s) = projector(tile.block).filter(|s| !s.mender) {
            keys.push((tile.position, s));
        }
    }
    keys.sort_unstable_by_key(|(k, _)| *k);
    for (key, s) in keys {
        advance(
            world,
            key,
            s,
            delta,
            power.get(&key).copied().unwrap_or_default(),
        );
        changed = true;
    }
    changed
}
