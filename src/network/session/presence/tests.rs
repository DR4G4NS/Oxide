use super::*;
use crate::{
    network::{
        codec::{read_tcp_packet, Writes},
        protocol::{player_id_for_connection, SEND_MESSAGE_2_PACKET_ID},
    },
    state::administration::ClientKey,
};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
};

#[derive(Default)]
struct Sink(RefCell<Vec<(bool, Vec<u8>)>>);

impl FrameEmit for Sink {
    fn broadcast(&self, frame: Vec<u8>) {
        assert_eq!(
            read_tcp_packet(frame.as_slice()).unwrap()[0],
            SEND_MESSAGE_PACKET_ID
        );
        self.0.borrow_mut().push((false, frame));
    }
    fn enqueue_to(&self, to: i32, frame: Vec<u8>, critical: bool) -> bool {
        assert_eq!(to, 42);
        assert!(!critical);
        assert_eq!(
            read_tcp_packet(frame.as_slice()).unwrap()[0],
            SEND_MESSAGE_2_PACKET_ID
        );
        self.0.borrow_mut().push((true, frame));
        true
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {
        unreachable!()
    }
}

#[test]
fn welcome_is_private_and_connection_messages_follow_first_confirm_and_final_leave() {
    let path = std::env::temp_dir().join(format!("oxide-welcome-{}.json", std::process::id()));
    let admin = Administration::with_file(path.clone());
    let count = Arc::new(AtomicU32::new(0));
    let mut data = Vec::new();
    let mut notices = [0; 2];
    let id = player_id_for_connection(42);
    let name = "[cyan]Ω Piloto 🌋";
    for bits in 0..8 {
        for raw in ["default", "Off", r"[orange]Hola\nMundo 🌋", "Listo"] {
            let confirmed = bits & 1 != 0;
            let entering = bits & 2 != 0;
            let leaving = bits & 4 != 0;
            let set = |enabled: bool| {
                admin
                    .set_hosting(
                        "showConnectMessages",
                        if enabled { "default" } else { "false" },
                    )
                    .unwrap()
            };
            set(entering);
            let text = admin.set_hosting("motd", raw).unwrap();
            let sink = Sink::default();
            data.write_bool(confirmed).unwrap();
            data.write_bool(entering).unwrap();
            data.write_bool(leaving).unwrap();
            data.write_utf(name).unwrap();
            data.write_utf(&text).unwrap();
            let mut peer = admin
                .begin_login(id, "traveller", ClientKey::new("tablet"))
                .unwrap();
            if confirmed {
                for unit in [17, 17, 34] {
                    if peer.confirm(&count, name, "127.0.0.1", unit) {
                        announce(&sink, &admin, id, name, true);
                    }
                }
            }
            set(leaving);
            if count.load(Ordering::Relaxed) > 0 {
                announce(&sink, &admin, id, name, false);
            }
            drop(peer);
            assert_eq!(count.load(Ordering::Relaxed), 0);
            let frames = sink.0.into_inner();
            data.write_b(frames.len() as u8).unwrap();
            for (private, frame) in frames {
                notices[usize::from(private)] += 1;
                data.write_bool(private).unwrap();
                data.extend(frame);
            }
        }
    }
    assert_eq!(notices, [16, 8]);
    assert_eq!(
        Administration::with_file(path.clone()).hosting().motd,
        "Listo"
    );
    std::fs::remove_file(path).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_CLIENT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("presence.bin"), data).unwrap();
    }
}
