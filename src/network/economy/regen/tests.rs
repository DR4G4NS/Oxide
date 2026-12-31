use super::super::tests::{erekir_test_world, erekir_tile};
use super::*;
use crate::{
    engine::save_io::{read_carried_payload, write_msav_building_chunk_for_version},
    logic::{LAccess, LObject, LVar, SensorValue, WorldView},
    network::{
        buildings::{construction::block_footprint, snapshot::encode_dynamic_tile_sync},
        codec::{read_tcp_packet, Writes},
        economy::{accept_liquid, accept_logistics_item, should_consume_power},
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::CarriedPayload,
    },
};
const fn pos(x: i32, y: i32) -> i32 {
    (x << 16) | y
}
const TOWERS: [i32; 3] = [pos(15, 17), pos(21, 17), pos(25, 13)];
const TARGETS: [(i32, i16, u8); 11] = [
    (pos(18, 13), 217, 1),
    (pos(30, 17), 216, 1),
    (pos(1, 3), 216, 1),
    (pos(24, 26), 217, 1),
    (pos(30, 25), 217, 1),
    (pos(29, 21), 217, 1),
    (pos(12, 17), 216, 2),
    (pos(24, 17), 217, 2),
    (pos(14, 12), 443, 1),
    (pos(3, 31), 216, 1),
    (pos(23, 3), 217, 1),
];

fn place(w: &DynamicWorld, key: i32, block: i16, team: u8, generation: u64) {
    let mut t = erekir_tile(key, block, 0);
    t.team = team;
    t.health = block_health(block);
    t.occupied = block_footprint(w, key, block).unwrap();
    t.generation = generation;
    w.tiles.insert(key, t);
    crate::network::buildings::placement::after_placement(w, key, &[]);
}

