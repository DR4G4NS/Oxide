//! Recover the shared Time.run order. Removed turrets and expired laser
//! parents have no surviving callback. Never bind to a replacement tile.
use super::{flights::Flights, point};
use crate::{
    game::{bullet_catalog::bullet_stats, turrets::turret},
    network::world::{DynamicTile, DynamicWorld},
    state::weapons::{ScheduledBarrel, ScheduledShot},
};
use dashmap::DashMap;
use std::collections::HashMap;

fn live(tiles: &DashMap<i32, DynamicTile>, shot: &ScheduledBarrel) -> bool {
    tiles.get(&shot.position).is_some_and(|t| {
        t.generation == shot.generation && t.block == shot.ammo.block && t.turret.is_some()
    })
}

fn barrels(shot: &ScheduledBarrel) -> bool {
    let r = shot.barrel;
    let Some(stats) = turret(r.block) else {
        return false;
    };
    r.block == shot.ammo.block
        && r.phase < stats.phases
        && r.delay > 0.
        && stats.volley(r.phase).iter().any(|expected| {
            r.delay <= expected.delay
                && r.helix == expected.helix
                && (r.x - expected.x).hypot(r.y - expected.y) <= stats.summon_radius + 0.0001
                && (r.angle - expected.angle).abs() <= stats.summon_spread + 0.0001
        })
}

fn parents(shots: &[ScheduledShot], flights: Option<&Flights>) -> HashMap<i32, i16> {
    if !shots.iter().any(|s| matches!(s, ScheduledShot::Arc(_))) {
        return HashMap::new();
    }
    flights.into_iter().flat_map(Flights::live_ids).collect()
}

pub(super) fn retain_live(shots: &mut Vec<ScheduledShot>, w: &DynamicWorld, flights: &Flights) {
    let rays = parents(shots, Some(flights));
    shots.retain(|shot| match shot {
        ScheduledShot::Unit(_) => true,
        ScheduledShot::Turret(r) => live(&w.tiles, r),
        ScheduledShot::Arc(a) => rays.get(&a.parent) == Some(&a.kind),
    });
}

pub(super) fn valid_units(shots: &[ScheduledShot], armed: &HashMap<i32, i16>) -> bool {
    let mut count = 0usize;
    shots.iter().all(|shot| {
        let ScheduledShot::Unit(r) = shot else {
            return true;
        };
        count += 1;
        count <= armed.len().saturating_mul(1024)
            && armed.get(&r.unit) == Some(&r.kind)
            && super::super::mounts::valid_round(r)
    })
}

pub(super) fn valid(
    shots: &[ScheduledShot],
    tiles: &DashMap<i32, DynamicTile>,
    flights: Option<&Flights>,
) -> bool {
    let rays = parents(shots, flights);
    let mut towers = HashMap::new();
    let mut arcs = HashMap::new();
    shots.iter().all(|shot| match shot {
        ScheduledShot::Unit(_) => true,
        ScheduledShot::Turret(r) => {
            let count = towers.entry(r.position).or_insert(0usize);
            *count += 1;
            *count <= 1024 && live(tiles, r) && barrels(r)
        }
        ScheduledShot::Arc(a) => {
            let count = arcs.entry(a.parent).or_insert(0usize);
            *count += 1;
            *count <= 4096
                && rays.get(&a.parent) == Some(&a.kind)
                && point(a.at)
                && a.angle.is_finite()
                && a.delay >= 0.
                && a.delay.is_finite()
                && bullet_stats(a.kind).is_some_and(|b| {
                    b.lightning_spacing > 0. && a.delay <= b.lightning_delay * 2048.
                })
        }
    })
}

pub(super) fn install(shots: &[ScheduledShot], w: &DynamicWorld) {
    let mut pending = HashMap::new();
    for shot in shots {
        if let ScheduledShot::Turret(r) = shot {
            *pending.entry(r.position).or_insert(0usize) += 1;
        }
    }
    for (position, count) in pending {
        if let Some(mut tile) = w.tiles.get_mut(&position) {
            if let Some(turret) = tile.turret.as_mut() {
                turret.control.pending = count;
            }
        }
    }
}
