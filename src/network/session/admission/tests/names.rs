use super::*;
use crate::state::administration::ConnectedPlayer;

#[test]
fn login_names_match_the_live_roster_and_saved_history_without_case_expansion() {
    let file =
        std::env::temp_dir().join(format!("oxide-names-{:016x}.json", rand::random::<u64>()));
    let admin = Administration::with_file(file.clone());
    let w = prepare_round(
        &GameState::new(),
        crate::engine::world_stream::embedded_map_template().unwrap(),
        "names".to_owned(),
        file.with_extension("world"),
        None,
    )
    .unwrap();

    let mut data = Vec::new();
    let names = [
        ("Iris", "IRIS", true),
        ("Iris", "ırİs", true),
        ("Iris", "i\u{307}ris", false),
        ("İ", "i\u{307}", false),
        ("Σ", "ς", true),
        ("ΟΣ", "οσ", true),
        ("ΟΣ", "ος", true),
        ("ſeed", "SEED", true),
        ("Kit", "KIT", true),
        ("µ", "Μ", true),
        ("Å", "å", true),
        ("Å", "A\u{30a}", false),
        ("ß", "ẞ", true),
        ("Straße", "STRASSE", false),
        ("ﬃ", "ffi", false),
        ("𐐀", "𐐨", true),
        ("Å", "\u{a0}å", false),
        ("火", "火", true),
    ];
    let mut cases = 0;
    let mut duplicates = 0;
    for strict in [false, true] {
        admin.set_strict_connections(strict);
        for (left, right, equivalent) in names {
            for (existing, incoming) in [
                (left.to_string(), right.to_string()),
                (format!("[red]{left}[]"), format!("[green]{right}")),
                (left.to_string(), format!("  {right}\t")),
            ] {
                cases += 1;
                let mut player = crate::network::units::test_session(11);
                player.name = existing.clone();
                player.uuid = format!("present-{cases}");
                let ip = "192.0.2.1";
                admin.record_handshake(
                    &player.uuid,
                    ip,
                    &existing,
                    w.game_state.simulation_version,
                    None,
                );
                admin.register_connection(ConnectedPlayer {
                    uuid: player.uuid.clone(),
                    name: existing.clone(),
                    ip: ip.into(),
                    player_id: player.id,
                    unit_id: player.unit_id,
                });
                let lookup = admin
                    .player_lookup(&incoming, false)
                    .iter()
                    .any(|(id, _)| *id == player.uuid);
                let online = admin.find_connected_by_name(&incoming).is_some();
                w.player_sessions.insert(player.unit_id, player);
                let (mut request, present) = packet(cases, 160, Some("official"), &incoming);
                let key = ClientKey::new(&request.usid);
                let result = validate_login(&w, &admin, "192.0.2.2", &mut request, key, present);
                let duplicate = matches!(result, Err(KickReason::NameInUse));
                assert!(result.is_ok() || duplicate, "{incoming:?}: {result:?}");
                assert_eq!(
                    duplicate,
                    equivalent && strict,
                    "{existing:?} and {incoming:?}"
                );
                duplicates += usize::from(duplicate);
                data.write_utf(&existing).unwrap();
                data.write_utf(&incoming).unwrap();
                for flag in [strict, lookup, online, duplicate] {
                    data.write_bool(flag).unwrap();
                }
                admin.clear_connections();
                w.player_sessions.clear();
            }
        }
    }
    assert_eq!((cases, duplicates), (108, 36));
    std::fs::remove_file(file).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_JOIN_POLICY_FIXTURES") {
        fs::write(Path::new(&dir).join("login-names.bin"), data).unwrap();
    }
}
