//! Explicit PowerNode edits are ordered operations. A new cable appends
//! the smaller graph. Cutting a cable visits each reachable side afresh.
use super::{
    power_connected, power_role, sample_role, settle, DynamicTile, DynamicWorld, PowerRole, Sample,
};
use crate::network::buildings::{construction::dynamic_at, router::proximity};
use std::collections::HashSet;

type Vertex = (DynamicTile, PowerRole);

fn vertex(w: &DynamicWorld, p: i32) -> Option<Vertex> {
    let t = dynamic_at(w, p)?;
    let role = power_role(t.block)?;
    Some((t, role))
}

/// Walk from the edited endpoint. Direct neighbours precede explicit
/// cables and a neighbour also listed as a cable occurs only once.
fn branch(w: &DynamicWorld, p: i32, seen: &mut HashSet<i32>) -> Vec<Vertex> {
    let mut entries = vec![];
    if let Some(start) = vertex(w, p).filter(|t| seen.insert(t.0.position)) {
        entries.push(start);
    }
    let mut cursor = 0;
    while cursor < entries.len() {
        let tile = &entries[cursor].0;
        let adj = proximity::ordered_peers(w, tile, None);
        let mut next = vec![];
        for q in adj
            .iter()
            .filter(|q| !tile.power_links.contains(q))
            .chain(&tile.power_links)
        {
            if seen.contains(q) {
                continue;
            }
            if let Some(peer) = vertex(w, *q) {
                if power_connected(w, &entries[cursor], &peer) && seen.insert(peer.0.position) {
                    next.push(peer);
                }
            }
        }
        entries.extend(next);
        cursor += 1;
    }
    entries
}

fn assign(w: &DynamicWorld, entries: &[Vertex]) {
    let mut meter = w.game_state.extras.power_meter.write();
    for (t, _) in entries {
        let rank = meter.next_rank;
        meter.next_rank += 1;
        meter.ranks.insert(t.position, (t.generation, rank));
    }
    meter.topology = None;
}

/// Read the existing networks before adding the new edge. An equal
/// partner joins the configuring node's graph, preserving both orders.
pub(crate) fn joining(w: &DynamicWorld, from: i32, to: i32) {
    let mut seen = HashSet::new();
    let mut left = branch(w, from, &mut seen);
    if seen.contains(&to) || left.is_empty() {
        return;
    }
    let mut right = branch(w, to, &mut seen);
    if right.is_empty() {
        return;
    }
    {
        let meter = w.game_state.extras.power_meter.read();
        for group in [&mut left, &mut right] {
            group.sort_by_cached_key(|(t, _)| meter.key(t.position, t.generation));
        }
    }
    if right.len() > left.len() {
        std::mem::swap(&mut left, &mut right);
    }
    left.extend(right);
    assign(w, &left);
}

/// A cut also updates the new graphs immediately, even if another path
/// keeps both endpoints connected. Other networks retain their readings.
pub(crate) fn cut(w: &DynamicWorld, from: i32, to: i32) {
    let mut seen = HashSet::new();
    let dt = w.game_state.extras.power_meter.read().delta.unwrap_or(1.);
    for start in [from, to] {
        let group = branch(w, start, &mut seen);
        if group.is_empty() {
            continue;
        }
        assign(w, &group);
        let vertices = group
            .into_iter()
            .filter_map(|(t, base)| {
                sample_role(w, &t, dt, base, Sample::BeforeBuildings).map(|role| (t, role))
            })
            .collect::<Vec<_>>();
        if !vertices.is_empty() {
            settle(w, &vertices, Some(dt), true);
        }
    }
}
