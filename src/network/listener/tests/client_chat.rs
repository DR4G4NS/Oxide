use super::*;
use crate::state::administration::ClientKey;

fn put(data: &mut Vec<u8>, bytes: &[u8]) {
    data.extend((bytes.len() as i32).to_be_bytes());
    data.extend(bytes);
}

pub(super) fn profile(p: &SessionPlayer, team: u8) -> PlayerCombatState {
    PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: p.uuid.clone(),
        player_id: p.id,
        unit_id: p.unit_id,
        team,
        x: 0.,
        y: 0.,
        health: 100.,
        shield: 0.,
        status_effect: -1,
        status_duration: 0.,
        statuses: vec![],
        dead: false,
        respawn_timer: 0.,
    }
}

#[test]
fn game_messages_cannot_precede_udp_registration() {
    let connections = DashMap::new();
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let (udp, _) = tokio::sync::mpsc::unbounded_channel();
    let mut peer = handshake_pending("127.0.0.1", tx, udp);
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.udp_socket = Some(Arc::new(socket));
    connections.insert(42, peer.clone());
    let notice = player_message_frame("Welcome", None, None).unwrap();
    for _ in 0..256 {
        broadcast(&connections, notice.clone());
        send_message_to_player(&connections, player_id_for_connection(42), "Waiting");
    }
    assert_eq!(peer.outbound_drops.load(Ordering::Relaxed), 0);
    assert_eq!(peer.outbound_queued.load(Ordering::Relaxed), 0);

    let source = "127.0.0.1:40000".parse().unwrap();
    let status = apply_register_udp(&connections, 42, source);
    assert_eq!(status, RegisterUdpOutcome::Bound);
    broadcast(&connections, notice.clone());
    assert_eq!(peer.outbound_queued.load(Ordering::Relaxed), 2);
    let ack = framework_registration(REGISTER_UDP, 0);
    assert_eq!(rx.try_recv().unwrap(), ack);
    assert_eq!(rx.try_recv().unwrap(), notice);
}

#[test]
fn registration_requires_a_live_tcp_writer() {
    let connections = DashMap::new();
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let (udp, _) = tokio::sync::mpsc::unbounded_channel();
    connections.insert(42, handshake_pending("127.0.0.1", tx, udp));
    drop(rx);
    let source = "127.0.0.1:40000".parse().unwrap();
    let status = apply_register_udp(&connections, 42, source);
    assert_eq!(status, RegisterUdpOutcome::QueueUnavailable);
    assert!(!udp_handshake_complete(&connections, 42));
}

