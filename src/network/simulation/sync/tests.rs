mod batches;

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
    let w = room();
    w.strategy.health.mark_building(123);
    assert!(!room().strategy.health.has_changes());
    assert_eq!(w.strategy.health.take_positions(), [123]);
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
fn processor_damage_and_healing_publish_one_value_per_core_including_secondary_cores() {
    use crate::{
        logic::{LAccess, LObject, LVar, SetPropKey, WorldView},
        network::{
            combat::{damage_team_core, heal_core_at},
            world::{register_team_core, team_core_snapshot, TeamCore},
        },
    };
    let w = room();
    let sink = Sink::default();
    let view = WorldView {
        world: &w,
        processor_pos: 0,
        out: &sink,
    };
    for i in 0..6 {
        let team = 1 + (i / 3) as u8;
        let pos = ((3 + i * 6) << 16) | 32;
        let block = 339 + i as i16;
        let max = crate::game::content::block_health(block);
        register_team_core(
            &w,
            team,
            TeamCore {
                position: pos,
                block,
                health: max,
                max_health: max,
            },
        );
        w.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                block,
                team,
                health: max,
                ..Default::default()
            },
        );
        let target = LVar::new_obj("core", LObject::Building(pos));
        let key = SetPropKey::Access(LAccess::Health);
        view.set_prop(&key, &target, &LVar::new_num("hp", 1e6));
        assert_eq!(w.tiles.get(&pos).unwrap().health, max);
        view.set_prop(&key, &target, &LVar::new_num("hp", 300.5));
        assert_eq!(heal_core_at(&w, team, pos, 17.), Some(317.5));
    }
    for team in [1, 2] {
        assert!(!damage_team_core(&w, &sink, team, 2.));
        assert_eq!(w.cores.get(&team).unwrap().health, 315.5);
        let cores = team_core_snapshot(&w, team);
        assert_eq!(
            cores.iter().map(|c| c.health).collect::<Vec<_>>(),
            [315.5, 317.5, 317.5]
        );
    }
    assert_eq!(*w.game_state.core_health.read(), 315.5);
    assert!(sink.0.borrow().is_empty());
    let mut calls = take_updates(&w);
    calls.sort_unstable_by_key(|v| v.0);
    assert_eq!(
        calls.iter().map(|v| v.1).collect::<Vec<_>>(),
        [315.5, 317.5, 317.5, 315.5, 317.5, 317.5]
    );
}

fn change_batch(w: &DynamicWorld, data: &mut Vec<u8>, count: i32, second: bool) {
    let sink = Sink::default();
    let mut kept = 0usize;
    data.write_i(count).unwrap();
    for i in 0..count {
        let pos = if second && i == 3 {
            0
        } else {
            ((3 + i % 22) << 16) | (if second { 20 } else { 3 } + i / 22)
        };
        let health = 25.5 + (i % 171) as f32;
        let change = i % 12;
        data.write_i(pos).unwrap();
        data.write_f(health).unwrap();
        data.write_b(change as u8).unwrap();
        w.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                block: 216,
                team: 1,
                health: health + 4.,
                occupied: vec![pos],
                ..Default::default()
            },
        );
        assert!(apply_enemy_direct_damage(w, &sink, Some(pos), false, 5.));
        assert_eq!(
            crate::network::units::mining::heal_direct(w, pos, 1, 1.),
            Some(health)
        );
        if second {
            use crate::logic::{LAccess, LObject, LVar, SetPropKey, WorldView};
            let view = WorldView {
                world: w,
                processor_pos: 0,
                out: &sink,
            };
            view.set_prop(
                &SetPropKey::Access(LAccess::Health),
                &LVar::new_obj("wall", LObject::Building(pos)),
                &LVar::new_num("hp", f64::from(health) + 7.25),
            );
        }
        match change {
            0 => {
                w.tiles.remove(&pos);
            }
            1 => w.tiles.get_mut(&pos).unwrap().block = 0,
            2 => {
                let mut replacement = w.tiles.get_mut(&pos).unwrap();
                replacement.block = 218;
                replacement.health = health + 23.;
            }
            _ => {}
        }
        kept += usize::from(change > 1);
    }
    assert!(sink.0.borrow().is_empty(), "sent unbatched damage");
    send_health(w, &sink);
    assert!(!w.strategy.health.has_changes());
    let frames = sink.0.into_inner();
    assert_eq!(frames.len(), kept.div_ceil(100));
    data.write_b(frames.len() as u8).unwrap();
    let mut total = 0;
    for frame in frames {
        let bytes = read_tcp_packet(frame.as_slice()).unwrap();
        assert!(bytes.len() <= 5 + MAX_SNAPSHOT_SIZE);
        total += (bytes.len() - 5) / 8;
        data.extend(frame);
    }
    assert_eq!(total, kept);
}

#[test]
fn paused_server_sends_current_health_in_chunks_and_observes_the_runtime_interval() {
    let w = room();
    w.game_state.is_paused.store(true, Ordering::Relaxed);
    let mut data = Vec::new();
    change_batch(&w, &mut data, 264, false);
    change_batch(&w, &mut data, 144, true);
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
