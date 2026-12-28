//! Map area transitions. Buildings use the origin tile and inclusive edges.
//! Bounded units have distinct movement limits in units::control.
use crate::{
    game::content::{block_placement, block_stats},
    network::{
        outbound::FrameEmit,
        units::WaveRules,
        wire::calls::encode_set_map_area_frame,
        world::{DynamicTile, DynamicWorld},
    },
};
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Area {
    bounds: Option<[i32; 4]>,
    disable: bool,
    env: i32,
}

impl From<&WaveRules> for Area {
    fn from(rules: &WaveRules) -> Self {
        Self {
            bounds: rules.limit_map_area.then_some([
                rules.limit_x,
                rules.limit_y,
                rules.limit_width,
                rules.limit_height,
            ]),
            disable: rules.disable_outside_area,
            env: rules.env,
        }
    }
}

fn contains([x, y, width, height]: [i32; 4], key: i32) -> bool {
    let (tx, ty) = (key >> 16, i32::from(key as i16));
    tx >= x && ty >= y && tx <= x.saturating_add(width) && ty <= y.saturating_add(height)
}

impl Area {
    fn check(self, tile: &mut DynamicTile, previous: Option<[i32; 4]>) {
        let b = block_stats(tile.block);
        if !b.has_building {
            return;
        }
        if !tile.enabled
            && b.auto_reset_enabled
            && previous.is_some_and(|bounds| !contains(bounds, tile.position))
        {
            tile.enabled = true;
        }
        if tile.team == 0
            || b.env_enabled & self.env == 0
            || b.env_disabled & self.env != 0
            || b.env_required & self.env != b.env_required
            || (self.disable
                && self
                    .bounds
                    .is_some_and(|bounds| !contains(bounds, tile.position))
                && !block_placement(tile.block).privileged)
        {
            tile.enabled = false;
        }
    }
}

pub(crate) fn placed(world: &DynamicWorld, position: i32) {
    let area = Area::from(&*world.wave_rules.read());
    if let Some(mut tile) = world.tiles.get_mut(&position) {
        area.check(&mut tile, None);
    }
}

pub(crate) fn loaded(world: &DynamicWorld) {
    let area = Area::from(&*world.wave_rules.read());
    // WorldLoadEvent checks Groups.build. Passive buildings can have an
    // enabled bit from readBase even when they belong to the derelict team.
    for mut tile in world.tiles.iter_mut() {
        if !tile.modifiers.editor_placed && block_stats(tile.block).update {
            area.check(&mut tile, None);
        }
    }
}

pub(crate) fn changed(world: &DynamicWorld, previous: Area, next: Area) {
    if previous == next {
        return;
    }
    let reset = if previous.bounds != next.bounds {
        world.navigation_revision.fetch_add(1, Ordering::Relaxed);
        // On the first contraction there was no old rectangle to preserve.
        Some(previous.bounds.unwrap_or([-1, -1, 0, 0]))
    } else if previous.disable && !next.disable {
        previous.bounds
    } else {
        None
    };
    for mut tile in world.tiles.iter_mut() {
        next.check(&mut tile, reset);
    }
}

pub(crate) fn set(world: &DynamicWorld, out: &dyn FrameEmit, [x, y, w, h]: [i32; 4]) {
    let bounds = [x.max(0), y.max(0), w.min(world.width), h.min(world.height)];
    let full = bounds == [0, 0, world.width, world.height];
    let (previous, next) = {
        let mut rules = world.wave_rules.write();
        let previous = Area::from(&*rules);
        if previous.bounds == Some(bounds) || (previous.bounds.is_none() && full) {
            return;
        }
        rules.limit_map_area = !full;
        if !full {
            [
                rules.limit_x,
                rules.limit_y,
                rules.limit_width,
                rules.limit_height,
            ] = bounds;
        }
        (previous, Area::from(&*rules))
    };
    changed(world, previous, next);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    // The generated RPC carries the original operands. Each client performs
    // the same normalization and resets. No separate SetRules is scheduled.
    if let Ok(frame) = encode_set_map_area_frame(x, y, w, h) {
        out.broadcast(frame);
    }
}
