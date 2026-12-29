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
    listener.spawn_udp(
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
        let (tx, _rx) = tokio::sync::mpsc::channel(16);
        let (incoming, _) = tokio::sync::mpsc::unbounded_channel();
        let pending = handshake_pending("192.0.2.11", tx, incoming);
        if !name.is_empty() {
            *pending.player_name.write() = Some(name.into());
        }
        kicks.push(pending.disconnect.subscribe());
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
    for kick in kicks {
        assert_eq!(*kick.borrow(), Some(KickReason::ServerClose));
    }
}
