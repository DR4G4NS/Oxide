//! Rebuild the neutral ruins and team plans of a lost Serpulo base on
//! fresh terrain. The old world is read-only until map commit succeeds.
use crate::{
    engine::typeio::TeamBlockPlan,
    game::{
        campaign::damage::{Cell, Field, Structure},
        content::{block_health, block_size, block_stats, is_core},
    },
    network::{
        buildings::construction::{
            block_footprint, dynamic_at, is_construct_block, rebuild_footprints, replacement,
            sites, work,
        },
        buildings::power,
        world::{DynamicTile, DynamicWorld, UnitBuildPlan},
    },
};

fn index(w: &DynamicWorld, pos: i32) -> Option<usize> {
    let x = pos >> 16;
    let y = i32::from(pos as i16);
    (x >= 0 && x < w.width && y >= 0 && y < w.height).then(|| (x + y * w.width) as usize)
}

fn battlefield(w: &DynamicWorld, tiles: &[DynamicTile], owner: u8, enemy: u8) -> Field {
    let mut floors = w.floors.clone();
    let mut overlays = w.overlays.clone();
    for (target, source) in [
        (&mut floors, &w.game_state.extras.floor_overrides),
        (&mut overlays, &w.game_state.extras.overlay_overrides),
    ] {
        for entry in source.iter() {
            if let Some(i) = index(w, *entry.key()) {
                target[i] = *entry;
            }
        }
    }
    let mut blocks = w.base_blocks.clone();
    for empty in w.tiles.iter().filter(|t| t.block == 0) {
        for &pos in empty.occupied.iter().chain([&empty.position]) {
            if let Some(i) = index(w, pos) {
                blocks[i] = 0;
            }
        }
    }
    let mut field = Field {
        width: w.width as usize,
        height: w.height as usize,
        cells: blocks
            .iter()
            .enumerate()
            .map(|(i, &block)| Cell::from_tiles(block, floors[i], overlays[i]))
            .collect(),
        structures: Vec::with_capacity(tiles.len()),
    };
    for (n, t) in tiles.iter().enumerate() {
        let core = is_core(t.block);
        let size = f32::from(block_size(t.block));
        field.structures.push(Structure {
            health: t.health.max(0.),
            area: size * size,
            allied: t.team == owner,
            core,
        });
        for &pos in t.occupied.iter().chain([&t.position]) {
            if let Some(i) = index(w, pos) {
                let cell = &mut field.cells[i];
                *cell = Cell::from_tiles(t.block, floors[i], overlays[i]);
                if block_stats(t.block).has_building {
                    cell.structure = Some(n);
                }
                if core && t.team == enemy {
                    cell.source = true;
                }
            }
        }
    }
    field
}

fn plan(t: &DynamicTile) -> TeamBlockPlan {
    TeamBlockPlan {
        x: (t.position >> 16) as i16,
        y: t.position as i16,
        rotation: i16::from(t.rotation),
        block: t.block,
        config: if power::is_power_node(t.block) {
            power::node_config(t)
        } else {
            crate::engine::typeio::plan_config(&t.config)
        },
    }
}

struct Remains {
    structures: Vec<DynamicTile>,
    plans: Vec<TeamBlockPlan>,
}

