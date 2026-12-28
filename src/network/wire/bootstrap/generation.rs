//! A map can run world scripts between editor passes. Each following
//! filter sees the layers produced by the preceding script, including
//! synthetic buildings. Save these changes through normal game edits.
use crate::{
    engine::{
        arc_rand::ArcRand,
        map_filters::Generated,
        world_stream::{inspect_map, NetworkMap},
    },
    logic::{ExecutorState, WorldView},
    network::{
        buildings::construction::{project_world, replacement},
        outbound::NOOP,
        units::mining::reload_ores,
        world::DynamicWorld,
    },
};
use std::io::Result;

/// WaveSpawner.reset scans only the overlay layer. The attack core
/// collection can change without a world reload.
pub(crate) fn markers(world: &DynamicWorld) -> Vec<(i16, i16)> {
    let width = world.width as usize;
    let mut overlays = world.overlays.clone();
    for entry in world.game_state.extras.overlay_overrides.iter() {
        let p = *entry.key();
        let index = p as u16 as usize * width + (p as u32 >> 16) as usize;
        if let Some(overlay) = overlays.get_mut(index) {
            *overlay = *entry;
        }
    }
    overlays
        .into_iter()
        .enumerate()
        .filter_map(|(i, id)| (id == 1).then_some(((i % width) as i16, (i / width) as i16)))
        .collect()
}

/// A rule change or server checkpoint keeps the active sequence when
/// it still describes exactly the same set of markers. A stale or edited
/// list must never introduce a second origin or hide a valid one.
pub(crate) fn ordered_markers(world: &DynamicWorld, order: &[(i16, i16)]) -> Vec<(i16, i16)> {
    let live = markers(world);
    if order.len() == live.len() && order != live {
        let mut sorted = order.to_vec();
        sorted.sort_unstable_by_key(|&(x, y)| (y, x));
        if sorted == live {
            return order.to_vec();
        }
    }
    live
}

fn apply_changes(world: &mut DynamicWorld, before: NetworkMap, after: NetworkMap) {
    let width = world.width as usize;
    let extras = &world.game_state.extras;
    for i in 0..before.blocks.len() {
        let pos = ((i % width) as i32) << 16 | (i / width) as i32;
        if before.floors[i] != after.floors[i] {
            extras.floor_overrides.insert(pos, after.floors[i]);
        }
        if before.overlays[i] != after.overlays[i] {
            extras.overlay_overrides.insert(pos, after.overlays[i]);
        }
        if before.blocks[i] != after.blocks[i] {
            if !before.block_centers[i] && crate::game::content::is_core(before.blocks[i]) {
                continue;
            }
            replacement::set_block(world, pos, after.blocks[i], 0, 0);
        }
    }
    world.tile_data = after.tile_data;
    world.tile_extras = after.tile_extras;
    reload_ores(world);
}

pub(super) fn run_scripts(world: &mut DynamicWorld, generated: Generated) -> Result<()> {
    let mut random = ArcRand::from_state(generated.random.0, generated.random.1);
    for stage in generated.scripts {
        let view = WorldView {
            world,
            processor_pos: -1,
            out: &NOOP,
        };
        ExecutorState::run_map_filter(&view, &stage.code, stage.repeat);
        if stage.has_filters() {
            let before = inspect_map(&project_world(world)?.template)?;
            let mut after = before.clone();
            let teams = {
                let rules = world.wave_rules.read();
                [rules.default_team, rules.wave_team]
            };
            stage.advance(&mut after, teams, &mut random);
            apply_changes(world, before, after);
        } else {
            random.below(1_000_000_000);
        }
    }
    world.game_state.extras.take_calls();
    *world.enemy_spawns.write() = markers(world);
    Ok(())
}
