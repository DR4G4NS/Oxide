use super::{authority_tests::authority_world, *};
use crate::network::{codec::Writes, simulation::simulate_unit_collisions};

#[test]
fn physics_frames_match_sorted_contacts_layer_changes_and_removal() {
    let mut data = vec![];
    let mut ticks = 0;
    let mut bodies = 0;
    let mut shifts = 0;
    for layout in 0..5 {
        let mut world = authority_world();
        let terrain = if layout == 4 { 22 } else { 33 };
        world.floors.fill(terrain);
        let wall = layout == 1;
        if wall {
            for y in 3..35 {
                if y % 8 != 0 {
                    world.base_blocks[20 + y * 40] = 80;
                }
            }
        }
        data.write_s(terrain).unwrap();
        data.write_bool(wall).unwrap();
        let size = [96, 64, 152, 209, 88][layout as usize];
        data.write_i(size).unwrap();
        for (i, layer) in world
            .game_state
            .extras
            .physics
            .lock()
            .layers
            .iter_mut()
            .enumerate()
        {
            layer.rng.set_seed(7100 + i as i64);
        }
        let mut ids = Vec::new();
        for j in 0..size {
            let kinds: &[i16] = match layout {
                0 => &[0, 1, 2, 3, 4],
                1 => &[1, 0, 38, 39, 40, 5],
                2 => &[5, 6, 7, 15, 16, 18, 21, 22],
                3 => &[
                    1, 2, 3, 4, 6, 12, 11, 14, 15, 16, 17, 18, 19, 40, 44, 45, 48,
                ],
                _ => &[25, 26, 27, 28, 29, 30, 31, 32, 33, 34],
            };
            let kind = kinds[j as usize % kinds.len()];
            let x = if j < 5 {
                140.
            } else {
                90. + ((j * 127 + 16 * j * j) % 524) as f32 * 0.25
            };
            let y = if j < 5 {
                148.
            } else {
                78. + ((j * 31 + 3 * j * j) % 550) as f32 * 0.25
            };
            data.write_s(kind).unwrap();
            data.write_f(x).unwrap();
            data.write_f(y).unwrap();
            ids.push((kind, x, y, None));
        }
        for tick in 0..100 {
            let mut live = 0;
            for (j, &mut (kind, x, y, ref mut id)) in ids.iter_mut().enumerate() {
                if tick == 0 && j % 6 != 1 || tick == 18 && j % 6 == 1 {
                    *id = spawn_unit_world(&world, kind, 1, x, y, 0.);
                    data.write_b(1).unwrap();
                } else if tick == 57 && j % 5 == 0 {
                    if let Some(dead) = id.take() {
                        world.enemies.remove(&dead);
                        world.unregister_unit_group(dead);
                    }
                    data.write_b(2).unwrap();
                } else {
                    data.write_b(0).unwrap();
                }
                if let Some(id) = *id {
                    let mut u = world.enemies.get_mut(&id).unwrap();
                    if matches!(kind, 5..=8) && tick % 12 == 3 {
                        u.elevation = [0., 0.0009, 0.001, 0.05, 0.09, 1.][(tick / 12 + j) % 6];
                    }
                    let dx = if tick == 0 {
                        0.
                    } else {
                        ((tick + 7 * j) % 13) as f32 * 0.0625 - 0.375
                    };
                    let dy = if tick == 0 {
                        0.
                    } else {
                        ((tick + 3 * j) % 9) as f32 * 0.125 - 0.5
                    };
                    u.x += dx;
                    u.y += dy;
                    for v in [u.elevation, dx, dy] {
                        data.write_f(v).unwrap();
                    }
                    live += 1;
                }
            }
            let moved = simulate_unit_collisions(&world);
            if matches!(tick, 0 | 17 | 18 | 34 | 56 | 57 | 87) {
                crate::network::combat::checkpoint::replay::interrupt(&world);
            }
            if tick == 0 {
                assert!(!moved);
            }
            shifts += usize::from(moved);
            data.write_i(live).unwrap();
            for id in ids.iter().filter_map(|p| p.3) {
                let u = world.enemies.get(&id).unwrap();
                assert!(u.x.is_finite() && u.y.is_finite());
                data.write_f(u.x).unwrap();
                data.write_f(u.y).unwrap();
                bodies += 1;
            }
            ticks += 1;
        }
    }
    eprintln!("physics ticks={ticks} bodies={bodies} shifts={shifts}");
    assert!(bodies > 50000 && shifts > 410);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("physics.bin"), data).unwrap();
    }
}
