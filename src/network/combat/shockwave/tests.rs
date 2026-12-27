use super::super::tests::{insert_wall_at_team, lightning_test_projectile, test_world};
use super::*;
use crate::{
    engine::save_io::{read_carried_payload, write_msav_building_chunk_for_version},
    game::content::block_health,
    logic::{LAccess, LObject, LVar, SensorValue, WorldView},
    network::{
        buildings::{construction::block_footprint, snapshot::encode_dynamic_tile_sync},
        codec::{read_tcp_packet, Writes},
        economy::{accept_liquid, should_consume_power},
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::CarriedPayload,
    },
};
const POS: i32 = (20 << 16) | 20;

fn install(w: &DynamicWorld) {
    insert_wall_at_team(w, POS, SPEC.block, 1, block_health(SPEC.block));
    let cells = block_footprint(w, POS, SPEC.block).unwrap();
    let mut t = w.tiles.get_mut(&POS).unwrap();
    t.occupied = cells;
    initialize(&mut t, &w.game_state);
}
fn barrage(w: &DynamicWorld, trace: &mut Vec<u8>, n: usize, tick: usize) -> usize {
    w.projectiles.clear();
    w.game_state.extras.projectile_order.lock().clear();
    let count = if tick % 120 < 39 || tick % 8 == n % 8 {
        if n % 3 == 0 {
            4
        } else {
            37
        }
    } else {
        0
    };
    trace.write_b(count).unwrap();
    for i in 0..count as usize {
        let kind = [6, 14, 6, 119, 7, 9][(tick + i) % 6];
        let id = i as i32 + 90;
        let mut b = lightning_test_projectile(id, kind, 0.);
        b.team = if i == 5 || i == 11 { 1 } else { 2 };
        b.source_x = 160.
            + match i {
                0 => 170.75,
                1 => 171.,
                2 => 165.,
                3 => 0.,
                _ => ((tick * 7 + 23 * i) % 270) as f32 - 135.,
            };
        b.source_y = 160.
            + if i == 2 {
                160.
            } else if i < 4 {
                0.
            } else {
                ((tick * 3 + 31 * i) % 196) as f32 - 98.
            };
        b.damage = [160., 50., 130., 300., 160.125, 180., 54.][(tick + 2 * i + n) % 7];
        trace.write_s(kind).unwrap();
        trace.write_b(b.team).unwrap();
        let at = b.segment(0.).0;
        for f in [b.damage, at.0, at.1] {
            trace.write_f(f).unwrap();
        }
        w.projectiles.insert(id, b);
    }
    contacts::begin(w);
    count as usize
}

