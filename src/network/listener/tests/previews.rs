//! Compare the assembled groups and every destination on the server clock.
use super::{legacy_weapons_test_world, player};
use crate::compat_target::SimulationVersion;
use crate::network::{
    codec::{read_tcp_packet, Writes},
    outbound::FrameEmit,
    protocol::{
        connection_for_player, packet_unreliable, player_id_for_connection,
        CLIENT_PLAN_SNAPSHOT_RECEIVED_PACKET_ID,
    },
    simulation::teams::assignment,
    units::respawn::fresh_profile,
    wire::previews::{self, Clock},
    world::DynamicWorld,
};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

const ACTOR: i32 = 11;
const CONNECTIONS: [i32; 4] = [ACTOR, 17, i32::MAX, i32::MIN];

#[derive(Default)]
struct Sink(RefCell<Vec<(i32, Vec<u8>)>>);

impl FrameEmit for Sink {
    fn broadcast(&self, _: Vec<u8>) {
        panic!("private preview sent globally")
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {
        unreachable!()
    }
    fn enqueue_to(&self, target: i32, frame: Vec<u8>, critical: bool) -> bool {
        assert!(!critical);
        let packet = read_tcp_packet(frame.as_slice()).unwrap();
        assert_eq!(packet[0], CLIENT_PLAN_SNAPSHOT_RECEIVED_PACKET_ID);
        assert!(packet_unreliable(packet[0]));
        let sender = i32::from_be_bytes(packet[1..5].try_into().unwrap());
        assert_ne!(connection_for_player(sender), target);
        self.0.borrow_mut().push((target, packet));
        true
    }
}

struct Trace {
    world: DynamicWorld,
    timer: Clock,
    start: Instant,
    data: Vec<u8>,
    serial: i32,
    group: i32,
    frames: usize,
}

fn blob(data: &mut Vec<u8>, bytes: &[u8]) {
    data.write_s(bytes.len() as i16).unwrap();
    data.extend_from_slice(bytes);
}

impl Trace {
    fn send_preview_fragment(&mut self, ms: u64, group: i32, amount: i16) {
        let mut data = Vec::new();
        data.write_i(group).unwrap();
        data.write_s(amount).unwrap();
        for _ in 0..amount {
            self.serial += 1;
            let n = self.serial;
            data.write_s(n as i16).unwrap();
            data.write_s(!n as i16).unwrap();
            if n % 2 == 0 {
                data.write_s(257).unwrap();
                data.write_b(n as u8).unwrap();
            } else {
                data.write_s(266).unwrap();
            }
            match n % 7 {
                0 => data.write_b(0).unwrap(),
                1 => {
                    data.write_b(1).unwrap();
                    data.write_i(-n).unwrap();
                }
                2 => {
                    data.write_b(2).unwrap();
                    data.write_l(i64::from(n) << 39).unwrap();
                }
                3 => {
                    data.write_b(3).unwrap();
                    data.write_f(n as f32 * 0.25).unwrap();
                }
                4 => data.extend_from_slice(&[5, 0, 0, (n % 22) as u8]),
                5 => data.extend_from_slice(&[10, n as u8]),
                _ => {
                    data.write_b(11).unwrap();
                    data.write_d(-f64::from(n) * 3.25).unwrap();
                }
            }
        }
        self.data.write_b(1).unwrap();
        blob(&mut self.data, &data);
        previews::receive(
            &self.world,
            player_id_for_connection(ACTOR),
            &data,
            self.start + Duration::from_millis(ms),
        )
        .unwrap();
    }

