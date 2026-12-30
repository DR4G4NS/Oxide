//! A processor can still hold an object the Arc pool did not keep.
//! Collect only the handles, without cloning executors, mounts or cargo.
use super::DynamicWorld;
use crate::{
    logic::LObject,
    network::world::{CarriedPayload, EnemyUnit},
    state::weapons::Armament,
};
use std::collections::HashSet;

fn mounts(seen: &mut HashSet<i32>, arm: &Armament) {
    seen.extend(arm.mounts.iter().filter_map(|m| m.logic_bullet));
}

fn passenger(seen: &mut HashSet<i32>, unit: &EnemyUnit) {
    seen.extend(unit.carried_logic_bullet());
    if let Some(arm) = unit.carried_armament() {
        mounts(seen, arm);
    }
    for child in &unit.payloads {
        cargo(seen, child);
    }
}

fn cargo(seen: &mut HashSet<i32>, payload: &CarriedPayload) {
    match payload {
        CarriedPayload::Unit(unit) => passenger(seen, unit),
        CarriedPayload::Build(build) => {
            if let Some(child) = build.tile.payload.as_deref() {
                cargo(seen, child);
            }
        }
    }
}

pub(super) fn collect(world: &DynamicWorld) {
    let mut seen = HashSet::new();
    for state in &world.logic_executors {
        for v in &state.vars {
            if let LObject::Bullet(id) = v.obj() {
                seen.insert(*id);
            }
        }
    }
    let extras = &world.game_state.extras;
    for c in &extras.logic_controls {
        seen.extend(c.aim.and_then(|a| a.bullet));
    }
    for arm in &extras.weapons {
        mounts(&mut seen, &arm);
    }
    // A stowed controller is outside the live maps until discharge.
    for unit in &world.enemies {
        passenger(&mut seen, &unit);
    }
    for p in &world.players {
        for child in &p.payloads {
            cargo(&mut seen, child);
        }
    }
    for p in &world.player_profiles {
        for child in &p.payloads {
            cargo(&mut seen, child);
        }
    }
    for tile in &world.tiles {
        if let Some(payload) = tile.payload.as_deref() {
            cargo(&mut seen, payload);
        }
    }
    let mut effects = extras.destruction.lock();
    for f in &effects.wrecks {
        passenger(&mut seen, &f.unit);
    }
    effects.timers.references.retain_discarded(&seen);
}
