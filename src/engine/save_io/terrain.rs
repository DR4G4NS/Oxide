//! Snapshot the terrain once and serialize the same map for SaveIO and
//! NetworkIO. Building bodies can consult other tiles (power, shared stores,
//! drone references), so the snapshot owns its tiles before encoding any.
use super::{checked_map_area, write_building_chunk, MsavWorld};
use crate::{
    game::content::{block_navigation, block_stats},
    network::{buildings::construction::pending_tile_snapshot, world::DynamicTile},
};
use std::io::Result;

fn layer(base: &[i16], area: usize) -> Vec<i16> {
    let mut out = base[..base.len().min(area)].to_vec();
    out.resize(area, 0);
    out
}

fn cell(width: usize, height: usize, pos: i32) -> Option<usize> {
    let x = (pos as u32 >> 16) as usize;
    let y = pos as u16 as usize;
    (x < width && y < height).then_some(y * width + x)
}

pub(super) fn tiles(world: &MsavWorld<'_>) -> Vec<DynamicTile> {
    let mut tiles: Vec<_> = world
        .dynamic_tiles
        .iter()
        .map(|t| t.value().clone())
        .collect();
    if let Some(live) = world.runtime.filter(|w| !w.pending_builds.is_empty()) {
        let origins: std::collections::HashSet<_> = tiles.iter().map(|t| t.position).collect();
        let pending: Vec<_> = live
            .pending_builds
            .iter()
            .filter(|p| !origins.contains(&p.position))
            .map(|p| p.value().clone())
            .collect();
        for request in pending {
            tiles.push(pending_tile_snapshot(live, &request));
        }
    }
    tiles.sort_unstable_by_key(|t| t.position);
    tiles
}

pub(super) fn encode(
    world: &MsavWorld<'_>,
    version: i32,
    tiles: &[DynamicTile],
) -> Result<Vec<u8>> {
    let (width, height) = (world.width, world.height);
    let area = checked_map_area(width, height)?;
    let mut floors = layer(world.floors, area);
    let mut overlays = layer(world.overlays, area);
    let mut blocks = layer(world.blocks, area);
    if let Some(live) = world.runtime {
        let extras = &live.game_state.extras;
        for (dst, edits) in [
            (&mut floors, &extras.floor_overrides),
            (&mut overlays, &extras.overlay_overrides),
        ] {
            for edit in edits.iter() {
                if let Some(i) = cell(width, height, *edit.key()) {
                    dst[i] = *edit;
                }
            }
        }
        // The template's building layer is a starting point. All surviving
        // centers are in the live snapshot, including those loaded from disk.
        // Clear proxies too, even if the replacement has a smaller footprint.
        let synthetic: Vec<_> = (0..crate::game::content::BLOCK_COUNT as i16)
            .map(|id| block_stats(id).has_building)
            .collect();
        for block in &mut blocks {
            if synthetic.get(*block as usize).copied().unwrap_or(false) {
                *block = 0;
            }
        }
    }
    let mut out = Vec::with_capacity(4096);
    out.extend_from_slice(&(width as u16).to_be_bytes());
    out.extend_from_slice(&(height as u16).to_be_bytes());
    let mut i = 0;
    while i < area {
        let mut end = i + 1;
        while end < (i + 256).min(area) && floors[end] == floors[i] && overlays[end] == overlays[i]
        {
            end += 1;
        }
        out.extend_from_slice(&floors[i].to_be_bytes());
        out.extend_from_slice(&overlays[i].to_be_bytes());
        out.push((end - i - 1) as u8);
        i = end;
    }
    // One index per occupied cell, with a single copy of each building.
    // A tombstone for a base structure may overlap a new building.
    let mut owner = vec![0u32; area];
    for t in tiles.iter().filter(|t| t.block == 0) {
        for &p in std::iter::once(&t.position).chain(&t.occupied) {
            if let Some(i) = cell(width, height, p) {
                blocks[i] = 0;
            }
        }
    }
    for (n, t) in tiles.iter().enumerate().filter(|(_, t)| t.block != 0) {
        if cell(width, height, t.position).is_none() {
            continue;
        }
        let entity = block_stats(t.block).has_building;
        for pos in super::building_save_footprint(t.position, t.block) {
            let Some(i) = cell(width, height, pos) else {
                continue;
            };
            if owner[i] != 0 && pos != t.position {
                continue;
            }
            blocks[i] = t.block;
            if entity {
                owner[i] = n as u32 + 1;
            }
        }
    }
    let saved: Vec<_> = (0..crate::game::content::BLOCK_COUNT as i16)
        .map(|id| block_navigation(id).save_data)
        .collect();
    let keeps_data = |block: i16| saved.get(block as usize).copied().unwrap_or(false);
    let has_data = |i: usize| {
        version >= 10 && (keeps_data(floors[i]) || keeps_data(overlays[i]) || keeps_data(blocks[i]))
    };
    i = 0;
    while i < area {
        let data = has_data(i);
        out.extend_from_slice(&blocks[i].to_be_bytes());
        out.push(u8::from(owner[i] != 0) | if data { 4 } else { 0 });
        if data {
            let mut bytes = [0; 7];
            if let Some(live) = world.runtime {
                bytes[0] = live.tile_data.get(i).copied().unwrap_or(0);
                if let Ok(index) = live.tile_extras.binary_search_by_key(&i, |entry| entry.0) {
                    bytes[1..].copy_from_slice(&live.tile_extras[index].1);
                }
            }
            out.extend_from_slice(&bytes);
        }
        if owner[i] != 0 {
            let t = &tiles[owner[i] as usize - 1];
            let center = cell(width, height, t.position) == Some(i);
            out.push(u8::from(center));
            if center {
                out.extend_from_slice(&write_building_chunk(t, version, world.runtime)?);
            }
        } else if !data {
            let mut end = i + 1;
            while end < (i + 256).min(area)
                && owner[end] == 0
                && blocks[end] == blocks[i]
                && !has_data(end)
            {
                end += 1;
            }
            out.push((end - i - 1) as u8);
            i = end;
            continue;
        }
        i += 1;
    }
    Ok(out)
}
