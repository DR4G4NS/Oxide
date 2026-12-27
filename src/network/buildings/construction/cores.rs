//! Core upgrades complete during BeginPlace. The previous team's shared
//! stock pays once and the new building starts with full health.
use super::*;
use crate::{
    game::content::{block_health, block_requirements},
    network::{buildings::snapshot::is_core_block, outbound::FrameEmit},
};

pub(crate) fn register(world: &DynamicWorld, team: u8, position: i32, block: i16) {
    if !is_core_block(block) {
        return;
    }
    let health = block_health(block);
    register_team_core(
        world,
        team,
        TeamCore {
            position,
            block,
            health,
            max_health: health,
        },
    );
    crate::network::core_inventory::storage::core_added(world, team, position);
    if team == 1 && core_position_for_team(world, team) == position {
        *world.game_state.core_health.write() = health;
    }
}

pub(super) fn upgrade(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: BuilderRef,
    team: u8,
    position: i32,
    block: i16,
    rotation: u8,
) -> std::io::Result<bool> {
    let Some(occupied) = block_footprint(world, position, block) else {
        return Ok(false);
    };
    let (free, cost) = {
        let rules = world.wave_rules.read();
        (
            rules.infinite_resources || world.game_state.infinite_resources.load(Ordering::Relaxed),
            rules.build_cost_multiplier,
        )
    };
    if !free {
        let mut items = items_for_team_mut(world, team);
        for &(id, amount) in block_requirements(block) {
            if let Some(count) = items.get_mut(id) {
                *count = (*count - (amount as f32 * cost.max(0.)).round() as i32).max(0);
            }
        }
    }
    // CoreBlock.beforePlaceBegan snapshots the paid inventory. Replacing
    // the core may attach new storage, then placeBegan restores that snapshot.
    let paid = crate::network::economy::items_for_team(world, team);
    let generation = crate::network::world::assign_new_building_generation(world, position);
    replacement::clear_covered(world, &occupied);
    // The old CoreBuild leaves the ordered list before the new one joins.
    // On a multi-core map this can change the team's primary spawn.
    if let Some(old) = core_team_at_position(world, position) {
        let was_primary = old == 1 && core_position_for_team(world, old) == position;
        unregister_team_core(world, old, position);
        if was_primary {
            if let Some(other) = team_core_snapshot(world, old).first() {
                *world.game_state.core_health.write() = other.health;
            }
        }
    }
    for &key in &occupied {
        world.tile_footprint.insert(key, position);
    }
    world.tiles.insert(
        position,
        DynamicTile {
            position,
            block,
            team,
            occupied,
            generation,
            health: block_health(block),
            config: vec![0],
            ..Default::default()
        },
    );
    register(world, team, position, block);
    building_placement::after_placement(world, position, &[]);
    *items_for_team_mut(world, team) = paid;
    super::super::plans::placed(world, team, position, block);
    invalidate_navigation_for_block(world, block);
    {
        let mut stats = world.game_state.game_stats.write();
        stats.buildings_built += 1;
        crate::state::game_state::GameStats::bump_block(&mut stats.placed_block_count, block);
    }
    world.persistence_dirty.store(true, Ordering::Relaxed);
    let payload = encode_begin_place_for_unit(unit, position, block, rotation, team, &[0])?;
    out.broadcast_critical(frame_generated_packet(
        BEGIN_PLACE_PACKET_ID,
        &payload,
        false,
    )?);
    Ok(true)
}
