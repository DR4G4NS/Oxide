//! CommandAI retains the previous receiver and a separate transfer direction.
//! Inferring direction from the cargo after a restart reverses a single-stop
//! loop the next time its pickup cooldown expires.
use crate::{
    game::unit_types::unit_type_allows_command,
    network::world::{DynamicTile, DynamicWorld, EnemyUnit, UnitOrder},
    state::game_state::{GameState, PayloadTransfer},
};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Pending {
    Load(i32),
    Unload(i32),
    Enter {
        id: i32,
        position: i32,
        generation: u64,
    },
}

impl Pending {
    fn id(&self) -> i32 {
        match *self {
            Self::Load(id) | Self::Unload(id) | Self::Enter { id, .. } => id,
        }
    }

    fn matches(&self, kind: i16, command: u8, tiles: &DashMap<i32, DynamicTile>) -> bool {
        unit_type_allows_command(kind, command)
            && match *self {
                Self::Load(_) | Self::Unload(_) => command == 9,
                Self::Enter {
                    position,
                    generation,
                    ..
                } => {
                    command == 5
                        && tiles
                            .get(&position)
                            .is_some_and(|t| t.generation == generation)
                }
            }
    }
}

pub(super) fn capture(world: &DynamicWorld) -> Vec<Pending> {
    let extras = &world.game_state.extras;
    let mut rows: Vec<_> = extras
        .payload_transfers
        .iter()
        .map(|e| match *e.value() {
            PayloadTransfer::Load => Pending::Load(*e.key()),
            PayloadTransfer::Unload => Pending::Unload(*e.key()),
        })
        .collect();
    rows.extend(extras.entry_targets.iter().map(|e| {
        let (position, generation) = *e.value();
        Pending::Enter {
            id: *e.key(),
            position,
            generation,
        }
    }));
    rows.retain(|r| {
        let kind = world.enemies.get(&r.id()).map(|u| u.unit_type);
        let command = world.unit_orders.get(&r.id()).map(|o| o.command);
        kind.zip(command)
            .is_some_and(|(k, c)| r.matches(k, c, &world.tiles))
    });
    rows.sort_unstable_by_key(Pending::id);
    rows
}

pub(super) fn valid(
    rows: &[Pending],
    bodies: &[EnemyUnit],
    orders: &[UnitOrder],
    tiles: &DashMap<i32, DynamicTile>,
) -> bool {
    if rows.is_empty() {
        return true;
    }
    let mut live: HashMap<_, _> = bodies.iter().map(|b| (b.id, b.unit_type)).collect();
    let commands: HashMap<_, _> = orders.iter().map(|o| (o.unit_id, o.command)).collect();
    rows.iter().all(|r| {
        live.remove(&r.id())
            .zip(commands.get(&r.id()))
            .is_some_and(|(k, &c)| r.matches(k, c, tiles))
    })
}

pub(super) fn install(rows: Vec<Pending>, state: &GameState) {
    let extras = &state.extras;
    for r in rows {
        match r {
            Pending::Enter {
                id,
                position,
                generation,
            } => {
                extras.entry_targets.insert(id, (position, generation));
            }
            Pending::Load(id) => {
                extras.payload_transfers.insert(id, PayloadTransfer::Load);
            }
            Pending::Unload(id) => {
                extras.payload_transfers.insert(id, PayloadTransfer::Unload);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        network::{combat::tests::test_world, units::fresh_command_order},
        state::game_state::GameMode,
    };

    #[test]
    fn only_the_current_receiver_and_the_active_loop_survive() {
        let (world, _) = test_world();
        let state = &world.game_state;
        let p = (6 << 16) | 7;
        let ship = EnemyUnit {
            id: 21,
            unit_type: 22,
            ..Default::default()
        };
        let dagger = EnemyUnit {
            id: 23,
            unit_type: 0,
            ..Default::default()
        };
        let units = [ship, dagger];
        let orders = [fresh_command_order(21, 9), fresh_command_order(23, 5)];
        for body in &units {
            world.enemies.insert(body.id, body.clone());
        }
        for order in &orders {
            world.unit_orders.insert(order.unit_id, order.clone());
        }
        world.tiles.insert(
            p,
            DynamicTile {
                block: 377,
                position: p,
                generation: 15,
                ..Default::default()
            },
        );
        state.extras.entry_targets.insert(23, (p, 15));
        state.extras.entry_targets.insert(21, (p, 15));
        state
            .extras
            .payload_transfers
            .insert(21, PayloadTransfer::Unload);
        state
            .extras
            .payload_transfers
            .insert(22, PayloadTransfer::Load);
        let rows = capture(&world);
        assert!(matches!(
            rows.as_slice(),
            [Pending::Unload(21), Pending::Enter { id: 23, .. }]
        ));
        let ok = |rows: &[Pending]| valid(rows, &units, &orders, &world.tiles);
        assert!(ok(&rows));
        assert!(!ok(&[rows[0], Pending::Load(21)]));
        assert!(!ok(&[Pending::Load(22)]));
        assert!(!ok(&[Pending::Unload(23)]));
        assert!(!valid(&rows, &units, &orders[..1], &world.tiles));
        world.tiles.get_mut(&p).unwrap().generation += 1;
        assert!(!ok(&rows));
        assert!(matches!(capture(&world).as_slice(), [Pending::Unload(21)]));
        state.start_hosting("new world".to_string(), GameMode::Sandbox);
        assert!(state.extras.entry_targets.is_empty());
        assert!(state.extras.payload_transfers.is_empty());
        let legacy: super::super::Saved = serde_json::from_str(r#"{"random":[7,9]}"#).unwrap();
        assert!(legacy.transport.is_empty());
    }
}
