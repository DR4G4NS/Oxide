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

// A map-only building needs a persistent tile to retain ownership or
// rotation across checkpoints. Keep its inventory and health intact.
fn materialize(world: &DynamicWorld, pos: i32, block: i16, owner: u8, rotation: u8) -> bool {
    if !world.tiles.contains_key(&pos) {
        let Some(cells) = block_footprint(world, pos, block) else {
            return false;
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
            if crate::game::turrets::combat_turret(block) {
                crate::network::buildings::turret::restore_base_ammo(&mut t, &b.inventory);
            } else {
                t.inventory = b.inventory;
            }
        }
        // Compact origins lack the projector clock. Draw it at creation,
        // before an active drill can consume the same random stream.
        crate::network::buildings::projector::initialize(&mut t, &world.game_state);
        world.tiles.insert(pos, t);
        for cell in cells {
            world.tile_footprint.insert(cell, pos);
        }
    }
    true
}

/// Run once while the loaded world is private. A compact legacy base
/// record is an ordinary building with local modules after migration.
/// Only an overlay may inherit a missing building. A complete snapshot
/// with no live tile or explicit origin must mask the original terrain.
pub(crate) fn reconcile_map_origins(world: &DynamicWorld, complete: bool) {
    for template in &world.base_building_templates {
        let pos = template.position;
        if world.tiles.contains_key(&pos) || !world.base_buildings.contains_key(&pos) {
            continue;
        }
        let blocked = complete
            || template
                .occupied
                .iter()
                .any(|&p| dynamic_at(world, p).is_some());
        if !blocked {
            if let Some(mut base) = world.base_buildings.get_mut(&pos) {
                base.inventory.clone_from(&template.inventory);
            }
            if materialize(
                world,
                pos,
                template.block,
                template.team,
                base_rotation(world, pos),
            ) {
                continue;
            }
        }
        world.base_buildings.remove(&pos);
        mark_vacant(world, &template.occupied);
    }
}

pub(crate) fn change_controlled_team(world: &DynamicWorld, pos: i32, owner: u8, team: u8) {
    if owner == team {
        return;
    }
    let Some(block) = world
        .tiles
        .get(&pos)
        .map(|t| (t.block, t.team, t.health))
        .or_else(|| {
            world
                .base_buildings
                .get(&pos)
                .map(|b| (b.block, b.team, b.health))
        })
        .filter(|&(_, t, health)| t == owner && health > 0.)
        .map(|(block, _, _)| block)
    else {
        return;
    };
    if materialize(world, pos, block, owner, base_rotation(world, pos)) {
        building_placement::change_building_team(world, pos, team);
    }
}

