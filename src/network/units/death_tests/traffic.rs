//! A synchronized death must not rebroadcast the rest of the world.
//! Replay the last periodic state and the reliable death calls separately.
use super::*;
use crate::network::{
    codec::read_packet,
    outbound::FrameEmit,
    protocol::{ENTITY_SNAPSHOT_PACKET_ID, UNIT_DEATH_PACKET_ID},
    wire::encode::encode_enemy_entity_snapshots,
};
use std::cell::RefCell;

#[derive(Default)]
struct Traffic(RefCell<Vec<Vec<u8>>>);

impl FrameEmit for Traffic {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().push(frame);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        panic!("unexpected private death packet")
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn mass_deaths_use_the_last_periodic_stack_without_replaying_the_world() {
    let mut data = Vec::new();
    for fog in [false, true] {
        let w = authority_world();
        {
            let mut r = w.wave_rules.write();
            r.damage_explosions = false;
            r.fog = fog;
        }
        for i in 0..64 {
            let id = 3100000 + i;
            let kind = [0, 5, 6, 15, 17, 19, 23, 24][i as usize % 8];
            let mut body = unit(kind, id, 1);
            if kind >= 15 {
                body.elevation = 1.;
            }
            match i / 8 % 4 {
                0 => {}
                1 => body.set_stack(7, 0),
                2 => body.set_stack(3, 5),
                _ => body.set_stack(14, 3),
            }
            w.enemies.insert(id, body);
            w.register_unit_group(id);
        }
        let initial = encode_enemy_entity_snapshots(&w).unwrap();
        data.write_bool(fog).unwrap();
        data.write_i(initial.len() as i32).unwrap();
        for batch in initial {
            data.extend(batch);
        }

        let out = Traffic::default();
        for i in 0..64 {
            let id = 3100000 + (i * 17) % 64;
            if i % 3 == 0 {
                // A change after the last periodic snapshot.
                w.enemies.get_mut(&id).unwrap().set_stack(1, 1);
            }
            kill_enemy(&w, &out, id);
            kill_enemy(&w, &out, id);
        }
        assert!(w.enemies.is_empty());
        let frames = out.0.into_inner();
        let mut deaths = 0;
        let mut snapshots = 0;
        let mut bytes = 0;
        for frame in &frames {
            bytes += frame.len();
            match frame[2] {
                ENTITY_SNAPSHOT_PACKET_ID => snapshots += 1,
                UNIT_DEATH_PACKET_ID => {
                    let packet = read_packet(&frame[2..]).unwrap();
                    assert_eq!(packet.len(), 5);
                    data.extend(packet);
                    deaths += 1;
                }
                other => panic!("unexpected packet {other}"),
            }
        }
        assert_eq!((deaths, snapshots, bytes), (64, 0, 640), "fog={fog}");
    }
    save("death-traffic.bin", data);
}