fn sensors(key: i32, w: &DynamicWorld, data: &mut Vec<u8>) {
    let view = WorldView {
        world: w,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("tower", LObject::Building(key));
    for a in [
        LAccess::Efficiency,
        LAccess::Heat,
        LAccess::Shield,
        LAccess::Range,
        LAccess::Timescale,
        LAccess::Progress,
        LAccess::Ammo,
        LAccess::TotalItems,
        LAccess::TotalLiquids,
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

fn reload(t: DynamicTile, chunk: &[u8]) -> DynamicTile {
    let mut bytes = vec![1, 1];
    bytes.write_s(SPEC.block).unwrap();
    bytes.extend_from_slice(&chunk[4..]);
    let size = bytes.len() as u64;
    bytes.push(41);
    let mut input = std::io::Cursor::new(bytes);
    let Some(CarriedPayload::Build(p)) = read_carried_payload(&mut input).unwrap() else {
        panic!("missing payload")
    };
    assert_eq!(input.position(), size);
    DynamicTile {
        position: t.position,
        occupied: t.occupied,
        generation: t.generation,
        ..p.tile.into_world_tile()
    }
}

#[test]
fn overlapping_projectors_batch_repairs_and_sample_consumers_before_the_scan() {
    let mut data = vec![];
    let mut counts = [0usize; 8];
    for n in 0..12usize {
        let mut w = erekir_test_world();
        w.core_position = pos(39, 39);
        // No core is installed in the matching native world. An extra off-screen
        // entry would also change the order of the first quadtree split.
        *w.game_state.core_health.write() = 0.;
        let seed = 371 + n as i64;
        data.write_l(seed).unwrap();
        w.game_state.extras.destruction.lock().rand.set_seed(seed);
        let towers = &TOWERS[..1 + n % 3];
        data.write_b(towers.len() as u8).unwrap();
        data.write_b(TARGETS.len() as u8).unwrap();
        for (i, &key) in towers.iter().enumerate() {
            place(&w, key, SPEC.block, 1, i as u64 + 1);
            data.write_i(key).unwrap();
        }
        for (i, &(key, block, team)) in TARGETS.iter().enumerate() {
            place(&w, key, block, team, i as u64 + 4);
            data.write_i(key).unwrap();
            data.write_s(block).unwrap();
            data.write_b(team).unwrap();
        }
        // Keep detached and published worlds in the same comparison. The
        // desktop and server JARs report the order of every initial scan.
        if n % 2 == 0 {
            crate::network::combat::initialize_targets(&w);
        }
        let mut targets = Targets::default();
        for &key in towers {
            let mut found = targets.within(&w, 1, building_world_center(key, SPEC.block));
            found.retain(|&(_, block)| !block_placement(block).privileged);
            assert!(found.iter().any(|&(pos, _)| pos == key));
            data.write_b(found.len() as u8).unwrap();
            for (pos, _) in found {
                data.write_i(pos).unwrap();
            }
        }
        for tick in 1..=1440usize {
            let dt = if n % 2 == 0 {
                1.
            } else {
                [0.25, 0.5, 1.5, 1., 2.][tick % 5]
            };
            *w.game_state.simulation_time.write() += dt;
            let cheat = n >= 6 && (294..=481).contains(&tick);
            w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
            data.write_f(dt).unwrap();
            data.write_bool(cheat).unwrap();
            let mut power = HashMap::new();
            for (i, &key) in towers.iter().enumerate() {
                let stage = (tick + i * 23) % 376;
                let scale = match stage {
                    20..=47 if n >= 3 => 0.,
                    121..=190 if n > 0 => 0.46,
                    _ => 1.,
                };
                power.insert(key, scale);
                let boosted = n % 2 == 1 && (42..=91).contains(&(stage % 96));
                let active = tick < 1440 && !(247..=279).contains(&stage);
                let suppressed =
                    (311..=349).contains(&stage) || (n >= 3 && (940..=971).contains(&tick));
                data.write_f(scale).unwrap();
                for flag in [boosted, active, suppressed] {
                    data.write_bool(flag).unwrap();
                }
                if suppressed {
                    w.heal_suppression.insert(key, 0.);
                } else {
                    w.heal_suppression.remove(&key);
                }
                {
                    let mut t = w.tiles.get_mut(&key).unwrap();
                    t.enabled = active;
                    if boosted {
                        t.modifiers.apply_boost(1.75, 4.);
                    }
                    t.modifiers.update(dt);
                }
                let id = if tick % 17 == 2 {
                    3
                } else if tick % 75 == 1 {
                    SPEC.liquid
                } else {
                    -1
                };
                data.write_s(id).unwrap();
                if id >= 0 {
                    let offer = if tick == 1 || n >= 9 {
                        0.0125
                    } else if n == 4 {
                        0.75
                    } else {
                        14.
                    };
                    let accepted = accept_liquid(&w, key, id, offer);
                    if id != SPEC.liquid {
                        assert_eq!(accepted, 0.);
                    }
                    data.write_f(offer).unwrap();
                    data.write_f(accepted).unwrap();
                }
                let item = if tick % 50 == 2 {
                    4
                } else if tick == 61 || tick % 230 == 5 && (i + n) % 2 == 0 {
                    SPEC.item
                } else {
                    -1
                };
                data.write_s(item).unwrap();
                if item >= 0 {
                    let accepted = accept_logistics_item(&w, key, item);
                    assert_eq!(accepted, item == SPEC.item);
                    data.write_bool(accepted).unwrap();
                }
            }
            let mut before = vec![];
            for (i, &(key, block, _)) in TARGETS.iter().enumerate() {
                let mut t = w.tiles.get_mut(&key).unwrap();
                let hp = if tick % 593 == 1 {
                    if n >= 3 && i % 3 == 1 {
                        block_health(block) - 0.125
                    } else {
                        17.
                    }
                } else if n >= 6 && tick % 227 == 40 {
                    block_health(block)
                } else {
                    -1.
                };
                if hp >= 0. {
                    t.health = hp;
                }
                data.write_f(hp).unwrap();
                before.push(t.health);
            }
            if matches!(
                tick,
                3 | 43 | 132 | 295 | 410 | 482 | 594 | 719 | 721 | 859 | 1188 | 1364
            ) {
                crate::network::combat::checkpoint::replay::interrupt(&w);
            }
            assert!(advance(&w, dt, &power));
            counts[0] += 1;
            for (i, &(key, block, team)) in TARGETS.iter().enumerate() {
                let health = w.tiles.get(&key).unwrap().health;
                if team != 1
                    || block_placement(block).privileged
                    || towers.len() == 1 && (i == 1 || i == 4)
                {
                    assert_eq!(health, before[i]);
                }
                assert!(health >= before[i] && health <= block_health(block));
                counts[1] += usize::from(health > before[i]);
                data.write_f(health).unwrap();
            }
            for &key in towers {
                let mut t = w.tiles.get(&key).unwrap().clone();
                let c = Cycle::get(&t);
                counts[2] += usize::from(c.targets);
                counts[3] += usize::from(c.healed);
                counts[4] += usize::from(c.optional > 0.);
                counts[5] += usize::from(c.efficiency > 0. && c.efficiency < 1.);
                for f in [
                    t.production_progress,
                    t.transport_progress,
                    t.ammo_units,
                    c.efficiency,
                    c.potential,
                    c.optional,
                    stored_liquid_amount(&t, SPEC.liquid),
                ] {
                    data.write_f(f).unwrap();
                }
                for flag in [
                    c.supplied,
                    should_consume_power(&w, &t),
                    c.healed,
                    c.targets,
                ] {
                    data.write_bool(flag).unwrap();
                }
                sensors(key, &w, &mut data);
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                data.write_s(body.len() as i16).unwrap();
                data.extend_from_slice(&body);
                if tick % 120 == 0 {
                    counts[6] += 1;
                    let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                    assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                    let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                    assert_eq!(&chunk[5..], body);
                    t = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
                    assert!(t.valid_building_data());
                    if tick == 720 {
                        t = reload(t, &chunk);
                        counts[7] += 1;
                    }
                    w.tiles.insert(key, t);
                }
            }
            let mut rng = w.game_state.extras.destruction.lock().rand.clone();
            data.write_l(rng.next_long()).unwrap();
        }
        assert!(w.game_state.extras.pending_regen.lock().is_empty());
    }
    if let Some(dir) = std::env::var_os("OXIDE_REGEN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("regen.bin"), data).unwrap();
    }
    assert_eq!(counts, [17280, 46757, 19414, 13696, 12003, 3514, 288, 24]);
}

#[test]
fn regeneration_updates_distinct_core_health_and_legacy_origins_once() {
    use crate::network::world::{register_team_core, BaseBuildingState, TeamCore};
    let w = erekir_test_world();
    let key = TOWERS[0];
    place(&w, key, SPEC.block, 1, 1);
    let power = HashMap::from([(key, 1.)]);
    assert_eq!(accept_liquid(&w, key, SPEC.liquid, 1.), 1.);
    let maximum = block_health(339);
    *w.game_state.core_health.write() = 40.;
    for p in [w.core_position, pos(8, 8), pos(37, 27)] {
        register_team_core(
            &w,
            1,
            TeamCore {
                position: p,
                block: 339,
                health: 40.,
                max_health: maximum,
            },
        );
        place(&w, p, 339, 1, 2);
        w.tiles.get_mut(&p).unwrap().health = 40.;
    }
    let legacy = pos(11, 25);
    let mirror = pos(11, 28);
    for p in [legacy, mirror] {
        w.base_buildings.insert(
            p,
            BaseBuildingState {
                position: p,
                team: 1,
                block: 216,
                health: 9.,
                occupied: vec![p],
                inventory: vec![],
            },
        );
    }
    place(&w, mirror, 216, 1, 3);
    w.tiles.get_mut(&mirror).unwrap().health = 10.;
    advance(&w, 1., &power);
    assert_eq!(*w.game_state.core_health.read(), 40.);
    assert_eq!(
        stored_liquid_amount(&w.tiles.get(&key).unwrap(), SPEC.liquid),
        1.
    );
    advance(&w, 1., &power);
    let expected = 40. + SPEC.percent * maximum / 100.;
    assert_eq!(*w.game_state.core_health.read(), expected);
    for c in team_core_snapshot(&w, 1) {
        let hp = if c.position == pos(37, 27) {
            40.
        } else {
            expected
        };
        assert_eq!(c.health, hp);
        assert_eq!(w.tiles.get(&c.position).unwrap().health, hp);
    }
    let amount = SPEC.percent * block_health(216) / 100.;
    assert_eq!(w.base_buildings.get(&legacy).unwrap().health, 9. + amount);
    assert_eq!(w.tiles.get(&mirror).unwrap().health, 10. + amount);
    assert_eq!(w.base_buildings.get(&mirror).unwrap().health, 9.);
}

#[test]
fn late_repair_follows_the_cell_across_suppression_and_replacement_until_map_reset() {
    let w = erekir_test_world();
    let key = TOWERS[0];
    let late = TOWERS[1];
    place(&w, key, SPEC.block, 1, 1);
    place(&w, late, SPEC.block, 1, 2);
    let target = pos(21, 9);
    place(&w, target, 216, 1, 3);
    w.tiles.get_mut(&target).unwrap().health = 10.;
    let power = HashMap::from([(late, 1.)]);
    assert_eq!(accept_liquid(&w, late, SPEC.liquid, 3.), 3.);
    for _ in 0..2 {
        advance(&w, 1., &power);
    }
    let amount = SPEC.percent * block_health(216) / 100.;
    assert_eq!(w.tiles.get(&target).unwrap().health, 10.);
    assert_eq!(
        w.game_state.extras.pending_regen.lock().get(&target),
        Some(&amount)
    );
    for p in [key, late] {
        w.heal_suppression.insert(p, 1.);
    }
    place(&w, target, 217, 2, 4);
    w.tiles.get_mut(&target).unwrap().health = 5.;
    advance(&w, 1., &power);
    assert_eq!(w.tiles.get(&target).unwrap().health, 5.);
    w.heal_suppression.remove(&late);
    advance(&w, 1., &power);
    assert_eq!(w.tiles.get(&target).unwrap().health, 5. + amount);
    assert!(w.game_state.extras.pending_regen.lock().is_empty());
    w.game_state
        .extras
        .pending_regen
        .lock()
        .insert(target, amount);
    w.game_state
        .start_hosting("next".into(), crate::state::game_state::GameMode::Sandbox);
    assert!(w.game_state.extras.pending_regen.lock().is_empty());
}

mod restart;
