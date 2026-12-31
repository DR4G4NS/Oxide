//! A carried UnitBlock runs on the carrier's grid at the carrier's
//! position. The empty tile cannot receive unitBlockSpawn, so a released
//! unit can keep following the output vector without joining Groups twice.
use super::*;
use crate::network::economy::payload::{launch_unit_payload, push_output};

use crate::network::{
    economy::{loader, payload::EMPTY_TILE},
    units::{self, tether},
};

/// A dropped UnitBlock keeps its payload. Until a successful dump, the
/// passenger and the body in Groups.unit refer to the same unit. Refresh
/// from the active body before the building can move it again.
pub(super) fn refresh_placed(w: &DynamicWorld, t: &DynamicTile) -> bool {
    let Some(CarriedPayload::Unit(view)) = t.payload.as_deref() else {
        return false;
    };
    if !view.live_output() {
        return false;
    }
    let body = w
        .enemies
        .get(&view.id)
        .filter(|u| u.team == view.team && u.unit_type == view.unit_type && u.health > 0.)
        .map(|u| u.clone());
    let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|v| v.identity() == t.identity())
    else {
        return true;
    };
    let Some(CarriedPayload::Unit(unit)) = live.payload.as_deref_mut() else {
        return true;
    };
    if unit.id != view.id || !unit.live_output() {
        return true;
    }
    if let Some(body) = body {
        *unit = body;
        unit.mark_live_output();
        false
    } else {
        // A missing body must not be re-created from a passenger view.
        live.payload = None;
        live.stored_amount = 0;
        true
    }
}

pub(in crate::network::economy) fn announce_again(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
) {
    if !unit.move_output(w, true) {
        return;
    }
    if let Ok(frame) = encode_unit_spawn_frame(w, unit) {
        out.broadcast(frame);
    }
}

#[derive(Default)]
pub(in crate::network::economy) struct Pending(Vec<Effect>);

enum Effect {
    Created(u8, i16),
    Follow(Box<EnemyUnit>),
    Manifold(Box<EnemyUnit>),
    Output {
        body: Box<EnemyUnit>,
        progress: f32,
        released: bool,
        spawn: bool,
    },
}

impl Pending {
    pub(in crate::network::economy) fn follow(&mut self, view: &EnemyUnit) {
        self.0.push(Effect::Follow(Box::new(view.clone())));
    }

    pub(in crate::network::economy) fn step(
        &mut self,
        w: &DynamicWorld,
        t: &mut DynamicTile,
        dt: f32,
        center: (f32, f32),
    ) -> (f32, bool) {
        let cycle = Cycle::sample(w, t, dt, Some(t.power_stored));
        let changed = match cycle.advance(t, center) {
            Step::Wait(changed) => changed,
            Step::Depart(changed) => changed | self.depart(w, t, cycle.delta, center),
            Step::Finish { kind, items } => {
                if let Some(unit) = new_passenger(w, t, kind) {
                    cycle.store(t, unit, items);
                    self.0.push(Effect::Created(t.team, kind));
                }
                true
            }
        };
        (cycle.efficiency, changed)
    }

    pub(in crate::network::economy) fn loader(
        &mut self,
        w: &DynamicWorld,
        t: &mut DynamicTile,
        dt: f32,
        center: (f32, f32),
    ) -> f32 {
        let room = self.room(w, t.team, loader::MANIFOLD);
        let (e, spawn) = loader::in_flight(w, t, dt, room);
        if spawn {
            let spec = units::enemy_spec(loader::MANIFOLD).expect("cargo drone");
            let mut unit = units::new_body(w, spec, t.team, center, 90., false);
            unit.tether = tether::Binding::read(EMPTY_TILE, 0);
            t.stored_amount = unit.id;
            self.0.push(Effect::Manifold(Box::new(unit)));
        }
        e
    }

