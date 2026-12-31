//! Conveyor queues, transport routing and floor-drill logistics.

#[cfg(test)]
use super::{active, drilling};
use super::{
    spec::{accept_logistics_item_from, item_transport_speed, offset_position},
    CONVEYOR_CAPACITY, CONVEYOR_ITEM_SPACE,
};
use crate::network::{
    buildings::{construction::dynamic_at, conveyor::Belt},
    world::{DynamicTile, DynamicWorld},
};

pub(crate) fn is_plain_conveyor(block: i16) -> bool {
    matches!(block, 257 | 258 | 260)
}

pub(crate) fn conveyor_rotates(block: i16) -> bool {
    crate::game::building::transport(block).is_some_and(|s| s.rotate)
}

pub(crate) fn tile_relative_to(from: i32, to: i32) -> Option<u8> {
    let fx = (from >> 16) as i16 as i32;
    let fy = from as i16 as i32;
    let tx = (to >> 16) as i16 as i32;
    let ty = to as i16 as i32;
    if fx == tx && fy == ty - 1 {
        Some(1)
    } else if fx == tx && fy == ty + 1 {
        Some(3)
    } else if fx == tx - 1 && fy == ty {
        Some(0)
    } else if fx == tx + 1 && fy == ty {
        Some(2)
    } else {
        None
    }
}

pub(crate) fn conveyor_facing_edge(source: &DynamicTile, target: i32) -> Option<i32> {
    let occupied = if source.occupied.is_empty() {
        std::slice::from_ref(&source.position)
    } else {
        source.occupied.as_slice()
    };
    occupied
        .iter()
        .copied()
        .find(|&tile| tile_relative_to(tile, target).is_some())
}

/// `ConveyorBuild.acceptItem` reads the `minitem` cached by the last
/// `updateTile`, not the live rear offset. `handleItem` does not refresh it,
/// so a same-tick burst (StackConveyor `while (moveForward)`) still sees the
/// pre-insert value. Items parked at ys=0 are this-tick inserts.
pub(crate) fn conveyor_accept_minitem(items: &[(i16, f32)]) -> f32 {
    items
        .iter()
        .map(|(_, progress)| *progress)
        .filter(|progress| *progress > 1e-4)
        .fold(1.0, f32::min)
}

pub(crate) fn conveyor_side_insert_index(items: &[(i16, f32)]) -> usize {
    // ConveyorBuild.updateTile: mid starts at 0; walking Java's rear-first
    // array, any item with ys > 0.5 and i > 0 sets mid = i - 1.
    let len = items.len();
    let mut mid = 0usize;
    for java_index in (0..len).rev() {
        let rust_index = len - 1 - java_index;
        if items[rust_index].1 > 0.5 && java_index > 0 {
            mid = java_index - 1;
        }
    }
    len - mid
}

/// Official `ConveyorBuild.acceptItem` / `handleItem` (158.1). `clogHeat` is
/// visual/ambient only; the illegal-crossing gate is `minitem` plus the
/// rotating-source U-turn (`source.block.rotate && next == source`).
pub(crate) fn accept_plain_conveyor_item(
    world: &DynamicWorld,
    target_key: i32,
    item: i16,
    source: Option<i32>,
) -> bool {
    let Some(snapshot) = world.tiles.get(&target_key).map(|tile| tile.clone()) else {
        return false;
    };
    offer_plain_conveyor(world, snapshot, item, source, true)
}
pub(super) fn offer_plain_conveyor(
    world: &DynamicWorld,
    snapshot: DynamicTile,
    item: i16,
    source: Option<i32>,
    send: bool,
) -> bool {
    let target_key = snapshot.position;
    if !is_plain_conveyor(snapshot.block) {
        return false;
    }
    let mut items = normalized_conveyor_items(&snapshot);
    if items.len() >= CONVEYOR_CAPACITY {
        return false;
    }
    let mut belt = Belt::of(&snapshot, &items);
    let minitem = belt.minimum;
    let mut offset = 0.0;
    if let Some(source_key) = source {
        let Some(source_tile) = dynamic_at(world, source_key)
            .or_else(|| world.tiles.get(&source_key).map(|tile| tile.clone()))
        else {
            return false;
        };
        let output = offset_position(snapshot.position, snapshot.rotation);
        if conveyor_rotates(source_tile.block)
            && dynamic_at(world, output).is_some_and(|next| next.position == source_tile.position)
        {
            return false;
        }
        let Some(facing) = conveyor_facing_edge(&source_tile, snapshot.position) else {
            return false;
        };
        let Some(rel) = tile_relative_to(facing, snapshot.position) else {
            return false;
        };
        let direction = (i32::from(rel) - i32::from(snapshot.rotation % 4)).unsigned_abs();
        let rear_ok = direction == 0 && minitem >= CONVEYOR_ITEM_SPACE;
        let side_ok = direction % 2 == 1 && minitem > 0.7;
        if !rear_ok && !side_ok {
            return false;
        }
        // ArmoredConveyorBuild.acceptItem: side inserts only from a Conveyor.
        if snapshot.block == 260
            && !is_plain_conveyor(source_tile.block)
            && rel != snapshot.rotation % 4
        {
            return false;
        }
        if side_ok {
            offset = if rel.wrapping_sub(snapshot.rotation) % 4 == 3 {
                1.0
            } else {
                -1.0
            };
        }
    } else if minitem < CONVEYOR_ITEM_SPACE {
        return false;
    }

    if !send {
        return true;
    }
    belt.insert(&mut items, item, offset);
    if let Some(mut conveyor) = world.tiles.get_mut(&target_key) {
        belt.store(&mut conveyor, items);
        let age = conveyor.generation;
        drop(conveyor);
        world
            .game_state
            .extras
            .buildings
            .lock()
            .wake(target_key, age);
        true
    } else {
        false
    }
}

