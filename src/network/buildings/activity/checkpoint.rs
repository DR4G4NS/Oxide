//! JSON retains the update order after swaps and transports going to sleep.
//! Native MSAV loads reconstruct the initial group from the map.
use super::{is_conduit, is_plain_conveyor, updating, DynamicTile};
use crate::state::{game_state::GameState, physics::BuildingOrder};
use dashmap::DashMap;
use std::collections::{HashMap, HashSet};

pub(crate) fn capture(state: &GameState, tiles: &[DynamicTile]) -> Option<BuildingOrder> {
    if tiles.is_empty() {
        return None;
    }
    let live = tiles
        .iter()
        .filter(|t| updating(t))
        .map(|t| (t.position, (t.generation, t.block)))
        .collect();
    let group = state.extras.buildings.lock().clone();
    group.checkpoint(&live)
}

pub(crate) fn valid(order: &BuildingOrder, tiles: &DashMap<i32, DynamicTile>) -> bool {
    let mut live: HashMap<_, _> = tiles
        .iter()
        .filter(|t| updating(t))
        .map(|t| (t.position, (t.generation, t.block)))
        .collect();
    if order.active.len() + order.sleeping.len() != live.len()
        || order.idle.len() > order.active.len()
    {
        return false;
    }
    let transport = |block| is_plain_conveyor(block) || is_conduit(block);
    let mut waiting = HashSet::new();
    for &(pos, elapsed) in &order.idle {
        if !(0.0..60.).contains(&elapsed) || !waiting.insert(pos) {
            return false;
        }
    }
    for &(pos, age) in &order.active {
        let Some((generation, block)) = live.remove(&pos) else {
            return false;
        };
        if age != generation || waiting.remove(&pos) && !transport(block) {
            return false;
        }
    }
    waiting.is_empty()
        && order.sleeping.iter().all(|&(pos, age)| {
            live.remove(&pos).is_some_and(|(generation, block)| {
                age == generation
                    && (transport(block) || super::super::construction::is_construct_block(block))
            })
        })
}

#[cfg(test)]
pub(crate) fn interrupt(world: &super::DynamicWorld) {
    let state = &world.game_state;
    let tiles: Vec<_> = world.tiles.iter().map(|t| t.value().clone()).collect();
    let bytes = serde_json::to_vec(&capture(state, &tiles)).unwrap();
    *state.extras.buildings.lock() = Default::default();
    if let Some(order) = serde_json::from_slice::<Option<BuildingOrder>>(&bytes).unwrap() {
        assert!(valid(&order, &world.tiles));
        *state.extras.buildings.lock() = order.restore();
    }
    assert_eq!(serde_json::to_vec(&capture(state, &tiles)).unwrap(), bytes);
}