fn sensors(w: &DynamicWorld, data: &mut Vec<u8>) {
    let view = WorldView {
        world: w,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("tower", LObject::Building(POS));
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

fn reload(w: &DynamicWorld, t: DynamicTile, chunk: &[u8]) -> DynamicTile {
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
    let mut restored = DynamicTile {
        position: POS,
        occupied: t.occupied,
        generation: t.generation,
        ..p.tile.into_world_tile()
    };
    initialize(&mut restored, &w.game_state);
    restored
}

#[test]
fn shockwaves_gate_ready_scans_on_power_cyanogen_and_hittable_rounds() {
    let mut trace = vec![];
    let mut counts = [0; 8];
    for n in 0..12usize {
        let (w, _) = test_world();
        let seed = 234 + n as i64;
        trace.write_l(seed).unwrap();
        w.game_state.extras.destruction.lock().rand.set_seed(seed);
        install(&w);
        for tick in 1..=1440usize {
            counts[0] += 1;
            let dt = if n % 2 == 0 {
                1.
            } else {
                [0.25, 0.5, 1.5, 1., 2.][tick % 5]
            };
            *w.game_state.simulation_time.write() += dt;
            let scale = match tick % 420 {
                18..=58 if n % 4 > 0 => 0.,
                292..=344 if n % 4 > 1 => 0.46,
                _ => 1.,
            };
            let power = HashMap::from([(POS, scale)]);
            let cheat = n % 3 == 1 && (314..=594).contains(&tick);
            w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
            let active = !(91..=127).contains(&(tick % 390));
            let boost = n % 2 == 1 && matches!(tick % 96, 34..=88);
            trace.write_f(dt).unwrap();
            trace.write_f(scale).unwrap();
            for b in [cheat, active, boost] {
                trace.write_bool(b).unwrap();
            }
            {
                let mut t = w.tiles.get_mut(&POS).unwrap();
                t.enabled = active;
                if boost {
                    t.modifiers.apply_boost(1.75, 4.);
                }
                t.modifiers.update(dt);
            }
            let liquid = if tick % 17 == 2 {
                3
            } else if tick % 79 == 1 {
                SPEC.liquid
            } else {
                -1
            };
            trace.write_s(liquid).unwrap();
            if liquid >= 0 {
                let amount = if tick == 1 || n >= 9 {
                    0.0125
                } else if n % 3 == 0 {
                    0.875
                } else {
                    17.
                };
                let accepted = accept_liquid(&w, POS, liquid, amount);
                trace.write_f(amount).unwrap();
                trace.write_f(accepted).unwrap();
                if liquid != SPEC.liquid {
                    assert_eq!(accepted, 0.);
                }
            }
            let count = barrage(&w, &mut trace, n, tick);
            counts[1] += count;
            assert!(advance(&w, &NOOP, dt, &power));
            let mut affected = 0;
            for i in 0..count {
                let damage = w
                    .projectiles
                    .get(&(90 + i as i32))
                    .map_or(-1., |p| p.damage);
                let initial = [160., 50., 130., 300., 160.125, 180., 54.][(tick + 2 * i + n) % 7];
                if damage < initial {
                    affected += 1;
                }
                counts[2] += usize::from(damage < 0.);
                counts[3] += usize::from(damage >= 0. && damage < initial);
                trace.write_f(damage).unwrap();
            }
            counts[4] += usize::from(affected > 0);
            counts[5] += usize::from(affected > 20);
            let mut t = w.tiles.get(&POS).unwrap().clone();
            let c = Cycle::get(&t);
            for f in [
                t.production_progress,
                t.transport_progress,
                c.efficiency,
                c.potential,
                stored_liquid_amount(&t, SPEC.liquid),
            ] {
                trace.write_f(f).unwrap();
            }
            trace.write_bool(c.supplied).unwrap();
            trace.write_bool(should_consume_power(&w, &t)).unwrap();
            sensors(&w, &mut trace);
            let mut body = vec![];
            encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
            trace.write_s(body.len() as i16).unwrap();
            trace.extend_from_slice(&body);
            if tick % 120 == 0 {
                counts[6] += 1;
                let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                assert_eq!(&chunk[5..], body);
                t = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
                assert!(t.valid_building_data());
                if tick == 720 {
                    t = reload(&w, t, &chunk);
                    counts[7] += 1;
                }
                w.tiles.insert(POS, t);
            }
            let mut rng = w.game_state.extras.destruction.lock().rand.clone();
            trace.write_l(rng.next_long()).unwrap();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_SHOCKWAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("shockwave.bin"), trace).unwrap();
    }
    assert_eq!(counts, [17280, 183900, 776, 910, 93, 56, 144, 12]);
}

#[test]
fn shockwave_demand_keeps_idle_ready_towers_off_the_battery() {
    use crate::network::economy::{effective_power_role, update_power_network};
    let mut data = vec![];
    let mut graphs = 0;
    let mut active = 0;
    for n in 0..144usize {
        let (w, _) = test_world();
        let mode = n % 6;
        let scale = if n / 6 % 2 == 0 { 1. } else { 1.75 };
        let dt = if n / 12 % 2 == 0 { 1. } else { 0.5 };
        let solar = n / 24 % 2 == 1;
        let cell = n / 48;
        let amount = match mode {
            1 | 4 => 0.,
            5 => 0.0001,
            _ => 5.,
        };
        install(&w);
        w.wave_rules.write().team_rules.entry(1).or_default().cheat = mode == 4;
        let mut tower = w.tiles.get(&POS).unwrap().clone();
        tower.enabled = mode != 3;
        tower.production_progress = if mode == 2 { SPEC.reload } else { 24. };
        tower.modifiers.time_scale = scale;
        if amount > 0. {
            set_liquid(&mut tower, SPEC.liquid, amount);
        }
        charge(&mut tower, 0., dt, 0., mode == 4);
        let demand = effective_power_role(&w, &tower, dt).unwrap().demand * (dt * scale);
        if matches!(mode, 1..=3) {
            assert_eq!(demand, 0.);
        } else {
            assert!(demand > 0.);
            active += 1;
        }
        w.tiles.insert(POS, tower);
        let left = (18 << 16) | 20;
        let right = (22 << 16) | 20;
        if solar {
            insert_wall_at_team(&w, left, 313, 1, block_health(313));
        }
        if cell != 0 {
            insert_wall_at_team(&w, right, 306, 1, block_health(306));
            if cell == 2 {
                w.tiles.get_mut(&right).unwrap().power_stored = 1375.;
            }
        }
        let supply = update_power_network(&w, dt);
        let battery = w.tiles.get(&right).map_or(-1., |t| t.power_stored);
        data.write_b(mode as u8).unwrap();
        data.write_f(scale).unwrap();
        data.write_f(dt).unwrap();
        data.write_bool(solar).unwrap();
        data.write_b(cell as u8).unwrap();
        for f in [amount, demand, supply[&POS], battery] {
            data.write_f(f).unwrap();
        }
        graphs += 1;
    }
    assert_eq!((graphs, active), (144, 72));
    if let Some(dir) = std::env::var_os("OXIDE_SHOCKWAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("shockwave-power.bin"), data).unwrap();
    }
}
