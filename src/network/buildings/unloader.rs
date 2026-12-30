//! A Serpulo unloader balances per-item fill fractions. Storage is a
//! source only. Keep the stable neighbor order between equal-priority pulls.
use super::{cargo, data::BuildingData, router, stack};
use crate::{
    game::{building::transport, content::block_stats},
    network::{
        core_inventory::core_item_capacity,
        economy::{
            configured_item, inventory_add, inventory_count, items_for_team, items_for_team_mut,
            spec::can_receive, storage_linked_to_core,
        },
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Unloader {
    last: i16,
    ports: Vec<Age>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) proximity: Option<Vec<i32>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    excluded: Vec<i32>,
}

/// A disabled core cannot enter the list of providers. A subsequent
/// rule edit affects canUnload on existing providers, but does not add
/// excluded buildings until the next proximity notification.
pub(super) fn refresh(world: &DynamicWorld, tile: &DynamicTile, order: Vec<i32>) {
    let mut excluded = Vec::new();
    if !world.wave_rules.read_recursive().allow_core_unloaders {
        for &pos in &order {
            let other = world.tiles.get(&pos).map(|b| b.clone());
            let linked = other
                .as_ref()
                .is_some_and(|b| storage_linked_to_core(world, b));
            if linked
                || crate::network::world::core_team_at_position(world, pos) == Some(tile.team)
                || other.is_some_and(|b| matches!(b.block, 339..=344))
            {
                excluded.push(pos);
            }
        }
    }
    if let Some(mut current) = world
        .tiles
        .get_mut(&tile.position)
        .filter(|b| b.block == 270 && b.team == tile.team && b.generation == tile.generation)
    {
        let mut data = match current.building_data.take().map(|b| *b) {
            Some(BuildingData::Unloader(data)) => data,
            _ => Unloader::default(),
        };
        data.proximity = Some(order);
        data.excluded = excluded;
        current.building_data = Some(Box::new(BuildingData::Unloader(data)));
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
struct Age {
    position: i32,
    generation: u64,
    wait: u32,
}

struct Port {
    age: Age,
    block: i16,
    core: bool,
    supplies: bool,
    receives: bool,
    inventory: [i32; 22],
    factor: f32,
}

impl Port {
    fn position(&self) -> i32 {
        self.age.position
    }
    fn storage(&self) -> bool {
        matches!(self.block, 339..=348)
    }

    fn observe(world: &DynamicWorld, t: &DynamicTile, pos: i32, block: i16) -> Option<Self> {
        let info = block_stats(block);
        if matches!(block, 339..=348) && !info.unloadable {
            return None;
        }
        // Most neighbours only need a generation and 22 item counts. A
        // linked store or a stack conveyor can ask about another tile, so
        // defer those queries until the guard has been released.
        let (generation, available, special) = if let Some(b) = world.tiles.get(&pos) {
            let special = stack::is_stack(block) || block_stats(b.block).core_merge;
            let available = if info.unloadable && info.has_items {
                quantities(&b)
            } else {
                [0; 22]
            };
            (b.generation, available, special.then(|| b.clone()))
        } else {
            (0, [0; 22], None)
        };
        let core = matches!(block, 339..=344)
            || special
                .as_ref()
                .is_some_and(|b| storage_linked_to_core(world, b));
        // A rule edit changes availability without rebuilding proximity.
        // Preserve the service order of receivers through the pause.
        let can_give = (!core || world.wave_rules.read().allow_core_unloaders)
            && info.unloadable
            && info.has_items
            && (!stack::is_stack(block)
                || special
                    .as_ref()
                    .is_some_and(|b| stack::state(world, b) != stack::LOAD));
        let mut inventory = [0; 22];
        if can_give {
            if core {
                for (n, v) in inventory.iter_mut().zip(items_for_team(world, t.team)) {
                    *n = v;
                }
            } else {
                inventory = available;
            }
        }
        let age = Age {
            position: pos,
            generation,
            wait: 0,
        };
        Some(Self {
            age,
            block,
            core,
            supplies: false,
            receives: false,
            inventory,
            factor: 0.,
        })
    }

    fn live(&self, world: &DynamicWorld, team: u8) -> Option<DynamicTile> {
        world
            .tiles
            .get(&self.position())
            .filter(|b| {
                b.generation == self.age.generation && b.team == team && b.block == self.block
            })
            .map(|b| b.clone())
    }

    fn fill(&self, world: &DynamicWorld, team: u8, item: i16) -> (i32, f32) {
        let (n, cap) = if self.core {
            let cap = if world.wave_rules.read().core_incinerates {
                i32::MAX / 2
            } else {
                core_item_capacity(world, team)
            };
            (
                items_for_team(world, team)
                    .get(item as usize)
                    .copied()
                    .unwrap_or(0),
                cap,
            )
        } else if let Some(b) = self.live(world, team) {
            (count(&b, item), cargo::item_limit(world, &b, item))
        } else {
            return (0, 0.);
        };
        (n, if cap == 0 { 0. } else { n as f32 / cap as f32 })
    }

    fn take(&self, world: &DynamicWorld, team: u8, item: i16) -> bool {
        if self.core {
            if !world.wave_rules.read().allow_core_unloaders {
                return false;
            }
            let mut slots = items_for_team_mut(world, team);
            let Some(n) = slots.get_mut(item as usize).filter(|n| **n > 0) else {
                return false;
            };
            *n -= 1;
            true
        } else {
            world
                .tiles
                .get_mut(&self.position())
                .filter(|b| {
                    b.generation == self.age.generation && b.team == team && b.block == self.block
                })
                .is_some_and(|mut b| cargo::withdraw(&mut b, item, 1) == 1)
        }
    }

    fn refund(&self, world: &DynamicWorld, team: u8, item: i16) {
        if self.core {
            if let Some(n) = items_for_team_mut(world, team).get_mut(item as usize) {
                *n = n.saturating_add(1);
            }
        } else if let Some(mut b) = world.tiles.get_mut(&self.position()).filter(|b| {
            b.generation == self.age.generation && b.team == team && b.block == self.block
        }) {
            if stack::is_stack(self.block) {
                cargo::stack(&mut b, item, 1);
            } else if matches!(self.block, 325..=328 | 337 | 338) && b.inventory.is_empty() {
                b.stored_item = item;
                b.stored_amount += 1;
            } else {
                inventory_add(&mut b.inventory, item, 1);
            }
        }
    }
}

pub(crate) fn count(t: &DynamicTile, item: i16) -> i32 {
    if !t.conveyor_items.is_empty() {
        return t.conveyor_items.iter().filter(|v| v.0 == item).count() as i32;
    }
    if t.stored_item == item
        && matches!(t.block,257..=260|266|267|272..=276|279|325..=328|337|338)
        && t.inventory.is_empty()
    {
        return t.stored_amount.max(0);
    }
    inventory_count(&t.inventory, item)
}

/// Same precedence as count(): conveyor, single-item storage, then
/// ItemModule. Reading duplicate legacy slots in reverse keeps the first.
fn quantities(t: &DynamicTile) -> [i32; 22] {
    let mut amounts = [0; 22];
    if !t.conveyor_items.is_empty() {
        for &(item, _) in &t.conveyor_items {
            if let Some(slot) = amounts.get_mut(item as usize) {
                *slot += 1;
            }
        }
    } else if t.inventory.is_empty() {
        if let Some(slot) = amounts.get_mut(t.stored_item as usize) {
            *slot = count(t, t.stored_item);
        }
    } else {
        for &(item, amount) in t.inventory.iter().rev() {
            if let Some(slot) = amounts.get_mut(item as usize) {
                *slot = amount;
            }
        }
    }
    amounts
}

fn select(world: &DynamicWorld, t: &DynamicTile, ports: &mut [Port], last: i16) -> Option<i16> {
    let filter = configured_item(&t.config);
    let mut ids = (1..=22)
        .map(|i| (last + i) % 22)
        .take(if filter.is_some() { 1 } else { 22 });
    ids.find_map(|id| {
        let id = filter.unwrap_or(id);
        if !ports.iter().any(|p| p.inventory[id as usize] > 0) {
            return None;
        }
        let mut provider = false;
        let mut sink = false;
        let mut pair = false;
        for p in &mut *ports {
            p.receives = !p.storage() && can_receive(world, p.position(), id, Some(t.position), 0);
            p.supplies = p.inventory[id as usize] > 0;
            pair |= provider && p.receives || sink && p.supplies;
            provider |= p.supplies;
            sink |= p.receives;
        }
        pair.then_some(id)
    })
}

fn distribute(
    world: &DynamicWorld,
    t: &DynamicTile,
    ports: &mut [Port],
    item: i16,
    timer: &mut f32,
    speed: f32,
) {
    for p in &mut *ports {
        p.factor = p.fill(world, t.team, item).1;
        p.age.wait = (p.age.wait + 1) % (i32::MAX as u32);
    }
    ports.sort_by(|a, b| {
        let key = |p: &Port| {
            (
                p.storage(),
                p.supplies && !p.receives,
                p.supplies || !p.receives,
            )
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| a.factor.total_cmp(&b.factor))
            .then_with(|| b.age.wait.cmp(&a.age.wait))
    });
    let mut moved = false;
    // A previously disconnected unloader may have accumulated a large
    // backlog. Retain unspent time for the next update.
    for _ in 0..4096 {
        if *timer < speed {
            break;
        }
        let Some(to) = ports.iter().position(|p| {
            p.receives && can_receive(world, p.position(), item, Some(t.position), 0)
        }) else {
            break;
        };
        let Some(from) = ports
            .iter()
            .rposition(|p| p.supplies && p.fill(world, t.team, item).0 > 0)
        else {
            break;
        };
        if from == to
            || (ports[from].receives
                && ports[from].fill(world, t.team, item).1 == ports[to].fill(world, t.team, item).1)
        {
            break;
        }
        // A gate may also border the source. Removing the item first
        // would make a full container eligible as its own destination.
        let Some(delivery) = router::Delivery::plan(
            world,
            t.position,
            ports[to].position(),
            ports[to].block,
            item,
        ) else {
            break;
        };
        if !ports[from].take(world, t.team, item) {
            break;
        }
        if !delivery.send(world, item) {
            ports[from].refund(world, t.team, item);
            break;
        }
        if ports[from].core {
            crate::network::simulation::campaign::core_delta(world, t.team, item, -1);
        }
        ports[from].age.wait = 0;
        ports[to].age.wait = 0;
        *timer -= speed;
        moved = true;
    }
    if !moved {
        *timer = timer.min(speed);
    }
}

impl Unloader {
    pub(crate) fn valid(&self, block: i16) -> bool {
        block == 270
            && (0..22).contains(&self.last)
            && self.proximity.as_ref().is_none_or(|order| {
                order.len() <= 4
                    && order
                        .iter()
                        .enumerate()
                        .all(|(i, p)| !order[..i].contains(p))
            })
            && self.excluded.len() <= 4
            && self.excluded.iter().enumerate().all(|(i, p)| {
                !self.excluded[..i].contains(p)
                    && self
                        .proximity
                        .as_ref()
                        .is_some_and(|order| order.contains(p))
            })
            && self.ports.len() <= 4
            && self.ports.iter().all(|age| age.wait < i32::MAX as u32)
    }

    fn step(&mut self, world: &DynamicWorld, t: &DynamicTile, timer: &mut f32, speed: f32) {
        let mut ports: Vec<_> = router::neighbors(world, t)
            .into_iter()
            .filter(|(pos, _)| !self.excluded.contains(pos))
            .filter_map(|(pos, block)| Port::observe(world, t, pos, block))
            .collect();
        if ports.len() == self.ports.len()
            && self.ports.iter().all(|old| {
                ports
                    .iter()
                    .any(|p| p.position() == old.position && p.age.generation == old.generation)
            })
        {
            ports.sort_by_key(|p| {
                self.ports
                    .iter()
                    .position(|age| age.position == p.position())
            });
            for (p, old) in ports.iter_mut().zip(&self.ports) {
                p.age.wait = old.wait;
            }
        } else if let Some(order) = &self.proximity {
            ports.sort_by_key(|p| {
                order
                    .iter()
                    .position(|&id| id == p.position())
                    .unwrap_or(usize::MAX)
            });
        }
        if ports.len() >= 2 {
            if let Some(item) = select(world, t, &mut ports, self.last) {
                self.last = item;
                distribute(world, t, &mut ports, item, timer, speed);
            } else {
                *timer = timer.min(speed);
            }
        }
        self.ports = ports.into_iter().map(|p| p.age).collect();
    }
}

pub(crate) fn step(world: &DynamicWorld, mut t: DynamicTile, delta: f32) -> bool {
    if !t.enabled {
        return false;
    }
    let speed = transport(270).unwrap().speed;
    let pos = t.position;
    let generation = t.generation;
    let mut timer = t.transport_progress + delta * t.modifiers.time_scale;
    if !timer.is_finite() {
        return false;
    }
    if timer >= speed {
        let mut data = match t.building_data.take().map(|v| *v) {
            Some(BuildingData::Unloader(data)) => data,
            _ => Unloader::default(),
        };
        data.step(world, &t, &mut timer, speed);
        t.building_data = Some(Box::new(BuildingData::Unloader(data)));
    }
    if let Some(mut live) = world
        .tiles
        .get_mut(&pos)
        .filter(|q| q.block == 270 && q.generation == generation)
    {
        live.transport_progress = timer;
        live.building_data = t.building_data;
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unloader_quantities_match_each_item_query_across_storage_formats() {
        for block in 0..crate::game::content::BLOCK_COUNT as i16 {
            let mut tile = DynamicTile {
                block,
                stored_item: 16,
                stored_amount: 7,
                ..Default::default()
            };
            let check = |t: &DynamicTile| {
                assert_eq!(
                    quantities(t),
                    std::array::from_fn(|i| count(t, i as i16)),
                    "block {block}"
                );
            };
            check(&tile);
            tile.stored_amount = -1;
            check(&tile);
            tile.inventory = vec![(3, 8), (21, 7), (3, 4), (-1, 5), (22, 9)];
            check(&tile);
            tile.conveyor_items = vec![(16, 0.3), (0, 0.6), (16, 0.95), (-1, 0.99)];
            check(&tile);
        }
    }
}
