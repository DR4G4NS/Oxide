//! Serpulo replaces two kinds of floor around a destroyed enemy core.
//! Sector capture runs a separate whole-map pass. Tile.setFloor preserves
//! ore, even on a metal floor hidden under a wall.
use crate::{
    game::{block_names::block_id_from_name, content::block_pathing, within},
    network::{
        buildings::construction::building_world_center,
        combat::{floor_at_tile, world_to_tile},
        world::{DynamicWorld, TeamCore},
    },
    state::destruction::CoreLoss,
};
use std::sync::{atomic::Ordering::Relaxed, OnceLock};

fn pairs() -> &'static [(i16, i16); 2] {
    static PAIRS: OnceLock<[(i16, i16); 2]> = OnceLock::new();
    PAIRS.get_or_init(|| {
        let id = |name| block_id_from_name(name).expect("vanilla metal floor");
        [
            (id("metal-tiles-12"), id("metal-tiles-11")),
            (id("metal-tiles-6"), id("metal-tiles-10")),
        ]
    })
}

fn bit(floor: i16) -> u8 {
    let list = pairs();
    if floor == list[0].0 {
        1
    } else if floor == list[1].0 {
        2
    } else {
        0
    }
}

/// BlockIndexer records floors when the tile is indexed. A floor-only
/// edit does not trigger this. A later block placement or break does.
pub(super) fn index(w: &DynamicWorld, cells: &[i32], block: i16) {
    let flags = &w.strategy.capture_floors;
    if flags.load(Relaxed) == 3 || block_pathing(block).is_static {
        return;
    }
    let mut mask = 0;
    for &pos in cells {
        mask |= bit(floor_at_tile(w, pos >> 16, i32::from(pos as i16)));
    }
    if mask != 0 {
        flags.fetch_or(mask, Relaxed);
    }
}

fn presence(w: &DynamicWorld) -> u8 {
    let mut mask = w.strategy.capture_floors.load(Relaxed);
    for (i, &floor) in w.floors.iter().enumerate() {
        if mask == 3 {
            break;
        }
        let key = bit(floor);
        if key != 0 && !block_pathing(w.base_blocks.get(i).copied().unwrap_or(0)).is_static {
            mask |= key;
        }
    }
    w.strategy.capture_floors.fetch_or(mask, Relaxed);
    mask
}

fn replace(w: &DynamicWorld, x: i32, y: i32, mask: u8) -> bool {
    let key = bit(floor_at_tile(w, x, y));
    if key & mask == 0 {
        return false;
    }
    let next = pairs()[key.trailing_zeros() as usize].1;
    w.game_state
        .extras
        .floor_overrides
        .insert((x << 16) | y, next);
    true
}

fn applies(w: &DynamicWorld) -> bool {
    w.wave_rules
        .read()
        .details
        .sector
        .as_deref()
        .is_some_and(|id| id.starts_with("serpulo-"))
}

pub(crate) fn core_lost(w: &DynamicWorld, loss: CoreLoss, range: f32, remaining: &[TeamCore]) {
    if !applies(w) {
        return;
    }
    let radius = world_to_tile(range);
    if radius <= 0 || presence(w) == 0 {
        return;
    }
    let (x, y) = building_world_center(loss.position, loss.block);
    let (x, y) = (world_to_tile(x), world_to_tile(y));
    let protected: Vec<_> = remaining
        .iter()
        .map(|c| building_world_center(c.position, c.block))
        .collect();
    let mut changed = false;
    // The outer circle uses integer tiles and a rounded radius. Surviving
    // cores use their precise world centers and the unrounded world range.
    for tx in x.saturating_sub(radius).max(0)..=x.saturating_add(radius).min(w.width - 1) {
        for ty in y.saturating_sub(radius).max(0)..=y.saturating_add(radius).min(w.height - 1) {
            if within(tx as f32, ty as f32, x as f32, y as f32, radius as f32)
                && !protected
                    .iter()
                    .any(|&(cx, cy)| within(cx, cy, tx as f32 * 8., ty as f32 * 8., range))
            {
                // TeamData tests presence once for the entire table.
                changed |= replace(w, tx, ty, 3);
            }
        }
    }
    if changed {
        w.navigation_revision.fetch_add(1, Relaxed);
    }
}

pub(crate) fn captured(w: &DynamicWorld) {
    if !applies(w) {
        return;
    }
    let mask = presence(w);
    if mask == 0 || w.width <= 0 {
        return;
    }
    // SectorCaptureEvent tests presence separately for each floor.
    let overrides = &w.game_state.extras.floor_overrides;
    let mut updates = Vec::new();
    for (i, &floor) in w.floors.iter().enumerate() {
        if bit(floor) & mask != 0 {
            let pos = (i as i32 % w.width) << 16 | (i as i32 / w.width);
            if !overrides.contains_key(&pos) {
                updates.push(pos);
            }
        }
    }
    updates.extend(
        overrides
            .iter()
            .filter_map(|e| (bit(*e) & mask != 0).then_some(*e.key())),
    );
    if !updates.is_empty() {
        for pos in updates {
            replace(w, pos >> 16, i32::from(pos as i16), mask);
        }
        w.navigation_revision.fetch_add(1, Relaxed);
    }
}