/// Return a protocol-safe, front-first conveyor queue.
///
/// Older checkpoints could contain progress values in the thousands because a
/// blocked belt advanced every item except its head indefinitely.  Project the
/// saved positions onto the official three-item, 0..=1 interval while keeping
/// FIFO order.  The backwards pass makes room for every trailing item; the
/// forwards pass caps the head and enforces `itemSpace` deterministically.
pub(crate) fn sanitize_conveyor_queue(items: &[(i16, f32)]) -> Vec<(i16, f32)> {
    let mut healed: Vec<_> = items
        .iter()
        .take(CONVEYOR_CAPACITY)
        .map(|(item, progress)| {
            let progress = if progress.is_finite() {
                progress.clamp(0.0, 1.0)
            } else {
                0.0
            };
            (*item, progress)
        })
        .collect();

    if healed.len() < 2 {
        return healed;
    }

    for index in (0..healed.len() - 1).rev() {
        healed[index].1 = healed[index]
            .1
            .max(healed[index + 1].1 + CONVEYOR_ITEM_SPACE);
    }
    healed[0].1 = healed[0].1.clamp(0.0, 1.0);
    for index in 1..healed.len() {
        let max_progress = (healed[index - 1].1 - CONVEYOR_ITEM_SPACE).max(0.0);
        healed[index].1 = healed[index].1.clamp(0.0, max_progress);
    }
    healed
}

