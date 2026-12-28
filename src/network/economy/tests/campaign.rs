use super::{erekir_test_world, erekir_tile};
use crate::{
    network::{
        buildings::construction::block_footprint,
        codec::{read_tcp_packet, Writes},
        economy::{simulate_factories, simulate_liquids},
        outbound::FrameEmit,
        protocol::RESEARCHED_PACKET_ID,
        simulation::{campaign, objectives},
        units::parse_wave_rules,
        wire::encode_block_snapshot,
    },
    state::campaign::Base,
};
use std::{cell::RefCell, collections::HashMap};

mod contention;
mod overstock;
mod resources;
mod routes;

/// Sample the raw per-item counters before the one-second average consumes
/// them. Unchanged entries carry over until the start of the next layout.
pub(super) struct Production(crate::state::campaign::Stock);

impl Production {
    pub(super) fn start(world: &crate::network::world::DynamicWorld) -> Self {
        campaign::test_base(world, "serpulo-170");
        Self(Default::default())
    }

    pub(super) fn record(
        &mut self,
        world: &crate::network::world::DynamicWorld,
        data: &mut Vec<u8>,
    ) {
        let mut campaign = world.game_state.extras.campaign.lock();
        let freight = campaign.freight().unwrap();
        for (id, last) in self.0.iter_mut().enumerate() {
            let current = freight.production_delta(id);
            if current != *last {
                data.write_b(id as u8).unwrap();
                data.write_i(current).unwrap();
                *last = current;
            }
        }
        data.write_b(255).unwrap();
        data.write_b(campaign.notify.len() as u8).unwrap();
        for (kind, id) in campaign.notify.drain(..) {
            data.write_b(kind).unwrap();
            data.write_s(id).unwrap();
        }
    }
}

#[derive(Default)]
struct Events(RefCell<Vec<Vec<u8>>>);

