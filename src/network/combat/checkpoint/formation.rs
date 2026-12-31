//! Only a completed group holds offsets. Unfinished per-player batches
//! expire with the session. A native CommandAI read has no group.
use crate::{
    game::unit_types::unit_stats,
    network::{
        units::unit_order_has_active_rts_target,
        world::{EnemyUnit, UnitOrder},
    },
    state::game_state::{FormationSlot, GameState},
};
use std::collections::HashSet;

pub(super) type Member = (i32, FormationSlot);

fn issued(bodies: &[EnemyUnit], orders: &[UnitOrder]) -> HashSet<i32> {
    let mut active: HashSet<_> = orders
        .iter()
        .filter(|o| unit_order_has_active_rts_target(o))
        .map(|o| o.unit_id)
        .collect();
    bodies
        .iter()
        .filter(|u| active.remove(&u.id) && unit_stats(u.unit_type).is_some_and(|s| s.command_ai))
        .map(|u| u.id)
        .collect()
}

pub(super) fn capture(
    state: &GameState,
    bodies: &[EnemyUnit],
    orders: &[UnitOrder],
) -> Vec<Member> {
    let slots = &state.extras.formation_slots;
    if slots.is_empty() {
        return Vec::new();
    }
    let active = issued(bodies, orders);
    let mut result: Vec<_> = slots
        .iter()
        .filter(|entry| active.contains(entry.key()))
        .map(|entry| (*entry.key(), *entry.value()))
        .collect();
    result.sort_unstable_by_key(|row| row.0);
    result
}

pub(super) fn valid(rows: &[Member], bodies: &[EnemyUnit], orders: &[UnitOrder]) -> bool {
    if rows.is_empty() {
        return true;
    }
    let mut available = issued(bodies, orders);
    // Slots are relative to a shared point and can extend past the map.
    // Leave room for a full map diagonal and several separation passes.
    let bounded = |(x, y): (f32, f32)| x.abs() <= 1_000_000. && y.abs() <= 1_000_000.;
    rows.iter().all(|(id, s)| {
        available.remove(id)
            && bounded(s.original)
            && bounded(s.offset)
            && (!s.airborne || s.original == s.offset)
    })
}

pub(super) fn install(rows: Vec<Member>, state: &GameState) {
    for (id, slot) in rows {
        state.extras.formation_slots.insert(id, slot);
    }
}
