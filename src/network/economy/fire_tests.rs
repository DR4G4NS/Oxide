use super::{block_footprint, erekir_test_world, erekir_tile, simulate_fires};
use crate::game::content::block_health;
use crate::network::buildings::puddles::ignite;
use crate::network::codec::Writes;
use crate::network::outbound::NOOP;
use crate::network::wire::encode::{encode_enemy_entity_snapshots, FIRE_ENTITY_CLASS_ID};
use crate::state::weather::WeatherEntry;

#[test]
fn fire_lifecycle_and_complete_sync_bodies_on_ground_and_buildings() {
    let pos = (16 << 16) | 16;
    let mut data = vec![];
    for mode in 0..8 {
        let mut world = erekir_test_world();
        world.floors.fill(33);
        if mode == 1 {
            world.floors[16 * world.width as usize + 16] = 22;
        }
        if matches!(mode, 2..=4 | 6 | 7) {
            let block = match mode {
                3 => 345,
                4 => 290,
                _ => 216,
            };
            let mut t = erekir_tile(pos, block, 0);
            t.health = block_health(block);
            t.occupied = block_footprint(&world, pos, block).unwrap();
            if mode == 3 {
                t.inventory.push((15, 300));
            }
            if mode == 4 {
                t.stored_liquid = 2;
                t.liquid_amount = 700.0;
            }
            world.tiles.insert(pos, t);
        }
        if mode == 5 {
            world
                .game_state
                .extras
                .weather
                .write()
                .entries
                .push(WeatherEntry {
                    entity_id: 1001,
                    opacity: 1.,
                    effect_time: 0.,
                    wind: (1., 0.),
                    position: (0., 0.),
                    weather_id: 1,
                    intensity: 1.0,
                    remaining: 600.0,
                });
        }
        if mode == 6 {
            world.wave_rules.write().fires_enabled = false;
        }
        if mode == 7 {
            world.wave_rules.write().env &= !(1 << 7);
        }
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        assert_eq!(ignite(&world, pos), mode < 6);
        for tick in 1..=550 {
            let (_, _, gone) = simulate_fires(&world, &NOOP, 1.0);
            assert!(gone.is_empty());
            if mode == 0 || mode == 1 {
                assert_eq!(world.puddles.has_fire(pos), tick < 100);
            }
            if mode == 2 {
                assert_eq!(world.puddles.has_fire(pos), tick < 500);
            }
            let batches = encode_enemy_entity_snapshots(&world).unwrap();
            let count = world.puddles.fires.len();
            data.write_i(count as i32).unwrap();
            // The rain case carries both types in one snapshot. Walk the
            // declared records and check the entire frame for every tick.
            let mut copied = 0;
            let mut weather = 0;
            for bytes in batches {
                let records = u16::from_be_bytes(bytes[..2].try_into().unwrap());
                let size = u16::from_be_bytes(bytes[2..4].try_into().unwrap());
                let mut entities = &bytes[4..];
                assert_eq!(entities.len(), usize::from(size));
                for _ in 0..records {
                    match entities[4] {
                        FIRE_ENTITY_CLASS_ID => {
                            data.extend_from_slice(&entities[5..25]);
                            entities = &entities[25..];
                            copied += 1;
                        }
                        crate::network::wire::weather::CLASS_ID => {
                            let mut expected = Vec::new();
                            let rain = world.game_state.extras.weather.read();
                            let entry = &rain.entries[weather];
                            expected.write_i(entry.entity_id).unwrap();
                            expected
                                .write_b(crate::network::wire::weather::CLASS_ID)
                                .unwrap();
                            crate::network::wire::weather::write_sync(&mut expected, entry)
                                .unwrap();
                            entities = entities
                                .strip_prefix(expected.as_slice())
                                .expect("full rain body");
                            weather += 1;
                        }
                        id => panic!("unexpected entity class {id}"),
                    }
                }
                assert!(entities.is_empty());
            }
            assert_eq!(count, copied);
            assert_eq!(weather, usize::from(mode == 5));
            data.write_f(world.tiles.get(&pos).map_or(-1.0, |b| b.health))
                .unwrap();
            data.write_i(world.projectiles.len() as i32).unwrap();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_FIRE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("fires.bin"), data).unwrap();
    }
}