fn collect(w: &DynamicWorld, spawn: i32) -> Option<Remains> {
    let origin = index(w, spawn)?;
    let footprint = block_footprint(w, spawn, 339)?;
    let (owner, wave) = {
        let r = w.wave_rules.read();
        (r.default_team, r.wave_team)
    };
    let mut tiles: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| {
            t.block != 0
                && !t.occupied.iter().any(|p| footprint.contains(p))
                && !footprint.contains(&t.position)
        })
        .map(|entry| entry.value().clone())
        .collect();
    // The damage pass always targets a temporary shard core, including
    // saves taken after its last tile had already disappeared.
    tiles.sort_unstable_by_key(|t| (t.position as i16, t.position >> 16));
    tiles.push(DynamicTile {
        block: 339,
        team: owner,
        position: spawn,
        occupied: footprint,
        health: block_health(339),
        ..Default::default()
    });
    let mut field = battlefield(w, &tiles, owner, wave);
    let damage = field.defeat(origin);
    // The indexer scans a loaded save in row order, then appends the
    // temporary core. Removal fills the vacant slot with the last member.
    // This order is visible when surviving buildings enqueue their plans.
    let mut owned = Vec::new();
    let mut rank = vec![0; tiles.len()];
    let mut neutral = Vec::new();
    for (id, tile) in tiles.iter().enumerate() {
        if !block_stats(tile.block).has_building {
            continue;
        }
        if tile.team == owner {
            rank[id] = owned.len();
            owned.push(id);
        } else if tile.team == 0 {
            neutral.push(id);
        }
    }
    let mut plans = Vec::new();
    let mut gone = std::collections::HashSet::new();
    for id in damage {
        let slot = rank[id];
        let removed = owned.swap_remove(slot);
        debug_assert_eq!(removed, id);
        if let Some(&moved) = owned.get(slot) {
            rank[moved] = slot;
        }
        let tile = &mut tiles[id];
        tile.power_links.retain(|p| !gone.contains(p));
        gone.insert(tile.position);
        // Construct blocks are hidden in campaign. A destroyed partial
        // build does not enqueue a blueprint of its intended result.
        if !is_core(tile.block)
            && block_stats(tile.block).rebuildable
            && sites::visible(w, owner, tile.block)
        {
            plans.push(plan(tile));
        }
    }
    plans.reverse();
    if let Some(previous) = w
        .team_build_plans
        .read()
        .teams
        .iter()
        .find(|entry| entry.team == i32::from(owner))
    {
        plans.extend(previous.plans.iter().cloned());
    }
    let mut structures = Vec::new();
    for id in neutral.into_iter().chain(owned) {
        let damaged = &field.structures[id];
        let mut tile = std::mem::take(&mut tiles[id]);
        if !damaged.core && damaged.health >= 0. {
            tile.health = damaged.health;
            if tile.team == owner {
                tile.power_links.clear();
            }
            if power::is_power_node(tile.block) {
                tile.config = power::node_config(&tile);
            }
            structures.push(tile);
        }
    }
    Some(Remains { structures, plans })
}

/// Place only compatible survivors. The game uses the normal terrain
/// rules, with visibility and enemy-core exclusion disabled for ruins.
pub(crate) fn restore(previous: &DynamicWorld, w: &DynamicWorld, spawn: i32) {
    if (w.width, w.height) != (previous.width, previous.height) || spawn == 0 {
        return;
    }
    let Some(remains) = collect(previous, spawn) else {
        return;
    };
    let (owner, wave) = {
        let r = w.wave_rules.read();
        (r.default_team, r.wave_team)
    };
    let originals: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| t.team == 0 && block_stats(t.block).has_building)
        .map(|entry| entry.position)
        .collect();
    for p in originals {
        replacement::set_block(w, p, 0, 0, 0);
    }
    let mut rebuild = Vec::new();
    for tile in remains.structures {
        let pos = tile.position;
        if dynamic_at(w, pos).is_some_and(|t| block_stats(t.block).has_building) {
            continue;
        }
        let proposal = UnitBuildPlan {
            position: pos,
            block: tile.block,
            rotation: tile.rotation,
            config: tile.config.clone(),
            breaking: false,
        };
        if !work::ruin_fits(w, tile.team, &proposal) {
            continue;
        }
        // Native saves retain work progress, but not ConstructBuild's
        // transient wasConstructing flag. Existing plans are merged below.
        let blueprint =
            (tile.team == owner && !is_construct_block(tile.block)).then(|| plan(&tile));
        if replacement::restore_ruin(w, tile) {
            rebuild.extend(blueprint);
        }
    }
    rebuild_footprints(w);
    rebuild.reverse();
    for previous in remains.plans {
        let pos = (i32::from(previous.x) << 16) | i32::from(previous.y as u16);
        if !dynamic_at(w, pos)
            .is_some_and(|t| t.position == pos && t.block == previous.block && t.team != wave)
        {
            rebuild.push(previous);
        }
    }
    let mut plans = w.team_build_plans.write();
    if let Some(entry) = plans
        .teams
        .iter_mut()
        .find(|group| group.team == i32::from(owner))
    {
        entry.plans = rebuild;
    } else if !rebuild.is_empty() {
        plans.teams.push(crate::engine::typeio::TeamPlans {
            team: i32::from(owner),
            plans: rebuild,
        });
    }
}
