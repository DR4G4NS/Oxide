//! Exercise the joined-session adapter and the actual generated admin call.
use super::*;
use crate::{
    network::{
        codec::{read_packet, Writes},
        session::admin_request,
    },
    state::administration::ClientKey,
};

fn sized(out: &mut Vec<u8>, data: &[u8]) {
    out.write_s(data.len() as i16).unwrap();
    out.extend_from_slice(data);
}

#[test]
fn admin_actions_use_live_rights_and_wave_skips_survive_pause_and_disabled_waves() {
    let (w, connections, _, _) = legacy_weapons_test_world();
    w.enemy_spawns.write().clear();
    let mut bytes = Vec::new();
    let mut cases = 0;
    let mut skips = 0;
    let mut kicks = 0;
    let mut traces = 0;
    let mut transfers = 0;
    // Actor may be a regular peer or operator. Address self, a player,
    // another operator and an absent player by the same TypeIO encoding.
    for role in 0..8u8 {
        for (action, params, mode) in [
            (0, vec![0], 0),
            (1, vec![0], 0),
            (2, vec![0], 0),
            (2, vec![20, 2], 0),
        ]
        .into_iter()
        .chain((0..16).map(|flags| (3, vec![0], flags)))
        .chain([0, 1, 2, 5, 6, 127, 128, 254, 255].map(|n| (4, vec![20, n], 0)))
        .chain([vec![0], vec![1, 0, 0, 0, 5], vec![10, 1]].map(|obj| (4, obj, 0)))
        {
            let admin = test_admin();
            let mut logins = Vec::new();
            let mut receivers = Vec::new();
            let mut players = Vec::new();
            for id in [1, 2] {
                let mut p = player();
                p.id = player_id_for_connection(id);
                p.unit_id = initial_unit_for_connection(id);
                p.uuid = format!("peer-{cases}-{id}");
                p.name = format!("Pilot {id}");
                let ip = format!("10.2.{cases}.{id}");
                let (tx, rx) = tokio::sync::mpsc::channel(16);
                let conn = handshake_pending(&ip, tx, tokio::sync::mpsc::unbounded_channel().0);
                connections.insert(id, conn);
                logins.push(
                    admin
                        .begin_login(p.id, &p.uuid, ClientKey::new(&p.uuid))
                        .unwrap(),
                );
                admin.player_joined(
                    &p.uuid,
                    &ip,
                    &p.name,
                    "es",
                    id == 1,
                    w.game_state.simulation_version,
                );
                let authorized = if id == 1 { role >= 4 } else { role % 4 == 2 };
                // Deliberately leave the snapshot flag stale through a hot grant/revocation.
                p.admin = !authorized;
                admin.add_admin(&p.uuid);
                if !authorized {
                    assert!(admin.remove_admin(&p.uuid));
                }
                w.players.insert(p.unit_id, client_chat::profile(&p, 1));
                w.player_sessions.insert(p.unit_id, p.clone());
                players.push(p);
                receivers.push(rx);
            }
            let target = match role % 4 {
                0 => 1,
                3 => 3,
                _ => 2,
            };
            let mut body = Vec::new();
            body.write_i(player_id_for_connection(target)).unwrap();
            body.write_b(action).unwrap();
            body.extend_from_slice(&params);
            w.game_state.wave.store(19, Ordering::Relaxed);
            w.game_state.game_stats.write().waves_lasted = 7;
            *w.game_state.wave_time.write() = 177.25;
            w.game_state
                .is_paused
                .store(mode & 1 != 0, Ordering::Relaxed);
            w.persistence_dirty.store(false, Ordering::Relaxed);
            {
                let mut r = w.wave_rules.write();
                r.wave_spacing = 333.5;
                r.waves_enabled = mode & 2 != 0;
                r.wave_timer = mode & 4 != 0;
                r.wait_enemies = mode & 8 != 0;
            }
            bytes.write_b(role).unwrap();
            bytes.write_b(mode).unwrap();
            sized(&mut bytes, &body);
            for _ in 0..if action == 3 { 2 } else { 1 } {
                admin_request(&w, &connections, &admin, &players[0], &body).unwrap();
            }
            let wave = w.game_state.wave.load(Ordering::Relaxed);
            if wave != 19 {
                assert_eq!(wave, 21);
                assert!(w.persistence_dirty.load(Ordering::Relaxed));
                skips += 2;
            }
            bytes.write_i(wave as i32).unwrap();
            bytes.write_f(*w.game_state.wave_time.read()).unwrap();
            bytes
                .write_i(w.game_state.game_stats.read().waves_lasted as i32)
                .unwrap();
            for (index, p) in players.iter().enumerate() {
                let team = player_team(&w, p);
                bytes.write_b(team).unwrap();
                transfers += usize::from(team != 1);
                let peer = connections.get(&(index as i32 + 1)).unwrap().clone();
                let ban = admin.banned_uuids_list().contains(&p.uuid);
                bytes.write_bool(ban).unwrap();
                bytes
                    .write_bool(admin.banned_ips_list().contains(&peer.ip.to_string()))
                    .unwrap();
                bytes
                    .write_i(admin.player_record(&p.uuid).unwrap().times_kicked)
                    .unwrap();
                bytes
                    .write_bool(admin.kick_time(&p.uuid, &peer.ip.to_string()).is_some())
                    .unwrap();
                let mut reply = vec![];
                if let Some(reason) = peer.disconnect.borrow().as_ref() {
                    reply = read_packet(&kick_reason_frame(reason).unwrap()[2..]).unwrap();
                    kicks += 1;
                }
                while let Ok(raw) = receivers[index].try_recv() {
                    let decoded = read_packet(&raw[2..]).unwrap();
                    if decoded[0] == TRACE_INFO_PACKET_ID {
                        assert!(reply.is_empty());
                        reply = decoded;
                        traces += 1;
                    }
                }
                sized(&mut bytes, &reply);
            }
            cases += 1;
        }
    }
    assert_eq!(
        (cases, skips, kicks, traces, transfers),
        (256, 64, 4, 4, 16)
    );
    if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("actions.bin"), bytes).unwrap();
    }
}

#[test]
fn invalid_admin_request_is_rejected_before_effects_but_a_nonteam_object_is_well_formed() {
    for bytes in [vec![], vec![20], vec![23], vec![255], vec![0, 1]] {
        let mut request = vec![0, 0, 0, 7, 4];
        request.extend(bytes);
        assert!(decode_admin_request(&request).is_err());
    }
    for bytes in [vec![0], vec![1, 0, 0, 0, 5], vec![10, 1]] {
        let mut request = vec![0, 0, 0, 7, 4];
        request.extend(bytes);
        assert!(decode_admin_request(&request).is_ok());
    }
}
