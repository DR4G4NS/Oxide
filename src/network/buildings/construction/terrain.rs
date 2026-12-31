//! Instant editor blocks change a tile layer directly. They never reserve
//! a construction footprint, charge a core or create a building proxy.
pub(crate) mod sector;
use super::*;
use crate::{
    game::content::{block_navigation, block_placement, ore_drop},
    network::{
        combat::{floor_at_tile, overlay_at_tile},
        outbound::FrameEmit,
        units::mining::update_ore_index,
    },
};

pub(crate) fn block_changed(world: &DynamicWorld, cells: &[i32], block: i16) {
    sector::index(world, cells, block);
    update_ore_index(world, cells, block);
}

/// Reindex saved overrides after materializing a JSON checkpoint.
pub(crate) fn restored(world: &DynamicWorld, edits: &TerrainEdits) {
    if let Some(mask) = edits.indexed_metals {
        world.strategy.capture_floors.store(mask, Ordering::Relaxed);
        return;
    }
    for &(p, _) in &edits.floors {
        sector::index(world, &[p], effective_block(world, p));
    }
}

fn coords(pos: i32) -> (i32, i32) {
    (pos >> 16, i32::from(pos as i16))
}

fn update_data(world: &DynamicWorld, pos: i32, edit: impl FnOnce(&mut [u8; 6])) {
    let (x, y) = coords(pos);
    let mut data = world
        .game_state
        .extras
        .terrain_data
        .entry(pos)
        .or_insert_with(|| TerrainEdits::base_data(world, (y * world.width + x) as usize));
    edit(&mut data);
}

pub(super) fn default_color(world: &DynamicWorld, pos: i32) {
    update_data(world, pos, |d| {
        if d[2..] == [0; 4] {
            d[2..].fill(255);
        }
    });
}

pub(crate) fn overlay(world: &DynamicWorld, pos: i32, block: i16) {
    let (x, y) = coords(pos);
    let previous = overlay_at_tile(world, x, y);
    if previous == block {
        return;
    }
    world.game_state.extras.overlay_overrides.insert(pos, block);
    // WaveSpawner uses an unordered Arc Seq. Removing a marker moves
    // the last point to its slot and changes the next wave's RNG order.
    if previous == 1 || block == 1 {
        let point = (x as i16, y as i16);
        let mut markers = world.enemy_spawns.write();
        if previous == 1 {
            if let Some(i) = markers.iter().position(|&p| p == point) {
                markers.swap_remove(i);
            }
        } else {
            markers.push(point);
        }
    }
    update_ore_index(world, &[pos], effective_block(world, pos));
}

pub(crate) fn floor(world: &DynamicWorld, pos: i32, block: i16) {
    world.game_state.extras.floor_overrides.insert(pos, block);
    if block == 159 {
        default_color(world, pos);
    }
    update_ore_index(world, &[pos], effective_block(world, pos));
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
}

fn wall_ore(block: i16) -> bool {
    ore_drop(block).is_some_and(|ore| ore.wall_ore)
}

pub(super) fn permitted(world: &DynamicWorld, team: u8, p: &UnitBuildPlan) -> bool {
    let pos = p.position;
    if p.block == 0 || !world.wave_rules.read().editor || !valid_build_position(world, pos) {
        return false;
    }
    let (x, y) = coords(pos);
    let spec = block_navigation(p.block);
    if spec.overlay {
        let old = overlay_at_tile(world, x, y);
        return old != p.block
            && (p.block != 3 || old != 0)
            && (!wall_ore(p.block) || block_navigation(effective_block(world, pos)).solid);
    }
    if spec.floor {
        return floor_at_tile(world, x, y) != p.block;
    }
    if p.block == 2 && effective_block(world, pos) == 0 {
        return false;
    }
    block_footprint(world, pos, p.block).is_some_and(|cells| {
        sites::terrain(world, team, p.block, pos, p.rotation, &cells)
            && replacement::fits(world, team, pos, p.block, p.rotation, &cells)
    })
}

fn integer(config: &[u8]) -> Option<i32> {
    let [1, a, b, c, d] = *config else {
        return None;
    };
    Some(i32::from_be_bytes([a, b, c, d]))
}

pub(super) fn place(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    builder: BuilderRef,
    team: u8,
    p: &UnitBuildPlan,
) -> std::io::Result<()> {
    let pos = p.position;
    let block = p.block;
    let payload = encode_begin_place_for_unit(builder, pos, block, p.rotation, team, &p.config)?;
    let begin = frame_generated_packet(BEGIN_PLACE_PACKET_ID, &payload, false)?;
    let spec = block_navigation(block);
    let old = effective_block(world, pos);
    if spec.floor && old != 0 && block_placement(old).always_replace {
        replacement::set_block(world, pos, 0, 0, 0);
    }
    if spec.overlay {
        overlay(world, pos, if block == 3 { 0 } else { block });
    } else if spec.floor {
        floor(world, pos, block);
    } else if block == 2 {
        replacement::set_block(world, pos, 0, 0, 0);
        let (x, y) = coords(pos);
        if wall_ore(overlay_at_tile(world, x, y)) {
            overlay(world, pos, 0);
        }
    } else {
        replacement::set_block(world, pos, block, team, 0);
    }
    let value = integer(&p.config);
    match block {
        159 | 160 => {
            if let Some(color) = value {
                update_data(world, pos, |d| d[2..].copy_from_slice(&color.to_be_bytes()));
            }
        }
        161 | 162 => update_data(world, pos, |d| {
            d[1] = (value.unwrap_or_default() as u8 & 63) | (p.rotation << 6);
        }),
        163 | 164 => {
            if let Some(glyph) = value {
                update_data(world, pos, |d| d[1] = glyph as u8);
            }
        }
        _ => {}
    }
    world.persistence_dirty.store(true, Ordering::Relaxed);
    // BlockBuildEnd records tile.block() after placeEnded, which may
    // still be a building on top of a replaced floor or overlay.
    let placed = effective_block(world, pos);
    crate::network::buildings::plans::placed(world, team, pos, placed);
    super::placed_block(world, builder, team, pos, placed);
    out.broadcast_critical(begin);
    Ok(())
}
