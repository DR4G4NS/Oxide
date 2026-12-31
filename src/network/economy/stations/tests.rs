use super::super::tests::{erekir_test_world, erekir_tile};
use super::*;
use crate::{
    game::content::block_health,
    logic::{LAccess, LObject, LVar, SensorValue, WorldView},
    network::{
        buildings::{construction::block_footprint, snapshot::encode_dynamic_tile_sync},
        economy::{accept_liquid, should_consume_power},
        outbound::NOOP,
        world::EnemyUnit,
    },
};

const BODIES: [i16; 19] = [
    0, 0, 3, 7, 11, 1, 12, 4, 14, 15, 2, 10, 5, 16, 6, 13, 0, 9, 1,
];

fn sensors(w: &DynamicWorld, key: i32, data: &mut Vec<u8>) {
    let view = WorldView {
        world: w,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("station", LObject::Building(key));
    for a in [
        LAccess::Efficiency,
        LAccess::Range,
        LAccess::Timescale,
        LAccess::Rotation,
        LAccess::TotalLiquids,
        LAccess::LiquidCapacity,
        LAccess::TotalPower,
    ] {
        data.write_f(if let SensorValue::Num(v) = view.sensor(&target, a) {
            v as f32
        } else {
            f32::NAN
        })
        .unwrap();
    }
}

fn movement(tick: usize, i: usize, target: &mut EnemyUnit, data: &mut Vec<u8>) {
    let wave = |time: usize, r: usize| (time % (r * 4)).abs_diff(r * 2) as f32 - r as f32;
    target.x = 160.
        + wave(
            tick * (1 + i % 3) + i * 37,
            if i % 3 == 0 { 138 } else { 78 },
        );
    target.y = 160.
        + wave(
            tick * (1 + i % 2) + i * 17,
            if i % 4 == 0 { 132 } else { 61 },
        );
    if (tick + i * 7) % 97 == 0 || (tick == 23 && i % 3 == 0) {
        target.health = (target.health - (7. + ((i * 13) % 56) as f32)).max(1.);
    }
    if (tick + 3 * i) % 221 == 0 {
        target.health = unit_stats(target.unit_type).unwrap().health;
    }
    for f in [target.x, target.y, target.health] {
        data.write_f(f).unwrap();
    }
}

fn supply(
    w: &DynamicWorld,
    key: i32,
    mode: usize,
    tick: usize,
    index: usize,
    dt: f32,
    data: &mut Vec<u8>,
) -> f32 {
    let stage = (tick + index * 39) % 211;
    let power = match stage {
        21..=57 if mode >= 2 => 0.,
        98..=131 if mode % 2 == 1 => 0.37,
        _ => 1.,
    };
    let boost = mode >= 3 && (62..=93).contains(&stage);
    let enabled = mode < 4 || !(163..=181).contains(&stage);
    let suppressed = mode >= 5 && (135..=161).contains(&stage);
    data.write_f(power).unwrap();
    for f in [boost, enabled, suppressed] {
        data.write_bool(f).unwrap();
    }
    if suppressed {
        w.heal_suppression.insert(key, 0.);
    } else {
        w.heal_suppression.remove(&key);
    }
    let block = {
        let mut t = w.tiles.get_mut(&key).unwrap();
        t.enabled = enabled;
        if boost {
            t.modifiers.apply_boost(1.75, 4.);
        }
        t.modifiers.update(dt);
        t.block
    };
    let s = repair_station(block).unwrap();
    let fluid = if tick % 67 == 5 && s.capacity > 0. {
        2
    } else if (tick % 83 == 1 || tick % 23 == 9) && s.capacity > 0. {
        if s.liquid >= 0 {
            s.liquid
        } else if (tick / 83 + mode) % 2 == 0 {
            0
        } else {
            3
        }
    } else {
        -1
    };
    data.write_s(fluid).unwrap();
    if fluid >= 0 {
        let amount = if mode <= 1 || stage >= 180 {
            100.
        } else if tick % 83 == 1 {
            2.25
        } else {
            0.03125
        };
        data.write_f(amount).unwrap();
        let accepted = accept_liquid(w, key, fluid, amount);
        data.write_f(accepted).unwrap();
    }
    power
}

#[test]
fn repair_stations_track_moving_targets_scan_times_and_optional_coolant() {
    let mut data = Vec::new();
    let mut counts = [0usize; 8];
    for mode in 0..8 {
        let w = erekir_test_world();
        let seed = 3712 + mode as i64;
        data.write_l(seed).unwrap();
        let mut layout = [
            ((17 << 16) | 17, 384),
            ((23 << 16) | 20, 385),
            ((18 << 16) | 23, 397),
        ];
        layout.rotate_left(mode % 3);
        if mode >= 3 {
            layout.reverse();
        }
        w.game_state.extras.destruction.lock().rand.set_seed(seed);
        for (i, &(key, block)) in layout.iter().enumerate() {
            let mut t = erekir_tile(key, block, 0);
            t.generation = i as u64 + 1;
            t.health = block_health(block);
            t.occupied = block_footprint(&w, key, block).unwrap();
            initialize(&mut t, &w.game_state);
            w.tiles.insert(key, t);
            data.write_i(key).unwrap();
            data.write_s(block).unwrap();
        }
        data.write_b(BODIES.len() as u8).unwrap();
        for (i, &kind) in BODIES.iter().enumerate() {
            let info = unit_stats(kind).unwrap();
            let id = 700 + i as i32;
            let team = if i == BODIES.len() - 1 { 2 } else { 1 };
            let body = EnemyUnit {
                id,
                unit_type: kind,
                entity_class: info.entity_class,
                team,
                health: info.health,
                status_effect: -1,
                ..Default::default()
            };
            w.enemies.insert(id, body);
            w.register_unit_group(id);
            data.write_s(kind).unwrap();
            data.write_b(team).unwrap();
        }
        for tick in 1..=960usize {
            let dt = if mode % 2 == 0 {
                1.
            } else {
                [0.5, 1.25, 2., 0.25, 0.75][tick % 5]
            };
            *w.game_state.simulation_time.write() += dt;
            let cheat = mode >= 6 && (147..=212).contains(&(tick % 257));
            w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
            data.write_f(dt).unwrap();
            data.write_bool(cheat).unwrap();
            let mut before = [0.; BODIES.len()];
            for (i, hp) in before.iter_mut().enumerate() {
                let mut u = w.enemies.get_mut(&(700 + i as i32)).unwrap();
                movement(tick, i, &mut u, &mut data);
                *hp = u.health;
            }
            let mut power = HashMap::new();
            for (i, &(key, _)) in layout.iter().enumerate() {
                power.insert(key, supply(&w, key, mode, tick, i, dt, &mut data));
            }
            assert!(advance(&w, dt, &power));
            for (i, hp) in before.iter().enumerate() {
                let value = w.enemies.get(&(700 + i as i32)).unwrap().health;
                counts[0] += 1;
                counts[1] += usize::from(value > *hp);
                if i == BODIES.len() - 1 {
                    assert_eq!(*hp, value);
                }
                data.write_f(value).unwrap();
            }
            for &(key, block) in &layout {
                let t = w.tiles.get(&key).unwrap().clone();
                let c = Cycle::get(&t).unwrap();
                assert!(c.valid(block));
                counts[2] += 1;
                counts[3] += usize::from(!c.targets.is_empty());
                counts[4] += usize::from(block == 385 && c.optional > 0.);
                counts[5] += usize::from(c.efficiency > 0. && c.efficiency < 1.);
                for f in [
                    c.strength,
                    c.progress,
                    c.scan,
                    c.efficiency,
                    c.potential,
                    c.optional,
                ] {
                    data.write_f(f).unwrap();
                }
                data.write_bool(targetable(&t, w.game_state.simulation_time.tick()))
                    .unwrap();
                data.write_bool(c.supplied).unwrap();
                data.write_bool(should_consume_power(&w, &t)).unwrap();
                data.write_b(c.targets.len() as u8).unwrap();
                for unit in &c.targets {
                    data.write_i(unit.id).unwrap();
                    counts[6] += 1;
                }
                for id in [0, 3, 7] {
                    data.write_f(stored_liquid_amount(&t, id)).unwrap();
                }
                sensors(&w, key, &mut data);
                let mut body = Vec::new();
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                assert_eq!(
                    body,
                    crate::engine::save_io::write_building_all_body(&t).unwrap()
                );
                data.write_s(body.len() as i16).unwrap();
                data.extend_from_slice(&body);
                if tick % 120 == 0 {
                    check_reload(&t);
                    counts[7] += 1;
                }
            }
        }
    }
    assert_eq!(
        counts,
        [145920, 24600, 23040, 15794, 3068, 1389, 42531, 192]
    );
    if let Some(dir) = std::env::var_os("OXIDE_STATION_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("stations.bin"), data).unwrap();
    }
}

fn check_reload(t: &DynamicTile) {
    use crate::{
        engine::save_io::{read_carried_payload, write_msav_building_chunk_for_version},
        network::world::CarriedPayload,
    };
    let mut framed = vec![1, 1];
    framed.write_s(t.block).unwrap();
    let chunk = write_msav_building_chunk_for_version(t, 13).unwrap();
    framed.extend_from_slice(&chunk[4..]);
    let length = framed.len() as u64;
    framed.push(0xaa);
    let mut input = std::io::Cursor::new(framed);
    let Some(CarriedPayload::Build(p)) = read_carried_payload(&mut input).unwrap() else {
        panic!("missing station")
    };
    assert_eq!(input.position(), length);
    assert_eq!(t.liquid_inventory, p.tile.liquid_inventory);
    if t.block != 397 {
        assert_eq!(t.mass_driver_rotation, p.tile.mass_driver_rotation);
    }
}

#[test]
fn truncated_and_nonfinite_repair_headings_leave_the_live_beam_unchanged() {
    for block in [384, 385] {
        let s = repair_station(block).unwrap();
        let mut t = erekir_tile(777, block, 0);
        t.mass_driver_rotation = 43.;
        for tail in [
            &[][..],
            &[4, 2, 1],
            &[0; 5],
            &f32::NAN.to_be_bytes(),
            &f32::INFINITY.to_be_bytes(),
        ] {
            assert!(read_tail(&mut t, s, 1, tail).is_err());
            assert_eq!(t.mass_driver_rotation, 43.);
        }
        read_tail(&mut t, s, 0, &[]).unwrap();
        assert_eq!(t.mass_driver_rotation, 90.);
    }
}

#[test]
fn repair_power_changes_with_the_previous_lock_and_ozone_supply() {
    use crate::network::economy::{effective_power_role, update_power_network};
    let mut data = vec![];
    let mut counts = [0; 2];
    for s in crate::game::building::REPAIR_STATIONS {
        for n in 0..192 {
            let mut w = erekir_test_world();
            w.core_position = (3 << 16) | 3;
            let mode = n % 8;
            let scale = if n / 8 % 2 == 0 { 1. } else { 1.75 };
            let dt = if n / 16 % 2 == 0 { 1. } else { 0.5 };
            let solar = n / 32 % 2 == 1;
            let cell = n / 64;
            let key = (20 << 16) | 20;
            let cheat = mode == 5;
            w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
            let mut t = erekir_tile(key, s.block, 0);
            t.health = block_health(s.block);
            t.occupied = block_footprint(&w, key, s.block).unwrap();
            t.enabled = mode != 3;
            t.modifiers.time_scale = scale;
            let liquid = if s.liquid >= 0 { s.liquid } else { 3 };
            let amount = match mode {
                1 | 4 | 5 => 0.,
                6 => 0.0001,
                _ => 6.,
            };
            if s.capacity > 0. && amount > 0. {
                base::set_liquid(&mut t, liquid, amount);
            }
            let mut c = Cycle::default();
            if !matches!(mode, 2 | 4) {
                c.targets.push(Target {
                    id: 700,
                    core: false,
                    kind: 0,
                });
            }
            c.consume(&mut t, s, dt, cheat);
            t.building_data = Some(Box::new(BuildingData::Repair(c)));
            let demand = effective_power_role(&w, &t, dt).unwrap().demand * (dt * scale);
            w.tiles.insert(key, t);
            let left = (19 << 16) | 20;
            let right = if s.block == 384 {
                (21 << 16) | 20
            } else {
                (22 << 16) | 20
            };
            if solar {
                let mut panel = erekir_tile(left, 313, 0);
                panel.occupied = block_footprint(&w, left, 313).unwrap();
                w.tiles.insert(left, panel);
            }
            if cell > 0 {
                let mut store = erekir_tile(right, 306, 0);
                store.occupied = block_footprint(&w, right, 306).unwrap();
                if cell == 2 {
                    store.power_stored = 1375.;
                }
                w.tiles.insert(right, store);
            }
            let fractions = update_power_network(&w, dt);
            let battery = w.tiles.get(&right).map_or(-1., |b| b.power_stored);
            data.write_s(s.block).unwrap();
            data.write_b(mode).unwrap();
            data.write_f(scale).unwrap();
            data.write_f(dt).unwrap();
            data.write_bool(solar).unwrap();
            data.write_b(cell).unwrap();
            data.write_s(liquid).unwrap();
            for f in [amount, demand, fractions[&key], battery] {
                data.write_f(f).unwrap();
            }
            counts[0] += 1;
            counts[1] += usize::from(demand > 0.);
        }
    }
    assert_eq!(counts, [576, 336]);
    if let Some(dir) = std::env::var_os("OXIDE_STATION_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("station-power.bin"), data).unwrap();
    }
}
