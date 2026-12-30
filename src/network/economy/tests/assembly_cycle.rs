use super::{
    assembler_spawn_regressions::seed_positioned_assembler_drones, erekir_test_world, erekir_tile,
};
use crate::network::{
    buildings::{base::set_liquid, unit_block::write_tail},
    codec::{read_packet, Writes},
    economy::{
        assembler_plan, assembly, offset_position_by, should_consume_power,
        simulate_erekir_assemblers, stored_liquid_amount, CYANOGEN_LIQUID,
    },
    outbound::FrameEmit,
    protocol::ASSEMBLER_UNIT_SPAWNED_PACKET_ID,
};
use std::{cell::RefCell, collections::HashMap};

const POS: i32 = (20 << 16) | 20;

#[derive(Default)]
struct Events(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Events {
    fn broadcast(&self, bytes: Vec<u8>) {
        let packet = read_packet(&bytes[2..]).unwrap();
        if packet[0] == ASSEMBLER_UNIT_SPAWNED_PACKET_ID {
            self.0.borrow_mut().push(packet);
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        true
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn assembly_consumption_progress_changes_and_release_match_all_plans() {
    let mut data = Vec::new();
    let mut completions = 0;
    let mut blocked = 0;
    let mut charged = 0;
    for scenario in 0..24 {
        let mut w = erekir_test_world();
        w.floors = vec![33; 1600];
        let block = 393 + scenario / 8;
        let rot = (scenario % 4) as u8;
        let initial = scenario % 8 >= 4;
        let module = offset_position_by(POS, rot, 18);
        let output = offset_position_by(POS, rot, 9);
        let scale = [1., 1.75, 0.5, 1.25][rot as usize];
        let mut machine = erekir_tile(POS, block, rot);
        machine.modifiers.time_scale = scale;
        w.tiles.insert(POS, machine);
        seed_positioned_assembler_drones(&w, POS);
        let drones = w.assembler_drone_ids(POS);
        let events = Events::default();
        let cost = [0.5, 1., 1.5][scenario as usize % 3];
        {
            let mut rules = w.wave_rules.write();
            rules.unit_factory_activation_delay = 12.;
            rules.unit_cap_variable = false;
            rules.disable_unit_cap = false;
            rules.unit_cost_multiplier = cost;
        }
        data.write_s(block).unwrap();
        data.write_b(rot).unwrap();
        data.write_f(scale).unwrap();
        data.write_f(cost).unwrap();
        // A warm host has an interval clock older than this round.
        w.game_state
            .simulation_time
            .restore(crate::state::clock::ClockValue {
                tick: 0.,
                timers: 4800.,
            });
        for step in 0..480 {
            let dt = [1., 1.5, 0.25, 2.][step % 4];
            let speed = if step % 17 < 13 { 1.25 } else { 0.75 };
            let power = match step {
                17..=28 => 0.,
                33..=51 => 0.375,
                135..=151 => 0.875,
                _ => 1.,
            };
            let enabled = !matches!(step,35..=37|129..=134);
            let cheat = matches!(step, 230..=238);
            let cap = if matches!(step,70..=74|202..=209) {
                0
            } else {
                10
            };
            let tier = usize::from(initial ^ (100..160).contains(&step));
            let (kind, time, req) = assembler_plan(block, tier).unwrap();
            let refill = matches!(step, 0 | 68 | 100 | 160 | 196);
            let blocked_output = matches!(step,40..=46 | 173..=178);
            let positioned = if matches!(step,48..=58|132..=155) {
                step % 5
            } else {
                4
            };
            let force = matches!(step, 65 | 190 | 455);
            let fuel = match step {
                0 | 54 | 138 | 204 | 278 | 354 | 433 => 80.,
                51 | 135 => 0.017,
                228 => 0.,
                241 => 30.,
                _ => -1.,
            };
            if matches!(step, 0 | 100 | 160) {
                if tier == 1 {
                    w.tiles
                        .insert(module, erekir_tile(module, 396, (rot + 2) % 4));
                } else {
                    w.tiles.remove(&module);
                }
            }
            if blocked_output {
                w.tiles.insert(output, erekir_tile(output, 238, 0));
            } else {
                w.tiles.remove(&output);
            }
            for (i, id) in drones.iter().enumerate() {
                w.enemies.get_mut(id).unwrap().rotation =
                    225. + 90. * (i % 4) as f32 + if i >= positioned { 90. } else { 0. };
            }
            w.game_state.simulation_time.advance(dt);
            {
                let mut rules = w.wave_rules.write();
                rules.unit_build_speed_multiplier = speed;
                rules.unit_cap = cap;
                rules.team_rules.entry(1).or_default().cheat = cheat;
            }
            {
                let mut a = w.tiles.get_mut(&POS).unwrap();
                a.enabled = enabled;
                if refill {
                    a.payload_inventory = req.iter().map(|&(id, count)| (id, count * 2)).collect();
                }
                if fuel >= 0. {
                    set_liquid(&mut a, CYANOGEN_LIQUID, fuel);
                }
                if force {
                    a.production_progress = time * 0.999999;
                }
            }
            let before = w.tiles.get(&POS).unwrap().clone();
            for input in [
                dt,
                speed,
                power,
                fuel,
                if force {
                    before.production_progress / time
                } else {
                    -1.
                },
            ] {
                data.write_f(input).unwrap();
            }
            for input in [enabled, cheat, refill, blocked_output] {
                data.write_bool(input).unwrap();
            }
            for input in [cap as u8, tier as u8, positioned as u8] {
                data.write_b(input).unwrap();
            }
            let draw = should_consume_power(&w, &before);
            data.write_bool(draw).unwrap();
            let produced =
                simulate_erekir_assemblers(&w, &events, dt, &HashMap::from([(POS, power)]));
            assert_eq!(produced, force, "scenario {scenario} step {step}");
            let tile = w.tiles.get(&POS).unwrap().clone();
            let occupancy = assembly::Cycle::occupied(&tile);
            assert_eq!(occupancy, blocked_output && block != 394);
            blocked += usize::from(occupancy);
            let efficient = assembly::sample(&tile);
            charged += usize::from(efficient > 0.);
            data.write_bool(occupancy).unwrap();
            data.write_f(efficient).unwrap();
            data.write_f(stored_liquid_amount(&tile, CYANOGEN_LIQUID))
                .unwrap();
            data.write_f(assembly::progress(&w, &tile)).unwrap();
            data.write_bool(produced).unwrap();
            let packet = events.0.borrow_mut().pop();
            assert!(events.0.borrow().is_empty());
            assert_eq!(packet.is_some(), produced);
            if let Some(packet) = packet {
                completions += 1;
                assert_eq!(packet.len(), 5);
                data.extend_from_slice(&packet);
                let outputs: Vec<_> = w
                    .enemies
                    .iter()
                    .filter(|u| u.unit_type != 63)
                    .map(|u| (u.id, u.unit_type))
                    .collect();
                assert_eq!(outputs.len(), 1);
                assert_eq!(outputs[0].1, kind);
                data.write_s(kind).unwrap();
                w.enemies.remove(&outputs[0].0);
                assert!(tile.payload_inventory.is_empty());
            }
            if step % 8 == 0 || produced {
                let mut bytes = Vec::new();
                write_tail(&mut bytes, &tile, Some(&w)).unwrap();
                data.write_us(u16::try_from(bytes.len()).unwrap()).unwrap();
                data.extend_from_slice(&bytes);
            }
        }
    }
    assert_eq!(completions, 72);
    assert_eq!(blocked, 208);
    assert_eq!(charged, 9344);
    if let Some(dir) = std::env::var_os("OXIDE_ASSEMBLY_CYCLE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("assembly-cycle.bin"), data).unwrap();
    }
}

#[test]
fn assembly_output_is_held_only_by_a_compatible_allied_receiver() {
    use crate::network::{economy::spawn_factory_unit, world::CarriedPayload};
    let mut data = Vec::new();
    let mut held = 0;
    let mut sequence = 0;
    for block in 393..=395 {
        for tier in 0..2 {
            let (kind, _, _) = assembler_plan(block, tier).unwrap();
            for receiver in (398..=409).chain([416, 417]) {
                for team in [1, 2] {
                    let w = erekir_test_world();
                    let a = erekir_tile(POS, block, 0);
                    let output = offset_position_by(POS, 0, 9);
                    let mut dest = erekir_tile(output, receiver, 1);
                    dest.team = team;
                    w.tiles.insert(output, dest);
                    let events = crate::network::outbound::capture::CapturedPackets::default();
                    let id = 20_000_000 + sequence * 50;
                    w.next_enemy_id
                        .store(id, std::sync::atomic::Ordering::Relaxed);
                    let seed = 9272 + i64::from(sequence) * 59;
                    sequence += 1;
                    w.game_state.extras.destruction.lock().rand.set_seed(seed);
                    spawn_factory_unit(&w, &events, &a, kind);
                    let t = w.tiles.get(&output).unwrap().clone();
                    data.write_s(block).unwrap();
                    data.write_b(tier as u8).unwrap();
                    data.write_s(receiver).unwrap();
                    data.write_b(team).unwrap();
                    data.write_bool(t.payload.is_some()).unwrap();
                    data.write_s(kind).unwrap();
                    let unit = match t.payload.as_deref() {
                        Some(CarriedPayload::Unit(unit)) => unit.clone(),
                        _ => w.enemies.iter().next().unwrap().clone(),
                    };
                    assert_eq!(unit.id, id);
                    let packet = events.0.lock();
                    assert_eq!(packet.len(), usize::from(t.payload.is_none()));
                    let frame = packet.first().map_or(&[][..], Vec::as_slice);
                    data.write_i(id).unwrap();
                    data.write_l(seed).unwrap();
                    data.write_l(
                        w.game_state
                            .extras
                            .destruction
                            .lock()
                            .rand
                            .clone()
                            .next_long(),
                    )
                    .unwrap();
                    data.write_f(unit.x).unwrap();
                    data.write_f(unit.y).unwrap();
                    data.write_f(unit.rotation).unwrap();
                    data.write_f(
                        w.game_state
                            .extras
                            .ground_contacts
                            .get(&id)
                            .map_or(-1., |c| c.distance),
                    )
                    .unwrap();
                    data.write_s(frame.len() as i16).unwrap();
                    data.extend(frame);
                    if let Some(payload) = t.payload.as_deref() {
                        held += 1;
                        assert_eq!(team, 1);
                        assert!(w.enemies.is_empty());
                        assert!(
                            matches!(payload,CarriedPayload::Unit(u) if u.unit_type==kind && u.team==1)
                        );
                    } else {
                        assert_eq!(w.enemies.len(), 1);
                        assert_eq!(w.enemies.iter().next().unwrap().unit_type, kind);
                    }
                }
            }
        }
    }
    assert_eq!(held, 10);
    if let Some(dir) = std::env::var_os("OXIDE_ASSEMBLY_CYCLE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("assembly-output.bin"), data).unwrap();
    }
}
