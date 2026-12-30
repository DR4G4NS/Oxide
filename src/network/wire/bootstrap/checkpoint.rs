//! The same materialization path serves startup and a named checkpoint.
//! Terrain is immutable after publication, so restoring over another roll
//! of the same map requires an entirely new candidate world.
use super::{apply_wave_rules_overrides, prepare_selected_round, Generation};
use crate::{
    network::{
        combat::enemy::hostile_unit_count,
        units::unit_order_has_active_rts_target,
        wire::persistence::{
            apply_loaded_team_cores, apply_loaded_team_items, apply_loaded_wave_rules,
            load_tiles_from,
        },
        world::{DynamicWorld, LoadedWorld, UnitAuthority, WorldStore},
    },
    state::{administration::Administration, game_state::GameState},
};
use std::{
    io::{Error, ErrorKind, Result},
    path::Path,
    sync::atomic::Ordering,
};
use tracing::info;

pub(super) mod maps;
pub(crate) use maps::{initial_map, retain_explicit_file};

pub(crate) fn startup(
    state: &GameState,
    template: Vec<u8>,
    name: String,
    save: &Path,
    source: Option<&[u8]>,
    admin: &Administration,
) -> Result<DynamicWorld> {
    let has_checkpoint = save.is_file();
    let map_size = source
        .map(crate::engine::save_io::SaveIO::read_meta)
        .transpose()?
        .map(|meta| (i32::from(meta.width), i32::from(meta.height)));
    let loaded = load_tiles_from(
        save,
        map_size,
        source.map(|b| (b, state.simulation_version)),
    )?;
    if let Some(saved) = &loaded.map_name {
        if saved != &name {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("save belongs to map '{saved}', selected map is '{name}'"),
            ));
        }
    } else if source.is_some() && has_checkpoint {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "legacy save has no map identity; use a new --save-file for the selected MSAV",
        ));
    }
    let generation = if has_checkpoint {
        loaded
            .terrain_seed
            .map_or(Generation::Raw, Generation::Replay)
    } else if source.is_some() {
        Generation::Fresh
    } else {
        Generation::Raw
    };
    let mode = maps::on_startup(state, &loaded, source)?;
    let world = prepare_selected_round(
        state,
        template,
        name,
        save.to_path_buf(),
        Some(mode),
        super::RoundInput::default(),
        generation,
    )?;
    if !has_checkpoint {
        if let Some(msav) = source {
            crate::engine::msav_roundtrip::apply_msav_entities(&world, msav)?;
            crate::network::combat::limits::native_caps(&world, &crate::network::outbound::NOOP);
            crate::network::combat::restore_falls(&world, None);
        }
    }
    let restart = !loaded.campaign.bases.is_empty();
    restore(&world, loaded, has_checkpoint, admin);
    if restart {
        let active_pads = super::campaign::has_powered_launch_pad(&world);
        world
            .game_state
            .extras
            .campaign
            .lock()
            .restart_freight(active_pads);
    }
    Ok(world)
}

