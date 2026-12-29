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
