//! Interactions with buildings already under a proposed footprint.
use super::*;
use crate::{
    game::content::{block_can_replace, block_health, block_placement, block_size, block_stats},
    network::outbound::FrameEmit,
};

pub(crate) fn break_allowed(world: &DynamicWorld, team: u8, pos: i32) -> bool {
    let (block, owner) = if let Some(t) = dynamic_at(world, pos) {
        (t.block, t.team)
    } else {
        (base_block(world, pos), effective_building_team(world, pos))
    };
    if block <= 0 || (owner != team && owner != 0) {
        return false;
    }
    let spec = block_placement(block);
    let rules = world.wave_rules.read();
    if !spec.breakable && !rules.allow_environment_deconstruct {
        return false;
    }
    if spec.privileged && !(rules.editor || rules.allow_edit_world_processors) {
        return false;
    }
    !matches!(block, 339..=344)
        || rules.editor
        || (rules.core_build_and_config && team_core_snapshot(world, owner).len() > 1)
}

fn base_rotation(world: &DynamicWorld, origin: i32) -> u8 {
    let (x, y) = (origin >> 16, i32::from(origin as i16));
    world
        .tile_data
        .get((y * world.width + x) as usize)
        .map_or(0, |d| d & 3)
}

/// A same-size replacement must cover the old center. For a larger
/// blueprint the complete bounds of every affected building must fit.
pub(super) fn fits(
    world: &DynamicWorld,
    team: u8,
    pos: i32,
    block: i16,
    rotation: u8,
    cells: &[i32],
) -> bool {
    let derelict = world.wave_rules.read().derelict_repair;
    let Some(&first) = cells.first() else {
        return false;
    };
    let Some(&last) = cells.last() else {
        return false;
    };
    let (left, bottom) = (first >> 16, i32::from(first as i16));
    let (right, top) = (last >> 16, i32::from(last as i16));
    for &key in cells {
        let (existing, origin, owner, old_rotation) = if let Some(t) = dynamic_at(world, key) {
            if is_construct_block(t.block)
                && t.position == pos
                && t.stored_amount == i32::from(block)
                && t.team == team
            {
                continue;
            }
            (t.block, t.position, t.team, t.rotation)
        } else {
            let base = base_block(world, key);
            if base == 0 {
                continue;
            }
            let origin = base_origin(world, key);
            let owner = effective_building_team(world, origin);
            (base, origin, owner, base_rotation(world, origin))
        };
        if existing == 0 {
            continue;
        }
        if owner != 0 && owner != team {
            return false;
        }
        let owned_build = block_stats(existing).has_building;
        if owner == 0 && !derelict && owned_build {
            return false;
        }
        let reclaim = owner == 0 && team != 0 && block == existing;
        if !reclaim
            && (!block_can_replace(block, existing)
                || (block == existing
                    && owned_build
                    && old_rotation == rotation
                    && block_placement(block).rotate))
        {
            return false;
        }
        let size = i32::from(block_size(existing));
        let min_x = (origin >> 16) - (size - 1) / 2;
        let min_y = i32::from(origin as i16) - (size - 1) / 2;
        if min_x < left || min_y < bottom || min_x + size - 1 > right || min_y + size - 1 > top {
            return false;
        }
    }
    true
}

