//! Routers select a neighbor before deciding whether to send. A probe must
//! never change a downstream conveyor, gate, core inventory or flow counter.
mod gates;
pub(crate) mod proximity;
use super::{construction::project_at, data::BuildingData};
use crate::{
    game::{arc_angle, building::transport, content::block_stats},
    network::{
        economy::{
            accept_logistics_item_from, building_center, offset_position, spec::can_receive,
        },
        world::{core_team_at_position, ControlledUnit, DynamicTile, DynamicWorld},
    },
};
pub(super) use gates::Delivery;
pub(crate) use gates::Selector;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Router {
    cycles: [u8; 22],
    input: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proximity: Option<Vec<i32>>,
}

impl Router {
    pub(crate) fn tracks(block: i16) -> bool {
        matches!(block, 266 | 267) || crate::network::economy::is_liquid_router(block)
    }

    pub(crate) fn valid(&self, block: i16) -> bool {
        Self::tracks(block)
            && if matches!(block, 266 | 267) {
                self.cycles.iter().all(|&n| n < 8)
            } else {
                self.cycles == [0; 22] && self.input.is_none()
            }
            && self.proximity.as_ref().is_none_or(|order| {
                order.len() <= 4 * usize::from(block_stats(block).size)
                    && order
                        .iter()
                        .enumerate()
                        .all(|(i, p)| !order[..i].contains(p))
            })
    }
    pub(crate) fn uninitialized(tile: &DynamicTile) -> bool {
        if tile.block == 270 {
            return !matches!(tile.building_data.as_deref(), Some(BuildingData::Unloader(u)) if u.proximity.is_some());
        }
        Self::tracks(tile.block)
            && !matches!(
                tile.building_data.as_deref(),
                Some(BuildingData::Router(r)) if r.proximity.is_some()
            )
    }
    fn on(t: &mut DynamicTile) -> &mut Self {
        let data = t
            .building_data
            .get_or_insert_with(|| Box::new(BuildingData::Router(Self::default())));
        if !matches!(data.as_ref(), BuildingData::Router(_)) {
            **data = BuildingData::Router(Self::default());
        }
        match data.as_mut() {
            BuildingData::Router(r) => r,
            _ => unreachable!(),
        }
    }
}

pub(crate) fn insert(t: &mut DynamicTile, source: Option<i32>, item: i16) -> bool {
    if t.stored_amount > 0 || !(0..22).contains(&item) {
        return false;
    }
    t.stored_item = item;
    t.stored_amount = 1;
    t.transport_progress = 0.;
    Router::on(t).input = source;
    true
}

pub(crate) fn instant(block: i16) -> bool {
    block_stats(block).instant_transfer
}

pub(in crate::network) fn edge_offsets(block: i16) -> impl ExactSizeIterator<Item = (i32, i32)> {
    // Only the size determines a perimeter. Never cache its occupants or
    // the router's proximity order, which can change in the same frame.
    use std::sync::OnceLock;
    type Ring = Vec<(i32, i32)>;
    static RINGS: [OnceLock<Ring>; 256] = [const { OnceLock::new() }; 256];
    let size = crate::game::content::block_size(block);
    RINGS[usize::from(size)]
        .get_or_init(|| sorted_edges(i32::from(size)))
        .iter()
        .copied()
}

fn sorted_edges(size: i32) -> Vec<(i32, i32)> {
    let bottom = -((size - 1) / 2);
    let top = size / 2;
    let mut offsets = Vec::with_capacity((4 * size) as usize);
    for i in bottom..=top {
        offsets.extend([(top + 1, i), (i, top + 1), (bottom - 1, i), (i, bottom - 1)]);
    }
    offsets.sort_by(|&(x, y), &(u, v)| {
        arc_angle(x as f32, y as f32).total_cmp(&arc_angle(u as f32, v as f32))
    });
    offsets
}

struct Contact {
    generation: u64,
    position: i32,
    block: i16,
    // First index in the perimeter. On a one-cell bridge this is also
    // the cardinal direction of the touching cell, even at a corner.
    edge: u8,
}

/// Deduplicate multi-tile buildings in the same order as the block perimeter.
fn edge_buildings(world: &DynamicWorld, t: &DynamicTile) -> Vec<Contact> {
    let offsets = edge_offsets(t.block);
    let mut orders: Vec<Contact> = Vec::with_capacity(offsets.len());
    for (edge, (x, y)) in offsets.enumerate() {
        let px = (t.position >> 16) + x;
        let py = i32::from(t.position as i16) + y;
        if !(0..world.width).contains(&px) || !(0..world.height).contains(&py) {
            continue;
        }
        let p = (px << 16) | py;
        if let Some((team, generation, position, block)) = project_at(world, p, |other| {
            (other.team, other.generation, other.position, other.block)
        }) {
            if team == t.team && block != 0 && !orders.iter().any(|q| q.position == position) {
                orders.push(Contact {
                    generation,
                    position,
                    block,
                    edge: edge as u8,
                });
            }
        } else if core_team_at_position(world, p) == Some(t.team) {
            let origin = super::construction::base_origin(world, p);
            if !orders.iter().any(|q| q.position == origin) {
                orders.push(Contact {
                    generation: 0,
                    position: origin,
                    block: 339,
                    edge: edge as u8,
                });
            }
        }
    }
    orders
}