#[test]
fn client_commands_route_colored_chat_and_private_usage_to_confirmed_recipients() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    let admin = test_admin();
    let mut senders = vec![];
    let mut logins = vec![];
    let mut inboxes = vec![];
    let mut data = Vec::new();
    let names = ["Café", "Lynx", "Bob", "[red]Frost"];
    for (index, name) in names.into_iter().enumerate() {
        let mut p = player();
        p.id = 401 + index as i32;
        p.unit_id = 501 + index as i32;
        p.name = name.into();
        p.uuid = format!("uuid-{index}");
        p.admin = matches!(index, 1 | 3);
        p.color = [0x55cc88ff, 0x1212eeff, 0xccff00ffu32 as i32, 0x083815ff][index];
        if p.admin {
            admin.add_admin(&p.uuid);
        }
        logins.push(
            admin
                .begin_login(p.id, &p.uuid, ClientKey::new(&p.uuid))
                .unwrap(),
        );
        data.extend(p.id.to_be_bytes());
        data.extend(p.color.to_be_bytes());
        put(&mut data, p.name.as_bytes());
        data.push(u8::from(p.admin));
        world.player_sessions.insert(p.unit_id, p.clone());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        connections.insert(
            connection_for_player(p.id),
            handshake_pending(
                &format!("10.0.0.{}", index + 1),
                tx,
                tokio::sync::mpsc::unbounded_channel().0,
            ),
        );
        inboxes.push(rx);
        senders.push(p);
    }
    let (tx, mut unopened) = tokio::sync::mpsc::channel(4);
    connections.insert(
        9999,
        handshake_pending("10.0.0.5", tx, tokio::sync::mpsc::unbounded_channel().0),
    );
    let mut commands = vec![];
    for cmd in [
        "/",
        "/help",
        "/help 0",
        "/help -1",
        "/help 1",
        "/help 2",
        "/help +1",
        "/help 01",
        "/help -2147483648",
        "/help -2147483647",
        "/help 2147483647",
        "/help 2147483648",
        "/help １",
        "/help +١",
        "/help ०১",
        "/help 𝟙",
        "/help -０",
        "/help ²",
        "/help error",
        "/help 2 1",
        "/help  1",
        "/help 1 ",
        "/help ",
        "/t",
        "/t ",
        "/a",
        "/a not allowed",
        "/vote",
        "/vote n y",
        "/vote y",
        "/votekick Missing why",
        "/sync extra",
        "/SyNc",
        "/HELP",
        "/h",
        "/t0",
        "/teamchat hi",
        "/adminchat test",
        "/hel",
        "/voot",
        "/votekik",
        "/votes",
        "/syn",
        "/zzzzzzzzz",
        "/  HELp",
        "//help",
        "/help\t2",
        "/Ω",
        "/🦊",
        "/stop",
    ] {
        commands.push((1, 0, cmd.to_owned()));
    }
    for team in 0..=u8::MAX {
        commands.push((team, 0, format!("/t [accent]Field {team} ⛏")));
        commands.push((team, 3, format!("/t  charge  {team}  ")));
        if team % 16 == 0 {
            commands.push((team, 1, format!("/a  Ping 🦊 {team}")));
        }
    }
    data.extend((commands.len() as i32).to_be_bytes());
    let mut counts = [0usize; 3];
    for (team, index, cmd) in commands {
        data.push(team);
        data.push(index as u8);
        put(&mut data, cmd.as_bytes());
        for (slot, p) in senders.iter().enumerate() {
            let live_team = if slot < 2 { team } else { team.wrapping_add(1) };
            world.players.insert(p.unit_id, profile(p, live_team));
            // The live entity overrides the persisted team on a map switch.
            world.player_profiles.insert(p.uuid.clone(), profile(p, 1));
        }
        assert!(
            !handle_client_command(&world, &connections, &mut senders[index], &cmd, &admin),
            "{cmd}"
        );
        for (slot, rx) in inboxes.iter_mut().enumerate() {
            let expected = if cmd.starts_with("/t ") && cmd.len() > 3 {
                counts[0] += usize::from(slot / 2 == index / 2);
                slot / 2 == index / 2
            } else if cmd.starts_with("/a ") && senders[index].admin {
                counts[1] += usize::from(senders[slot].admin);
                senders[slot].admin
            } else {
                counts[2] += usize::from(slot == index);
                slot == index
            };
            let frame = rx.try_recv().ok();
            assert_eq!(frame.is_some(), expected, "{cmd} recipient {slot}");
            let packet = frame
                .map(|bytes| crate::network::codec::read_tcp_packet(bytes.as_slice()).unwrap())
                .unwrap_or_default();
            if expected {
                assert_eq!(packet[0], SEND_MESSAGE_2_PACKET_ID);
            }
            put(&mut data, &packet);
            assert!(rx.try_recv().is_err());
        }
    }
    assert_eq!(counts, [1024, 32, 50]);
    assert!(unopened.try_recv().is_err());
    // Revocation takes effect between two packets even with a stale session snapshot.
    assert!(admin.remove_admin(&senders[3].uuid));
    handle_client_command(
        &world,
        &connections,
        &mut senders[1],
        "/a confidential",
        &admin,
    );
    assert!(inboxes[1].try_recv().is_ok());
    assert!(inboxes[3].try_recv().is_err());
    // A cached admin flag must not protect a demoted target. Conversely a
    // newly granted target is protected before the next entity update.
    assert!(admin.add_admin(&senders[2].uuid));
    admin.set_votekick_enabled(true);
    handle_client_command(
        &world,
        &connections,
        &mut senders[3],
        "/votekick #403 griefing",
        &admin,
    );
    assert!(admin.vote_status().is_none());
    handle_client_command(
        &world,
        &connections,
        &mut senders[2],
        "/votekick #404 griefing",
        &admin,
    );
    assert_eq!(admin.vote_status(), Some((senders[3].name.clone(), 1)));
    if let Some(path) = std::env::var_os("OXIDE_CHAT_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("chat.bin"), data).unwrap();
    }
}

