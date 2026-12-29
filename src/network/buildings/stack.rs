//! Stack conveyors move a package in a single transfer. A loading dock
//! builds the package, intermediate segments reel it in, and the terminal
//! either distributes it among neighbors or pushes it straight ahead.
use super::{cargo, construction::dynamic_at, data::BuildingData, router};
use crate::{
    game::building::{transport, TransportStats},
    network::{
        economy::{accept_logistics_item_from, offset_position},
        world::{core_team_at_position, DynamicTile, DynamicWorld},
    },
};

const MOVE: u8 = 0;
pub(crate) const LOAD: u8 = 1;
pub(super) const UNLOAD: u8 = 2;

pub(crate) fn is_stack(block: i16) -> bool {
    matches!(block, 259 | 279)
}

/// Only the segment behind can propagate the non-directional output of
/// a terminal. Follow that dependency iteratively, even for a saved loop.
pub(crate) fn state(world: &DynamicWorld, t: &DynamicTile) -> u8 {
    let mut p = t.position;
    let mut block = t.block;
    let mut rotation = t.rotation;
    let mut visited = Vec::new();
    loop {
        let adjacent = |side| {
            let d = (rotation + side) % 4;
            let q = offset_position(p, d);
            world
                .tiles
                .get(&q)
                .filter(|b| is_stack(b.block))
                .map(|b| (q, b.block, b.team == t.team, b.rotation % 4))
        };
        let front = adjacent(0);
        let rear = adjacent(2);
        let feeds = |slot: Option<(i32, i16, bool, u8)>, side: u8| {
            slot.is_some_and(|(_, _, own, r)| own && r == (rotation + side + 2) % 4)
        };
        let side = feeds(adjacent(1), 1) || feeds(adjacent(3), 3);
        let behind = feeds(rear, 2);
        if front.is_some_and(|(_, _, own, _)| own) {
            return if p == t.position && !side && !behind && !feeds(front, 0) {
                LOAD
            } else {
                MOVE
            };
        }
        if !transport(block).is_some_and(|s| s.output_router) {
            return if front.is_none() { UNLOAD } else { MOVE };
        }
        if side {
            return MOVE;
        }
        if behind {
            return UNLOAD;
        }
        let Some((next, id, true, rot)) = rear else {
            return MOVE;
        };
        if next == t.position || visited.contains(&next) {
            return MOVE;
        }
        visited.push(next);
        (p, block, rotation) = (next, id, rot);
    }
}

pub(crate) fn accepts(world: &DynamicWorld, t: &DynamicTile, item: i16, source: i32) -> bool {
    let Some(spec) = transport(t.block) else {
        return false;
    };
    if t.conveyor_items.len() >= spec.capacity as usize
        || t.conveyor_items.first().is_some_and(|v| v.0 != item)
    {
        return false;
    }
    if source == t.position {
        return true;
    }
    if t.stack_cooldown > spec.recharge - 1. || state(world, t) != LOAD {
        return false;
    }
    let front = offset_position(t.position, t.rotation);
    source != dynamic_at(world, front).map_or(front, |v| v.position)
        && world.tiles.get(&source).is_none_or(|q| q.team == t.team)
}

fn dump(
    world: &DynamicWorld,
    t: &DynamicTile,
    item: i16,
    cursor: &mut u8,
    spec: &TransportStats,
) -> i32 {
    let targets = if spec.output_router {
        router::neighbors(world, t)
    } else {
        let pos = offset_position(t.position, t.rotation);
        if dynamic_at(world, pos).is_some_and(|v| v.team == t.team)
            || core_team_at_position(world, pos) == Some(t.team)
        {
            vec![(pos, 0)]
        } else {
            Vec::new()
        }
    };
    let mut moved = 0;
    let mut rejected = 0;
    let max = t.conveyor_items.iter().filter(|v| v.0 == item).count() as i32;
    while moved < max && rejected < targets.len() {
        let i = usize::from(*cursor) % targets.len();
        *cursor = ((i + 1) % targets.len()) as u8;
        if accept_logistics_item_from(world, targets[i].0, item, Some(t.position), 0) {
            moved += 1;
            rejected = 0;
        } else {
            rejected += 1;
        }
    }
    moved
}

fn handoff(world: &DynamicWorld, t: &DynamicTile) -> bool {
    let pos = offset_position(t.position, t.rotation);
    let Some(mut front) = world.tiles.get_mut(&pos).filter(|b| {
        is_stack(b.block) && b.team == t.team && b.stack_link == -1 && b.conveyor_items.is_empty()
    }) else {
        return false;
    };
    front.conveyor_items.clone_from(&t.conveyor_items);
    cargo::mirror_stack(&mut front);
    front.stack_link = t.position;
    front.stack_cooldown = 1.;
    true
}

/// A packet can finish reeling in without a network. On a loaded
/// drop its animation starts from the rear of the new destination.
pub(crate) fn dropped(t: &mut DynamicTile) {
    if t.conveyor_items.is_empty() && t.stored_amount <= 0 {
        t.stack_link = -1;
    } else {
        t.stack_link = offset_position(t.position, (t.rotation + 2) % 4);
        t.stack_cooldown = 0.;
    }
}

pub(crate) fn reel(t: &DynamicTile, spec: &TransportStats, delta: f32, power: f32) -> f32 {
    let mut cooldown = t.stack_cooldown;
    if cooldown > 0. {
        let eff = if !t.enabled || spec.base_efficiency == 0. {
            1.
        } else {
            power.clamp(0., 1.) + spec.base_efficiency
        };
        cooldown = (cooldown - spec.speed * eff * (delta * t.modifiers.time_scale))
            .clamp(0., spec.recharge);
    }
    cooldown
}

pub(crate) fn advance(world: &DynamicWorld, t: &DynamicTile, delta: f32, power: f32) -> bool {
    let Some(spec) = transport(t.block) else {
        return false;
    };
    let mode = state(world, t);
    let mut cooldown = reel(t, spec, delta, power);
    let mut cursor = match t.building_data.as_deref() {
        Some(BuildingData::Stack { dump }) => *dump,
        _ => 0,
    };
    let item = t.conveyor_items.first().map_or(-1, |v| v.0);
    let mut moved = 0;
    if t.enabled && t.stack_link != -1 && item >= 0 && cooldown <= 0. {
        if mode == UNLOAD {
            moved = dump(world, t, item, &mut cursor, spec);
        } else if (mode != LOAD || t.conveyor_items.len() >= spec.capacity as usize)
            && handoff(world, t)
        {
            cooldown = spec.recharge;
            moved = t.conveyor_items.len() as i32;
        }
    }
    if mode == t.stack_state && cooldown == t.stack_cooldown && moved == 0 {
        return false;
    }
    if let Some(mut tile) = world
        .tiles
        .get_mut(&t.position)
        .filter(|q| q.identity() == t.identity() && q.block == t.block && q.team == t.team)
    {
        tile.stack_state = mode;
        tile.stack_cooldown = cooldown;
        if moved > 0 {
            if mode == UNLOAD {
                cargo::withdraw(&mut tile, item, moved);
                if spec.output_router {
                    tile.building_data = Some(Box::new(BuildingData::Stack { dump: cursor }));
                }
            } else {
                tile.conveyor_items.clear();
                cargo::mirror_stack(&mut tile);
            }
        }
    }
    true
}
