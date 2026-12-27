//! Campaign arrivals share a timer per item, regardless of pad count.
//! Never hold a progress guard while inspecting a building, or two
//! building guards while swapping priorities.
use super::{block_stats, config, notify, BuildingData, DynamicWorld, FrameEmit, Landing};
use crate::state::campaign::{shipping::Request, ITEMS};
use std::collections::BTreeMap;

pub(super) fn unlocked(world: &DynamicWorld, item: i16) -> bool {
    let progress = world.game_state.extras.campaign.lock();
    crate::logic::item_name_from_id(item).is_some_and(|name| progress.has(name))
}

pub(super) struct Queue {
    ready: [bool; ITEMS],
    waiting: Vec<Request>,
}

fn priority(world: &DynamicWorld, request: Request) -> Option<i32> {
    let tile = world.tiles.get(&request.pos)?;
    (tile.generation == request.generation
        && tile.block == 428
        && config::selected_item(&tile.config).flatten() == Some(request.item))
    .then(|| Landing::of(&tile).priority)
}

fn update(world: &DynamicWorld, request: Request, priority: i32, arrive: bool) -> bool {
    let Some(mut tile) = world.tiles.get_mut(&request.pos).filter(|t| {
        t.generation == request.generation
            && t.block == 428
            && config::selected_item(&t.config).flatten() == Some(request.item)
    }) else {
        return false;
    };
    let mut pad = Landing::of(&tile);
    pad.priority = priority;
    if arrive {
        pad.begin_descent(request.item);
    }
    tile.building_data = Some(Box::new(BuildingData::Landing(pad)));
    true
}

impl Queue {
    pub(super) fn advance(w: &DynamicWorld, out: &dyn FrameEmit, dt: f32) -> Option<Self> {
        let mut progress = w.game_state.extras.campaign.lock();
        let legacy = progress.legacy();
        let rates = progress.imports();
        let freight = progress.freight()?;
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
        for (item, mut pads) in by_item {
            // The Arc overload sorts float keys, including ties for
            // distinct integer priorities above float's exact range.
            pads.sort_by(|a, b| (a.0 as f32).total_cmp(&(b.0 as f32)));
            let (low, first) = pads[0];
            let (high, last) = pads[pads.len() - 1];
            if update(w, first, high, true) {
                if first != last {
                    update(w, last, low, false);
                }
                if let Some(freight) = w.game_state.extras.campaign.lock().freight() {
                    freight.timers[item as usize] = 0.;
                }
                ready[item as usize] = false;
                notify(out, first.pos);
            }
        }
        Some(Self {
            ready,
            waiting: Vec::new(),
        })
    }

    pub(super) fn request(&mut self, pos: i32, generation: u64, item: i16) {
        if self.ready.get(item as usize) == Some(&true) {
            self.waiting.push(Request {
                pos,
                generation,
                item,
            });
        }
    }

    pub(super) fn finish(self, world: &DynamicWorld) {
        if !self.waiting.is_empty() {
            if let Some(freight) = world.game_state.extras.campaign.lock().freight() {
                freight.waiting = self.waiting;
            }
        }
    }
}
