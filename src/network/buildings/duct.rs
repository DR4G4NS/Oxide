//! Directional transport shares one admission path with conventional belts.
//! Duct bridges remember the last live feeder per side. This is transient
//! topology and is rebuilt after a world load by the feeder's own tick.
use super::{construction::dynamic_at, data::BuildingData, router::neighbors};
use crate::{
    game::{
        building::transport,
        content::{block_placement, block_stats},
    },
    network::{
        economy::{
            accept_logistics_item_from, aligned_direction, configured_item, conveyor_facing_edge,
            erekir_offset_by, inventory_add, inventory_count, inventory_remove, inventory_total,
            offset_position, spec::can_receive, storage_linked_to_core,
        },
        world::{core_team_at_position, DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Duct {
    unloading: bool,
    take_index: i16,
    #[serde(skip)]
    link: Option<i32>,
    #[serde(skip)]
    occupied: [Option<i32>; 4],
}

impl Duct {
    fn current(t: &DynamicTile) -> Option<&Self> {
        if let Some(BuildingData::Duct(d)) = t.building_data.as_deref() {
            Some(d)
        } else {
            None
        }
    }
    fn state(t: &mut DynamicTile) -> &mut Self {
        if Self::current(t).is_none() {
            t.building_data = Some(Box::new(BuildingData::Duct(Self::default())));
        }
        match t.building_data.as_deref_mut() {
            Some(BuildingData::Duct(d)) => d,
            _ => unreachable!(),
        }
    }
    pub(crate) fn valid(&self, block: i16) -> bool {
        matches!(block, 277 | 280 | 298)
            && (!self.unloading || block == 280)
            && (0..=22).contains(&self.take_index)
    }
}

pub(crate) fn link(world: &DynamicWorld, t: &DynamicTile) -> Option<i32> {
    if !matches!(t.block, 277 | 298) {
        return None;
    }
    (1..=transport(t.block)?.range).find_map(|dist| {
        let p = erekir_offset_by(t.position, t.rotation, dist);
        world
            .tiles
            .get(&p)
            .is_some_and(|q| q.block == t.block && q.team == t.team)
            .then_some(p)
    })
}

pub(crate) fn update_link(world: &DynamicWorld, t: &DynamicTile) -> Option<i32> {
    let to = link(world, t);
    let mut occupied = Duct::current(t).map_or([None; 4], |d| d.occupied);
    for (dir, slot) in occupied.iter_mut().enumerate() {
        if let Some(p) = *slot {
            if !world.tiles.get(&p).is_some_and(|q| {
                q.team == t.team
                    && q.block == t.block
                    && usize::from(q.rotation) == dir
                    && Duct::current(&q).is_some_and(|s| s.link == Some(t.position))
            }) {
                *slot = None;
            }
        }
    }
    if let Some(mut live) = world
        .tiles
        .get_mut(&t.position)
        .filter(|b| b.block == t.block)
    {
        let s = Duct::state(&mut live);
        s.link = to;
        s.occupied = occupied;
    }
    if let Some(mut target) = to
        .and_then(|p| world.tiles.get_mut(&p))
        .filter(|b| b.block == t.block)
    {
        Duct::state(&mut target).occupied[usize::from(t.rotation % 4)] = Some(t.position);
    }
    to
}

fn facing(world: &DynamicWorld, t: &DynamicTile, source: i32) -> Option<u8> {
    let edge = dynamic_at(world, source)
        .as_ref()
        .and_then(|s| conveyor_facing_edge(s, t.position))
        .unwrap_or(source);
    aligned_direction(t.position, edge)
}

/// A self offer has relative direction -1 and tests occupied slot 1.
pub(crate) fn allows_stack(world: &DynamicWorld, t: &DynamicTile) -> bool {
    link(world, t).is_some() && Duct::current(t).is_none_or(|d| d.occupied[1].is_none())
}

pub(crate) fn accepts_liquid(world: &DynamicWorld, t: &DynamicTile, source: i32) -> bool {
    let Some(sender) = dynamic_at(world, source) else {
        return false;
    };
    if sender.team != t.team
        || (link(world, t).is_none() && link(world, &sender) != Some(t.position))
    {
        return false;
    }
    let Some(rel) = facing(world, t, source) else {
        return false;
    };
    let feeder = Duct::current(t).and_then(|s| s.occupied[usize::from((rel + 2) % 4)]);
    rel != t.rotation && feeder.is_none_or(|p| p == sender.position)
}

/// Return the direction that handleItem must serialize on reception.
pub(crate) fn admission(
    world: &DynamicWorld,
    t: &DynamicTile,
    item: i16,
    source: i32,
) -> Option<u8> {
    let rel = facing(world, t, source)?;
    let src = dynamic_at(world, source);
    if src.as_ref().is_some_and(|q| q.team != t.team) {
        return None;
    }
    let rear = rel == t.rotation.wrapping_add(2) % 4;
    let cap = transport(t.block)?.capacity;
    let ok = match t.block {
        272 => t.stored_amount == 0 && rel != t.rotation,
        273 => {
            t.stored_amount == 0
                && (rear
                    || src.is_some_and(|q| {
                        let b = block_stats(q.block);
                        b.has_items
                            && b.is_duct
                            && block_placement(q.block).rotate
                            && offset_position(q.position, q.rotation) == t.position
                    }))
        }
        274..=276 => t.stored_amount == 0 && rear,
        277 => {
            rel != t.rotation
                && inventory_total(&t.inventory) < cap
                && link(world, t).is_some()
                && Duct::current(t).is_none_or(|s| s.occupied[usize::from((rel + 2) % 4)].is_none())
        }
        280 => {
            rear && inventory_total(&t.inventory) < cap
                && !t.inventory.iter().any(|&(id, n)| id != item && n > 0)
                && Duct::current(t).is_none_or(|s| !s.unloading)
        }
        _ => false,
    };
    ok.then_some(rel)
}

pub(crate) fn insert(t: &mut DynamicTile, id: i16, dir: u8) -> bool {
    match t.block {
        272..=276 if t.stored_amount == 0 => {
            t.stored_item = id;
            t.stored_amount = 1;
            t.transport_progress = -1.;
            if t.block <= 273 {
                t.duct_rec_dir = dir;
            }
        }
        277 | 280 if inventory_total(&t.inventory) < block_stats(t.block).item_capacity => {
            inventory_add(&mut t.inventory, id, 1);
            if t.block == 280 {
                t.transport_progress = -1.;
            }
        }
        _ => return false,
    }
    true
}

fn send(world: &DynamicWorld, t: &DynamicTile, to: i32, id: i16) -> bool {
    if !dynamic_at(world, to).is_some_and(|other| other.team == t.team)
        && core_team_at_position(world, to) != Some(t.team)
    {
        return false;
    }
    accept_logistics_item_from(world, to, id, Some(t.position), 0)
}

fn route(world: &DynamicWorld, t: &DynamicTile, id: i16, cursor: &mut i16) -> bool {
    let front = t.rotation % 4;
    let out = |d| send(world, t, offset_position(t.position, d), id);
    match t.block {
        272 | 273 => out(front),
        275 | 276 => {
            let left = (front + 1) % 4;
            let right = (front + 3) % 4;
            let mut order = if t.block == 275 {
                [front, right, left]
            } else {
                [left, right, front]
            };
            if *cursor != 0 {
                if t.block == 275 {
                    order.swap(1, 2);
                } else {
                    order.swap(0, 1);
                }
            }
            if order.into_iter().any(out) {
                *cursor = if *cursor == 0 { 2 } else { 0 };
                true
            } else {
                false
            }
        }
        _ => router_target(world, t, id, cursor).is_some_and(|to| send(world, t, to, id)),
    }
}

fn router_target(world: &DynamicWorld, t: &DynamicTile, id: i16, cursor: &mut i16) -> Option<i32> {
    let front = t.rotation % 4;
    let filter = configured_item(&t.config);
    let choices = neighbors(world, t);
    for _ in 0..choices.len() {
        let i = (*cursor as usize) % choices.len();
        *cursor = ((i + 1) % choices.len()) as i16;
        let to = choices[i].0;
        let rel = aligned_direction(t.position, to);
        if rel == Some((front + 2) % 4) || filter.is_some_and(|v| (v == id) != (rel == Some(front)))
        {
            continue;
        }
        if can_receive(world, to, id, Some(t.position), 0) {
            return Some(to);
        }
    }
    None
}

fn advance_slot(world: &DynamicWorld, t: &DynamicTile, delta: f32, speed: f32) -> bool {
    if t.stored_amount <= 0 && t.transport_progress == 0. {
        return false;
    }
    let mut progress = t.transport_progress + (delta / speed) * 2.;
    let threshold = 1. - 1. / speed;
    let mut cursor = t.unloader_offset;
    let front = offset_position(t.position, t.rotation);
    let disconnected = t.block <= 273
        && dynamic_at(world, front).is_none()
        && core_team_at_position(world, front).is_none();
    let moved = if disconnected || t.stored_amount == 0 {
        progress = 0.;
        false
    } else if progress >= threshold && route(world, t, t.stored_item, &mut cursor) {
        progress %= threshold;
        true
    } else {
        false
    };
    if let Some(mut live) = world
        .tiles
        .get_mut(&t.position)
        .filter(|b| b.generation == t.generation && b.block == t.block)
    {
        live.transport_progress = progress;
        live.unloader_offset = cursor;
        if moved {
            live.stored_item = -1;
            live.stored_amount = 0;
        }
    }
    moved || progress != t.transport_progress
}

fn advance_bridge(world: &DynamicWorld, t: &DynamicTile, delta: f32, speed: f32) -> bool {
    let to = update_link(world, t);
    if t.inventory.is_empty() {
        return false;
    }
    let Some(link) = to else {
        let Some(item) = t.inventory.iter().filter(|e| e.1 > 0).map(|e| e.0).min() else {
            return false;
        };
        if send(world, t, offset_position(t.position, t.rotation), item) {
            if let Some(mut live) = world.tiles.get_mut(&t.position) {
                return inventory_remove(&mut live.inventory, item, 1);
            }
        }
        return false;
    };
    let capacity = block_stats(t.block).item_capacity;
    if world
        .tiles
        .get(&link)
        .is_none_or(|q| inventory_total(&q.inventory) >= capacity)
    {
        return false;
    }
    let mut progress = t.production_progress + delta;
    // The bridge crosses the interval strictly after its boundary. Even
    // when there is no transfer the remainder belongs to the next tick.
    while progress > speed {
        let next = {
            let Some(mut live) = world.tiles.get_mut(&t.position) else {
                return false;
            };
            let start = Duct::state(&mut live).take_index;
            let next = live
                .inventory
                .iter()
                .filter(|e| e.1 > 0)
                .map(|e| e.0)
                .min_by_key(|&id| (id - start).rem_euclid(22));
            if let Some(id) = next {
                Duct::state(&mut live).take_index = id + 1;
                inventory_remove(&mut live.inventory, id, 1);
            }
            next
        };
        if let Some(id) = next {
            if let Some(mut dest) = world
                .tiles
                .get_mut(&link)
                .filter(|b| b.block == t.block && b.team == t.team)
            {
                insert(&mut dest, id, 0);
            }
        } else {
            progress %= speed;
            if progress == 0. {
                progress = speed;
            }
            break;
        }
        progress -= speed;
    }
    if let Some(mut live) = world.tiles.get_mut(&t.position) {
        live.production_progress = progress;
    }
    true
}

fn charge_sorter(
    t: &DynamicTile,
    spec: &crate::game::building::TransportStats,
    power: f32,
) -> (bool, f32) {
    let mut unloading = Duct::current(t).is_some_and(|v| v.unloading);
    let mut progress = t.transport_progress;
    if !unloading && inventory_total(&t.inventory) >= spec.capacity {
        // StackRouter advances once per update, independent of Time.delta.
        progress += power.clamp(0., 1.) + spec.base_efficiency;
        if progress >= spec.speed {
            unloading = true;
            progress %= spec.speed;
        }
    }
    (unloading, progress)
}

pub(crate) fn isolated(t: &mut DynamicTile, dt: f32, power: f32) -> bool {
    if !t.enabled {
        return false;
    }
    let old = t.transport_progress;
    let spec = transport(t.block).expect("duct");
    if t.block == 280 {
        let (unloading, progress) = charge_sorter(t, spec, power);
        t.transport_progress = progress;
        Duct::state(t).unloading = unloading;
    } else if t.block <= 273 || t.stored_amount == 0 {
        // The straight ducts need a downstream tile to advance.
        t.transport_progress = 0.;
    } else {
        t.transport_progress += dt * t.modifiers.time_scale / spec.speed * 2.;
    }
    old != t.transport_progress
}

fn advance_sorter(world: &DynamicWorld, t: &DynamicTile, power: f32) -> bool {
    let mut unloading = Duct::current(t).is_some_and(|d| d.unloading);
    if t.inventory.is_empty() && !unloading {
        return false;
    }
    let spec = transport(t.block).unwrap();
    let mut progress = t.transport_progress;
    let mut cursor = t.unloader_offset;
    let mut moved = 0;
    if let Some(&(id, amount)) = t.inventory.iter().filter(|e| e.1 > 0).min_by_key(|e| e.0) {
        (unloading, progress) = charge_sorter(t, spec, power);
        if unloading {
            while moved < amount.min(spec.capacity) && route(world, t, id, &mut cursor) {
                moved += 1;
            }
            if moved >= amount {
                // The loop in StackRouter obtains the following destination
                // before testing whether the stack still has an item.
                router_target(world, t, id, &mut cursor);
                unloading = false;
            }
        }
        if moved > 0 {
            if let Some(mut live) = world.tiles.get_mut(&t.position) {
                inventory_remove(&mut live.inventory, id, moved);
            }
        }
    } else {
        unloading = false;
    }
    if let Some(mut live) = world.tiles.get_mut(&t.position) {
        live.unloader_offset = cursor;
        live.transport_progress = progress;
        Duct::state(&mut live).unloading = unloading;
    }
    moved != 0 || progress != t.transport_progress
}

fn available(world: &DynamicWorld, t: &DynamicTile, item: i16) -> bool {
    block_stats(t.block).unloadable
        && (!super::stack::is_stack(t.block) || super::stack::state(world, t) != super::stack::LOAD)
        && super::unloader::count(t, item) > 0
}

pub(crate) fn remove(world: &DynamicWorld, from: &DynamicTile, item: i16) -> bool {
    let Some(mut live) = world.tiles.get_mut(&from.position).filter(|q| {
        q.block == from.block && q.team == from.team && q.identity() == from.identity()
    }) else {
        return false;
    };
    super::cargo::withdraw(&mut live, item, 1) == 1
}

fn unload(world: &DynamicWorld, t: &DynamicTile) -> Option<i16> {
    let front = offset_position(t.position, t.rotation);
    let back = dynamic_at(
        world,
        offset_position(t.position, t.rotation.wrapping_add(2) % 4),
    )?;
    if back.team != t.team
        || matches!(back.block, 339..=344)
        || storage_linked_to_core(world, &back)
    {
        return None;
    }
    let filter = configured_item(&t.config);
    let start = filter.unwrap_or(t.unloader_offset).rem_euclid(22);
    for step in 0..if filter.is_some() { 1 } else { 22 } {
        let id = (start + step) % 22;
        if available(world, &back, id)
            && can_receive(world, front, id, Some(t.position), 0)
            && send(world, t, front, id)
        {
            remove(world, &back, id);
            return Some(if filter.is_some() {
                t.unloader_offset
            } else {
                id + 1
            });
        }
    }
    None
}

fn advance_unloader(world: &DynamicWorld, t: &DynamicTile, delta: f32, speed: f32) -> bool {
    let mut timer = t.transport_progress + delta;
    let mut offset = t.unloader_offset;
    if timer >= speed {
        if let Some(next) = unload(world, t) {
            offset = next;
        }
        timer %= speed;
    }
    if let Some(mut live) = world.tiles.get_mut(&t.position) {
        live.unloader_offset = offset;
        live.transport_progress = timer;
    }
    true
}

pub(crate) fn advance(world: &DynamicWorld, t: &DynamicTile, delta: f32, power: f32) -> bool {
    if !t.enabled {
        return false;
    }
    let speed = transport(t.block).expect("duct content").speed;
    let dt = delta * t.modifiers.time_scale;
    match t.block {
        272..=276 => advance_slot(world, t, dt, speed),
        277 => advance_bridge(world, t, dt, speed),
        278 => advance_unloader(world, t, dt, speed),
        280 => advance_sorter(world, t, power),
        _ => false,
    }
}
