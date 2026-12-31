//! The world entity group runs after player updates and before units.
//! Its cursor is independent of the order used for sync packets.
use super::weather;
use crate::{
    network::{
        buildings::spills, economy, outbound::FrameEmit, wire::encode_build_destroyed_frame,
        world::DynamicWorld,
    },
    state::strategy::sync::Member,
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Flights {
    positions: Option<HashMap<i32, usize>>,
}

impl Flights {
    /// Launch storage has its own swap order. Index only when a payload
    /// is in flight and draw its smoke offsets at the actual entity slot.
    pub(super) fn update(&mut self, w: &DynamicWorld, id: i32, dt: f32) {
        let extras = &w.game_state.extras;
        let now = *w.game_state.simulation_time.read();
        let mut flights = extras.launches.lock();
        let positions = self
            .positions
            .get_or_insert_with(|| flights.iter().enumerate().map(|(i, f)| (f.id, i)).collect());
        let Some(&index) = positions.get(&id) else {
            return;
        };
        let mut draws = 0;
        let landed = flights[index].update(now, dt, &mut draws).then(|| {
            let flight = flights.swap_remove(index);
            positions.remove(&id);
            if let Some(other) = flights.get(index) {
                positions.insert(other.id, index);
            }
            flight
        });
        drop(flights);
        if draws != 0 {
            let mut state = extras.destruction.lock();
            for _ in 0..draws {
                state.rand.next_float();
            }
        }
        if let Some(flight) = landed {
            w.strategy.synced.remove(Member::Launch(id));
            let team = w.wave_rules.read().default_team;
            extras.campaign.lock().settle_launches(team, &[flight]);
        }
    }
}

pub(super) fn update(w: &DynamicWorld, out: &dyn FrameEmit, dt: f32) -> bool {
    weather::recycle(w);
    economy::liquids::refresh_spread_masks(w);
    let mut flights = Flights::default();
    let mut changed = false;
    let mut visit = |actor, tile| {
        match (actor, tile) {
            (Member::Weather(id), _) => weather::update(w, id, dt),
            (Member::Launch(id), _) => flights.update(w, id, dt),
            (Member::Puddle(id), Some(pos)) => spills::update(w, out, dt, id, pos),
            (Member::Fire(id), Some(pos)) => {
                if let Some(destroyed) = economy::update_fire(w, out, dt, id, pos) {
                    if let Ok(frame) = encode_build_destroyed_frame(destroyed) {
                        out.broadcast(frame);
                    }
                }
            }
            _ => return,
        }
        changed = true;
    };
    let group = &w.strategy.synced;
    group.update_world(&mut visit);
    // Standalone worlds can own an independent liquid system. Hosted
    // worlds share both the entity allocator and this group.
    if !w.puddles.synced.same_group(group) {
        w.puddles.synced.update_world(visit);
    }
    changed
}
