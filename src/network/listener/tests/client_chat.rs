use super::*;

fn put(data: &mut Vec<u8>, bytes: &[u8]) {
    data.extend((bytes.len() as i32).to_be_bytes());
    data.extend(bytes);
}

fn profile(p: &SessionPlayer, team: u8) -> PlayerCombatState {
    PlayerCombatState {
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
fn client_commands_route_colored_chat_and_private_usage_to_confirmed_recipients() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    let admin = test_admin();
    let mut senders = vec![];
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
    assert_eq!(counts, [1024, 32, 40]);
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
    if let Some(path) = std::env::var_os("OXIDE_CHAT_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("chat.bin"), data).unwrap();
    }
}
