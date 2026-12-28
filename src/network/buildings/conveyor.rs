//! Vanilla belt items have both a forward and a lateral position. The
//! server keeps the front item at index zero. The Java arrays run in the
//! opposite direction. Admission uses the preceding update's minimum Y.
use super::data::BuildingData;
use crate::engine::world_stream::entity_content::EntityContent;
mod motion;
use crate::network::{
    codec::{Reads, Writes},
    economy::{
        conveyor_accept_minitem, conveyor_side_insert_index, normalized_conveyor_items,
        CONVEYOR_ITEM_SPACE,
    },
    world::DynamicTile,
};
pub(crate) use motion::push;
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Error, ErrorKind, Result};

pub(crate) const CAPACITY: usize = 3;
pub(crate) type Queue = Vec<(i16, f32)>;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Belt {
    offsets: [f32; CAPACITY],
    pub(crate) minimum: f32,
    mid: u8,
    /// Local timer, reset when the queue clears. It never crosses TypeIO.
    #[serde(skip)]
    pub(crate) clog_heat: f32,
}

impl Default for Belt {
    fn default() -> Self {
        Self {
            offsets: [0.; CAPACITY],
            minimum: 1.,
            mid: 0,
            clog_heat: 0.,
        }
    }
}

impl Belt {
    pub(crate) fn valid(&self, t: &DynamicTile) -> bool {
        matches!(t.block, 257 | 258 | 260)
            && t.conveyor_items.len() <= CAPACITY
            && self
                .offsets
                .iter()
                .all(|x| x.is_finite() && x.abs() <= 1.01)
            && (0.0..=1.0).contains(&self.minimum)
            && usize::from(self.mid) < CAPACITY
            && t.conveyor_items.iter().all(|&(id, y)| {
                crate::game::content::item_stats(id).is_some() && (0.0..=1.0).contains(&y)
            })
    }

    pub(crate) fn live(t: &DynamicTile) -> Option<Self> {
        match t.building_data.as_deref() {
            Some(BuildingData::Belt(belt)) if belt.valid(t) => Some(*belt),
            _ => None,
        }
    }

    pub(crate) fn of(t: &DynamicTile, items: &[(i16, f32)]) -> Self {
        Self::live(t).unwrap_or_else(|| Self {
            minimum: conveyor_accept_minitem(items),
            mid: items
                .len()
                .saturating_sub(conveyor_side_insert_index(items)) as u8,
            ..Default::default()
        })
    }

    pub(crate) fn offset(&self, idx: usize) -> f32 {
        self.offsets[idx]
    }

    pub(crate) fn set_rear_offset(t: &mut DynamicTile, offset: f32) {
        let Some(i) = t.conveyor_items.len().checked_sub(1) else {
            return;
        };
        if let Some(BuildingData::Belt(belt)) = t.building_data.as_deref_mut() {
            if let Some(slot) = belt.offsets.get_mut(i) {
                *slot = offset;
            }
        }
    }

    pub(crate) fn store(self, t: &mut DynamicTile, items: Queue) {
        let (item, y) = items.first().copied().unwrap_or((-1, 0.));
        t.stored_item = item;
        t.stored_amount = items.len() as i32;
        t.transport_progress = y;
        t.inventory.clear();
        t.conveyor_items = items;
        if let Some(BuildingData::Belt(old)) = t.building_data.as_deref_mut() {
            *old = self;
        } else {
            t.building_data = Some(Box::new(BuildingData::Belt(self)));
        }
    }

    pub(crate) fn insert(&mut self, items: &mut Queue, item: i16, offset: f32) {
        let side = offset != 0.;
        let i = if side {
            items.len().saturating_sub(usize::from(self.mid))
        } else {
            items.len()
        };
        self.offsets[i..].rotate_right(1);
        self.offsets[i] = offset;
        items.insert(i, (item, if side { 0.5 } else { 0. }));
    }

    fn remove(&mut self, items: &mut Queue, index: usize) {
        self.offsets[index..].rotate_left(1);
        self.offsets[CAPACITY - 1] = 0.;
        items.remove(index);
    }