/// Rotate or restore the existing instance before charging construction
/// materials. Cache the old inventory and health when promoting a map block.
pub(super) fn reuse(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: BuilderRef,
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
    if !materialize(world, pos, block, owner, rotation % 4) {
        return Ok(false);
    }
    let Some(mut t) = world
        .tiles
        .get_mut(&pos)
        .filter(|t| t.team == owner && t.block == block)
    else {
        return Ok(false);
    };
    // Build.beginPlace in 160.5 assigns the requested signed byte
    // verbatim during derelict repair. A quick rotate always wraps.
    t.rotation = if reclaim
        && world.game_state.simulation_version == crate::compat_target::SimulationVersion::Previous
    {
        rotation
    } else {
        rotation % 4
    };
    if reclaim {
        t.enabled = true;
        drop(t);
        building_placement::change_building_team(world, pos, team);
        build_end(world, unit, team, block, false);
    } else {
        let rotated = t.clone();
        drop(t);
        building_placement::after_rotation(world, &rotated);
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
    let requested = block_placement(p.block);
    if requested.instant_build && !requested.rotate {
        let layer = crate::game::content::block_navigation(p.block);
        let (x, y) = (p.position >> 16, i32::from(p.position as i16));
        return if layer.overlay {
            crate::network::combat::overlay_at_tile(world, x, y) != p.block
        } else if layer.floor {
            crate::network::combat::floor_at_tile(world, x, y) != p.block
        } else {
            effective_block(world, p.position) != p.block
        };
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

fn mark_empty_cell(world: &DynamicWorld, pos: i32) {
    if world.tile_footprint.contains_key(&pos) {
        return;
    }
    world.tiles.entry(pos).or_insert_with(|| DynamicTile {
        position: pos,
        occupied: vec![pos],
        config: vec![0],
        health: f32::MAX,
        ..Default::default()
    });
}

/// A smaller replacement can consume the center that masked all of a
/// map building's old cells. Preserve the uncovered part as individual
/// overrides, leaving newer structures and their links alone.
fn consume_marker(world: &DynamicWorld, origin: i32, cells: &[i32]) {
    let Some((_, empty)) = world.tiles.remove_if(&origin, |_, t| t.block == 0) else {
        return;
    };
    if let Some(removed) = world.strategy.indexed_deletions.write().as_mut() {
        for old in &empty.occupied {
            if removed.get(old) == Some(&origin) {
                removed.remove(old);
            }
        }
    }
    for p in empty.occupied {
        if !cells.contains(&p) && base_block(world, p) != 0 {
            mark_empty_cell(world, p);
        }
    }
}

/// Collect all affected origins before removing any footprint. A large
/// site can take the place of several independent buildings at once.
pub(in crate::network::buildings) fn clear_covered(world: &DynamicWorld, cells: &[i32]) {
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
            consume_marker(world, origin, cells);
        } else {
            building_placement::remove_building_from_world(world, origin);
        }
    }
    for origin in bases {
        building_placement::retire_base_building(world, origin);
        world.building_commands.remove(&origin);
    }
}

/// The unmodified map still contains these buildings. Keep one deletion
/// for each of their original centers across save, restart and late join.
pub(in crate::network::buildings) fn mark_vacant(world: &DynamicWorld, cells: &[i32]) {
    let mut originals = HashSet::new();
    for &p in cells {
        let original = base_block(world, p);
        if original == 0 {
            continue;
        }
        let origin = base_origin(world, p);
        if let Some(tile) = dynamic_at(world, origin) {
            if tile.block != 0 || !tile.occupied.contains(&p) {
                mark_empty_cell(world, p);
                continue;
            }
        }
        if !originals.insert(origin) {
            continue;
        }
        let occupied = block_footprint(world, origin, original).unwrap_or_else(|| vec![origin]);
        super::index_deletion(world, origin, &occupied);
        world.tiles.entry(origin).or_insert_with(|| DynamicTile {
            position: origin,
            occupied,
            health: f32::MAX,
            config: vec![0],
            ..Default::default()
        });
    }
}

/// Direct Tile.setBlock from a world processor. A different block or team
/// creates a fresh building, even when the previous one shares its origin.
pub(crate) fn set_block(
    world: &DynamicWorld,
    pos: i32,
    block: i16,
    team: u8,
    rotation: u8,
) -> Option<()> {
    install(world, pos, block, team, rotation, false)
}

/// SetTile recreates even an identical instance. The world processor
/// setblock instruction, by contrast, skips that placement entirely.
pub(crate) fn set_network_block(world: &DynamicWorld, pos: i32, block: i16, team: u8) {
    install(world, pos, block, team, 0, true);
}

fn install(
    world: &DynamicWorld,
    pos: i32,
    block: i16,
    team: u8,
    rotation: u8,
    force: bool,
) -> Option<()> {
    let owner = replace(world, pos, block, team, rotation, force)?;
    // A team can still have loadout items in an old checkpoint
    // without any core. Network creation starts an empty module.
    if force && crate::game::content::is_core(block) && team_core_snapshot(world, owner).is_empty()
    {
        crate::network::economy::inventory::items_for_owner_mut(world, owner).fill(0);
    }
    if block == 160 {
        terrain::default_color(world, pos);
    }
    building_placement::after_creation(world, pos, &[]);
    if super::super::power::is_power_node(block) {
        super::super::power::sync_node_config_with_links(world, pos);
    }
    cores::register(world, owner, pos, block);
    Some(())
}

/// A recovered building keeps its modules. Register its new footprint and
/// proximity without running placement autolinks against the other ruins.
pub(crate) fn restore_ruin(world: &DynamicWorld, mut tile: DynamicTile) -> bool {
    let pos = tile.position;
    if replace(world, pos, tile.block, 0, tile.rotation, false).is_none() {
        return false;
    }
    building_placement::register(world, pos, &[]);
    let Some(mut placed) = world.tiles.get_mut(&pos) else {
        return false;
    };
    tile.generation = placed.generation;
    tile.occupied = std::mem::take(&mut placed.occupied);
    tile.team = 0;
    tile.enabled = false;
    tile.logic_control = None;
    *placed = tile;
    true
}

fn replace(
    world: &DynamicWorld,
    pos: i32,
    block: i16,
    team: u8,
    rotation: u8,
    force: bool,
) -> Option<u8> {
    let current = effective_block(world, pos);
    let current_team = if block_stats(current).has_building {
        effective_building_team(world, pos)
    } else {
        0
    };
    if !force && current == block && current_team == team {
        return None;
    }
    let stats = block_stats(block);
    let team = if stats.has_building {
        crate::game::content::block_navigation(block)
            .forced_team
            .unwrap_or(team)
    } else {
        0
    };
    // World logic may put an even-sized multiblock against a map edge.
    let cells = block_footprint(world, pos, block).unwrap_or_else(|| {
        let size = i32::from(block_size(block)).max(1);
        let offset = -(size - 1) / 2;
        let mut clipped = Vec::new();
        for dy in 0..size {
            for dx in 0..size {
                let (x, y) = (
                    (pos >> 16) + offset + dx,
                    i32::from(pos as i16) + offset + dy,
                );
                if (0..world.width).contains(&x) && (0..world.height).contains(&y) {
                    clipped.push((x << 16) | y);
                }
            }
        }
        clipped
    });
    let mut retired = Vec::new();
    let mut affected = cells.clone();
    for &p in &cells {
        if let Some(tile) = dynamic_at(world, p).filter(|t| t.block != 0) {
            if retired
                .iter()
                .any(|&(position, _, _)| position == tile.position)
            {
                continue;
            }
            affected.extend_from_slice(&tile.occupied);
            retired.push((tile.position, tile.team, tile.block));
        }
    }
    for &(origin, owner, old) in &retired {
        if world.pending_builds.remove(&origin).is_some() {
            remove_team_plan(world, owner, (origin >> 16) as i16, origin as i16);
        }
        world.pending_breaks.remove(&origin);
        if crate::game::content::is_core(old) {
            crate::network::core_inventory::storage::core_removed(world, owner, origin);
        }
    }
    clear_covered(world, &cells);
    for (origin, owner, old) in retired {
        if crate::game::content::is_core(old) {
            reregister_team_core(world, owner);
        } else {
            crate::network::core_inventory::storage::storage_removed(world, owner, old);
        }
        world.base_buildings.remove(&origin);
    }
    mark_vacant(world, &affected);
    if block == 0 {
        return Some(Default::default());
    }
    for &p in &cells {
        consume_marker(world, p, &cells);
    }
    let generation = assign_new_building_generation(world, pos);
    for &p in &cells {
        world.tile_footprint.insert(p, pos);
    }
    world.tiles.insert(
        pos,
        DynamicTile {
            position: pos,
            block,
            team,
            rotation,
            generation,
            occupied: cells,
            config: vec![0],
            health: block_health(block),
            shield: stats.shield_health,
            ..Default::default()
        },
    );
    Some(team)
}
