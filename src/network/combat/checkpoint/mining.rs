//! The beam belongs to MinerAI, but the 12-tick item transfer belongs
//! to the hull. A change of controller does not cancel a delivery.
use crate::{
    game::unit_types::unit_type_allows_command,
    network::{
        core_inventory::ITEM_COUNT,
        economy::default_unit_command,
        units::mining::{MiningTarget, MINED_ITEM_DELAY},
        world::{DynamicWorld, EnemyUnit, UnitOrder},
    },
    state::game_state::MinedItem,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Delivery {
    id: i32,
    item: i16,
    remaining: f32,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub(super) struct Mining {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    routes: Vec<(i32, MiningTarget)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deliveries: Vec<Delivery>,
}

fn active(kind: i16, command: Option<u8>) -> bool {
    unit_type_allows_command(kind, 4) && command.unwrap_or_else(|| default_unit_command(kind)) == 4
}

fn item_exists(item: i16) -> bool {
    (item as usize) < ITEM_COUNT
}

impl Mining {
    pub(super) fn empty(&self) -> bool {
        self.routes.is_empty() && self.deliveries.is_empty()
    }

    pub(super) fn capture(world: &DynamicWorld) -> Self {
        let mut routes: Vec<_> = world
            .mono_mining_targets
            .iter()
            .map(|r| (*r.key(), *r.value()))
            .collect();
        routes.retain(|(id, _)| {
            let kind = world
                .enemies
                .get(id)
                .map(|u| u.unit_type)
                .or_else(|| world.descending_controller(*id).map(|u| u.unit_type));
            let command = world.unit_orders.get(id).map(|o| o.command);
            kind.is_some_and(|k| active(k, command))
        });
        routes.sort_unstable_by_key(|r| r.0);
        let pending = world.game_state.extras.pending_mined_items.lock().clone();
        let deliveries = pending
            .into_iter()
            .filter(|d| {
                d.avatar.is_none()
                    && (world.enemies.contains_key(&d.unit_id)
                        || world.descending_controller(d.unit_id).is_some())
            })
            .map(|d| Delivery {
                id: d.unit_id,
                item: d.item,
                remaining: d.remaining,
            })
            .collect();
        Self { routes, deliveries }
    }

    pub(super) fn valid(
        &self,
        bodies: &[EnemyUnit],
        orders: &[UnitOrder],
        within: impl Fn(i32) -> bool,
    ) -> bool {
        if self.empty() {
            return true;
        }
        let mut live: HashMap<_, _> = bodies.iter().map(|b| (b.id, b.unit_type)).collect();
        if self.deliveries.iter().any(|d| {
            !live.contains_key(&d.id)
                || !item_exists(d.item)
                || !(d.remaining > 0. && d.remaining <= MINED_ITEM_DELAY)
        }) {
            return false;
        }
        let commands: HashMap<_, _> = orders.iter().map(|o| (o.unit_id, o.command)).collect();
        self.routes.iter().all(|(id, r)| {
            live.remove(id)
                .is_some_and(|kind| active(kind, commands.get(id).copied()))
                && r.item.is_none_or(item_exists)
                && r.ore.is_none_or(&within)
                && r.mine_tile.is_none_or(&within)
                && [r.item_elapsed, r.ore_elapsed]
                    .into_iter()
                    .all(|x| x.is_finite() && x >= 0.)
        })
    }

    pub(super) fn install(self, world: &DynamicWorld) {
        for (id, r) in self.routes {
            world.mono_mining_targets.insert(id, r);
        }
        world
            .game_state
            .extras
            .pending_mined_items
            .lock()
            .extend(self.deliveries.into_iter().map(|d| MinedItem {
                avatar: None,
                unit_id: d.id,
                item: d.item,
                remaining: d.remaining,
            }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::msav_roundtrip::{load_msav_world, save_msav_world};
    use crate::network::{
        combat::tests::test_world,
        units::{fresh_command_order, mining::advance_mining_transfers, spawn_unit_world},
        wire::persistence::tile_tests::restarted,
    };

    #[test]
    fn a_delivery_in_transit_survives_a_restart_but_a_session_does_not() {
        let (mut map, _) = test_world();
        map.floors.fill(33);
        let tile = (14 << 16) | 14;
        map.overlays[14 * 40 + 14] = 168;
        let source = save_msav_world(&map).unwrap();
        let world = load_msav_world(&source, "mining").unwrap();
        let id = spawn_unit_world(&world, 20, 1, 128., 128., 45.).unwrap();
        world.unit_orders.insert(id, fresh_command_order(id, 4));
        let target = MiningTarget {
            item: Some(1),
            ore: Some(tile),
            mine_tile: Some(tile),
            item_elapsed: 51.25,
            ore_elapsed: 7.75,
            returning: false,
        };
        world.mono_mining_targets.insert(id, target);
        let gift = MinedItem {
            unit_id: id,
            avatar: None,
            item: 1,
            remaining: 7.5,
        };
        world.game_state.extras.pending_mined_items.lock().extend([
            gift,
            MinedItem {
                avatar: Some(4),
                ..gift
            },
            MinedItem { unit_id: 3, ..gift },
        ]);
        let reopened = restarted(&world, "mining", &source);
        assert_eq!(
            reopened.game_state.extras.pending_mined_items.lock().len(),
            1
        );
        let route = *reopened.mono_mining_targets.get(&id).unwrap();
        assert_eq!(route.mine_tile, Some(tile));
        assert_eq!(route.item_elapsed, 51.25);
        assert_eq!(route.ore_elapsed, 7.75);
        // The original hull can change orders before the item arrives.
        reopened.unit_orders.insert(id, fresh_command_order(id, 0));
        let turned = restarted(&reopened, "move", &source);
        assert!(turned.mono_mining_targets.is_empty());
        assert!(!advance_mining_transfers(&turned, 7.));
        assert!(advance_mining_transfers(&turned, 0.5));
        assert!(!advance_mining_transfers(&turned, 12.));
        assert_eq!(turned.enemies.get(&id).unwrap().items, vec![(1, 1)]);
    }

    #[test]
    fn invalid_clocks_content_ids_and_unbound_routes_are_rejected() {
        let bodies = [EnemyUnit {
            id: 73,
            unit_type: 20,
            ..Default::default()
        }];
        let route = MiningTarget {
            item: Some(1),
            ore: Some(0),
            mine_tile: Some(1),
            ..Default::default()
        };
        let mut state = Mining {
            routes: vec![(73, route)],
            deliveries: vec![Delivery {
                id: 73,
                item: 1,
                remaining: 12.,
            }],
        };
        let valid = |s: &Mining| s.valid(&bodies, &[], |p| (0..2).contains(&p));
        assert!(valid(&state));
        state.routes.push((73, route));
        assert!(!valid(&state));
        state.routes.pop();
        for i in 0..10 {
            let mut bad = state.clone();
            match i {
                0 => bad.routes[0].0 = 99,
                1 => bad.routes[0].1.mine_tile = Some(2),
                2 => bad.routes[0].1.item = Some(-1),
                3 => bad.routes[0].1.ore_elapsed = f32::NAN,
                4 => bad.routes[0].1.item_elapsed = -0.01,
                5 => bad.deliveries[0].item = ITEM_COUNT as i16,
                6 => bad.deliveries[0].remaining = 0.,
                7 => bad.deliveries[0].remaining = 12.1,
                8 => bad.deliveries[0].id = 0,
                _ => bad.routes[0].1.ore = Some(-1),
            }
            assert!(!valid(&bad), "case {i}");
        }
    }
}
