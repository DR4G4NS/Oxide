//! Reproduce an uninterrupted update through the power and building groups.
use super::*;
use crate::{
    game::content::block_stats,
    network::{buildings::base::generator_state, economy::inventory_count, simulation::frame},
};

const STEPS: usize = 300;
const DELTAS: [f32; 6] = [0.5, 0.75, 1., 2.25, 0.5, 1.5];

fn grid(bytes: &mut Vec<u8>, block: i16, reverse: bool, empty: bool) -> [usize; 3] {
    let w = erekir_test_world();
    w.wave_rules.write().can_game_over = false;
    let stats = block_stats(block);
    let size = i32::from(stats.size);
    let gen = at(18);
    let inlet = at(17 - (size - 1) / 2);
    let cell = if reverse { 307 } else { 306 };
    let radius = i32::from(block_stats(cell).size) / 2;
    let bank = at(19 + size / 2 + radius);
    let lamp = bank + ((1 + radius) << 16);
    let positions = [inlet, gen, bank, lamp];
    let fuel = match block {
        308 => 5,
        312 | 315 => 7,
        316 => 14,
        _ => -1,
    };
    bytes.write_s(block).unwrap();
    bytes.write_s(fuel).unwrap();
    bytes.write_s(cell).unwrap();
    for n in 0..4 {
        let i = if reverse { 3 - n } else { n };
        place(&w, positions[i], [412, block, cell, 420][i], n as u64 + 1);
        bytes.write_b(i as u8).unwrap();
        bytes.write_i(positions[i]).unwrap();
    }
    let initial = if empty { 0. } else { 0.625 };
    read_battery(&mut w.tiles.get_mut(&bank).unwrap(), initial);
    bytes.write_f(initial).unwrap();
    let mut counts = [0; 3];
    for step in 0..STEPS {
        let delta = if empty {
            1.
        } else {
            DELTAS[step % DELTAS.len()]
        };
        let feed = fuel >= 0 && ((7..=18).contains(&step) || (115..=195).contains(&step));
        let burning = !(56..=77).contains(&step);
        let consumer = !(119..=153).contains(&step);
        let light = [1., 0., 0.75, 0.25][(step / 21) % 4];
        bytes.write_f(delta).unwrap();
        bytes.write_bool(feed).unwrap();
        bytes.write_bool(burning).unwrap();
        bytes.write_bool(consumer).unwrap();
        bytes.write_f(light).unwrap();
        w.tiles.get_mut(&inlet).unwrap().config = if feed {
            vec![5, 0, 0, fuel as u8]
        } else {
            vec![0]
        };
        w.tiles.get_mut(&lamp).unwrap().enabled = consumer;
        w.wave_rules.write().solar_multiplier = light;
        {
            let mut source = w.tiles.get_mut(&gen).unwrap();
            source.enabled = burning;
            if matches!(block, 315 | 316) {
                set_liquid(&mut source, 3, 10.);
            }
        }
        w.game_state.simulation_time.advance(delta);
        let power = frame::update(&w, &NOOP, delta).power.unwrap();
        let t = w.tiles.get(&gen).unwrap().clone();
        let produced = if t.enabled {
            generator_state(&t).unwrap().0 * stats.power_production
        } else {
            0.
        };
        let level = battery_status(&w.tiles.get(&bank).unwrap());
        bytes.write_i(inventory_count(&t.inventory, fuel)).unwrap();
        for quantity in [produced, level, power[&lamp]] {
            bytes.write_f(quantity).unwrap();
        }
        if block == 316 {
            bytes.write_f(power[&gen]).unwrap();
        }
        readings(&w, bank, bytes);
        counts[0] += usize::from(produced > 0.);
        counts[1] += usize::from(power[&lamp] > 0.);
        counts[2] += usize::from(level > 0.);
        if (step + 1) % 75 == 0 {
            snapshot(&w, bank, &power, bytes);
        }
    }
    counts
}

#[test]
fn grid_samples_the_previous_building_turn_before_fuel_and_sunlight_change() {
    let mut bytes = vec![];
    let mut counts = [0; 3];
    for block in [308, 312, 313, 314, 315, 316] {
        for reverse in [false, true] {
            for empty in [false, true] {
                let seen = grid(&mut bytes, block, reverse, empty);
                for i in 0..3 {
                    counts[i] += seen[i];
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("generator-turns.bin"),
            bytes,
        )
        .unwrap();
    }
    assert_eq!(counts, [5337, 5827, 6346]);
}

#[test]
fn native_lamp_starts_cold_while_json_resumes_the_admitted_draw() {
    use crate::engine::save_io::write_msav_building_chunk_for_version;
    let w = erekir_test_world();
    w.wave_rules.write().can_game_over = false;
    place(&w, PANEL, 420, 1);
    place(&w, SMALL, 306, 2);
    read_battery(&mut w.tiles.get_mut(&SMALL).unwrap(), 0.5);
    let step = || {
        w.game_state.simulation_time.advance(1.);
        let power = frame::update(&w, &NOOP, 1.).power.unwrap();
        (power[&PANEL], battery_status(&w.tiles.get(&SMALL).unwrap()))
    };
    let cold = w.tiles.get(&PANEL).unwrap().clone();
    assert_eq!(step(), (0., 0.5));
    let active = w.tiles.get(&PANEL).unwrap().clone();
    let json = serde_json::to_vec(&active).unwrap();
    assert_eq!(active.modifiers.power_ready, Some(true));
    assert_eq!(cold.modifiers.power_ready, None);
    for version in [12, 13] {
        assert_eq!(
            write_msav_building_chunk_for_version(&active, version).unwrap(),
            write_msav_building_chunk_for_version(&cold, version).unwrap()
        );
    }
    w.tiles
        .insert(PANEL, serde_json::from_slice(&json).unwrap());
    let (supply, charged) = step();
    assert_eq!(supply, 1.);
    assert!(charged < 0.5);
    w.tiles.insert(PANEL, cold);
    assert_eq!(step(), (0., charged));
    let (supply, remaining) = step();
    assert_eq!(supply, 1.);
    assert!(remaining < charged);
}