    fn check_preview_poll(&mut self, ms: u64, commit: bool, expected: Option<usize>) {
        let sink = Sink::default();
        self.timer
            .poll(&self.world, &sink, self.start + Duration::from_millis(ms))
            .unwrap();
        let sent = sink.0.into_inner();
        self.data.write_b(2).unwrap();
        self.data.write_bool(expected.is_some()).unwrap();
        self.data.write_bool(commit).unwrap();
        self.data.write_s(sent.len() as i16).unwrap();
        self.frames += sent.len();
        if let Some(count) = expected {
            let mut delivered = 0;
            for (target, packet) in sent {
                self.data.write_i(target).unwrap();
                blob(&mut self.data, &packet);
                let from =
                    connection_for_player(i32::from_be_bytes(packet[1..5].try_into().unwrap()));
                assert_eq!(
                    i32::from_be_bytes(packet[5..9].try_into().unwrap()),
                    self.group
                );
                let n = u16::from_be_bytes(packet[9..11].try_into().unwrap()) as usize;
                assert!(n <= 75);
                if from == ACTOR && matches!(target, 17 | i32::MAX) {
                    delivered += n;
                } else if from != ACTOR {
                    assert_eq!(n, 0);
                }
            }
            assert_eq!(delivered, count, "ms={ms}");
            self.group += 1;
        } else {
            assert!(sent.is_empty());
        }
    }
}

fn preview_trace(profile: SimulationVersion) -> Vec<u8> {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    world.game_state.simulation_version = profile;
    for (connection, team) in CONNECTIONS.into_iter().zip([1, 1, 5, 1]) {
        let mut p = player();
        p.id = player_id_for_connection(connection);
        p.unit_id = connection;
        let body = fresh_profile(&world, team, p.id, p.unit_id, connection.to_string());
        world.players.insert(p.unit_id, body);
        assignment::confirmed(&world, p.id);
        world.player_sessions.insert(p.unit_id, p);
    }
    let mut t = Trace {
        world,
        timer: Clock::default(),
        start: Instant::now(),
        data: Vec::new(),
        serial: 0,
        group: 0,
        frames: 0,
    };
    t.send_preview_fragment(0, -1, 4);
    t.send_preview_fragment(0, 0, 70);
    t.send_preview_fragment(44, 0, 8);
    t.check_preview_poll(99, false, Some(0));
    t.send_preview_fragment(123, 0, 5);
    t.check_preview_poll(599, true, None);
    t.check_preview_poll(600, true, Some(83));
    t.send_preview_fragment(620, 0, 11);
    t.send_preview_fragment(800, -1, 13);
    t.check_preview_poll(1101, true, Some(83));
    t.send_preview_fragment(1200, 2, 1000);
    t.send_preview_fragment(1260, 1, 4);
    t.send_preview_fragment(1503, 3, 74);
    t.check_preview_poll(1602, false, Some(83));
    t.send_preview_fragment(1603, 3, 1);
    t.check_preview_poll(2103, true, Some(75));
    t.send_preview_fragment(2504, 4, 999);
    t.send_preview_fragment(2510, 4, 30);
    t.check_preview_poll(2604, true, Some(1000));
    t.check_preview_poll(3105, true, Some(1000));
    t.send_preview_fragment(3550, 5, 0);
    t.check_preview_poll(3606, false, Some(1000));
    t.check_preview_poll(4107, true, Some(0));
    t.send_preview_fragment(4508, 6, 150);
    t.send_preview_fragment(4509, 6, 1);
    t.check_preview_poll(4608, true, Some(151));
    t.world.players.get_mut(&ACTOR).unwrap().team = 5;
    t.data.write_b(3).unwrap();
    t.check_preview_poll(5109, true, Some(151));
    t.send_preview_fragment(5510, 7, 1);
    t.check_preview_poll(5610, true, Some(1));
    t.send_preview_fragment(6000, 8, 0);
    t.check_preview_poll(6111, true, Some(0));
    let actor = player_id_for_connection(ACTOR);
    assignment::disconnected(&t.world, actor);
    assert!(!t.world.strategy.previews.contains_key(&actor));
    assert_eq!((t.serial, t.group, t.frames), (2371, 13, 162));
    t.data
}

#[test]
fn preview_batches_commit_once_on_the_server_clock_and_follow_team_changes() {
    let current = preview_trace(SimulationVersion::Current);
    let previous = preview_trace(SimulationVersion::Previous);
    assert_ne!(current, previous);
    if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
        for (v, data) in [
            (SimulationVersion::Current, current),
            (SimulationVersion::Previous, previous),
        ] {
            let name = format!("preview-{}.bin", v.name());
            std::fs::write(std::path::PathBuf::from(&dir).join(name), data).unwrap();
        }
    }
}

#[test]
fn shared_preview_reaches_only_the_registered_team_over_udp_or_tcp_fallback() {
    use crate::network::decoders::encode_client_plan_snapshot_received;
    use std::{
        net::UdpSocket,
        sync::{atomic::Ordering, Arc},
    };
    use tokio::sync::mpsc;
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let registry = Arc::new(dashmap::DashMap::new());
    let mut queues = Vec::new();
    for id in 0..5 {
        let (tx, rx) = mpsc::channel(1);
        let mut conn = super::handshake_pending("127.0.0.1", tx, mpsc::unbounded_channel().0);
        if id < 3 {
            conn.udp_socket = Some(socket.clone());
            *conn.udp_endpoint.write() = match id {
                0 => Some(peer.local_addr().unwrap()),
                1 => None,                             // awaiting RegisterUDP
                _ => Some("[::1]:9".parse().unwrap()), // cannot send IPv6 on this v4 socket
            };
        }
        registry.insert(id, conn);
        queues.push(rx);
    }
    let frame = encode_client_plan_snapshot_received(17, 4, &[0, 0]).unwrap();
    let sink: &dyn FrameEmit = &registry;
    sink.send_to_group(&[0, 1, 2, 3, 500], &frame);
    let mut received = [0u8; 64];
    let len = peer.recv(&mut received).unwrap();
    assert_eq!(&received[..len], &frame[2..]);
    // Both queue recipients are full for the next call. Preserve their
    // first frame and count drops independently. Connection 4 is on
    // another team. It must never receive either frame.
    sink.send_to_group(
        &[1, 2, 3],
        &encode_client_plan_snapshot_received(17, 5, &[0, 0]).unwrap(),
    );
    for (id, queue) in queues.iter_mut().enumerate() {
        let via_tcp = matches!(id, 2 | 3);
        let conn = registry.get(&(id as i32)).unwrap();
        assert_eq!(
            conn.outbound_queued.load(Ordering::Relaxed),
            u64::from(via_tcp)
        );
        assert_eq!(
            conn.outbound_drops.load(Ordering::Relaxed),
            u64::from(via_tcp)
        );
        assert_eq!(conn.critical_drops.load(Ordering::Relaxed), 0);
        drop(conn);
        if via_tcp {
            assert_eq!(queue.try_recv().unwrap(), frame);
        }
        assert!(queue.try_recv().is_err());
    }
}