impl FrameEmit for Events {
    fn broadcast(&self, frame: Vec<u8>) {
        if frame[2] == RESEARCHED_PACKET_ID {
            self.0.borrow_mut().push(frame);
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn only_campaign_owners_discover_produced_items_and_dumped_liquids() {
    let mut data = Vec::new();
    for (team, owner, managed) in [(1, 1, true), (2, 1, true), (3, 3, true), (1, 1, false)] {
        let w = erekir_test_world();
        let events = Events::default();
        let rules = serde_json::json!({"defaultTeam":owner,"researched":{"values":["oil","graphite"]},
            "objectives":[{"class":"Research","content":"graphite","flagsAdded":["made"]},
                       {"class":"Produce","content":"oil","flagsAdded":["pumped"]}]});
        *w.wave_rules.write() = parse_wave_rules(&rules.to_string());
        w.game_state.core_items.write().fill(0);
        if managed {
            let id = "serpulo-170";
            w.wave_rules.write().details.sector = Some(id.into());
            let mut campaign = w.game_state.extras.campaign.lock();
            campaign.active = Some(id.into());
            campaign.bases.insert(
                id.into(),
                Base {
                    has_core: true,
                    waves: true,
                    ..Default::default()
                },
            );
        }
        let press = (16 << 16) | 16;
        let reservoir = (24 << 16) | 24;
        let mut factory = erekir_tile(press, 181, 0);
        factory.team = team;
        factory.occupied = block_footprint(&w, press, 181).unwrap();
        factory.inventory = vec![(5, 8)];
        w.tiles.insert(press, factory);
        let mut router = erekir_tile(reservoir, 289, 0);
        router.team = team;
        router.occupied = vec![reservoir];
        router.stored_liquid = 2;
        router.liquid_amount = 0.0001;
        w.tiles.insert(reservoir, router);
        data.write_b(team).unwrap();
        data.write_b(owner).unwrap();
        data.write_bool(managed).unwrap();
        let power = HashMap::new();
        for tick in 1..=480 {
            if tick == 101 {
                w.tiles.get_mut(&reservoir).unwrap().liquid_amount = 1.;
            }
            simulate_factories(&w, 1., &power);
            simulate_liquids(&w, &events, 1., &power);
            campaign::discoveries(&w, &events);
            objectives::advance(&w, &events, 1.);
            let flags = &w.wave_rules.read().objective_flags;
            for key in ["made", "pumped"] {
                data.write_bool(flags.contains(key)).unwrap();
            }
            if tick % 120 == 0 {
                let tile = w.tiles.get(&press).unwrap().clone();
                let packet = encode_block_snapshot(&w, &tile, &power).unwrap().unwrap();
                let bytes = read_tcp_packet(packet.as_slice()).unwrap();
                data.write_s((bytes.len() - 11) as i16).unwrap();
                data.extend_from_slice(&bytes[11..]);
            }
        }
        let frames = events.0.into_inner();
        assert_eq!(frames.len(), if managed && team == owner { 2 } else { 0 });
        data.write_b(frames.len() as u8).unwrap();
        for frame in frames {
            data.extend_from_slice(&frame);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join("discoveries.bin"), data).unwrap();
    }
}

#[test]
fn campaign_status_discovery_obeys_immunity_and_ignores_the_affected_team() {
    use crate::network::units::{
        apply_status_in_world, carried_body, set_status_duration_in_world,
    };
    let mut data = vec![];
    for (sector, team) in [(None, 1), (Some("serpulo-170"), 2), (Some("erekir-10"), 1)] {
        let w = erekir_test_world();
        w.game_state.core_items.write().fill(0);
        if let Some(id) = sector {
            campaign::test_base(&w, id);
        }
        let state = &w.game_state.extras.campaign;
        let tech = state.lock().visible_research();
        for kind in 0..crate::game::unit_types::UNIT_COUNT as i16 {
            for id in 0..=crate::game::status::STATUS_DYNAMIC {
                state.lock().effects.clear();
                let mut unit = carried_body(&w, kind, team).unwrap();
                let events = Events::default();
                set_status_duration_in_world(&mut unit, &w, id, 0.);
                assert!(state.lock().notify.is_empty());
                let apply = |unit: &mut crate::network::world::EnemyUnit| {
                    if team == 1 {
                        set_status_duration_in_world(unit, &w, id, 1.);
                    } else {
                        apply_status_in_world(unit, &w, id, 60.);
                    }
                };
                apply(&mut unit);
                campaign::discoveries(&w, &events);
                let name = crate::game::status::status_name(id).unwrap();
                data.write_bool(state.lock().has(name)).unwrap();
                let frames = events.0.take();
                data.write_b(frames.len() as u8).unwrap();
                for frame in frames {
                    data.extend_from_slice(&frame);
                }
                if kind == 0 {
                    let saved = serde_json::to_vec(&*state.lock()).unwrap();
                    *state.lock() = serde_json::from_slice(&saved).unwrap();
                    state.lock().validate().unwrap();
                }
                apply(&mut unit);
                assert!(state.lock().notify.is_empty());
            }
        }
        assert_eq!(tech, state.lock().visible_research());
    }
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("status-discovery.bin"),
            data,
        )
        .unwrap();
    }
}

#[test]
fn spawning_a_wave_discovers_enemy_effects_once_in_application_order() {
    use crate::network::{
        combat::enemy::spawn_effect,
        units::{apply_status_in_world, carried_body},
    };
    let w = erekir_test_world();
    campaign::test_base(&w, "serpulo-170");
    w.game_state.core_items.write().fill(0);
    let events = Events::default();
    for _ in 0..2 {
        let mut unit = carried_body(&w, 0, 2).unwrap();
        spawn_effect(&w, &events, &mut unit);
        apply_status_in_world(&mut unit, &w, 16, 60.);
    }
    campaign::discoveries(&w, &events);
    let frames = events.0.into_inner();
    let events: Vec<_> = frames
        .iter()
        .map(|f| read_tcp_packet(f.as_slice()).unwrap()[1..].to_vec())
        .collect();
    assert_eq!(events, [vec![5, 0, 3], vec![5, 0, 21], vec![5, 0, 16]]);
    let mut invalid = w.game_state.extras.campaign.lock().clone();
    invalid.effects.insert(23);
    assert!(invalid.validate().is_err());
}
