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
        config: t.config.clone(),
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
    tiles.push(DynamicTile {
        block: 339,
        team: owner,
        position: spawn,
        occupied: footprint,
        health: block_health(339),
        ..Default::default()
    });
    tiles.sort_unstable_by_key(|t| (t.position as i16, t.position >> 16));
    let mut field = battlefield(w, &tiles, owner, wave);
    let damage = field.defeat(origin);
    let mut plans = Vec::new();
    for id in damage.into_iter().rev() {
        let tile = &tiles[id];
        if is_construct_block(tile.block) {
            if let Some(site) = w.pending_builds.get(&tile.position) {
                let mut p = plan(tile);
                p.block = site.block;
                p.config = site.config.clone();
                plans.push(p);
            }
        } else if block_stats(tile.block).rebuildable && sites::visible(w, owner, tile.block) {
            plans.push(plan(tile));
        }
    }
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
    for (mut t, damaged) in tiles.into_iter().zip(field.structures) {
        if (t.team == owner || t.team == 0)
            && !damaged.core
            && damaged.health >= 0.
            && block_stats(t.block).has_building
            && !is_construct_block(t.block)
        {
            t.health = damaged.health;
            structures.push(t);
        }
    }
    structures.sort_by_key(|t| t.team != 0);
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
    for mut tile in remains.structures {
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
        let owned = tile.team == owner;
        if replacement::set_block(w, pos, tile.block, 0, tile.rotation).is_none() {
            continue;
        }
        if owned {
            rebuild.push(plan(&tile));
        }
        tile.team = 0;
        tile.logic_control = None;
        if let Some(mut placed) = w.tiles.get_mut(&pos) {
            tile.generation = placed.generation;
            tile.occupied = std::mem::take(&mut placed.occupied);
            tile.power_links = std::mem::take(&mut placed.power_links);
            *placed = tile;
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
