//! Compact map records become normal local item and power modules before
//! the first update. Two more checkpoints must leave the clocks intact.
use super::erekir_test_world;
use crate::{
    game::content::block_health,
    network::{
        buildings::{
            construction::{block_footprint, effective_block},
            projector::Projector,
            snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Writes},
        economy::{
            inventory_count, items_for_team, simulate_factories, simulate_logistics,
            simulate_menders,
        },
        wire::{
            encode_block_snapshot,
            persistence::{
                self,
                tile_tests::{base_overlay, checkpoint},
            },
        },
        world::{BaseBuildingState, DynamicWorld},
    },
};
use std::{collections::HashMap, fs};

const DRILL: i32 = 6 << 16 | 5;
const PRESS: i32 = 23 << 16 | 6;
const MENDER: i32 = 7 << 16 | 29;
const WALL: i32 = 10 << 16 | 29;
const MAP: [(i32, i16); 4] = [(DRILL, 325), (PRESS, 181), (MENDER, 245), (WALL, 216)];

fn original() -> DynamicWorld {
    let mut w = erekir_test_world();
    w.floors.fill(33);
    w.overlays[5 * w.width as usize + 6] = 167;
    for (position, block) in MAP {
        let occupied = block_footprint(&w, position, block).unwrap();
        for &p in &occupied {
            let cell = (p >> 16) as usize + p as u16 as usize * w.width as usize;
            w.base_blocks[cell] = block;
            w.base_centers[cell] = p == position;
        }
        w.base_building_templates.push(BaseBuildingState {
            position,
            block,
            team: 1,
            health: block_health(block),
            occupied,
            inventory: if position == PRESS {
                vec![(5, 4)]
            } else {
                vec![]
            },
        });
    }
    crate::network::buildings::construction::index_world(&mut w);
    w
}

#[test]
fn complete_topology_without_a_map_origin_masks_its_entire_footprint() {
    let w = original();
    let mut complete = base_overlay(15, (w.width, w.height), &[], &[]).unwrap();
    complete.core_team_order = Some(vec![]);
    persistence::apply_loaded_tiles(&w, &complete);
    assert!(w.base_buildings.is_empty());
    for origin in &w.base_building_templates {
        for &cell in &origin.occupied {
            assert_eq!(effective_block(&w, cell), 0);
        }
    }
}

#[test]
fn map_damage_local_production_and_power_survive_promotion_and_two_reloads() {
    let w = original();
    let bounds = (w.width, w.height);
    let old = base_overlay(7, bounds, &[(WALL, 120.)], &[]).unwrap();
    w.game_state.extras.destruction.lock().rand.set_seed(1111);
    persistence::apply_loaded_tiles(&w, &old);
    let charge = || {
        Projector::of(&w.tiles.get(&MENDER).unwrap())
            .charge
            .unwrap()
    };
    assert_eq!(charge(), 110.655525);
    w.game_state.core_items.write().fill(0);
    w.game_state.core_items.write()[5] = 10;
    let before = items_for_team(&w, 1);
    let mut fixture = vec![];
    fixture.write_f(charge()).unwrap();
    let mut packets = 0;
    for step in 1..=1500 {
        *w.game_state.simulation_time.write() = step as f32;
        let supply = match step {
            1..=420 | 880..=899 => 0.,
            900..=1100 => 0.4,
            _ => 1.,
        };
        let power = HashMap::from([(MENDER, supply)]);
        simulate_logistics(&w, 1., &power);
        simulate_factories(&w, 1., &power);
        simulate_menders(&w, 1., &power);
        if step <= 520 {
            assert_eq!(w.tiles.get(&WALL).unwrap().health, 120.);
        } else if step == 521 {
            assert_eq!(w.tiles.get(&WALL).unwrap().health, 132.8);
        }
        assert_eq!(items_for_team(&w, 1), before);
        for (pos, _) in MAP {
            let tile = w.tiles.get(&pos).unwrap().clone();
            let mut sync = Vec::new();
            encode_dynamic_tile_sync(&mut sync, &tile, &power, Some(&w)).unwrap();
            fixture.write_s(sync.len() as i16).unwrap();
            fixture.extend_from_slice(&sync);
            if step % 360 == 0 {
                let packet = encode_block_snapshot(&w, &tile, &power).unwrap().unwrap();
                assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], sync);
                packets += 1;
            }
        }
        if matches!(step, 501 | 1023) {
            let before_reload = charge();
            let path = checkpoint(&w);
            let loaded = persistence::load_tiles(&path, Some(bounds)).unwrap();
            fs::remove_file(path).unwrap();
            persistence::apply_loaded_tiles(&w, &loaded);
            assert_eq!(charge(), before_reload);
        }
    }
    assert_eq!(packets, 16);
    assert_eq!(
        inventory_count(&w.tiles.get(&PRESS).unwrap().inventory, 3),
        2
    );
    let drill = w.tiles.get(&DRILL).unwrap();
    assert_eq!((drill.stored_item, drill.stored_amount), (0, 2));
    drop(drill);
    assert!(w.tiles.get(&WALL).unwrap().health > 120.);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        fs::write(std::path::Path::new(&dir).join("compact-map.bin"), fixture).unwrap();
    }
}