/// Rotate or restore the existing instance before charging construction
/// materials. Cache the old inventory and health when promoting a map block.
pub(super) fn reuse(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: i32,
    team: u8,
    pos: i32,
    block: i16,
    rotation: u8,
) -> std::io::Result<bool> {
    let old = effective_block(world, pos);
    if old != block {
        if matches!(block, 339..=344) && matches!(old, 339..=344) {
            return cores::upgrade(world, out, unit, team, pos, block, rotation);
        }
        return Ok(false);
    }
    let owner = effective_building_team(world, pos);
    let reclaim = owner == 0
        && team != 0
        && block_placement(block).allow_repair
        && world.wave_rules.read().derelict_repair;
    if !(reclaim || owner == team && block_placement(block).quick_rotate) {
        return Ok(false);
    }
    if !world.tiles.contains_key(&pos) {
        let Some(cells) = block_footprint(world, pos, block) else {
            return Ok(false);
        };
        let base = world.base_buildings.remove(&pos).map(|(_, b)| b);
        let generation = crate::network::world::assign_new_building_generation(world, pos);
        let mut t = DynamicTile {
            position: pos,
            block,
            rotation,
            team: owner,
            enabled: true,
            occupied: cells.clone(),
            generation,
            health: block_health(block),
            shield: block_stats(block).shield_health,
            ..Default::default()
        };
        if let Some(b) = base {
            t.health = b.health;
            t.inventory = b.inventory;
        }
        world.tiles.insert(pos, t);
        for cell in cells {
            world.tile_footprint.insert(cell, pos);
        }
    }
    let Some(mut t) = world
        .tiles
        .get_mut(&pos)
        .filter(|t| t.team == owner && t.block == block)
    else {
        return Ok(false);
    };
    t.rotation = rotation;
    if reclaim {
        t.enabled = true;
    }
    drop(t);
    if reclaim {
        building_placement::change_building_team(world, pos, team);
    } else {
        building_placement::after_placement(world, pos, &[]);
    }
    let data = encode_begin_place_for_unit(unit, pos, block, rotation, team, &[0])?;
    out.broadcast_critical(frame_generated_packet(BEGIN_PLACE_PACKET_ID, &data, false)?);
    crate::network::buildings::plans::placed(world, team, pos, block);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    Ok(true)
}

/// An existing plan only remains actionable when it can redirect a
/// rotatable building or restore a derelict owned by no team.
pub(crate) fn pending(world: &DynamicWorld, team: u8, p: &UnitBuildPlan) -> bool {
    if p.breaking {
        return effective_block(world, p.position) != 0;
    }
    // The placement footprint reserves the destination block immediately.
    // A ConstructBuild at that position still needs its builder.
    let live = dynamic_at(world, p.position);
    if live
        .as_ref()
        .map_or_else(|| base_block(world, p.position), |t| t.block)
        != p.block
    {
        return true;
    }
    let (owner, rotation) = live.map(|t| (t.team, t.rotation)).unwrap_or_else(|| {
        (
            effective_building_team(world, p.position),
            base_rotation(world, p.position),
        )
    });
    (owner == 0 && team != 0) || (block_placement(p.block).rotate && rotation != p.rotation)
}

/// Collect all affected origins before removing any footprint. A large
/// site can take the place of several independent buildings at once.
pub(super) fn clear_covered(world: &DynamicWorld, cells: &[i32]) {
    let mut live = HashSet::new();
    let mut bases = HashSet::new();
    for &p in cells {
        if let Some(t) = dynamic_at(world, p) {
            if t.block != 0 || cells.contains(&t.position) {
                live.insert((t.position, t.block));
            }
        }
        if base_block(world, p) != 0 {
            bases.insert(base_origin(world, p));
        }
    }
    for (origin, block) in live {
        if block == 0 {
            world.tiles.remove(&origin);
        } else {
            building_placement::remove_building_from_world(world, origin);
        }
    }
    for origin in bases {
        world.base_buildings.remove(&origin);
        world.building_commands.remove(&origin);
    }
}

/// The unmodified map still contains these buildings. Keep one deletion
/// for each of their original centers across save, restart and late join.
pub(super) fn mark_vacant(world: &DynamicWorld, cells: &[i32]) {
    let mut originals = HashSet::new();
    for &p in cells {
        let original = base_block(world, p);
        if original == 0 {
            continue;
        }
        let origin = base_origin(world, p);
        if !originals.insert(origin) || dynamic_at(world, origin).is_some_and(|t| t.block != 0) {
            continue;
        }
        let occupied = block_footprint(world, origin, original).unwrap_or_else(|| vec![origin]);
        world.tiles.entry(origin).or_insert_with(|| DynamicTile {
            position: origin,
            occupied,
            health: f32::MAX,
            config: vec![0],
            ..Default::default()
        });
    }
}