/// Read either the current per-item representation or the legacy shared
/// fields, returning the same front-first representation used by Rust.  This
/// is also used by the snapshot codec so a freshly loaded legacy save cannot
/// send invalid offsets before its first simulation tick.
pub(crate) fn normalized_conveyor_items(tile: &DynamicTile) -> Vec<(i16, f32)> {
    if Belt::live(tile).is_some() {
        // Multiple entries can overlap temporarily on the tick of admission.
        return tile.conveyor_items.clone();
    }
    if !tile.conveyor_items.is_empty() {
        return sanitize_conveyor_queue(&tile.conveyor_items);
    }
    if tile.stored_item < 0 || tile.stored_amount <= 0 {
        if let Some(&(item, amount)) = tile.inventory.first() {
            let amount = (amount as usize).min(CONVEYOR_CAPACITY);
            let legacy: Vec<_> = (0..amount)
                .map(|index| (item, (1.0 - index as f32 * CONVEYOR_ITEM_SPACE).max(0.0)))
                .collect();
            return sanitize_conveyor_queue(&legacy);
        }
        return Vec::new();
    }

    let amount = usize::try_from(tile.stored_amount)
        .unwrap_or(CONVEYOR_CAPACITY)
        .min(CONVEYOR_CAPACITY);
    let front = if tile.transport_progress.is_finite() {
        tile.transport_progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let legacy: Vec<_> = (0..amount)
        .map(|index| {
            (
                tile.stored_item,
                (front - index as f32 * CONVEYOR_ITEM_SPACE).max(0.0),
            )
        })
        .collect();
    sanitize_conveyor_queue(&legacy)
}

pub(crate) fn aligned_conveyor_next_max(world: &DynamicWorld, tile: &DynamicTile) -> f32 {
    let output = offset_position(tile.position, tile.rotation);
    let Some(next) = dynamic_at(world, output) else {
        return 1.0;
    };
    if !is_plain_conveyor(next.block)
        || next.team != tile.team
        || next.rotation % 4 != tile.rotation % 4
    {
        return 1.0;
    }

    // Official ConveyorBuild.updateTile:
    // nextMax = 1 - max(itemSpace - nextc.minitem, 0).
    let next_min = Belt::live(&next).map(|b| b.minimum).unwrap_or_else(|| {
        normalized_conveyor_items(&next)
            .last()
            .map(|(_, progress)| *progress)
            .unwrap_or(1.0)
    });
    (1.0 - (CONVEYOR_ITEM_SPACE - next_min).max(0.0)).clamp(0.0, 1.0)
}

pub(crate) fn routed_transport(block: i16) -> bool {
    is_plain_conveyor(block) || matches!(block, 261..=263 | 266 | 267 | 270)
}

fn belt_step(tile: &DynamicTile, speed: f32, delta_ticks: f32) -> f32 {
    let raw_step = speed * (delta_ticks * tile.modifiers.time_scale);
    if tile.enabled && raw_step.is_finite() {
        raw_step.max(0.0)
    } else {
        0.0
    }
}

/// A lifted belt has no next tile or proximity. It must not query
/// neighbors at its old coordinates, even if that cell has been rebuilt.
pub(super) fn isolated(world: &DynamicWorld, t: &mut DynamicTile, dt: f32, power: f32) -> bool {
    use crate::network::buildings::{duct, router, stack};
    if let Some(speed) = item_transport_speed(t.block, world.game_state.simulation_version) {
        let mut items = normalized_conveyor_items(t);
        let mut belt = Belt::of(t, &items);
        if items.is_empty() && belt.minimum == 1. && belt.clog_heat == 0. {
            return false;
        }
        belt.advance(&mut items, belt_step(t, speed, dt), 1., |_, _| false);
        belt.accumulate_clog(belt.minimum < CONVEYOR_ITEM_SPACE, dt);
        belt.store(t, items);
        return true;
    }
    match t.block {
        259 | 279 => {
            let Some(spec) = crate::game::building::transport(t.block) else {
                return false;
            };
            let next = stack::reel(t, spec, dt, power);
            let changed = next != t.stack_cooldown;
            t.stack_cooldown = next;
            changed
        }
        266 | 267 if t.enabled && t.stored_amount > 0 => {
            let time = router::charge(t, dt).min(1.);
            let changed = t.transport_progress != time;
            t.transport_progress = time;
            changed
        }
        272..=276 | 280 => duct::isolated(t, dt, power),
        _ => false,
    }
}

pub(crate) fn update_transport(
    world: &DynamicWorld,
    tile: DynamicTile,
    delta_ticks: f32,
    energy: f32,
) -> bool {
    let key = tile.position;
    if tile.block == 261 {
        return crate::network::buildings::junction::step(world, tile, delta_ticks);
    }
    if tile.block == 270 {
        return crate::network::buildings::unloader::step(world, tile, delta_ticks);
    }
    if matches!(tile.block, 262 | 263) {
        return crate::network::buildings::bridge::advance(world, tile, delta_ticks, energy);
    }
    if matches!(tile.block, 266 | 267) {
        return crate::network::buildings::router::advance(world, tile, delta_ticks);
    }
    let Some(speed) = item_transport_speed(tile.block, world.game_state.simulation_version) else {
        return false;
    };
    let mut moved_items = normalized_conveyor_items(&tile);
    let mut belt = Belt::of(&tile, &moved_items);
    if moved_items.is_empty() && belt.minimum == 1.0 && belt.clog_heat == 0. {
        return false;
    }
    let step = belt_step(&tile, speed, delta_ticks);
    let next_max = aligned_conveyor_next_max(world, &tile);
    if Belt::live(&tile).is_none() && next_max < 1.0 {
        // A legacy save may have positions thousands of tiles beyond
        // the exit. Include the downstream bound in this one-time
        // repair. Live Java queues never pull trailing items back.
        let mut limit = next_max;
        for (_, y) in &mut moved_items {
            *y = y.min(limit);
            limit = (*y - CONVEYOR_ITEM_SPACE).max(0.0);
        }
    }
    let output = offset_position(tile.position, tile.rotation);
    belt.advance(&mut moved_items, step, next_max, |item, x| {
        if !accept_logistics_item_from(world, output, item, Some(tile.position), 0) {
            return false;
        }
        if x != 0.0 {
            if let Some(mut next) = world
                .tiles
                .get_mut(&output)
                .filter(|t| is_plain_conveyor(t.block) && t.rotation == tile.rotation)
            {
                Belt::set_rear_offset(&mut next, x);
            }
        }
        true
    });
    belt.clog(world, &tile, delta_ticks);
    if let Some(mut conveyor) = world
        .tiles
        .get_mut(&key)
        .filter(|t| t.generation == tile.generation && t.block == tile.block)
    {
        belt.store(&mut conveyor, moved_items);
        return true;
    }
    false
}

/// Exercise logistics without driving the combat simulation.
#[cfg(test)]
pub(crate) fn simulate_logistics(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    crate::network::buildings::activity::advance(
        world,
        delta_ticks,
        |id| routed_transport(id) || drilling::floor(id),
        |tile| {
            let energy = power.get(&tile.position).copied();
            active::Update::for_block(tile.block)
                .expect("belt or drill")
                .advance(world, tile, delta_ticks, energy)
        },
    )
}
