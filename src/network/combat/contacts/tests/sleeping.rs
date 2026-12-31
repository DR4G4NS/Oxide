mod restart;
use super::*;
use crate::network::{
    buildings::{
        conveyor,
        placement::{after_placement, remove_building_from_world},
    },
    economy::{accept_liquid, accept_plain_conveyor_item, is_plain_conveyor},
    world::next_building_generation,
};

const BLOCKS: [i16; 12] = [257, 286, 349, 288, 258, 349, 287, 260, 296, 349, 257, 349];

fn location(i: usize) -> i32 {
    ((5 + (i as i32 % 4) * 9) << 16) | (8 + i as i32 / 4 * 11)
}

fn trigger(w: &DynamicWorld, key: i32, kind: i16, event: u8) {
    match event {
        1 if is_plain_conveyor(kind) => {
            assert!(accept_plain_conveyor_item(w, key, 0, None));
            assert_eq!(
                conveyor::withdraw(&mut w.tiles.get_mut(&key).unwrap(), 0, 1),
                1
            );
        }
        1 => {
            assert_eq!(accept_liquid(w, key, 0, 1.), 1.);
            let mut t = w.tiles.get_mut(&key).unwrap();
            t.liquid_amount = 0.;
            t.stored_liquid = -1;
            t.liquid_inventory.clear();
        }
        2 => {
            insert_wall_at_team(w, key + 1, 216, 1, 320.);
            after_placement(w, key + 1, &[0]);
        }
        3 => {
            remove_building_from_world(w, key + 1);
        }
        _ => {}
    }
}

#[test]
fn idle_transport_leaves_and_rejoins_the_building_group_during_firing() {
    let mut data = Vec::new();
    let mut counts = [0; 4];
    for layout in 0..6 {
        let (w, _) = test_world();
        let extra = &w.game_state.extras;
        let mut sites = Vec::new();
        for i in 0..BLOCKS.len() {
            let j = (i * 5 + layout) % BLOCKS.len();
            let key = location(j);
            let kind = BLOCKS[j];
            insert_wall_at_team(&w, key, kind, 1, 320.);
            let age = next_building_generation();
            w.tiles.get_mut(&key).unwrap().generation = age;
            after_placement(&w, key, &[0]);
            sites.push((key, kind, age));
            data.write_i(key).unwrap();
            data.write_s(kind).unwrap();
        }
        extra.destruction.lock().rand.set_seed(123456);
        let mut active = [true; BLOCKS.len()];
        let mut time = 240.;
        for tick in 0..780 {
            if matches!(
                tick,
                1 | 59 | 60 | 84 | 112 | 192 | 271 | 442 | 527 | 606 | 701
            ) {
                crate::network::buildings::activity::checkpoint::interrupt(&w);
            }
            let dt = [1., 0.5, 1.25, 1., 0.75][(tick / 120 + layout) % 5];
            data.write_f(dt).unwrap();
            time += dt;
            *w.game_state.simulation_time.write() = time;
            for (i, &(key, kind, _)) in sites.iter().enumerate() {
                if kind == 349 {
                    aim(&w, key);
                    continue;
                }
                let enabled = (tick + i * 17) % 230 < 196;
                let mut event = 0;
                if (tick + 13 * i + layout) % 154 == 132 {
                    event = 1;
                }
                if i == 0 || i == 3 || i == 7 || i == 10 {
                    match tick {
                        192 | 514 => event = 2,
                        270 | 605 => event = 3,
                        _ => {}
                    }
                }
                trigger(&w, key, kind, event);
                w.tiles.get_mut(&key).unwrap().enabled = enabled;
                data.write_bool(enabled).unwrap();
                data.write_b(event).unwrap();
            }
            crate::network::buildings::activity::simulate_active_buildings(
                &w,
                &NOOP,
                dt,
                &HashMap::new(),
            );
            {
                let group = extra.buildings.lock();
                for (i, &(key, _, age)) in sites.iter().enumerate() {
                    let slot = group.slot(key, age);
                    data.write_i(slot.map_or(-1, |n| n as i32)).unwrap();
                    counts[0] += usize::from(active[i] && slot.is_none());
                    counts[1] += usize::from(!active[i] && slot.is_some());
                    active[i] = slot.is_some();
                }
            }
            let order = Group::ordered(&w, std::mem::take(&mut *extra.projectile_order.lock()));
            counts[2] += order.len();
            counts[3] += usize::from(order.len() > 1);
            data.write_i(order.len() as i32).unwrap();
            for id in order {
                let (_, shot) = w.projectiles.remove(&id).unwrap();
                let b = shot.motion.unwrap();
                floats(&mut data, &[b.x, b.y, b.vx, b.vy]);
            }
            data.write_l(extra.destruction.lock().rand.clone().next_long())
                .unwrap();
        }
    }
    assert_eq!(counts, [246, 222, 828, 207]);
    if let Some(dir) = std::env::var_os("OXIDE_SLEEPING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("sleeping.bin"), data).unwrap();
    }
}
