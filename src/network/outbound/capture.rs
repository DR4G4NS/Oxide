use crate::network::{codec::read_tcp_packet, outbound::FrameEmit};
use parking_lot::Mutex;

#[derive(Default)]
pub(crate) struct CapturedPackets(pub(crate) Mutex<Vec<Vec<u8>>>);
impl FrameEmit for CapturedPackets {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0
            .lock()
            .push(read_tcp_packet(frame.as_slice()).unwrap());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

impl CapturedPackets {
    /// 1 for UnitDeath followed by 2 for UnitDestroy, in send order.
    pub(crate) fn death_sequence(&self, id: i32) -> u8 {
        use crate::network::protocol::{UNIT_DEATH_PACKET_ID, UNIT_DESTROY_PACKET_ID};
        let mut sequence = 0;
        for packet in self.0.lock().iter() {
            let digit = match packet[0] {
                UNIT_DEATH_PACKET_ID => 1,
                UNIT_DESTROY_PACKET_ID => 2,
                _ => continue,
            };
            assert!(packet.ends_with(&id.to_be_bytes()));
            sequence = sequence * 10 + digit;
        }
        sequence
    }
}
