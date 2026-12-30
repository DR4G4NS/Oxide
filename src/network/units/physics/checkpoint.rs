//! Pending displacements belong to the next tick. Restarting between the
//! two passes must also preserve tie breaks and the previous motion sample.
use super::{reconcile, unit_collision_layer, unit_movement, Layer, Physics};
use crate::{
    engine::arc_rand::ArcRand,
    network::world::EnemyUnit,
    state::game_state::{GameState, MotionSample},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Contacts {
    frame: Frame,
    motion: Vec<(i32, MotionSample)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Frame {
    members: Vec<(i32, usize)>,
    layers: [Vec<i32>; 4],
    random: [(u64, u64); 4],
    pending: Vec<(i32, f32, f32)>,
}

fn roster(bodies: &[EnemyUnit]) -> HashMap<i32, usize> {
    bodies
        .iter()
        .filter_map(|body| {
            let movement = unit_movement(body.unit_type);
            (movement.physics && movement.hit_size > 0.)
                .then(|| (body.id, unit_collision_layer(body) as usize))
        })
        .collect()
}

impl Frame {
    fn capture(mut frame: Physics, bodies: &[EnemyUnit]) -> Self {
        let live = roster(bodies);
        // Saved bodies are already in group order. Work on a copy so
        // saving never changes the next physics tick of a running game.
        let known: HashSet<_> = frame.members.iter().map(|p| p.0).collect();
        let arrivals = bodies
            .iter()
            .map(|u| u.id)
            .filter(|id| live.contains_key(id) && !known.contains(id))
            .collect();
        reconcile(&mut frame, arrivals, |id| live.get(&id).copied());
        frame.pending.retain(|(id, ..)| live.contains_key(id));
        // An empty interval between waves still carries the next draw.
        Self {
            members: frame.members,
            random: frame.layers.each_ref().map(|l| l.rng.state()),
            layers: frame.layers.map(|l| l.ids),
            pending: frame.pending,
        }
    }

    fn valid(&self, bodies: &[EnemyUnit]) -> bool {
        let current = roster(bodies);
        if self.members.len() != current.len()
            || self.random.contains(&(0, 0))
            || self.pending.len() > current.len()
        {
            return false;
        }
        let mut left = HashMap::new();
        for &(id, layer) in &self.members {
            if current.get(&id) != Some(&layer) || left.insert(id, layer).is_some() {
                return false;
            }
        }
        for (layer, ids) in self.layers.iter().enumerate() {
            if ids.iter().any(|id| left.remove(id) != Some(layer)) {
                return false;
            }
        }
        // A body is displaced by at most one full span per pair, even
        // in a stack. Include pilots since they can leave after the solve.
        let limit = crate::state::MAX_WORLD_ENTITIES as f32 * 256.;
        let mut seen = HashSet::new();
        left.is_empty()
            && self.pending.iter().all(|&(id, dx, dy)| {
                current.contains_key(&id)
                    && seen.insert(id)
                    && dx.abs() <= limit
                    && dy.abs() <= limit
            })
    }

    fn into_physics(mut self) -> Physics {
        let layers = std::array::from_fn(|i| {
            let (a, b) = self.random[i];
            Layer {
                ids: std::mem::take(&mut self.layers[i]),
                rng: ArcRand::from_state(a, b),
            }
        });
        Physics {
            layers,
            members: self.members,
            pending: self.pending,
        }
    }
}

impl Contacts {
    pub(crate) fn capture(state: &GameState, bodies: &[EnemyUnit]) -> Self {
        let physics = state.extras.physics.lock().clone();
        let frame = Frame::capture(physics, bodies);
        let samples = state.extras.unit_motion.lock();
        let motion: Vec<_> = bodies
            .iter()
            .filter_map(|u| samples.get(&u.id).map(|m| (u.id, m.clone())))
            .collect();
        Self { frame, motion }
    }

    pub(crate) fn valid(&self, bodies: &[EnemyUnit]) -> bool {
        let mut available: HashSet<_> = bodies.iter().map(|u| u.id).collect();
        self.frame.valid(bodies)
            && self.motion.iter().all(|(id, m)| {
                available.remove(id)
                    && m.position.0.is_finite()
                    && m.position.1.is_finite()
                    && m.delta.0.is_finite()
                    && m.delta.1.is_finite()
                    && m.splash_distance.is_finite()
                    && m.splash_distance >= 0.
            })
    }

    pub(crate) fn install(self, state: &GameState) {
        *state.extras.physics.lock() = self.frame.into_physics();
        *state.extras.unit_motion.lock() = self.motion.into_iter().collect();
    }
}
