//! A falling aircraft keeps its group slot in saved worlds and Groups.sync.
//! Native reads can also restore a controller during the remaining descent.
use super::{DynamicWorld, Wreck};
use crate::{
    game::{content::unit_movement, unit_types::unit_stats},
    network::world::EnemyUnit,
    state::{destruction::Fall, game_state::GameState},
};
use dashmap::DashMap;
use std::collections::{HashMap, HashSet};

impl Wreck {
    pub(crate) fn snapshot(&self) -> EnemyUnit {
        let mut body = self.unit.as_ref().clone();
        body.elevation = self.elevation;
        body.velocity_x = self.vx;
        body.velocity_y = self.vy;
        body.health = self.health;
        body.shield = self.shield;
        if let Some(runtime) = body.ability_runtime.as_mut() {
            runtime.active = self.field_active;
            runtime.radius_scale = self.field_scale;
        }
        body
    }

    fn flight(&self) -> Fall {
        Fall {
            id: self.unit.id,
            drag: self.drag,
            orphan: self.orphan,
            controller_active: self.controller_active,
            healed: self.health > 0.,
        }
    }
}

/// Merge by group slot, keeping a pilot's unregistered wreck and old
/// checkpoints with no slot information. The merged list is read-only.
pub(crate) fn saved_bodies(
    state: &GameState,
    live: &DashMap<i32, EnemyUnit>,
    order: Vec<i32>,
    mut flights: Option<&mut Vec<Fall>>,
    avatars: Vec<EnemyUnit>,
) -> Vec<EnemyUnit> {
    let mut detached: HashMap<_, _> = state
        .extras
        .destruction
        .lock()
        .visible_falls()
        .map(|w| {
            // Save both sides of the checkpoint record from the same tick.
            if let Some(flights) = &mut flights {
                flights.push(w.flight());
            }
            (w.unit.id, w.snapshot())
        })
        .collect();
    // A native save writes connected pilots' physical bodies alongside
    // the other units. JSON stores only their profiles and pending wrecks.
    detached.extend(avatars.into_iter().map(|unit| (unit.id, unit)));
    let expected = live.len() + detached.len();
    let mut bodies = Vec::with_capacity(expected);
    for id in order {
        if let Some(unit) = detached.remove(&id) {
            bodies.push(unit);
        } else if let Some(unit) = live.get(&id) {
            bodies.push(unit.value().clone());
        }
    }
    if bodies.len() != expected || !detached.is_empty() {
        let start = bodies.len();
        let known: HashSet<_> = bodies.iter().map(|u| u.id).collect();
        bodies.extend(
            live.iter()
                .filter(|u| !known.contains(&u.id))
                .map(|u| u.value().clone()),
        );
        bodies.extend(detached.into_values());
        bodies[start..].sort_unstable_by_key(|u| u.id);
    }
    bodies
}

impl DynamicWorld {
    /// A privileged instruction can keep an object reference even
    /// after a normal kill, until the unit leaves the simulation group.
    pub(crate) fn observed_fall(&self, id: i32) -> Option<(EnemyUnit, bool)> {
        self.game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .find(|w| w.unit.id == id)
            .map(|w| (w.snapshot(), w.controller_active))
    }

    pub(crate) fn descending_controller(&self, id: i32) -> Option<EnemyUnit> {
        self.game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .find(|w| w.unit.id == id && w.controller_active && !w.orphan)
            .map(Wreck::snapshot)
    }

    /// A native save carries health, but the transient death flag starts
    /// clear. Target searches still see those units until kill or impact.
    /// Release the destruction lock before evaluating any weapon or AI.
    pub(in crate::network::combat) fn restored_flight_targets(&self) -> Vec<EnemyUnit> {
        self.game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .filter(|w| w.controller_active)
            .map(Wreck::snapshot)
            .collect()
    }

    pub(in crate::network::combat) fn restored_flight_target(&self, id: i32) -> Option<EnemyUnit> {
        self.game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .find(|w| w.unit.id == id && w.controller_active)
            .map(Wreck::snapshot)
    }

