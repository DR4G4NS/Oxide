use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    engine::save_io::write_msav_building_chunk_for_version,
    game::content::block_health,
    network::{
        buildings::base::set_liquid,
        codec::Writes,
        economy::{
            accept_liquid_from, accept_logistics_item_from, disposal, simulate_liquids,
            spec::can_receive,
        },
        outbound::NOOP,
    },
};
use std::collections::HashMap;

const POS: i32 = (17 << 16) | 14;
const INLET: i32 = POS - 65536;

#[test]
fn incinerators_check_each_inlet_after_heat_slag_and_control_changes() {
    let mut data = Vec::new();
    for block in [198, 209] {
        let world = erekir_test_world();
        let mut t = erekir_tile(POS, block, 0);
        t.health = block_health(block);
        world.tiles.insert(POS, t);
        world.tiles.insert(INLET, erekir_tile(INLET, 286, 0));
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(7855);
        let mut items = 0;
        let mut liquids = 0;
        for tick in 1..=720 {
            let dt = [0.5, 1., 1.25, 2.5][(tick % 4) as usize];
            let power = match tick % 200 {
                45..=80 => 0.5,
                81..=100 => 0.125,
                101..=148 => 0.,
                _ => 1.,
            };
            let cheat = (108..=140).contains(&tick);
            world
                .wave_rules
                .write()
                .team_rules
                .entry(1)
                .or_default()
                .cheat = cheat;
            let on = tick % 157 < 142;
            let slag = if tick % 63 < 30 { 0. } else { 3.25 };
            let boost = tick == 33 || tick == 291;
            for n in [dt, power, slag] {
                data.write_f(n).unwrap();
            }
            data.extend([cheat as u8, on as u8, boost as u8]);
            {
                let mut t = world.tiles.get_mut(&POS).unwrap();
                t.enabled = on;
                if block == 209 {
                    set_liquid(&mut t, 1, slag);
                } else {
                    t.power_stored = power;
                }
                if boost {
                    t.modifiers.apply_boost(1.75, 40.);
                }
                t.modifiers.update(dt);
            }
            simulate_liquids(&world, &NOOP, dt, &HashMap::from([(POS, power)]));
            let item = (tick % 22) as i16;
            let preview = can_receive(&world, POS, item, Some(INLET), 0);
            let burned = accept_logistics_item_from(&world, POS, item, Some(INLET), 0);
            assert_eq!(preview, burned);
            data.write_bool(burned).unwrap();
            items += i32::from(burned);
            let liquid = (tick % 11) as i16;
            let moved = accept_liquid_from(&world, Some(INLET), POS, liquid, 1.25);
            liquids += i32::from(moved > 0.);
            data.write_f(moved).unwrap();
            let t = world.tiles.get(&POS).unwrap().clone();
            assert!(t.inventory.is_empty());
            if block == 198 {
                assert!(t.liquid_inventory.is_empty());
            }
            let (heat, efficiency) = disposal::sample(&t).unwrap();
            data.write_f(heat).unwrap();
            data.write_f(efficiency).unwrap();
            data.write_l(
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .clone()
                    .next_long(),
            )
            .unwrap();
            let start = data.len();
            record(&mut data, &world, POS, tick);
            if tick % 120 == 0 {
                let mut saved = serde_json::from_slice::<crate::network::world::DynamicTile>(
                    &serde_json::to_vec(&t).unwrap(),
                )
                .unwrap();
                assert_eq!(disposal::sample(&saved), Some((heat, efficiency)));
                let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                assert_eq!(&chunk[5..], &data[start + 4..]);
                if tick == 360 {
                    // Neither model writes a subclass tail. A native reload
                    // starts with a fresh thermal state.
                    saved.building_data = None;
                }
                world.tiles.insert(POS, saved);
            }
        }
        assert!((150..680).contains(&items), "{block}: {items}");
        assert!(liquids > 0);
    }
    if let Some(folder) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&folder).join("disposal.bin"), data).unwrap();
    }
}
