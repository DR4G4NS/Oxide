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
    let hostiles = crate::network::combat::enemy::sample_hostiles(world);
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
    crate::logic::roster::begin(world);
    let initial_hostiles = crate::network::combat::enemy::sample_hostiles(world);
    *world.strategy.frame_hostiles.lock() = Some(initial_hostiles);
    dirty |= crate::network::fog::update(world, delta);
    dirty |= campaign::advance(world, delta);
    dirty |= simulate_unit_collisions(world);
    dirty |= crate::network::units::interpolation::advance(world, std::time::Instant::now());
    crate::network::units::collision::sample_motion(world, delta);
    dirty |= crate::network::combat::mounts::advance_scheduled(world, out, delta);
    // The cut-off for spatial bullet queries comes between delayed
    // damage and the first shield update on a falling aircraft.
    dirty |= crate::network::combat::begin_unit_frame(world, out, delta);
    dirty |= crate::network::units::mining::advance_mining_transfers(world, delta);

    let power = if editing {
        None
    } else {
        dirty |= weather::schedule(world, delta);
        dirty |= teams::update(world, out);
        dirty |= objectives::advance(world, out, delta);
        dirty |= crate::network::economy::generators::run(world, out, delta);
        dirty |= simulate_reactors_with_network(world, out, delta);
        let power = update_power_network(world, delta);
        // P0-03 / P1-B1: LogicAI lease + processor validity — the Rust
        // counterpart of the timeout block at the top of
        // `LogicAI.updateMovement` (LogicAI.java:59-64). Runs before the
        // unit movement pass so an invalid/ expired lease never moves.
        dirty |= simulate_logic_control_leases(world, delta);

        Some(power)
    };
    // P1-06: Java `Logic.updateEntities` runs `Groups.unit.update()`
    // before `Groups.build.update()`. Allied movement therefore uses
    // last tick's `ucontrol` / CommandAI orders; this tick's logic
    // processors assign the next tick's destination.
    if !editing {
        dirty |= crate::network::economy::payload::flight::pilots(world, delta);
    } else {
        dirty |= simulate_all_unit_statuses(world, out, delta);
        dirty |= crate::network::economy::payload::flight::tick(world, delta);
        // Core ships can still finish a descent while editing.
        dirty |= crate::network::combat::update_unit_group(world, out, delta, |_| {});
    }
    // Only the bullets present at the start of physics can be
    // intercepted. Unit fields and weapon mounts precede buildings.
    dirty |= crate::network::units::mining::player::simulate(world, out, delta);
    let (enemy_dirty, destroyed_buildings, health_updates) = if editing {
        dirty |= simulate_controlled_unit_weapons(world, out, delta);
        simulate_waves_and_enemies(world, out, delta)
    } else {
        super::waves::live(world, out, delta)
    };
    dirty |= enemy_dirty;

    if !editing {
        dirty |= simulate_logic(world, out, delta);
    }
    if world.game_state.rules_dirty.swap(false, Ordering::Relaxed) {
        let json = crate::engine::msav_roundtrip::rules_json_from_world(world);
        if let Ok(frame) = crate::network::wire::encode::encode_set_rules_frame(&json) {
            out.broadcast(frame);
        }
    }

    if let Some(supply) = &power {
        dirty |= buildings_and_projectiles(world, out, delta, supply);
    } else {
        dirty |= remaining::emit_calls(world, out);
    }
    dirty |= if editing {
        simulate_player_combat(world, out, delta)
    } else {
        crate::network::combat::finish_player_combat(world, out, delta, false)
    };

    if !editing {
        dirty |= simulate_auto_doors(world, out);
    }
    // Share the construction lock with plan receipt and save capture
    // without holding it over movement, power or building updates.
    {
        let _construction = world.persistence_lock.lock();
        dirty |= simulate_constructions(world, out, delta);
        dirty |= simulate_breaks(world, out, delta);
    }
    dirty |= simulate_unit_elevation(world, delta);
    campaign::discoveries(world, out);
    crate::logic::roster::end(world);
    if check_outcome {
        outcome::finish(world, out, Some(initial_hostiles));
    }
    *world.strategy.frame_hostiles.lock() = None;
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
    dirty |= simulate_overdrives(world, delta, power);
    dirty |= crate::network::economy::simulate_shield_walls(world, delta, power);
    dirty |= update_liquid_network(world, out, delta, power);
    // P1: authoritative puddles (evaporation/spread/reactions) —
    // classId 13 writeSync is emitted separately; this tick is the
    // amount/spread pass. P1-14 then applies status/fire.
    dirty |= crate::network::buildings::spills::tick(world, out, delta);
    dirty |= crate::network::economy::simulate_puddle_tile_effects(world, delta);
    let (fire_changed, puddle_destroyed) =
        crate::network::economy::simulate_fires(world, out, delta);
    dirty |= fire_changed;
    for position in puddle_destroyed {
        if let Ok(frame) = encode_build_destroyed_frame(position) {
            out.broadcast(frame);
        }
    }
    dirty |= crate::network::buildings::payload_source::advance(world, out, delta);
    dirty |= simulate_payload_conveyors(world, out, delta);
    dirty |= simulate_payload_mass_drivers(world, out, delta, power);
    dirty |= simulate_payload_loaders(world, out, delta, power);
    dirty |= simulate_payload_deconstructors(world, out, delta, power);
    dirty |= simulate_payload_constructors(world, out, delta, power);
    dirty |= simulate_mass_drivers(world, delta, power);
    dirty |= crate::network::economy::heat::advance(world, out, delta, power);
    dirty |= simulate_unit_factories(world, out, delta, power);
    dirty |= simulate_reconstructors(world, out, delta, power);
    dirty |= simulate_menders(world, delta, power);
    dirty |= simulate_repair_and_cargo(world, out, delta, power);
    // Production samples the newly assigned formation after the drone update.
    dirty |= simulate_erekir_assemblers(world, out, delta, power);
    dirty |= simulate_radars(world, delta, power);
    dirty |= simulate_regen_projectors(world, delta, power);
    dirty |=
        crate::network::buildings::activity::simulate_active_buildings(world, out, delta, power);
    dirty |= crate::network::simulation::remaining::simulate_remaining(world, out, delta, power);
    dirty |= simulate_shockwave_towers(world, out, delta, power);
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
