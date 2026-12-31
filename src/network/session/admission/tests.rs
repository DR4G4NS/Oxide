mod names;
use super::*;
use crate::{
    network::{
        codec::{Reads, Writes},
        decoders::write_trace_info,
        packets::Packet,
        wire::bootstrap::prepare_round,
    },
    state::game_state::GameState,
};
use base64::{engine::general_purpose, Engine as _};
use std::{fs, io::Cursor, path::Path};

fn packet(case: i64, version: i32, kind: Option<&str>, name: &str) -> (ConnectPacket, bool) {
    let request = ConnectPacket {
        version,
        version_type: kind.unwrap_or_default().to_owned(),
        name: name.to_owned(),
        locale: "es".to_owned(),
        uuid: general_purpose::STANDARD.encode(case.to_be_bytes()),
        usid: "device".to_owned(),
        mobile: false,
        color: -1,
        mods: vec![],
    };
    let mut bytes = Vec::new();
    Packet::ConnectPacket(request).write(&mut bytes).unwrap();
    if kind.is_none() {
        bytes.splice(4..7, [0]);
    }
    let (Packet::ConnectPacket(c), label) = Packet::read_inbound(bytes.as_slice(), 3).unwrap()
    else {
        unreachable!()
    };
    assert_eq!(label, kind.is_some());
    assert_eq!(c.version_type, kind.unwrap_or_default());
    (c, label)
}

#[test]
fn allowlist_custom_build_decisions_and_history_follow_connect_packet_order() {
    let file = std::env::temp_dir().join(format!(
        "oxide-admission-{:016x}.json",
        rand::random::<u64>()
    ));
    let admin = Administration::with_file(file.clone());
    let w = prepare_round(
        &GameState::new(),
        crate::engine::world_stream::embedded_map_template().unwrap(),
        "policy".to_owned(),
        file.with_extension("world"),
        None,
    )
    .unwrap();
    let ip = "127.0.0.1";
    let mut rows = Vec::new();
    let mut cases = 0;
    let mut count = [0; 4];
    for allow in [false, true] {
        admin
            .set_hosting("allowCustomClients", if allow { "on" } else { "default" })
            .unwrap();
        for membership in 0..=2 {
            admin.set_whitelist_enabled(membership != 0);
            for version in [-1, 159, 160, 161] {
                for kind in [None, Some(""), Some("official"), Some("fork")] {
                    for name in ["pilot", "   "] {
                        let (mut c, present) = packet(cases, version, kind, name);
                        let key = ClientKey::new(&c.usid);
                        if membership == 2 {
                            assert!(admin.whitelist_add(&c.uuid));
                        }
                        let verdict = validate_login(&w, &admin, ip, &mut c, key, present);
                        rows.write_i(version).unwrap();
                        rows.write_typeio_string(kind).unwrap();
                        rows.write_utf(name).unwrap();
                        rows.write_bool(allow).unwrap();
                        rows.write_b(membership).unwrap();
                        let notification = match verdict {
                            Ok(()) => {
                                let reservation =
                                    admin.begin_login(cases as i32, &c.uuid, key).unwrap();
                                record_admitted_player(&w, &admin, ip, &c);
                                count[0] += 1;
                                rows.write_b(255).unwrap();
                                drop(reservation);
                                None
                            }
                            Err(reason) => {
                                reason.write(&mut rows).unwrap();
                                admission_notice(&reason).unwrap()
                            }
                        };
                        let record = admin.player_record(&c.uuid).unwrap_or_default();
                        if membership == 1 {
                            assert_eq!(record.last_name, name);
                        }
                        let mut trace = vec![];
                        write_trace_info(&mut trace, ip, &c.uuid, &record).unwrap();
                        let mut trace = Cursor::new(trace);
                        for _ in 0..3 {
                            trace.read_typeio_string().unwrap();
                        }
                        let custom = trace.read_bool().unwrap();
                        assert_eq!(custom, record.custom);
                        rows.write_bool(custom).unwrap();
                        rows.write_i(record.times_joined).unwrap();
                        rows.write_bool(notification.is_some()).unwrap();
                        if let Some(bytes) = notification {
                            rows.extend(bytes);
                            count[1] += 1;
                        }
                        count[2] += i32::from(custom);
                        count[3] += record.times_joined;
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 192);
    assert_eq!(count, [14, 64, 6, 30]);
    let restored = Administration::with_file(file.clone());
    assert!(restored.is_whitelist_enabled());
    assert!(restored.allow_custom_clients());
    for index in 0..cases {
        let id = general_purpose::STANDARD.encode(index.to_be_bytes());
        if let Some(profile) = restored.player_record(&id) {
            assert!(!profile.custom);
        }
    }
    fs::remove_file(file).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_JOIN_POLICY_FIXTURES") {
        fs::write(Path::new(&dir).join("admission.bin"), rows).unwrap();
    }
}

#[test]
fn repeated_names_reload_and_excessive_search_never_blocks_a_shared_address() {
    let file = std::env::temp_dir().join(format!("name-references-{}.json", rand::random::<u64>()));
    let admin = Administration::with_file(file.clone());
    admin
        .add_name_pattern(r"^(?<word>[a-z]+)-\k<word>$")
        .unwrap();
    admin.add_name_pattern(r"^(.*)(.*)(.*)\3\2\1!$").unwrap();
    let admin = Administration::with_file(file.clone());
    let ip = "192.0.2.119";
    let login = |name: &str| {
        let (connect, _) = packet(812, 160, Some("official"), name);
        ban_reason(&admin, ip, &connect)
    };
    assert!(matches!(
        login(&"a".repeat(256)),
        Some(KickReason::Custom(_))
    ));
    assert!(admin.kick_time("guest", ip).is_none());
    assert!(login("Oxide-Rust").is_none());
    assert!(matches!(login("Oxide-OXIDE"), Some(KickReason::Banned)));
    assert!(admin.kick_time("guest", ip).is_some());
    fs::remove_file(file).unwrap();
}