    /// A payload can carry a unit read from a native save part way
    /// through its descent. Reuse the existing group slot and the orders
    /// installed at discharge. Register only one owner of the new ID.
    pub(crate) fn publish_passenger(&self, mut unit: EnemyUnit) {
        if falling_body(&unit) {
            let stats = unit_stats(unit.unit_type).unwrap();
            let drag = unit.take_descent().unwrap_or(stats.drag);
            let mut wreck = super::super::new_fall(self, &unit, unit.spawned_by_core, stats);
            wreck.drag = drag;
            wreck.controller_active = true;
            wreck.orphan = unit.spawned_by_core;
            self.game_state.extras.destruction.lock().wrecks.push(wreck);
        } else {
            self.enemies.insert(unit.id, unit);
        }
    }

    pub(crate) fn synced_units(&self) -> Vec<EnemyUnit> {
        self.synced_with_avatars(Vec::new())
    }

    pub(crate) fn synced_with_avatars(&self, avatars: Vec<EnemyUnit>) -> Vec<EnemyUnit> {
        let order = self.unit_group_order.lock().snapshot();
        saved_bodies(&self.game_state, &self.enemies, order, None, avatars)
    }
}

impl Fall {
    pub(crate) fn valid(&self, body: &EnemyUnit) -> bool {
        self.id == body.id
            && self.drag.is_finite()
            && self.drag >= 0.
            && self.drag <= 1000.
            && (!self.orphan || body.spawned_by_core)
            && if self.healed {
                !self.controller_active
                    && body.health > 0.
                    && unit_movement(body.unit_type).flying
                    && unit_stats(body.unit_type)
                        .is_some_and(|s| s.create_wreck && body.health <= s.health)
            } else {
                falling_body(body)
            }
    }
}

fn falling_body(body: &EnemyUnit) -> bool {
    body.health <= 0.
        && unit_movement(body.unit_type).flying
        && unit_stats(body.unit_type).is_some_and(|s| s.create_wreck)
}

/// A native read resets transient drag. A pilot's core aircraft also
/// loses its owner. Its first update ends in a despawn unless it lands
/// first. A JSON checkpoint resumes the actual fall without either reset.
pub(crate) fn restore_falls(w: &DynamicWorld, checkpoint: Option<Vec<Fall>>) {
    let pending: HashSet<_> = w
        .game_state
        .extras
        .pending_cap_deaths
        .lock()
        .iter()
        .copied()
        .collect();
    let flights = match checkpoint {
        Some(saved) => saved,
        None => w
            .active_unit_ids()
            .into_iter()
            .filter_map(|id| {
                let u = w.enemies.get(&id)?;
                if !falling_body(&u) || pending.contains(&id) {
                    return None;
                }
                Some(Fall {
                    id,
                    drag: unit_stats(u.unit_type)?.drag,
                    orphan: u.spawned_by_core,
                    controller_active: true,
                    healed: false,
                })
            })
            .collect(),
    };
    for flight in flights {
        let Some((id, unit)) = w.enemies.remove(&flight.id) else {
            continue;
        };
        w.clear_unit_runtime(id);
        // A core builder acquires its defense clock on read, before
        // the first controller step. A lazy fallback sets its own phase.
        if flight.controller_active
            && !flight.orphan
            && unit_stats(unit.unit_type)
                .is_some_and(|s| s.wave_ai == crate::game::unit_types::WaveAI::Builder)
            && !crate::network::units::unit_uses_command_ai(Some(w), &unit)
        {
            let mut arms = crate::state::weapons::Armament::new(unit.unit_type);
            arms.tracking.scan_time = *w.game_state.simulation_time.read();
            w.game_state.extras.weapons.insert(id, arms);
        }
        let stats = unit_stats(unit.unit_type).expect("validated aircraft");
        let mut wreck = super::super::new_fall(w, &unit, unit.spawned_by_core, stats);
        wreck.drag = flight.drag;
        wreck.orphan = flight.orphan;
        wreck.controller_active = flight.controller_active;
        w.game_state.extras.destruction.lock().wrecks.push(wreck);
    }
}
