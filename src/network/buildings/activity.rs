//! Empty conveyors and conduits leave Groups.build after a second. The
//! building remains present in the tile map and can still accept input.
use crate::network::{
    economy::{is_conduit, is_plain_conveyor},
    world::{DynamicTile, DynamicWorld},
};

pub(crate) fn idle(t: &DynamicTile) -> Option<bool> {
    if is_plain_conveyor(t.block) {
        // An overdriven conveyor stays active even when empty. A disabled
        // conveyor still receives updateTile, unlike a disabled conduit.
        Some(
            (t.modifiers.time_scale - 1.).abs() < 0.000001
                && t.conveyor_items.is_empty()
                && (t.stored_item < 0 || t.stored_amount <= 0)
                && !t.inventory.iter().any(|&(_, n)| n > 0),
        )
    } else if is_conduit(t.block) && t.enabled {
        Some(t.liquid_amount <= 0.0001)
    } else {
        None
    }
}

pub(super) fn neighbors(w: &DynamicWorld, pos: i32, block: i16, team: Option<u8>) {
    if !w.game_state.extras.buildings.lock().has_idle() {
        return;
    }
    let mut nearby = Vec::new();
    for (dx, dy) in super::router::edge_offsets(block) {
        let x = (pos >> 16) + dx;
        let y = i32::from(pos as i16) + dy;
        if !(0..w.width).contains(&x) || !(0..w.height).contains(&y) {
            continue;
        }
        // The only blocks that sleep are one tile wide.
        let p = (x << 16) | y;
        if let Some(t) = w.tiles.get(&p).filter(|t| {
            team.is_none_or(|n| t.team == n) && (is_plain_conveyor(t.block) || is_conduit(t.block))
        }) {
            nearby.push((p, t.generation));
        }
    }
    if !nearby.is_empty() {
        let mut group = w.game_state.extras.buildings.lock();
        for (key, age) in nearby {
            group.wake(key, age);
        }
    }
}