    fn depart(
        &mut self,
        w: &DynamicWorld,
        t: &mut DynamicTile,
        delta: f32,
        center: (f32, f32),
    ) -> bool {
        let Some(CarriedPayload::Unit(unit)) = t.payload.as_deref_mut() else {
            return false;
        };
        let released = t.modifiers.carried.is_some_and(|m| m.released);
        if released {
            let Some(body) = w
                .enemies
                .get(&unit.id)
                .filter(|v| v.team == unit.team && v.unit_type == unit.unit_type && v.health > 0.)
            else {
                // The live unit died or was picked up. A saved view cannot
                // resurrect it, even if a slot at the cap is now available.
                t.payload = None;
                t.stored_amount = 0;
                t.modifiers.carried.get_or_insert_default().released = false;
                return true;
            };
            unit.clone_from(&body);
        }
        let dest = apply_move_out_slide(t, delta, Some(center));
        let (x, y) = unit_block_pay_vector(t);
        let distance = (x - dest.0).hypot(y - dest.1);
        let progress = 1. - distance / unit_block_half(t.block);
        if progress <= 0.55 && !released {
            return true;
        }
        let Some(CarriedPayload::Unit(unit)) = t.payload.as_deref_mut() else {
            return false;
        };
        // The output has already been moved by updatePayload when the
        // JAR tests for overlap. Its own grounded body blocks another dump
        // even after the carrier moves beyond the old bounding box.
        let self_overlap = released
            && !crate::game::content::unit_movement(unit.unit_type).flying
            && unit_is_grounded(unit.elevation);
        let spawn = distance <= PAYLOAD_AT_DEST
            && !self_overlap
            && self.room(w, unit.team, unit.unit_type)
            && payload_dump_world_clear(w, unit, unit.x, unit.y);
        if spawn {
            if !released && (unit.id <= 0 || w.enemies.contains_key(&unit.id)) {
                unit.id = w.next_entity_id();
            }
            t.modifiers.carried.get_or_insert_default().released = true;
        }
        self.0.push(Effect::Output {
            body: Box::new(unit.clone()),
            progress,
            released,
            spawn,
        });
        true
    }

    fn room(&self, w: &DynamicWorld, team: u8, kind: i16) -> bool {
        let earlier = self
            .0
            .iter()
            .filter(|effect| match effect {
                Effect::Output {
                    body,
                    released: false,
                    spawn: true,
                    ..
                }
                | Effect::Manifold(body) => body.team == team && body.unit_type == kind,
                _ => false,
            })
            .count();
        has_room_for(w, team, kind, earlier)
    }

    /// Publish only after the carrier still owns the same cargo. In
    /// particular, never add a unit while holding a reference to its parent.
    pub(in crate::network::economy) fn commit(self, w: &DynamicWorld, out: &dyn FrameEmit) {
        for effect in self.0 {
            let (mut unit, progress, released, spawn) = match effect {
                Effect::Follow(view) => {
                    view.move_output(w, false);
                    continue;
                }
                Effect::Manifold(body) => {
                    let id = body.id;
                    w.enemies.insert(id, *body);
                    w.register_unit_group(id);
                    tether::announce(out, EMPTY_TILE, id);
                    continue;
                }
                Effect::Created(team, kind) => {
                    crate::network::simulation::statistics::produced(w, team, kind);
                    continue;
                }
                Effect::Output {
                    body,
                    progress,
                    released,
                    spawn,
                } => (*body, progress, released, spawn),
            };
            if released && !unit.move_output(w, false) {
                continue;
            }
            let point = (unit.x, unit.y);
            let cargo = CarriedPayload::Unit(unit);
            push_output(w, &cargo, point, progress);
            if !spawn {
                continue;
            }
            let CarriedPayload::Unit(body) = cargo else {
                unreachable!()
            };
            unit = body;
            launch_unit_payload(w, &mut unit);
            if released {
                announce_again(w, out, &unit);
            } else {
                let factory = DynamicTile {
                    position: EMPTY_TILE,
                    team: unit.team,
                    ..Default::default()
                };
                insert_released_unit(w, out, &factory, unit);
            }
            if let Ok(frame) = encode_unit_block_spawn_frame(EMPTY_TILE) {
                out.broadcast(frame);
            }
        }
    }
}