#[test]
fn chat_limits_separate_transport_commands_and_shared_text_history() {
    use crate::network::codec::read_tcp_packet;
    use std::time::Duration;
    let (world, connections, _, _) = legacy_weapons_test_world();
    let mut counts = [0usize; 6];
    let mut data = Vec::new();
    let mut run = |settings: [u8; 5], early: usize, messages: Vec<String>| {
        let [role, enabled, limit, seconds, strikes] = settings;
        let admin = test_admin();
        admin.set_limit("antiSpam", &enabled.to_string()).unwrap();
        admin
            .set_limit("chatSpamLimit", &limit.to_string())
            .unwrap();
        admin
            .set_limit("messageRateLimit", &seconds.to_string())
            .unwrap();
        admin
            .set_limit("messageSpamKick", &strikes.to_string())
            .unwrap();
        let mut p = player();
        p.id = 777;
        p.color = 0x55cc88ff;
        p.admin = role != 0;
        p.uuid = format!("chat-{}", counts[0]);
        p.name = "Tester".into();
        if p.admin {
            admin.add_admin(&p.uuid);
        }
        world.player_sessions.insert(p.unit_id, p.clone());
        world.players.insert(p.unit_id, profile(&p, 1));
        let _login = admin
            .begin_login(p.id, &p.uuid, ClientKey::new(&p.uuid))
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        connections.insert(
            connection_for_player(p.id),
            handshake_pending("10.0.0.1", tx, tokio::sync::mpsc::unbounded_channel().0),
        );
        data.extend(settings);
        data.push(early as u8);
        data.push(messages.len() as u8);
        counts[0] += 1;
        let last = messages.len() - 1;
        for (i, message) in messages.into_iter().enumerate() {
            put(&mut data, message.as_bytes());
            let payload = encode_typeio_string(&message).unwrap();
            let age = Duration::from_millis(if i < early { 499 } else { 500 });
            let result = receive_chat(&world, &connections, &mut p, &payload, &admin, age).unwrap();
            let mut frame = rx.try_recv().ok();
            let mut outcome = String::new();
            counts[1] += 1;
            if i < early {
                assert!(frame.is_none());
            }
            match result {
                ChatAction::Handled => {}
                ChatAction::Refresh => panic!("unexpected world sync"),
                ChatAction::Disconnect {
                    reason,
                    duration,
                    blacklist,
                    warning,
                } => {
                    assert_eq!(i, last);
                    assert!(frame.is_none());
                    frame = warning;
                    match reason {
                        KickReason::Kick => {
                            assert!(blacklist);
                            counts[4] += 1;
                            outcome = format!("kick {} true", duration.as_millis());
                        }
                        KickReason::Custom(reason) => {
                            assert!(!blacklist);
                            counts[5] += 1;
                            outcome = format!("{reason} {} false", duration.as_millis());
                        }
                        _ => panic!("wrong kick reason"),
                    }
                }
            }
            let packet = frame
                .map(|bytes| read_tcp_packet(bytes.as_slice()).unwrap())
                .unwrap_or_default();
            if !packet.is_empty() {
                assert_eq!(packet[0], SEND_MESSAGE_2_PACKET_ID);
                let mut input = &packet[1..];
                input.read_typeio_string().unwrap().unwrap();
                if input.read_typeio_string().unwrap().is_some() {
                    counts[2] += 1;
                } else {
                    counts[3] += 1;
                }
            }
            assert!(rx.try_recv().is_err());
            put(&mut data, &packet);
            put(&mut data, outcome.as_bytes());
        }
        let _ = std::fs::remove_file(admin.file_path());
    };
    let list = |text: &[&str]| text.iter().map(|s| s.to_string()).collect();
    run(
        [0, 1, 20, 0, 3],
        2,
        (0..23).map(|i| format!("message {i}")).collect(),
    );
    run(
        [0, 1, 20, 0, 3],
        0,
        list(&[
            "hello",
            "/t hello",
            "hello",
            "/t again",
            "again",
            "new\nline",
            "newline",
            "/help",
        ]),
    );
    run(
        [0, 1, 20, 5, 3],
        0,
        list(&["one", "/t two", "/help", "three", "four"]),
    );
    run(
        [0, 1, 20, 5, 0],
        0,
        list(&["one", "two", "/t three", "four", "/vote n", "five"]),
    );
    run(
        [0, 0, 20, 5, 1],
        0,
        list(&["one", "one", "/t one", "two", "three", "/help"]),
    );
    run(
        [1, 1, 20, 5, 1],
        0,
        list(&["one", "one", "/a one", "/t one", "three", "/help"]),
    );
    run(
        [1, 1, 2, 5, 1],
        0,
        list(&["/help", "/a permitted", "/a cap"]),
    );
    run([0, 0, 2, 0, 0], 0, list(&["/vote y", "/t test", "/help"]));
    run([0, 1, 0, 0, 3], 0, list(&["/help"]));
    run(
        [0, 1, 20, 0, 3],
        0,
        vec![
            "a".repeat(150),
            "b".repeat(151),
            "🌊".repeat(75),
            "🌊".repeat(76),
            "a\nb\nc".into(),
            "/t  one\n two".into(),
            "/he\nlp".into(),
        ],
    );
    assert_eq!(counts, [10, 68, 41, 19, 4, 1]);
    if let Some(path) = std::env::var_os("OXIDE_LIMIT_FIXTURES") {
        let mut bytes = vec![counts[0] as u8];
        bytes.extend(data);
        std::fs::write(std::path::Path::new(&path).join("chat-limits.bin"), bytes).unwrap();
    }
}
