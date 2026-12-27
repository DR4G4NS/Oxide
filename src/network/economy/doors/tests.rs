use super::super::tests::{erekir_test_world, erekir_tile};
use super::*;
use crate::{
    game::{content::block_health, unit_types::unit_stats},
    logic::{LAccess, LObject, LVar, SensorValue, WorldView},
    network::{
        buildings::{
            construction::block_footprint, placement::after_placement,
            snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Writes},
        outbound::NOOP,
        protocol::AUTO_DOOR_TOGGLE_PACKET_ID,
        world::EnemyUnit,
    },
};
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
struct Toggles(RefCell<Vec<Vec<u8>>>);

impl FrameEmit for Toggles {
    fn broadcast(&self, frame: Vec<u8>) {
        let body = read_tcp_packet(frame.as_slice()).unwrap();
        assert_eq!(body[0], AUTO_DOOR_TOGGLE_PACKET_ID);
        assert_eq!(body.len(), 6);
        self.0.borrow_mut().push(body[1..].to_vec());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        panic!("selective toggle")
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {
        unreachable!()
    }
}

fn movement(tick: usize, i: usize, pos: i32, u: &mut EnemyUnit, data: &mut Vec<u8>) {
    let (x, y) = building_world_center(pos, AUTO_DOOR.block);
    let edge = 20.0 + unit_hit_size(u.unit_type) * 0.5;
    let step = tick + 17 * i;
    let offset = match (step / 33) % 9 {
        0 => -edge,
        1 => -edge + 0.125,
        2 => edge,
        3 => edge - 0.125,
        4 => edge + 0.125,
        5 => 0.,
        _ => (step % 104).abs_diff(52) as f32 - 26.,
    };
    (u.x, u.y) = match (step / 99 + i) % 4 {
        0 => (x + offset, y),
        1 => (x, y + offset),
        2 => (x + offset, y + offset),
        _ => (x - offset, y + offset),
    };
    u.elevation = match (step / 47 + i) % 11 {
        0 => 0.0009,
        2 => 0.001,
        4 => 0.05,
        7 => 0.09,
        9 => 1.,
        _ => 0.,
    };
    for f in [u.x, u.y, u.elevation] {
        data.write_f(f).unwrap();
    }
}

fn check_state(world: &DynamicWorld, key: i32, data: &mut Vec<u8>) -> bool {
    let view = WorldView {
        world,
        processor_pos: 0,
        out: &NOOP,
    };
    let obj = LVar::new_obj("gate", LObject::Building(key));
    for a in [LAccess::Enabled, LAccess::Solid] {
        let SensorValue::Num(value) = view.sensor(&obj, a) else {
            panic!("door sensor")
        };
        data.write_f(value as f32).unwrap();
    }
    let t = world.tiles.get(&key).unwrap().clone();
    let mut body = Vec::new();
    encode_dynamic_tile_sync(&mut body, &t, &HashMap::new(), Some(world)).unwrap();
    assert_eq!(
        body,
        crate::engine::save_io::write_building_all_body(&t).unwrap()
    );
    data.write_s(body.len() as i16).unwrap();
    data.extend_from_slice(&body);
    t.door_open
}

#[test]
fn auto_door_toggles_follow_hitbox_edges_liftoff_and_elapsed_disabled_time() {
    let mut data = Vec::new();
    let mut counts = [0; 4];
    for case in 0..8 {
        let w = erekir_test_world();
        w.game_state
            .extras
            .buildings
            .lock()
            .reconcile(&HashMap::new());
        let out = Toggles::default();
        let seed = 3711 + case as i64;
        data.write_l(seed).unwrap();
        let start = [0., 0., 10.25, 15.5, 21., 37., 594., 109.][case];
        *w.game_state.simulation_time.write() = start;
        data.write_f(start).unwrap();
        w.game_state.extras.destruction.lock().rand.set_seed(seed);
        let mut keys = [
            (7 << 16) | 7,
            (18 << 16) | 8,
            (30 << 16) | 7,
            (7 << 16) | 24,
            (18 << 16) | 25,
            (30 << 16) | 24,
        ];
        keys.rotate_left(case % 6);
        if case >= 4 {
            keys.reverse();
        }
        for (i, &key) in keys.iter().enumerate() {
            let mut t = erekir_tile(key, AUTO_DOOR.block, 0);
            t.generation = 100 - i as u64;
            t.occupied = block_footprint(&w, key, t.block).unwrap();
            t.health = block_health(t.block);
            w.tiles.insert(key, t);
            after_placement(&w, key, &[0]);
            data.write_i(key).unwrap();
        }
        data.write_l(w.game_state.extras.destruction.lock().rand.next_long())
            .unwrap();
        for i in 0..keys.len() {
            let kind = [0, 1, 4, 7, 10, 11, 14, 15, 25, 31, 38, 41][(case * 3 + i) % 12];
            let stats = unit_stats(kind).unwrap();
            let id = 530 + i as i32;
            let team = if i == 5 && case % 2 == 0 { 2 } else { 1 };
            w.enemies.insert(
                id,
                EnemyUnit {
                    id,
                    unit_type: kind,
                    entity_class: stats.entity_class,
                    health: stats.health,
                    status_effect: -1,
                    team,
                    ..Default::default()
                },
            );
            w.register_unit_group(id);
            data.write_s(kind).unwrap();
            data.write_b(team).unwrap();
        }
        for tick in 1..=960usize {
            let dt = if case % 2 == 0 {
                1.
            } else {
                [0.25, 1., 2.75, 0.5, 2., 1.25][tick % 6]
            };
            data.write_f(dt).unwrap();
            for (i, &key) in keys.iter().enumerate() {
                let enabled = case < 2 || !(63..=109).contains(&((tick + 7 * i) % 197));
                w.tiles.get_mut(&key).unwrap().enabled = enabled;
                data.write_bool(enabled).unwrap();
                counts[0] += usize::from(!enabled);
                movement(
                    tick,
                    i,
                    key,
                    &mut w.enemies.get_mut(&(530 + i as i32)).unwrap(),
                    &mut data,
                );
            }
            let before = w.navigation_revision.load(Ordering::Relaxed);
            *w.game_state.simulation_time.write() += dt;
            let changed = advance(&w, &out);
            let frames = out.0.take();
            assert_eq!(changed, !frames.is_empty());
            assert_eq!(
                w.navigation_revision.load(Ordering::Relaxed) - before,
                frames.len() as u64
            );
            data.write_b(frames.len() as u8).unwrap();
            for body in frames {
                counts[1 + body[4] as usize] += 1;
                data.extend_from_slice(&body);
            }
            for key in keys {
                counts[3] += usize::from(check_state(&w, key, &mut data));
            }
        }
    }
    assert_eq!(counts, [8460, 323, 331, 15280]);
    if let Some(dir) = std::env::var_os("OXIDE_DOOR_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("doors.bin"), data).unwrap();
    }
}
