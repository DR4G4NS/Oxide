//! Pickup and drop use a shared per-unit timeout. The server and the
//! processor can reach a boundary with different local tick counts.
use super::*;
use crate::{
    logic::{compile_for, ExecutorState, WorldView},
    network::{combat::unit_hit_size, outbound::capture::CapturedPackets},
};

#[test]
fn logic_freight_selects_passengers_across_reach_and_clock_boundaries() {
    let mut w = erekir_test_world();
    w.floors.fill(33);
    w.wave_rules.write().unit_cap = 1000;
    let actions = ["payTake 1", "payDrop 0"].map(|cmd| {
        compile_for(
            &format!("ucontrol {cmd} 0 0 0 0"),
            true,
            true,
            w.game_state.simulation_version,
        )
        .0
        .unwrap()
    });
    let mut data = vec![];
    let mut calls = 0;
    let mut attempts = 0;
    for transport in [0, 22, 23, 24, 52, 54, 58, 59, 60] {
        let size = unit_hit_size(transport);
        for passenger in [
            0, 1, 2, 4, 5, 8, 9, 11, 15, 18, 25, 30, 34, 35, 38, 41, 45, 49, 56, 57,
        ] {
            let hit = unit_hit_size(passenger);
            let edge = (hit + size * 1.2).min(size * 2. + hit * 0.5);
            for (case, dx, dy) in [
                (0, 0., 0.),
                (1, edge - 0.01, 0.),
                (2, edge, 0.),
                (3, edge + 0.01, 0.),
                (4, 0., 0.),
                (5, 0., 0.),
                (6, 0., 0.),
                (7, 0., 0.),
                (8, edge * 0.6, edge * 0.8),
                (9, 0., 0.),
            ] {
                let a = spawn_unit_world(&w, transport, 1, 160., 160., 72.).unwrap();
                let b = spawn_unit_world(
                    &w,
                    passenger,
                    if case == 4 { 2 } else { 1 },
                    160. + dx,
                    160. + dy,
                    0.,
                )
                .unwrap();
                {
                    let mut other = w.enemies.get_mut(&b).unwrap();
                    if case == 5 {
                        other.elevation = 1.;
                    }
                    if case == 6 {
                        other.spawned_by_core = true;
                    }
                    if case == 7 {
                        other.elevation = 0.;
                    }
                }
                let base = match case {
                    0 => 90.0f32.next_up(),
                    9 => 68_000_000.,
                    _ => 90.,
                };
                data.write_s(transport).unwrap();
                data.write_s(passenger).unwrap();
                data.write_b(case).unwrap();
                data.write_i(a).unwrap();
                data.write_i(b).unwrap();
                data.write_f(160. + dx).unwrap();
                data.write_f(160. + dy).unwrap();
                for (time, op) in [
                    (89., 0),
                    (base, 0),
                    (base + 60., 1),
                    (base + 90., 1),
                    (base + 95., 1),
                ] {
                    *w.game_state.simulation_time.write() = time;
                    let mut state = ExecutorState::new(actions[op].clone(), vec![]);
                    state.bound_unit = Some(a);
                    state.privileged = true;
                    let out = CapturedPackets::default();
                    state.run_tick(
                        Some(&WorldView {
                            world: &w,
                            processor_pos: 0,
                            out: &out,
                        }),
                        1,
                    );
                    let packets = out.0.into_inner();
                    data.write_f(time).unwrap();
                    data.write_b(op as u8).unwrap();
                    data.write_i(w.enemies.len() as i32).unwrap();
                    let held = w.enemies.get(&a).unwrap().payloads.len();
                    data.write_i(held as i32).unwrap();
                    let last = w
                        .game_state
                        .extras
                        .logic_transfer_times
                        .get(&a)
                        .map_or(0., |v| *v);
                    data.write_f(last as f32).unwrap();
                    data.write_b(packets.len() as u8).unwrap();
                    calls += packets.len();
                    for packet in packets {
                        data.write_b(packet.len() as u8).unwrap();
                        data.extend(packet);
                    }
                    attempts += 1;
                }
                for id in w.active_unit_ids() {
                    w.enemies.remove(&id);
                    w.unit_orders.remove(&id);
                    w.unregister_unit_group(id);
                }
            }
        }
    }
    eprintln!("logic unit freight steps={attempts} calls={calls}");
    assert_eq!((attempts, calls), (9000, 788));
    trace("logic-freight.bin", data);
}