fn restore(
    world: &DynamicWorld,
    loaded: LoadedWorld,
    has_checkpoint: bool,
    admin: &Administration,
) {
    if has_checkpoint {
        crate::network::wire::persistence::apply_loaded_tiles(world, &loaded);
        apply_loaded_team_cores(world, &loaded);
        apply_loaded_team_items(world, &loaded);
        apply_loaded_wave_rules(world, &loaded);
        if loaded.campaign.active.is_some() {
            *world.game_state.mode.write() = world.wave_rules.read().effective_mode();
        }
    }
    apply_wave_rules_overrides(world, admin);
    crate::network::buildings::construction::initialize_proximity(world);
    if has_checkpoint {
        if !loaded.terrain.site_order.is_empty() {
            if let Some(sites) = world.strategy.target_sites.write().as_mut() {
                if sites.resume(&loaded.terrain.site_order).is_none() {
                    tracing::warn!(
                        "Rebuilt building target order after a change in map membership"
                    );
                }
            }
        }
        *world.enemy_spawns.write() =
            super::generation::ordered_markers(world, &loaded.terrain.spawn_order);
    }
    if let Some(simulation_time) = loaded.simulation_time {
        world.game_state.simulation_time.restore(simulation_time);
    }
    crate::network::wire::persistence::apply_loaded_puddles(world, &loaded.puddles);
    crate::network::wire::persistence::apply_loaded_fires(world, &loaded.fires);
    if has_checkpoint {
        crate::network::wire::weather::restore_checkpoint(world, loaded.weather);
        *world.game_state.game_stats.write() = loaded.game_stats;
    }
    if let Some(items) = loaded.core_items {
        *world.game_state.core_items.write() = items;
    }
    if let Some(wave) = loaded.wave {
        world.game_state.wave.store(wave, Ordering::Relaxed);
    }
    if let Some(wave_time) = loaded.wave_time {
        *world.game_state.wave_time.write() = wave_time;
    }
    for enemy in loaded.enemies {
        // A persisted player controller references a session-local ID.
        // No sessions exist at startup, so restore the unit's own AI.
        let stale_player = matches!(enemy.authority, UnitAuthority::Player { .. });
        world.next_enemy_id.store(
            world
                .next_enemy_id
                .load(Ordering::Relaxed)
                .max(enemy.id.saturating_add(1)),
            Ordering::Relaxed,
        );
        let enemy_id = enemy.id;
        world.enemies.insert(enemy_id, enemy);
        if stale_player {
            crate::network::units::reset_unit_authority(world, enemy_id);
        }
        world.register_unit_group(enemy_id);
    }
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    for player in loaded.players {
        world.player_profiles.insert(player.uuid.clone(), player);
    }
    for command in loaded.building_commands {
        world.building_commands.insert(command.position, command);
    }
    for order in loaded.unit_orders {
        world.unit_orders.insert(order.unit_id, order);
    }
    // P0-01: checkpoints written before the authority field existed load
    // units as DefaultAi; persisted ACTIVE RTS commands must keep Command
    // authority. Default orders without targets stay at the unit default.
    let rts_commanded: Vec<i32> = world
        .unit_orders
        .iter()
        .filter(|order| unit_order_has_active_rts_target(order.value()))
        .map(|order| *order.key())
        .collect();
    for unit_id in rts_commanded {
        if let Some(mut unit) = world.enemies.get_mut(&unit_id) {
            if unit.authority == UnitAuthority::DefaultAi {
                unit.authority = UnitAuthority::Command;
            }
        }
    }
    if crate::network::core_inventory::normalize_loaded_inventories(
        world,
        loaded.core_team_order.is_some(),
    ) {
        info!("Clamped persisted core inventory to the loaded core topology");
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
    if has_checkpoint {
        for entry in loaded.launches {
            world
                .next_enemy_id
                .fetch_max(entry.id + 1, Ordering::Relaxed);
            crate::network::simulation::campaign::add_launch(world, entry);
        }
        *world.game_state.extras.pending_cap_deaths.lock() = loaded.pending_cap_deaths;
        world.restore_payload_ids();
        crate::network::combat::restore_falls(world, Some(loaded.falls));
        if let Some(combat) = loaded.combat {
            combat.restore_world(world, loaded.driver_bolts);
        } else {
            crate::network::combat::bolts::restore_driver_bolts(world, loaded.driver_bolts);
        }
        world.restore_assembler_drones(loaded.assembler_drones);
        *world.team_build_plans.write() = loaded.team_build_plans;
        if let Some(groups) = loaded.entity_groups {
            // Live units, launch packets and held cargo may already have
            // reserved a higher ID when reading an older checkpoint.
            world
                .next_enemy_id
                .fetch_max(groups.next_id, Ordering::Relaxed);
            world.strategy.synced.restore(groups);
        }
    }
    // Only materialized ConstructBlocks carry resumable work. Never
    // restore a builder session or continue construction on its own.
    if has_checkpoint {
        *world.strategy.markers.write() = loaded.markers;
    }
    if let Some(fog) = loaded.static_fog {
        *world.strategy.fog.write() = fog;
    }
    crate::network::fog::update(world, 3.);
    crate::network::simulation::remaining::restore_pending_from_construct(world);
}

pub(crate) fn slot(store: &WorldStore, path: &Path, admin: &Administration) -> Result<()> {
    let _boundary = store.transition.lock();
    let old = store.load();
    let saved = crate::network::wire::persistence::decode_checkpoint(&std::fs::read(path)?)?;
    let maps::SlotMap {
        name,
        template,
        size,
        source,
    } = maps::slot_map(&old, path, &saved)?;
    let loaded = crate::network::wire::persistence::materialize_checkpoint(
        saved,
        size,
        source
            .as_deref()
            .map(|b| (b, old.game_state.simulation_version)),
    )?;
    drop(source);
    let mode = loaded
        .map_start
        .map(|start| start.mode)
        .unwrap_or_else(|| *old.game_state.mode.read());
    let state = super::staged_state(&old.game_state);
    if loaded.campaign.active.is_none() {
        *state.extras.map_base.lock() = loaded
            .map_start
            .map(|start| start.base)
            .or_else(|| *old.game_state.extras.map_base.lock());
    }
    *state.mode.write() = mode;
    *state.map_name.write() = name.clone();
    let candidate = prepare_selected_round(
        &state,
        template,
        name,
        old.save_path.clone(),
        Some(mode),
        super::RoundInput::default(),
        loaded
            .terrain_seed
            .map_or(Generation::Raw, Generation::Replay),
    )?;
    if (candidate.width, candidate.height) != size {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "save slot has different map dimensions",
        ));
    }
    restore(&candidate, loaded, true, admin);
    super::commit_round(store, &old, candidate, None)?;
    Ok(())
}

#[cfg(test)]
mod tests;
