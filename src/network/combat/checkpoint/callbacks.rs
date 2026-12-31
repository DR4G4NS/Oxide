//! Recover the shared Time.run order. Removed turrets and expired laser
//! parents have no surviving callback. Never bind to a replacement tile.
use super::{flights::Flights, point};
use crate::{
    game::{bullet_catalog::bullet_stats, turrets::turret},
    network::{
        economy::payload::EMPTY_TILE,
        world::{note_building_generation, CarriedPayload, DynamicTile, DynamicWorld, EnemyUnit},
    },
    state::weapons::{ScheduledBarrel, ScheduledShot},
};
use dashmap::DashMap;
use std::collections::HashMap;

fn live(tiles: &DashMap<i32, DynamicTile>, shot: &ScheduledBarrel) -> bool {
    tiles.get(&shot.position).is_some_and(|t| {
        t.generation == shot.generation && t.block == shot.ammo.block && t.turret.is_some()
    })
}

// A fresh native payload has generation zero and no timer. JSON restores
// a callback only when its nonzero instance is present exactly once.
fn holds(
    shots: &[ScheduledShot],
    bodies: &[EnemyUnit],
    tiles: &DashMap<i32, DynamicTile>,
) -> HashMap<u64, i16> {
    let mut index = HashMap::new();
    if shots
        .iter()
        .any(|s| matches!(s, ScheduledShot::Turret(r) if r.position == EMPTY_TILE))
    {
        let mut register = |p: &CarriedPayload| {
            if let CarriedPayload::Build(b) = p {
                let t = &b.tile;
                if t.generation > 0 && t.generation < u64::MAX && t.turret.is_some() {
                    index
                        .entry(t.generation)
                        .and_modify(|v| *v = -1)
                        .or_insert(t.block);
                }
            }
        };
        for p in bodies.iter().flat_map(|u| &u.payloads) {
            register(p);
        }
        for t in tiles {
            if let Some(p) = t.payload.as_deref() {
                register(p);
            }
        }
    }
    index
}

pub(super) fn retain_carried(
    shots: &mut Vec<ScheduledShot>,
    bodies: &[EnemyUnit],
    tiles: &DashMap<i32, DynamicTile>,
) {
    let guns = holds(shots, bodies, tiles);
    shots.retain(|s| match s {
        ScheduledShot::Turret(r) if r.position == EMPTY_TILE => {
            guns.get(&r.generation) == Some(&r.ammo.block)
        }
        _ => true,
    });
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
        ScheduledShot::Turret(r) => r.position == EMPTY_TILE || live(&w.tiles, r),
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
    bodies: &[EnemyUnit],
) -> bool {
    let guns = holds(shots, bodies, tiles);
    let rays = parents(shots, flights);
    let mut towers = HashMap::new();
    let mut arcs = HashMap::new();
    shots.iter().all(|shot| match shot {
        ScheduledShot::Unit(_) => true,
        ScheduledShot::Turret(r) => {
            let present = if r.position == EMPTY_TILE {
                guns.get(&r.generation) == Some(&r.ammo.block)
            } else {
                live(tiles, r)
            };
            let count = towers.entry((r.position, r.generation)).or_insert(0usize);
            *count += 1;
            *count <= 1024 && present && barrels(r)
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

fn restore_barrel_counts<'a>(
    slots: impl IntoIterator<Item = &'a mut CarriedPayload>,
    carried: &HashMap<u64, usize>,
) {
    for p in slots {
        if let CarriedPayload::Build(b) = p {
            let generation = b.tile.generation;
            if let (Some(&count), Some(turret)) = (carried.get(&generation), b.tile.turret.as_mut())
            {
                note_building_generation(generation);
                turret.control.pending = count;
            }
        }
    }
}

pub(super) fn install(shots: &[ScheduledShot], w: &DynamicWorld) {
    let mut pending = HashMap::new();
    let mut airborne = HashMap::new();
    for shot in shots {
        if let ScheduledShot::Turret(r) = shot {
            if r.position == EMPTY_TILE {
                *airborne.entry(r.generation).or_insert(0usize) += 1;
            } else {
                *pending.entry(r.position).or_insert(0usize) += 1;
            }
        }
    }
    if !airborne.is_empty() {
        for mut t in w.tiles.iter_mut() {
            restore_barrel_counts(t.payload.as_deref_mut(), &airborne);
        }
        for mut u in w.enemies.iter_mut() {
            restore_barrel_counts(&mut u.payloads, &airborne);
        }
        for f in &mut w.game_state.extras.destruction.lock().wrecks {
            restore_barrel_counts(&mut f.unit.payloads, &airborne);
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
