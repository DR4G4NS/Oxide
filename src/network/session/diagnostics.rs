//! Exercise the same delivery paths used by the live connection task.
use super::*;
use crate::network::codec::Writes;
use tokio::net::TcpListener;

#[test]
fn generated_call_delivery_matches_both_registries() {
    for manifest in [
        include_str!("../../../compat/160.9/rpc.json"),
        include_str!("../../../compat/160.5/rpc.json"),
    ] {
        let data: serde_json::Value = serde_json::from_str(manifest).unwrap();
        let rpcs = data["rpc"].as_array().unwrap();
        assert_eq!(rpcs.len(), 166);
        let mut ids = HashSet::new();
        for rpc in rpcs {
            let id = u8::try_from(rpc["packet_id"].as_u64().unwrap()).unwrap();
            assert!(ids.insert(id));
            assert_eq!(
                !packet_unreliable(id),
                rpc["reliable"].as_bool().unwrap(),
                "{}",
                rpc["generated_class"],
            );
        }
        assert_eq!(
            (0..=u8::MAX).filter(|&id| packet_unreliable(id)).count(),
            51
        );
    }
}

#[test]
fn debug_status_calls_match_official_flags_and_acknowledgements() {
    let mut bytes = Vec::new();
    for bits in 0..16 {
        let value = status_flags(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        assert_eq!(bits, value);
        for last in [-1, 0, 42, i32::MAX] {
            for kind in [
                DEBUG_STATUS_CLIENT_PACKET_ID,
                DEBUG_STATUS_CLIENT_UNRELIABLE_PACKET_ID,
            ] {
                let frame = encode_debug_status_client(kind, value, last).unwrap();
                bytes.write_bool(!packet_unreliable(kind)).unwrap();
                bytes.extend_from_slice(&frame);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("diagnostics.bin"), bytes).unwrap();
    }
}

#[tokio::test]
async fn direct_replies_select_the_registered_datagram_peer_or_fall_back_to_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (_, mut writer) = listener.accept().await.unwrap().0.into_split();
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let peer = Some(receiver.local_addr().unwrap());
    let reliable = encode_debug_status_client(DEBUG_STATUS_CLIENT_PACKET_ID, 14, 32).unwrap();
    let diagnostic =
        encode_debug_status_client(DEBUG_STATUS_CLIENT_UNRELIABLE_PACKET_ID, 14, 32).unwrap();
    let snapshot = frame_generated_packet(BLOCK_SNAPSHOT_PACKET_ID, &[0; 12], false).unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let ping = frame_generated_packet(PING_RESPONSE_PACKET_ID, &[42; 8], false).unwrap();
        send_generated_packet_prefer_udp(
            &Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()),
            peer,
            &mut writer,
            PING_RESPONSE_PACKET_ID,
            &[42; 8],
            false,
        )
        .await
        .unwrap();
        send_response(&mut writer, &server, peer, &reliable)
            .await
            .unwrap();
        for packet in [&diagnostic, &snapshot] {
            send_response(&mut writer, &server, peer, packet)
                .await
                .unwrap();
            let mut bytes = [0; 64];
            let (n, source) = receiver.recv_from(&mut bytes).await.unwrap();
            assert_eq!(source, server.local_addr().unwrap());
            assert_eq!(&bytes[..n], &packet[2..]);
        }
        send_response(&mut writer, &server, None, &snapshot)
            .await
            .unwrap();
        // An IPv4 socket cannot send to an IPv6 destination.
        send_response(
            &mut writer,
            &server,
            Some("[::1]:1".parse().unwrap()),
            &diagnostic,
        )
        .await
        .unwrap();
        writer.shutdown().await.unwrap();
        let mut tcp = Vec::new();
        client.read_to_end(&mut tcp).await.unwrap();
        assert_eq!(tcp, [ping, reliable, snapshot, diagnostic].concat());
    })
    .await
    .expect("both ArcNet transports must receive replies");
}

#[tokio::test]
async fn registry_policy_is_live_and_udp_errors_leave_the_session_open() {
    let dir = std::path::PathBuf::from(format!("target/ingress-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let admin = Administration::with_file(dir.join("admin.json"));
    assert!(admin.strict_connections());
    let world = crate::network::wire::bootstrap::fresh_world_from_template(
        &crate::state::game_state::GameState::new(),
        crate::engine::world_stream::embedded_map_template().unwrap(),
        "drop".into(),
        dir.join("world.json"),
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut peer = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (socket, addr) = listener.accept().await.unwrap();
    let (_out, rx) = tokio::sync::mpsc::channel(2);
    let (udp, datagrams) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(handle_tcp(
        socket,
        addr,
        15,
        admin.clone(),
        rx,
        datagrams,
        Arc::new(DashMap::new()),
        WorldStore::new(world),
        Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()),
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut hello = [0; 8];
        peer.read_exact(&mut hello).await.unwrap();
        assert_eq!(hello, framework_registration(REGISTER_TCP, 15));
        let unknown = [0, 4, 200, 0, 0, 0];
        // The second datagram must be read after the first one. Its
        // reply goes back over TCP like Connection.notifyReceived.
        udp.send(unknown[2..].to_vec()).unwrap();
        udp.send(framework_ping(93)[2..].to_vec()).unwrap();
        let mut reply = [0; 9];
        peer.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, framework_ping_reply(93));
        admin.set_strict_connections(false);
        peer.write_all(&unknown).await.unwrap();
        peer.write_all(&framework_ping(95)).await.unwrap();
        peer.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, framework_ping_reply(95));
        admin.set_strict_connections(true);
        peer.write_all(&unknown).await.unwrap();
        assert_eq!(peer.read(&mut reply).await.unwrap(), 0);
        assert_eq!(
            server.await.unwrap().unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    })
    .await
    .expect("ArcNet session did not respond");
    std::fs::remove_dir_all(dir).unwrap();
}
