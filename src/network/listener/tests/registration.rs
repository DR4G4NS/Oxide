use super::*;
use crate::network::wire::registration::Registrations;

async fn send_registration_and_query(client: &UdpSocket, id: i32) {
    let frame = framework_registration(REGISTER_UDP, id);
    client.send(&frame[2..]).await.unwrap();
    // A discovery reply shows the loop has processed the registration.
    client
        .send(&[FRAMEWORK_MESSAGE_ID as u8, DISCOVER_HOST])
        .await
        .unwrap();
    let mut reply = [0; 512];
    let len = tokio::time::timeout(std::time::Duration::from_secs(2), client.recv(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert!(len > FRAMEWORK_PACKET_LEN);
}

#[tokio::test]
async fn registration_uses_the_arcnet_id_only_while_the_tcp_lease_is_alive() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let registry = Registrations::default();
    let lease = registry.reserve(&world).unwrap();
    let wire = lease.wire;
    let game = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let address = game.local_addr().unwrap();
    let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    client.connect(address).await.unwrap();

    let connections = Arc::new(DashMap::new());
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let (inbound, _) = tokio::sync::mpsc::unbounded_channel();
    let pending = handshake_pending("192.0.2.12", tx, inbound);
    let endpoint = pending.udp_endpoint.clone();
    connections.insert(lease.slot, pending);
    let admin = Administration::with_file(
        Path::new("target").join(format!("registration-{}.json", rand::random::<u64>())),
    );
    let state = GameState::new();
    state.start_hosting("maze".into(), GameMode::Survival);
    let listener = NetworkListener::new(address.port(), state, admin);
    let _task = NetworkListener::spawn_udp(
        listener.state.clone(),
        listener.admin.clone(),
        game,
        connections,
        Arc::new(parking_lot::Mutex::new(DiscoveryWindow::new())),
        registry,
    );

    send_registration_and_query(&client, lease.slot).await;
    assert_eq!(*endpoint.read(), None);
    assert!(rx.try_recv().is_err());
    send_registration_and_query(&client, wire).await;
    assert_eq!(*endpoint.read(), Some(client.local_addr().unwrap()));
    assert_eq!(
        rx.try_recv().unwrap(),
        framework_registration(REGISTER_UDP, 0)
    );
    send_registration_and_query(&client, wire).await;
    assert!(rx.try_recv().is_err());

    // Simulate an unbound connection occupying this slot after teardown.
    drop(lease);
    *endpoint.write() = None;
    send_registration_and_query(&client, wire).await;
    assert_eq!(*endpoint.read(), None);
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn stop_closes_named_players_a_pending_stream_and_a_bare_tcp_slot() {
    use crate::{
        network::{
            protocol::initial_unit_for_connection,
            runtime::spawn_runtime_commands,
            units::respawn::joining,
            world::{RuntimeCommand, WorldStore},
        },
        state::administration::ConnectedPlayer,
    };
    let (world, connections, _, _) = legacy_weapons_test_world();
    let admin = Administration::with_file(
        Path::new("target").join(format!("stop-{}.json", rand::random::<u64>())),
    );
    let mut kicks = Vec::new();
    for (index, name) in ["Alpha", "Beta", "streaming", ""].into_iter().enumerate() {
        let slot = index as i32 + 1;
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (incoming, _) = tokio::sync::mpsc::unbounded_channel();
        let pending = handshake_pending("192.0.2.11", tx, incoming);
        if !name.is_empty() {
            *pending.player_name.write() = Some(name.into());
        }
        kicks.push((pending.disconnect.subscribe(), rx));
        connections.insert(slot, pending);
        let mut user = player();
        user.id = player_id_for_connection(slot);
        user.unit_id = initial_unit_for_connection(slot);
        user.name = name.into();
        user.uuid = format!("user-{slot}");
        if slot <= 2 {
            admin.register_connection(ConnectedPlayer {
                uuid: user.uuid.clone(),
                name: user.name.clone(),
                ip: "192.0.2.11".into(),
                player_id: user.id,
                unit_id: user.unit_id,
            });
            world.player_sessions.insert(user.unit_id, user);
        } else if slot == 3 {
            joining::reserve_stream(&world, &user, 1);
        }
    }
    let store = WorldStore::new(world);
    let active = store.load();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    spawn_runtime_commands(store, Arc::new(connections), rx, admin.clone());
    let (reply, result) = tokio::sync::oneshot::channel();
    tx.send(RuntimeCommand::Stop(reply)).unwrap();
    assert_eq!(result.await.unwrap(), 2);
    assert!(!active.game_state.is_hosting.load(Ordering::Acquire));
    assert!(active.player_sessions.is_empty());
    assert!(active.strategy.joining.lock().is_empty());
    assert!(admin.connected_players_list().is_empty());
    for (kick, mut frames) in kicks {
        assert_eq!(*kick.borrow(), Some(KickReason::ServerClose));
        assert!(
            frames.try_recv().is_err(),
            "no presence broadcast during whole-server shutdown"
        );
    }
}

#[tokio::test]
async fn hosting_releases_tcp_and_udp_before_reusing_the_selected_port() {
    use super::super::hosting::{Bound, Service};
    use crate::network::world::RuntimeCommand;
    use tokio::{
        io::AsyncReadExt,
        net::TcpStream,
        time::{timeout, Duration},
    };

    for bind in ["127.0.0.1:0", "[::1]:0"] {
        let (world, connections, _, _) = legacy_weapons_test_world();
        let admin = Administration::with_file(
            Path::new("target").join(format!("port-reuse-{}.json", rand::random::<u64>())),
        );
        let store = WorldStore::new(world);
        let connections = Arc::new(connections);
        let bound = Bound::bind_game_port(bind.parse().unwrap()).await.unwrap();
        let address = bound.address;
        let mut host = Service::new(bound, &store, &connections, &admin, false);
        let window = host.discovery.clone();
        for visit in 1..=3 {
            assert!(host
                .reserve_game_port(&RuntimeCommand::NextMap)
                .await
                .unwrap()
                .is_none());
            let mut pending = TcpStream::connect(address).await.unwrap();
            let mut greeting = [0u8; 8];
            timeout(Duration::from_secs(2), pending.read_exact(&mut greeting))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&greeting[..4], &[0, 6, 254, 4]);
            let id = i32::from_be_bytes(greeting[4..].try_into().unwrap());
            let client = UdpSocket::bind(bind).await.unwrap();
            client.connect(address).await.unwrap();
            // Keep this check independent of scheduling across three binds.
            window.lock().started = std::time::Instant::now();
            send_registration_and_query(&client, id).await;
            assert_eq!(window.lock().replies.get(&address.ip()), Some(&visit));
            timeout(Duration::from_secs(2), pending.read_exact(&mut greeting))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(greeting, framework_registration(REGISTER_UDP, 0));
            crate::network::session::stop_hosting(&store.load(), &connections, &admin);
            host.stop().await;
            host.stop().await;
            assert!(connections.is_empty());
            let mut end = Vec::new();
            timeout(Duration::from_secs(2), pending.read_to_end(&mut end))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(end, [0, 5, 66, 0, 1, 0, 10]);

            let in_use = UdpSocket::bind(address).await.unwrap();
            let conflict = host.reserve_game_port(&RuntimeCommand::LoadAutosave).await;
            assert_eq!(
                conflict.err().unwrap().kind(),
                std::io::ErrorKind::AddrInUse
            );
            // No TCP listener should have survived the failed UDP bind.
            drop(TcpListener::bind(address).await.unwrap());
            drop(in_use);
            let rebound = host
                .reserve_game_port(&RuntimeCommand::NextMap)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(rebound.address, address);
            store
                .load()
                .game_state
                .start_hosting("same-map".into(), GameMode::Survival);
            host.listen(rebound, &store, &connections, &admin);
        }
        host.stop().await;
    }
}

#[tokio::test]
async fn configured_game_port_changes_only_when_reopening_without_an_override() {
    use super::super::hosting::{Bound, Service};
    use crate::network::world::RuntimeCommand;
    for follow in [false, true] {
        let save = Path::new("target").join(format!("port-setting-{}.json", rand::random::<u64>()));
        let admin = Administration::with_file(save.clone());
        let (world, connections, _, _) = legacy_weapons_test_world();
        let store = WorldStore::new(world);
        let connections = Arc::new(connections);
        let ephemeral = "127.0.0.1:0".parse().unwrap();
        let first = Bound::bind_game_port(ephemeral).await.unwrap();
        let explicit = first.address;
        let mut host = Service::new(first, &store, &connections, &admin, follow);
        let alternate = Bound::bind_game_port(ephemeral).await.unwrap();
        let configured = alternate.address;
        admin
            .set_hosting("port", &configured.port().to_string())
            .unwrap();
        let command = RuntimeCommand::HostMap {
            map: "maze".into(),
            mode: "survival".into(),
        };
        assert!(host.reserve_game_port(&command).await.unwrap().is_none());
        assert!(Bound::bind_game_port(explicit).await.is_err());
        host.stop().await;
        drop(alternate);
        let next = host.reserve_game_port(&command).await.unwrap().unwrap();
        assert_eq!(next.address, if follow { configured } else { explicit });
        std::fs::remove_file(save).unwrap();
    }
}

#[tokio::test]
async fn a_natural_loss_announces_a_single_override_and_a_second_end_closes_without_a_winner_call()
{
    use crate::network::{
        codec::read_tcp_packet,
        runtime::spawn_runtime_commands,
        simulation::outcome,
        wire::encode::INFO_MESSAGE_PACKET_ID,
        world::{RuntimeCommand, WorldStore},
    };
    let (mut world, connections, _, _) = legacy_weapons_test_world();
    let path = Path::new("target").join(format!("round-{}.json", rand::random::<u64>()));
    let admin = Administration::with_file(path.clone());
    admin.set_map_list(vec!["frontier".into()]);
    admin.set_shuffle_mode("none");
    admin.queue_map("maze".into());
    world.game_state.round_finished = Some(Arc::default());
    *world.game_state.core_health.write() = 0.;
    world.wave_rules.write().can_game_over = true;
    let (outgoing, mut frames) = tokio::sync::mpsc::channel(8);
    let (incoming, _) = tokio::sync::mpsc::unbounded_channel();
    let socket = handshake_pending("192.0.2.15", outgoing, incoming);
    let mut kick = socket.disconnect.subscribe();
    connections.insert(1, socket);
    // The deferred event is consumable even if the runtime has not
    // yet polled its first notification.
    outcome::check(&world, &connections, None);
    assert!(world.game_state.game_over.load(Ordering::Acquire));
    assert!(frames.try_recv().is_err());
    let peer = player();
    world.player_sessions.insert(peer.unit_id, peer);
    let store = WorldStore::new(world);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    spawn_runtime_commands(store.clone(), Arc::new(connections), rx, admin);
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        let notice = frames.recv().await.unwrap();
        let notice = read_tcp_packet(notice.as_slice()).unwrap();
        assert_eq!(notice[0], INFO_MESSAGE_PACKET_ID);
        assert!(String::from_utf8_lossy(&notice[1..]).contains("12 seconds"));
        let result = frames.recv().await.unwrap();
        assert_eq!(read_tcp_packet(result.as_slice()).unwrap(), [167, 2]);
        assert!(store.load().game_state.is_hosting.load(Ordering::Acquire));
        tx.send(RuntimeCommand::GameOver).unwrap();
        kick.changed().await.unwrap();
        assert_eq!(*kick.borrow(), Some(KickReason::Gameover));
        assert!(frames.try_recv().is_err());
        assert!(!store.load().game_state.is_hosting.load(Ordering::Acquire));
    })
    .await
    .unwrap();
    std::fs::remove_file(path).unwrap();
}