/// Only live adjacent origins are candidates. Saved proximity can influence
/// their order but can never authorize delivery to an unrelated tile.
fn ordered_contacts(world: &DynamicWorld, t: &DynamicTile) -> Vec<Contact> {
    let mut orders = edge_buildings(world, t);
    let contacts = crate::network::economy::heat::contacts::orders_outputs(t.block)
        .then(|| world.strategy.heat.lock());
    let proximity = match t.building_data.as_deref() {
        Some(BuildingData::Router(r)) => r.proximity.as_deref().unwrap_or_default(),
        Some(BuildingData::Unloader(u)) => u.proximity.as_deref().unwrap_or_default(),
        _ => contacts
            .as_ref()
            .and_then(|c| c.peers(t))
            .unwrap_or_default(),
    };
    orders.sort_by_key(|site| {
        (
            proximity
                .iter()
                .position(|&q| site.position == q)
                .unwrap_or(usize::MAX),
            site.generation,
        )
    });
    orders
}

pub(crate) fn neighbors(world: &DynamicWorld, t: &DynamicTile) -> Vec<(i32, i16)> {
    ordered_contacts(world, t)
        .into_iter()
        .map(|c| (c.position, c.block))
        .collect()
}

/// A bridge rejects the *face* occupied by each incoming link. Return
/// the touching cell for this test. Transfer code resolves its owner.
pub(crate) fn bridge_outlets(world: &DynamicWorld, t: &DynamicTile) -> Vec<i32> {
    debug_assert_eq!(crate::game::content::block_size(t.block), 1);
    ordered_contacts(world, t)
        .into_iter()
        .map(|c| offset_position(t.position, c.edge))
        .collect()
}

fn manual(world: &DynamicWorld, t: &DynamicTile) -> Option<Option<i32>> {
    if !matches!(t.block, 266 | 267) {
        return None;
    }
    let p = world
        .player_sessions
        .iter()
        .find(|p| p.controlled_unit == ControlledUnit::Building(t.position))?;
    if !p.shooting {
        return Some(None);
    }
    let (x, y) = building_center(t.position, t.block);
    let dir = ((arc_angle(p.mouse_x - x, p.mouse_y - y) + 45.) / 90.) as u8 % 4;
    Some(Some(offset_position(t.position, dir)))
}

pub(crate) fn charge(t: &DynamicTile, dt: f32) -> f32 {
    let spec = transport(t.block).expect("router stats");
    t.transport_progress + (1. / spec.speed) * (dt * t.modifiers.time_scale)
}

pub(crate) fn advance(world: &DynamicWorld, t: DynamicTile, dt: f32) -> bool {
    let id = t.stored_item;
    if !t.enabled || t.stored_amount <= 0 || !(0..22).contains(&id) {
        return false;
    }
    let time = charge(&t, dt);
    let mut next = None;
    let target = if let Some(p) = manual(world, &t) {
        p.and_then(|p| project_at(world, p, |other| (other.team, other.position, other.block)))
            .filter(|&(team, _, _)| team == t.team)
            .map(|(_, pos, block)| (pos, block))
    } else {
        let (start, src) = match t.building_data.as_deref() {
            Some(BuildingData::Router(r)) => (usize::from(r.cycles[id as usize]), r.input),
            _ => (0, None),
        };
        let adjacent = neighbors(world, &t);
        (0..adjacent.len()).find_map(|step| {
            let at = (start + step) % adjacent.len();
            let (p, b) = adjacent[at];
            if (b == 268 && Some(p) == src) || !can_receive(world, p, id, Some(t.position), 0) {
                return None;
            }
            next = Some(((at + 1) % adjacent.len()) as u8);
            Some((p, b))
        })
    };
    let sent = target.is_some_and(|(p, b)| {
        (time >= 1. || !(matches!(b, 266 | 267) || instant(b)))
            && accept_logistics_item_from(world, p, id, Some(t.position), 0)
    });
    if let Some(mut live) = world
        .tiles
        .get_mut(&t.position)
        .filter(|q| q.block == t.block && q.generation == t.generation)
    {
        if sent {
            if let Some(index) = next {
                Router::on(&mut live).cycles[id as usize] = index;
            }
            live.stored_amount = 0;
            live.stored_item = -1;
            live.transport_progress = 0.;
        } else {
            live.transport_progress = time.min(1.);
        }
    }
    sent || t.transport_progress < 1.
}

/// Shared dumpAccumulate routing. The caller owns the fractional clock
/// and supplies the number of completed attempts.
pub(crate) fn dump(world: &DynamicWorld, t: &mut DynamicTile, cursor: &mut u8, attempts: usize) {
    use crate::network::economy::{inventory_remove, inventory_total};
    if attempts == 0 || t.inventory.is_empty() {
        return;
    }
    let targets = neighbors(world, t);
    if targets.is_empty() {
        return;
    }
    t.inventory.sort_by_key(|v| v.0);
    for _ in 0..attempts.min(inventory_total(&t.inventory).max(0) as usize) {
        let mut sent = false;
        for _ in 0..targets.len() {
            let i = usize::from(*cursor) % targets.len();
            *cursor = ((i + 1) % targets.len()) as u8;
            let Some(&(id, _)) = t.inventory.iter().find(|&&(id, n)| {
                n > 0 && accept_logistics_item_from(world, targets[i].0, id, Some(t.position), 0)
            }) else {
                continue;
            };
            inventory_remove(&mut t.inventory, id, 1);
            sent = true;
            break;
        }
        if !sent {
            break;
        }
    }
}
