use super::*;
use crate::network::{
    codec::read_tcp_packet,
    combat::limits::drain_cap_deaths,
    outbound::capture::CapturedPackets,
    protocol::{PAYLOAD_DROPPED_PACKET_ID, UNIT_CAP_DEATH_PACKET_ID, UNIT_DESTROY_PACKET_ID},
};

#[test]
fn oct_can_release_at_the_cap_but_lowering_it_before_a_drop_posts_removal() {
    let mut data = Vec::new();
    let mut cases = 0;
    let mut destroyed = 0;
    for kind in [0, 11, 15, 24, 31, 42, 58, 63] {
        for team in [1, 2, 6] {
            for trial in 0..8 {
                let mut w = erekir_test_world();
                let next = 12_000_000 + cases * 500;
                w.next_enemy_id.store(next, Ordering::Relaxed);
                let blocked = trial == 6;
                let cap = match trial {
                    0 | 6 => 1,
                    1 => 2,
                    _ => 0,
                };
                let mut flags = 0;
                w.floors
                    .fill(if crate::game::content::unit_movement(kind).naval {
                        21
                    } else {
                        33
                    });
                {
                    let mut r = w.wave_rules.write();
                    r.unit_cap_variable = false;
                    r.unit_cap = cap;
                    r.editor = trial == 3;
                    r.disable_unit_cap = trial == 4;
                    r.pvp = trial == 5;
                    if r.editor {
                        flags |= 1;
                    }
                    if r.disable_unit_cap {
                        flags |= 2;
                    }
                    if r.pvp {
                        flags |= 4;
                    }
                }
                let key = (26 << 16) | 26;
                if blocked {
                    let mut wall = erekir_tile(key, 216, 0);
                    wall.team = team;
                    w.tiles.insert(key, wall);
                }
                let mut oct = passenger_body(&w, 24, team, 821, 56.).unwrap();
                oct.x = 208.;
                oct.y = 208.;
                let mut cargo = passenger_body(&w, kind, team, 822, 0.).unwrap();
                cargo.spawned_by_core = trial == 7;
                if cargo.spawned_by_core {
                    flags |= 8;
                }
                oct.payloads.push(CarriedPayload::Unit(cargo));
                w.register_unit_group(oct.id);
                w.enemies.insert(oct.id, oct.clone());
                let count = team_unit_count(&w, team, kind);
                let seed = 1140809 + i64::from(cases) * 11;
                w.game_state.extras.destruction.lock().rand.set_seed(seed);
                let attempt = payload::drop_last(&w, &oct).expect("payload");
                let out = CapturedPackets::default();
                let pending = w
                    .game_state
                    .extras
                    .pending_cap_deaths
                    .lock()
                    .contains(&next);
                let now = team_unit_count(&w, team, kind);
                let added = w.enemies.contains_key(&next);
                assert_eq!(added, attempt.dropped);
                assert_eq!(w.enemies.get(&oct.id).unwrap().payloads.is_empty(), added);
                let mut packets = attempt
                    .frames
                    .into_iter()
                    .map(|f| read_tcp_packet(f.as_slice()).unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(packets.last().unwrap()[0], PAYLOAD_DROPPED_PACKET_ID);
                assert_eq!(packets[0][0] == UNIT_CAP_DEATH_PACKET_ID, pending);
                assert_eq!(drain_cap_deaths(&w, &out), pending);
                assert!(!drain_cap_deaths(&w, &out));
                for record in out.0.lock().iter() {
                    if record[0] == UNIT_DESTROY_PACKET_ID {
                        packets.push(record.clone());
                    }
                }
                if pending {
                    destroyed += 1;
                }
                let remains = w.enemies.contains_key(&next);
                assert_eq!(remains, added && !pending);
                data.write_s(kind).unwrap();
                data.write_b(team).unwrap();
                data.write_b(flags).unwrap();
                data.write_i(cap).unwrap();
                data.write_bool(blocked).unwrap();
                data.write_i(next).unwrap();
                data.write_l(seed).unwrap();
                data.write_i(count as i32).unwrap();
                data.write_bool(added).unwrap();
                data.write_bool(pending).unwrap();
                data.write_i(now as i32).unwrap();
                data.write_bool(remains).unwrap();
                data.write_b(packets.len() as u8).unwrap();
                for p in packets {
                    data.write_s(p.len() as i16).unwrap();
                    data.extend(p);
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 192);
    assert_eq!(destroyed, 23);
    if let Some(dir) = std::env::var_os("OXIDE_DUMP_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("drop-caps.bin"), data).unwrap();
    }
}
