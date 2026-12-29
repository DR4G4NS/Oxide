//! Timers and live missiles follow their turret through pickup and placement.
//! All payloads share a single empty tile. A nonzero generation identifies
//! the actual gun, including when two identical turrets share a hold.
use super::driver;
use crate::{
    network::{
        combat::avatar,
        economy::payload::{edit_hold, EMPTY_TILE},
        outbound::FrameEmit,
        world::{next_building_generation, CarriedPayload, DynamicTile, DynamicWorld, EnemyUnit},
    },
    state::weapons::{ScheduledBarrel, ScheduledShot},
};

pub(crate) fn relocate_turret(w: &DynamicWorld, t: &mut DynamicTile, from: i32, to: i32) {
    let delayed = t.turret.as_ref().is_some_and(|s| s.control.pending > 0);
    if !delayed && t.block != 374 {
        return;
    }
    let old = t.generation;
    if old == 0 {
        t.generation = next_building_generation();
    }
    if t.block == 374 {
        crate::network::combat::guidance::move_launcher(w, t, old, from, to);
    }
    if !delayed {
        return;
    }
    for shot in w.game_state.extras.rounds.lock().iter_mut() {
        if let ScheduledShot::Turret(r) = shot {
            if r.position == from && r.generation == old && r.ammo.block == t.block {
                r.position = to;
                r.generation = t.generation;
            }
        }
    }
}

fn carries(hold: &[CarriedPayload], r: &ScheduledBarrel) -> bool {
    hold.iter().any(|p| {
        matches!(p, CarriedPayload::Build(b)
            if b.tile.generation == r.generation && b.tile.block == r.ammo.block)
    })
}

fn source(w: &DynamicWorld, r: &ScheduledBarrel) -> Option<(EnemyUnit, bool)> {
    if let Some(u) = w.enemies.iter().find(|u| carries(&u.payloads, r)) {
        return Some((u.clone(), false));
    }
    let player = w
        .players
        .iter()
        .find(|u| !u.dead && carries(&u.payloads, r))
        .map(|u| u.unit_id);
    if let Some(id) = player {
        return avatar::body(w, id).map(|u| (u, false));
    }
    let deaths = w.game_state.extras.destruction.lock();
    deaths
        .wrecks
        .iter()
        .find(|f| carries(&f.unit.payloads, r))
        .map(|f| ((*f.unit).clone(), true))
}

pub(super) fn fire(w: &DynamicWorld, out: &dyn FrameEmit, dt: f32, r: ScheduledBarrel) -> bool {
    let Some((u, falling)) = source(w, &r) else {
        return false;
    };
    let Some((index, gun)) = u.payloads.iter().enumerate().find_map(|(i, p)| match p {
        CarriedPayload::Build(b)
            if b.tile.generation == r.generation
                && b.tile.block == r.ammo.block
                && b.tile
                    .turret
                    .as_ref()
                    .is_some_and(|s| s.control.pending > 0) =>
        {
            Some((i, b))
        }
        _ => None,
    }) else {
        return false;
    };
    // Resolve the launch with no unit map or destruction guard held.
    let mut tile = gun.tile.clone();
    let Some(s) = crate::game::turrets::turret(tile.block) else {
        return false;
    };
    driver::carried_step(
        w,
        out,
        &mut tile,
        s,
        dt,
        (u.x, u.y),
        driver::Phase::Delayed(r),
    );
    let publish = |hold: &mut Vec<CarriedPayload>| {
        let Some(CarriedPayload::Build(b)) = hold.get_mut(index) else {
            return false;
        };
        if b.tile.identity() != gun.tile.identity()
            || b.tile.block != tile.block
            || b.tile.team != tile.team
        {
            return false;
        }
        b.tile = tile;
        b.sync.clear();
        true
    };
    if falling {
        let mut deaths = w.game_state.extras.destruction.lock();
        return deaths
            .wrecks
            .iter_mut()
            .find(|f| f.unit.id == u.id)
            .is_some_and(|f| publish(&mut f.unit.payloads));
    }
    edit_hold(w, &u, publish)
}
