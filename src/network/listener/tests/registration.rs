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
    let listener = NetworkListener::new(address.port(), GameState::new(), admin);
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
