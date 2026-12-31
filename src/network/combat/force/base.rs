//! Editor base shields. Their circle contracts after an outage and still
//! blocks hostile ordnance until the radius falls to one world unit.
use crate::{
    game::{bullet_catalog::bullet_stats, unit_types::unit_stats, within},
    network::{
        buildings::{construction::building_world_center, data::BuildingData},
        combat::{avatar, contacts, damage, projectiles},
        economy::lerp_delta,
        outbound::FrameEmit,
        units::{collision, nearby},
        world::{DynamicTile, DynamicWorld, EnemyUnit},
    },
};
use serde::{Deserialize, Serialize};
use std::io::{Error, ErrorKind, Result};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct State {
    pub(crate) radius: f32,
    pub(crate) broken: bool,
}

fn maximum(block: i16) -> f32 {
    if block == 256 {
        400.
    } else {
        200.
    }
}

impl State {
    pub(crate) fn get(tile: &DynamicTile) -> Self {
        if let Some(BuildingData::BaseShield(state)) = tile.building_data.as_deref() {
            *state
        } else {
            Self::default()
        }
    }

    pub(crate) fn valid(self, block: i16) -> bool {
        matches!(block, 255 | 256) && (0. ..=maximum(block)).contains(&self.radius)
    }

    fn store(self, tile: &mut DynamicTile) {
        if let Some(BuildingData::BaseShield(state)) = tile.building_data.as_deref_mut() {
            *state = self;
        } else {
            tile.building_data = Some(Box::new(BuildingData::BaseShield(self)));
        }
    }
}

pub(crate) fn read_tail(t: &mut DynamicTile, revision: u8, bytes: &[u8]) -> Result<()> {
    let invalid = || Error::new(ErrorKind::InvalidData, "invalid base shield state");
    let state = match (revision, bytes) {
        (0, []) => State::default(),
        (1, [a, b, c, d, broken @ 0..=1]) => State {
            radius: f32::from_be_bytes([*a, *b, *c, *d]),
            broken: *broken == 1,
        },
        _ => return Err(invalid()),
    };
    if !state.valid(t.block) {
        return Err(invalid());
    }
    state.store(t);
    Ok(())
}

struct Field {
    center: (f32, f32),
    team: u8,
    radius: f32,
}

impl Field {
    fn intercept(&self, w: &DynamicWorld, out: &dyn FrameEmit, shots: &[nearby::Entry<i32>]) {
        for e in shots {
            let Some(p) = contacts::lookup(w, e.value) else {
                continue;
            };
            if p.team == self.team
                || p.absorbed
                || !within(p.at.0, p.at.1, self.center.0, self.center.1, self.radius)
                || !bullet_stats(p.kind).is_some_and(|b| b.absorbable)
            {
                continue;
            }
            if let Some(live) = contacts::intercept(w, e.value, true) {
                projectiles::absorb(w, out, &live, p.at);
            }
        }
    }

    fn repel(&self, w: &DynamicWorld, out: &dyn FrameEmit) {
        for team in contacts::opponents(w, self.team) {
            for e in nearby::order(w, team) {
                let (id, core) = e.value;
                let dx = e.x - self.center.0;
                let dy = e.y - self.center.1;
                let len2 = dx * dx + dy * dy;
                let depth = self.radius + e.size * 0.5 - len2.sqrt();
                if depth <= 0. {
                    continue;
                }
                if depth > 1.5 * e.size {
                    if core {
                        damage::damage_player(w, out, id, f32::MAX, -1, 0.);
                    } else {
                        let kill = w
                            .enemies
                            .get(&id)
                            .is_some_and(|u| unit_stats(u.unit_type).is_some_and(|s| s.killable));
                        if kill {
                            damage::kill_enemy(w, out, id);
                        }
                    }
                    continue;
                }
                let extent = depth + 0.01;
                let ratio = if len2 == 0. {
                    0.
                } else {
                    (extent * extent / len2).sqrt()
                };
                let push = |u: &mut EnemyUnit| {
                    u.velocity_x = 0.;
                    u.velocity_y = 0.;
                    (u.x, u.y) = collision::slide(w, u, dx * ratio, dy * ratio);
                };
                if core {
                    let Some(mut u) = avatar::body(w, id) else {
                        continue;
                    };
                    push(&mut u);
                    avatar::move_body(w, &u);
                } else if let Some(mut u) = w.enemies.get_mut(&id) {
                    push(&mut u);
                } else {
                    continue;
                }
                // The effect probability consumes a draw even on headless.
                w.game_state.extras.destruction.lock().rand.next_float();
            }
        }
    }
}

pub(in crate::network::combat) fn step(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: &DynamicTile,
    dt: f32,
    status: f32,
    shots: &[nearby::Entry<i32>],
) -> bool {
    let mut state = State::get(t);
    let power = status.clamp(0., 1.);
    let target = if t.enabled {
        maximum(t.block) * power
    } else {
        0.
    };
    state.radius = lerp_delta(state.radius, target, 0.05, dt);
    let changed = {
        let Some(mut live) = w
            .tiles
            .get_mut(&t.position)
            .filter(|b| b.block == t.block && b.generation == t.generation)
        else {
            return false;
        };
        let changed = t.power_stored != power || State::get(t).radius != state.radius;
        state.store(&mut live);
        live.power_stored = power;
        changed
    };
    if state.radius <= 1. {
        return changed;
    }
    let field = Field {
        center: building_world_center(t.position, t.block),
        team: t.team,
        radius: state.radius,
    };
    field.intercept(w, out, shots);
    field.repel(w, out);
    true
}
