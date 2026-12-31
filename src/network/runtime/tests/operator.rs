use super::{super::moderation::kick_sessions, test_world};
use crate::{
    network::{
        listener::kick_reason_frame,
        packets::KickReason,
        protocol::{player_id_for_connection, SEND_MESSAGE_PACKET_ID},
        simulation::teams::assignment::confirmed,
        units::test_session,
        wire::{encode::frame_generated_packet, persistence::encode_typeio_string},
        world::{PendingConnection, WorldStore},
    },
    state::administration::Administration,
};
use dashmap::DashMap;
use tokio::sync::{mpsc, watch};

fn socket(index: u8) -> (PendingConnection, mpsc::Receiver<Vec<u8>>) {
    let (outbound, rx) = mpsc::channel(1);
    let peer = PendingConnection {
        disconnect: watch::Sender::new(None),
        ip: [127, 0, 0, index].into(),
        outbound,
        udp_inbound: mpsc::unbounded_channel().0,
        udp_endpoint: Default::default(),
        udp_socket: None,
        player_name: Default::default(),
        outbound_drops: Default::default(),
        critical_drops: Default::default(),
        last_keepalive_rtt_ms: Default::default(),
        last_packet_epoch_ms: Default::default(),
        outbound_queued: Default::default(),
    };
    (peer, rx)
}

#[test]
fn console_kick_prefers_group_order_and_cannot_lose_its_notice_to_a_full_queue() {
    let store = WorldStore::new(test_world());
    let w = store.load();
    let connections = DashMap::new();
    let path =
        std::env::temp_dir().join(format!("oxide-kicks-{:016x}.json", rand::random::<u64>()));
    let admin = Administration::with_file(path.clone());
    admin.set_strict_connections(false);
    let mut leases = Vec::new();
    let mut readers = Vec::new();
    for (index, name) in ["iris", "Iris", "Iris"].into_iter().enumerate() {
        let lease = store.registrations.reserve(&w).unwrap();
        let mut actor = test_session(player_id_for_connection(lease.slot));
        actor.name = name.into();
        w.player_sessions.insert(actor.unit_id, actor);
        let (socket, rx) = socket(index as u8 + 1);
        connections.insert(lease.slot, socket);
        leases.push(lease);
        readers.push(rx);
    }
    for index in [0, 2, 1] {
        confirmed(&w, player_id_for_connection(leases[index].slot));
    }
    let slot = leases[2].slot;
    let target = connections.get(&slot).unwrap().clone();
    target.outbound.try_send(vec![123]).unwrap();
    assert_eq!(
        kick_sessions(&store, &connections, &admin, "Iris", KickReason::Kick),
        1
    );
    assert_eq!(target.disconnect.borrow().as_ref(), Some(&KickReason::Kick));
    assert_eq!(readers[2].try_recv().unwrap(), vec![123]);
    let notice = frame_generated_packet(
        SEND_MESSAGE_PACKET_ID,
        &encode_typeio_string("[scarlet]Iris[scarlet] has been kicked by the server.").unwrap(),
        false,
    )
    .unwrap();
    for i in 0..2 {
        assert_eq!(readers[i].try_recv().unwrap(), notice);
        assert!(connections
            .get(&leases[i].slot)
            .unwrap()
            .disconnect
            .borrow()
            .is_none());
    }
    // A second request cannot replace the first writer or repeat its notice.
    assert_eq!(
        kick_sessions(&store, &connections, &admin, "Iris", KickReason::Kick),
        0
    );
    assert!(readers.iter_mut().all(|rx| rx.try_recv().is_err()));
    let kick = kick_reason_frame(&KickReason::Kick).unwrap();
    assert_eq!(
        store.registrations.close_frames(slot, kick.clone()),
        [notice, kick.clone()].concat()
    );
    assert_eq!(store.registrations.close_frames(slot, kick.clone()), kick);
    assert!(store.registrations.stage_notice(slot, &[1, 2, 3]));
    drop(leases);
    assert_eq!(store.registrations.close_frames(slot, kick.clone()), kick);
    std::fs::remove_file(path).unwrap();
}
