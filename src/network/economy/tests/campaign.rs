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
