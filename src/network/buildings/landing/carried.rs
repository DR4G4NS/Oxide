//! Payloads keep the pad object. A held pad can finish a descent, but
//! a new landing RPC still resolves its current tile, which may be empty.
use super::{
    notify, pad, shipping::Queue, BuildingData, DynamicTile, DynamicWorld, FrameEmit, Landing,
};
use crate::{
    network::world::CarriedPayload,
    state::campaign::shipping::{Location, Request},
};

fn matches(request: Request, tile: &DynamicTile) -> bool {
    tile.block == 428 && request.pos == tile.position && request.generation == tile.generation
}

pub(in crate::network::buildings) fn picked(world: &DynamicWorld, tile: &mut DynamicTile) {
    let mut state = Landing::of(tile);
    // A pad picked up before its first building turn has not yet sampled
    // the full water tank, even when enough water is already present.
    state.sample.get_or_insert(0.);
    tile.building_data = Some(Box::new(BuildingData::Landing(state)));
    if let Some(f) = world.game_state.extras.campaign.lock().freight() {
        for r in &mut f.waiting {
            if matches(*r, tile) {
                r.carried = Some(Location::Pickup);
            }
        }
    }
}

pub(in crate::network::buildings) fn placed(world: &DynamicWorld, tile: &DynamicTile, pos: i32) {
    if let Some(f) = world.game_state.extras.campaign.lock().freight() {
        for r in &mut f.waiting {
            if r.carried.is_some() && matches(*r, tile) {
                r.pos = pos;
                r.retired_priority = None;
                r.carried = None;
            }
        }
    }
}

fn rank(tile: &mut DynamicTile, priority: i32) {
    let mut state = Landing::of(tile);
    state.priority = priority;
    tile.building_data = Some(Box::new(BuildingData::Landing(state)));
}

fn on_board(hold: &[CarriedPayload], request: Request) -> bool {
    hold.iter()
        .any(|p| matches!(p,CarriedPayload::Build(b) if matches(request,&b.tile)))
}

pub(super) fn rerank(
    world: &DynamicWorld,
    current: Option<&mut DynamicTile>,
    request: Request,
    priority: i32,
) {
    if let Some(t) = current.filter(|t| matches(request, t)) {
        rank(t, priority);
        return;
    }
    // With unitPayloadUpdate disabled, the first ground pad still resolves
    // a reservation created just before pickup. Find that exceptional
    // passenger without holding a guard while publishing the changed hold.
    let carrier = world
        .enemies
        .iter()
        .find(|u| on_board(&u.payloads, request))
        .map(|u| u.clone())
        .or_else(|| {
            let key = world
                .players
                .iter()
                .find(|u| on_board(&u.payloads, request))
                .map(|u| *u.key())?;
            crate::network::combat::avatar::body(world, key)
        })
        .or_else(|| {
            let effects = world.game_state.extras.destruction.lock();
            effects
                .wrecks
                .iter()
                .find(|f| on_board(&f.unit.payloads, request))
                .map(|f| f.unit.as_ref().clone())
        });
    if let Some(unit) = carrier {
        crate::network::economy::payload::edit_hold(world, &unit, |hold| {
            for p in hold {
                if let CarriedPayload::Build(b) = p {
                    if matches(request, &b.tile) {
                        rank(&mut b.tile, priority);
                        b.sync.clear();
                        return true;
                    }
                }
            }
            false
        });
    }
}

pub(crate) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    t: &mut DynamicTile,
    dt: f32,
) -> f32 {
    let owner = {
        let rules = world.wave_rules.read_recursive();
        rules.details.sector.as_ref().map(|_| rules.default_team)
    };
    let queue = owner.and_then(|team| Queue::advance(world, out, dt, team, Some(t)));
    let mut state = Landing::of(t);
    let arrival = state.arriving;
    state.update(t, pad(t.block).unwrap(), dt);
    if arrival >= 0 {
        world.game_state.extras.destruction.lock().rand.next_float();
        if state.arriving < 0 && Some(t.team) == owner {
            super::receipt(world, t.team, arrival);
        }
    }
    if let Some(item) = state.ready(t) {
        if Some(t.team) != owner {
            notify(out, crate::network::economy::payload::EMPTY_TILE);
        } else if let Some(queue) = queue {
            queue.reserve(
                world,
                Request {
                    pos: t.position,
                    generation: t.generation,
                    item,
                    retired_priority: Some(state.priority),
                    carried: Some(Location::EmptyTile),
                },
            );
        }
    }
    let efficiency = state.sample.unwrap_or_default();
    t.building_data = Some(Box::new(BuildingData::Landing(state)));
    efficiency
}