    pub(crate) fn advance(
        &mut self,
        items: &mut Queue,
        step: f32,
        limit: f32,
        mut pass: impl FnMut(i16, f32) -> bool,
    ) {
        self.minimum = 1.;
        self.mid = 0;
        let mut i = 0;
        while i < items.len() {
            let front = if i == 0 { 100. } else { items[i - 1].1 };
            let (item, y) = items[i];
            let moved = (front - CONVEYOR_ITEM_SPACE - y).clamp(0., step);
            let next = (y + moved).min(limit);
            items[i].1 = next;
            let java_index = items.len() - 1 - i;
            if next > 0.5 && java_index > 0 {
                self.mid = (java_index - 1) as u8;
            }
            let x = self.offsets[i];
            self.offsets[i] = if x < 0. {
                (x + step * 2.).min(0.)
            } else {
                (x - step * 2.).max(0.)
            };
            if next >= 1. && pass(item, self.offsets[i]) {
                self.remove(items, i);
            } else {
                self.minimum = self.minimum.min(next);
                i += 1;
            }
        }
    }
}

pub(crate) fn deposit_on_belt(t: &mut DynamicTile, item: i16, requested: i32) -> i32 {
    push_stack(t, item, requested, true)
}

/// setProp calls ConveyorBuild.handleStack directly, bypassing the
/// entrance-spacing check of acceptStack.
pub(crate) fn set_stack(t: &mut DynamicTile, item: i16, requested: i32) -> i32 {
    push_stack(t, item, requested, false)
}

fn push_stack(t: &mut DynamicTile, item: i16, requested: i32, check_space: bool) -> i32 {
    let mut items = normalized_conveyor_items(t);
    let mut belt = Belt::of(t, &items);
    let room = CAPACITY.saturating_sub(items.len()) as i32;
    let amount = if check_space {
        requested.min((belt.minimum / CONVEYOR_ITEM_SPACE) as i32)
    } else {
        requested
    }
    .clamp(0, room);
    for i in (0..amount).rev() {
        belt.offsets[items.len()] = 0.;
        items.push((item, i as f32 * CONVEYOR_ITEM_SPACE));
    }
    if amount > 0 {
        belt.store(t, items);
    }
    amount
}

pub(crate) fn withdraw(t: &mut DynamicTile, item: i16, requested: i32) -> i32 {
    let mut items = normalized_conveyor_items(t);
    let mut belt = Belt::of(t, &items);
    let mut taken = 0;
    for i in (0..items.len()).rev() {
        if taken < requested && items[i].0 == item {
            belt.remove(&mut items, i);
            taken += 1;
        }
    }
    if taken > 0 {
        belt.store(t, items);
    }
    taken
}

pub(crate) fn write_tail(out: &mut Vec<u8>, t: &DynamicTile, items: &[(i16, f32)]) -> Result<()> {
    let belt = Belt::of(t, items);
    out.write_i(items.len() as i32)?;
    for (i, &(id, y)) in items.iter().enumerate().rev() {
        out.write_s(id)?;
        out.write_b((belt.offset(i) * 127.) as i8 as u8)?;
        out.write_b((y * 255. - 128.) as i8 as u8)?;
    }
    Ok(())
}

/// Read bounded arrays before committing the queue. Revision zero packed
/// the 8-bit ID and both signed offsets into the first three bytes of an int.
pub(crate) fn read_tail(
    tile: &mut DynamicTile,
    raw: &[u8],
    revision: u8,
    ids: &EntityContent,
) -> Result<()> {
    let mut r = Cursor::new(raw);
    let n = r.read_i()?;
    if !(0..=CAPACITY as i32).contains(&n) || raw.len() != 4 + 4 * n as usize {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid conveyor length",
        ));
    }
    let mut items = Vec::with_capacity(n as usize);
    let mut belt = Belt::default();
    for i in (0..n as usize).rev() {
        let id = if revision == 0 {
            i16::from(r.read_b()?)
        } else {
            r.read_s()?
        };
        let id = ids.item(id)?;
        if crate::game::content::item_stats(id).is_none() {
            return Err(Error::new(ErrorKind::InvalidData, "unknown conveyor item"));
        }
        belt.offsets[i] = f32::from(r.read_b()? as i8) / 127.;
        let y = (f32::from(r.read_b()? as i8) + 128.) / 255.;
        if revision == 0 {
            r.read_b()?;
        }
        items.push((id, y));
    }
    items.reverse();
    // ConveyorBuild.read ends with updateTile before the facing
    // neighbour is available. The saved base sample and boost determine
    // this one step. An isolated tail has no consumption sample.
    let efficiency = std::mem::take(&mut tile.modifiers.storage_efficiency);
    let speed = crate::game::building::transport_version(tile.block, ids.profile)
        .unwrap()
        .speed;
    let step = speed * ((f32::from(efficiency[0]) / 255.) * tile.modifiers.time_scale);
    belt.advance(&mut items, step, 1., |_, _| false);
    tile.config = vec![0];
    belt.store(tile, items);
    Ok(())
}
