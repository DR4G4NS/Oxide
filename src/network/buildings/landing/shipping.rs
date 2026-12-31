//! Campaign arrivals share a timer per item, regardless of pad count.
//! Never hold a progress guard while inspecting a building, or two
//! building guards while swapping priorities.
use super::{block_stats, config, notify, BuildingData, DynamicWorld, FrameEmit, Landing};
use crate::state::campaign::{
    shipping::{Location, Request},
    ITEMS,
};
use std::collections::BTreeMap;

pub(super) fn unlocked(world: &DynamicWorld, item: i16) -> bool {
    let progress = world.game_state.extras.campaign.lock();
    crate::logic::item_name_from_id(item).is_some_and(|name| progress.has(name))
}

pub(super) struct Queue {
    ready: [bool; ITEMS],
}

/// The queue holds the old building object. A final configuration
/// change cancels its request, but removal alone keeps its priority.
pub(in crate::network::buildings) fn retire(world: &DynamicWorld, tile: &super::DynamicTile) {
    let mut progress = world.game_state.extras.campaign.lock();
    if let Some(f) = progress.freight() {
        f.waiting.retain_mut(|r| {
            if r.pos != tile.position || r.generation != tile.generation {
                return true;
            }
            if config::selected_item(&tile.config).flatten() != Some(r.item) {
                return false;
            }
            r.retired_priority = Some(Landing::of(tile).priority);
            true
        });
    }
}

fn priority(world: &DynamicWorld, request: Request) -> Option<i32> {
    if let Some(rank) = request.retired_priority {
        return Some(rank);
    }
    let tile = world.tiles.get(&request.pos)?;
    (tile.generation == request.generation
        && tile.block == 428
        && config::selected_item(&tile.config).flatten() == Some(request.item))
    .then(|| Landing::of(&tile).priority)
}

fn rerank(
    world: &DynamicWorld,
    request: Request,
    priority: i32,
    current: Option<&mut super::DynamicTile>,
) {
    if request.carried.is_some() {
        super::carried::rerank(world, current, request, priority);
        return;
    }
    if request.retired_priority.is_some() {
        return;
    }
    if let Some(mut tile) = world
        .tiles
        .get_mut(&request.pos)
        .filter(|t| t.generation == request.generation && t.block == 428)
    {
        let mut pad = Landing::of(&tile);
        pad.priority = priority;
        tile.building_data = Some(Box::new(BuildingData::Landing(pad)));
    }
}

/// LandingPadLanded names a tile. Its current occupant, if any, reads
/// its own configuration and resets the timer for the item it accepts.
fn deliver(world: &DynamicWorld, pos: i32, owner: u8) -> Option<i16> {
    let key = super::super::construction::project_at(world, pos, super::DynamicTile::identity)?;
    let mut tile = world
        .tiles
        .get_mut(&key.position)
        .filter(|t| t.block == 428 && t.identity() == key)?;
    let item = config::selected_item(&tile.config).flatten()?;
    let mut pad = Landing::of(&tile);
    pad.begin_descent(item);
    tile.building_data = Some(Box::new(BuildingData::Landing(pad)));
    (tile.team == owner).then_some(item)
}

impl Queue {
    pub(super) fn advance(
        w: &DynamicWorld,
        out: &dyn FrameEmit,
        dt: f32,
        owner: u8,
        mut current: Option<&mut super::DynamicTile>,
    ) -> Option<Self> {
        let mut progress = w.game_state.extras.campaign.lock();
        let legacy = progress.legacy();
        let rates = progress.imports();
        let freight = progress.freight()?;
        if let Some(tile) = current.as_deref() {
            for r in &mut freight.waiting {
                if r.pos == tile.position && r.generation == tile.generation && r.carried.is_some()
                {
                    r.carried = Some(Location::EmptyTile);
                }
            }
        }
        if freight.queue_updated {
            return Some(Self {
                ready: std::array::from_fn(|i| !legacy && rates[i] > 0. && freight.timers[i] >= 1.),
            });
        }
        freight.queue_updated = true;
        let capacity = block_stats(428).item_capacity as f32;
        let mut ready = [false; ITEMS];
        for (i, timer) in freight.timers.iter_mut().enumerate() {
            let per_frame = rates[i] / 60.;
            if per_frame > 0. {
                *timer += (capacity / per_frame).recip() * dt;
                ready[i] = !legacy && *timer >= 1.;
            } else {
                *timer = 0.;
            }
        }
        let waiting = std::mem::take(&mut freight.waiting);
        drop(progress);
        let mut by_item = BTreeMap::<i16, Vec<(i32, Request)>>::new();
        for request in waiting {
            if let Some(p) = priority(w, request) {
                by_item.entry(request.item).or_default().push((p, request));
            }
        }
        for mut pads in by_item.into_values() {
            // The Arc overload sorts float keys, including ties for
            // distinct integer priorities above float's exact range.
            pads.sort_by(|a, b| (a.0 as f32).total_cmp(&(b.0 as f32)));
            let (low, first) = pads[0];
            let (high, last) = pads[pads.len() - 1];
            let target = if first.carried == Some(Location::EmptyTile) {
                crate::network::economy::payload::EMPTY_TILE
            } else {
                first.pos
            };
            if let Some(item) = deliver(w, target, owner) {
                if let Some(freight) = w.game_state.extras.campaign.lock().freight() {
                    freight.timers[item as usize] = 0.;
                }
                ready[item as usize] = false;
            }
            notify(out, target);
            if first != last {
                rerank(w, first, high, current.as_deref_mut());
                rerank(w, last, low, current.as_deref_mut());
            }
        }
        Some(Self { ready })
    }

    pub(super) fn request(&self, world: &DynamicWorld, pos: i32, generation: u64, item: i16) {
        self.reserve(
            world,
            Request {
                pos,
                generation,
                item,
                retired_priority: None,
                carried: None,
            },
        );
    }

    pub(super) fn reserve(&self, world: &DynamicWorld, request: Request) {
        if self.ready.get(request.item as usize) == Some(&true) {
            if let Some(freight) = world.game_state.extras.campaign.lock().freight() {
                freight.waiting.push(request);
            }
        }
    }
}
