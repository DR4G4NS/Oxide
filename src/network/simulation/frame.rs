//! A simulation step independent of the real-time scheduler. The editor
//! advances players and the wave clock but skips autonomous entity groups.
use super::*;
use crate::network::outbound::FrameEmit;
use std::collections::HashMap;
type Power = HashMap<i32, f32>;

pub(crate) struct Step {
    pub changed: bool,
    pub power: Option<Power>,
    pub destroyed: Vec<i32>,
}

pub(crate) fn paused(world: &DynamicWorld, out: &dyn FrameEmit) {
    let hostiles = crate::network::combat::enemy::sample_hostiles(world, |_| {});
    outcome::check(world, out, Some(hostiles));
}

pub(crate) fn update(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> Step {
    // Logic samples this permission before any objective or processor can
    // change it. The resulting wave and core topology are checked last.
    let (editing, check_outcome) = {
        let r = world.wave_rules.read();
        (r.editor, !r.editor && r.can_game_over)
    };
    let mut dirty = world.persistence_dirty.swap(false, Ordering::Relaxed);
    crate::network::economy::regen::begin(world);
    crate::logic::roster::begin(world);
    let initial_hostiles = teams::sample(world);
    *world.strategy.frame_hostiles.lock() = Some(initial_hostiles);
    dirty |= crate::network::fog::update(world, delta);
    dirty |= campaign::advance_clock(world, delta);
    dirty |= simulate_unit_collisions(world);
    crate::network::units::interpolation::observe(world);
    crate::network::units::collision::sample_motion(world, delta);
    dirty |= crate::network::combat::mounts::advance_scheduled(world, out, delta);
    // The cut-off for spatial bullet queries comes between delayed
    // damage and the first shield update on a falling aircraft.
    dirty |= crate::network::combat::begin_unit_frame(world, out, delta);
    dirty |= crate::network::units::mining::advance_mining_transfers(world, delta);

    if !editing {
        dirty |= weather::schedule(world, delta);
        dirty |= teams::update(world, out);
        dirty |= objectives::advance(world, out, delta);
        // P0-03 / P1-B1: LogicAI lease + processor validity — the Rust
        // counterpart of the timeout block at the top of
        // `LogicAI.updateMovement` (LogicAI.java:59-64). Runs before the
        // unit movement pass so an invalid/ expired lease never moves.
        dirty |= simulate_logic_control_leases(world, delta);
    }
    // Remote input latched the trigger against the previous height.
    // Groups.player now updates lift before weather and Groups.unit.
    dirty |= super::units::pilot_elevation(world, delta);
    // P1-06: Java `Logic.updateEntities` runs `Groups.unit.update()`
    // before `Groups.build.update()`. Allied movement therefore uses
    // last tick's `ucontrol` / CommandAI orders; this tick's logic
    // processors assign the next tick's destination.
    if !editing {
        // Logic records environmental attributes before Groups.all.
        // Weather then applies impulses and statuses before Groups.unit.
        crate::network::economy::sample_environment(world);
        dirty |= super::environment::update(world, out, delta);
    } else {
        dirty |= simulate_all_unit_statuses(world, out, delta);
        // Core ships can still finish a descent while editing.
        let work = super::waves::player_work(world, out, delta);
        let mut active = false;
        dirty |= crate::network::combat::update_unit_group(world, out, delta, |id| {
            if let Some(p) = work(id) {
                super::units::controlled_turn(world, out, delta, p);
                active = true;
            } else if world.enemies.get(&id).is_some_and(|u| u.spawned_by_core) {
                active |= crate::network::economy::payload::flight::pilot(world, out, id, delta);
            }
        });
        dirty |= active;
    }
    // Only the bullets present at the start of physics can be
    // intercepted. Unit fields and weapon mounts precede buildings.
    let (enemy_dirty, destroyed_buildings, health_updates) = if editing {
        simulate_waves_and_enemies(world, out, delta)
    } else {
        super::waves::live(world, out, delta)
    };
    dirty |= enemy_dirty;

    // Share the construction lock with plan receipt and save capture
    // without holding it over movement, power or building updates.
    {
        let _construction = world.persistence_lock.lock();
        dirty |= crate::network::buildings::construction::advance_sites(world, out, delta);
        dirty |= simulate_breaks(world, out, delta);
    }

    // PowerGraphUpdater runs between units and buildings. Production and
    // consumer admission come from the preceding building pass.
    let power = (!editing).then(|| crate::network::economy::advance_grid(world, delta));
    if let Some(supply) = &power {
        dirty |= buildings_and_projectiles(world, out, delta, supply);
    } else {
        dirty |= remaining::emit_calls(world, out);
    }
    if world.game_state.rules_dirty.swap(false, Ordering::Relaxed) {
        let json = crate::engine::msav_roundtrip::rules_json_from_world(world);
        if let Ok(frame) = crate::network::wire::encode::encode_set_rules_frame(&json) {
            out.broadcast(frame);
        }
    }

    dirty |= if editing {
        simulate_player_combat(world, out, delta)
    } else {
        crate::network::combat::finish_player_combat(world, out, delta, false)
    };

    campaign::discoveries(world, out);
    crate::logic::roster::end(world);
    if check_outcome {
        outcome::finish(world, out, Some(initial_hostiles));
    }
    *world.strategy.frame_hostiles.lock() = None;
    *world.strategy.frame_environment.lock() = None;
    for (position, _) in health_updates {
        world.strategy.health.mark_building(position);
    }

    Step {
        changed: dirty,
        power,
        destroyed: destroyed_buildings,
    }
}

fn buildings_and_projectiles(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
    power: &Power,
) -> bool {
    let mut dirty = false;
    dirty |= prune_tethers(world, out);
    dirty |=
        crate::network::buildings::activity::simulate_active_buildings(world, out, delta, power);
    dirty |= crate::network::simulation::remaining::simulate_remaining(world, out, delta);
    // P1-B2: Java runs `Groups.bullet.update/collide` after all unit
    // updates; bullet-applied statuses must not affect movement/weapons
    // until the following tick's StatusComp pass.
    dirty |= simulate_shock_mines(world, out, delta);
    dirty |= simulate_projectiles(world, out, delta);

    dirty
}

impl DynamicWorld {
    /// Logic.updateEntities narrows only the unit update pass. Uncontrolled
    /// units remain present in snapshots, collisions and target queries.
    pub(crate) fn updating_unit_ids(&self) -> Vec<i32> {
        let mut ids = self.active_unit_ids();
        if self.wave_rules.read_recursive().editor && !ids.is_empty() {
            let controlled: std::collections::HashSet<_> = self
                .player_sessions
                .iter()
                .filter_map(|s| s.controlled_unit.standard_id())
                .collect();
            ids.retain(|id| {
                controlled.contains(id) || self.enemies.get(id).is_some_and(|u| u.spawned_by_core)
            });
        }
        ids
    }
}
