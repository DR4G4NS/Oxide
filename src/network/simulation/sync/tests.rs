use super::*;
use crate::network::{
    codec::{read_tcp_packet, Writes},
    protocol::BUILD_HEALTH_UPDATE_PACKET_ID,
    wire::bootstrap::prepare_round,
};
use std::cell::RefCell;

fn room() -> Arc<DynamicWorld> {
    let state = crate::state::game_state::GameState::new();
    let w = prepare_round(
        &state,
        crate::engine::world_stream::embedded_map_template().unwrap(),
        "sync".to_owned(),
        std::env::temp_dir().join("oxide-sync-test.json"),
        None,
    )
    .unwrap();
    w.base_buildings.clear();
    w.team_core_lists.clear();
    w.cores.clear();
    w.tiles.clear();
    Arc::new(w)
}

#[test]
fn deadlines_ignore_game_pause_keep_millisecond_boundaries_and_forget_retired_damage() {
    let mut clock = Times::default();
    let poll = |s: &mut Times, now, interval, n, dirty| {
        let d = s.poll(now, interval, n, dirty);
        (d.states, d.blocks, d.damage)
    };
    assert_eq!(poll(&mut clock, 0, 50, false, true), (false, false, false));
    assert_eq!(poll(&mut clock, 4, 50, true, true), (false, true, true));
    assert_eq!(poll(&mut clock, 50, 50, true, true), (true, false, false));
    assert_eq!(poll(&mut clock, 101, 50, true, true), (true, false, false));
    assert_eq!(poll(&mut clock, 150, 50, true, true), (false, false, false));
    assert_eq!(poll(&mut clock, 504, 200, true, true), (true, false, false));
    assert_eq!(
        poll(&mut clock, 505, 200, true, false),
        (false, false, false)
    );
    assert_eq!(poll(&mut clock, 506, 200, true, true), (false, false, true));
    assert_eq!(
        poll(&mut clock, 6004, 200, true, false),
        (true, false, false)
    );
    assert_eq!(
        poll(&mut clock, 6005, 200, true, false),
        (false, true, false)
    );
    assert_eq!(poll(&mut clock, 6006, 0, true, false), (true, false, false));
    assert_eq!(
        poll(&mut clock, 6006, -1, true, false),
        (true, false, false)
    );
    let mut sync = Sync::new();
    let w = room();
    sync.select(&w);
    sync.damage.insert(123, 40.);
    sync.select(&w);
    assert_eq!(sync.damage.get(&123), Some(&40.));
    sync.select(&room());
    assert!(sync.damage.is_empty());
}

#[derive(Default)]
struct Sink(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Sink {
    fn broadcast(&self, frame: Vec<u8>) {
        assert_eq!(
            read_tcp_packet(frame.as_slice()).unwrap()[0],
            BUILD_HEALTH_UPDATE_PACKET_ID
        );
        self.0.borrow_mut().push(frame);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        unreachable!()
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {
        unreachable!()
    }
}

#[test]
fn paused_server_sends_current_health_in_chunks_and_observes_the_runtime_interval() {
    let w = room();
    w.game_state.is_paused.store(true, Ordering::Relaxed);
    let mut data = Vec::new();
    let mut pending = HashMap::new();
    let mut kept = 0;
    let count = 264;
    data.write_i(count).unwrap();
    for i in 0..count {
        let pos = ((3 + i % 22) << 16) | (3 + i / 22);
        let health = 25.5 + (i % 171) as f32;
        let change = i % 12;
        data.write_i(pos).unwrap();
        data.write_f(health).unwrap();
        data.write_b(change as u8).unwrap();
        coalesce_build_health(&mut pending, pos, 1.);
        coalesce_build_health(&mut pending, pos, 2.);
        if change == 0 {
            continue;
        }
        let block = match change {
            1 => 0,
            2 => 218,
            _ => 216,
        };
        if block != 0 {
            kept += 1;
        }
        w.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                block,
                team: 1,
                health,
                occupied: vec![pos],
                ..Default::default()
            },
        );
    }
    let sink = Sink::default();
    send_health(&w, &sink, &mut pending);
    assert!(pending.is_empty());
    let frames = sink.0.into_inner();
    assert_eq!(frames.len(), 3);
    data.write_b(frames.len() as u8).unwrap();
    let mut total = 0;
    for frame in frames {
        let bytes = read_tcp_packet(frame.as_slice()).unwrap();
        assert!(bytes.len() <= 5 + MAX_SNAPSHOT_SIZE);
        total += (bytes.len() - 5) / 8;
        data.extend(frame);
    }
    assert_eq!(total, kept);
    let mut clock = Times::default();
    let mut time = 0;
    let mut states = 0;
    for i in 0..192 {
        let interval = [0, 50, 200, 500, 1000, -1][i / 32];
        let elapsed = [0, 0, 1, 4, 7, 700, 17, 2000][i % 8];
        time += elapsed;
        let due = clock.poll(time, interval, true, false);
        states += i32::from(due.states);
        data.write_i(interval).unwrap();
        data.write_i(time as i32).unwrap();
        data.write_bool(due.states).unwrap();
        data.write_bool(due.blocks).unwrap();
    }
    assert!(states > 64);
    if let Some(path) = std::env::var_os("OXIDE_SYNC_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("cadence.bin"), data).unwrap();
    }
}
