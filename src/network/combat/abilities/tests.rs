use super::*;
use crate::network::{codec::Writes, combat::tests::test_world, outbound::NOOP};

fn unit(id: i32, kind: i16, team: u8, x: f32, y: f32) -> EnemyUnit {
    let info = unit_stats(kind).unwrap();
    EnemyUnit {
        id,
        unit_type: kind,
        entity_class: info.entity_class,
        team,
        x,
        y,
        health: info.health,
        status_effect: -1,
        shield: info.initial_shield,
        ability_data: info.initial_abilities(1.),
        ..Default::default()
    }
}

fn group(data: &mut Vec<u8>, kind: i16, crowded: bool) {
    let (world, _) = test_world();
    let field = &fields(kind)[0];
    let n = if crowded { 12 } else { 7 };
    data.write_s(kind).unwrap();
    data.write_b(field.slot).unwrap();
    data.write_b(n).unwrap();
    for i in 0..i32::from(n) {
        let other = match i {
            0 => kind,
            1 | 3 | 4 => 0,
            2 => 1,
            _ => i as i16 + 6,
        };
        let team = if i == 4 { 2 } else { 1 };
        let (x, y) = match i {
            0 => (160., 160.),
            1 => (160. + field.range + unit_hit_size(other) * 0.5 - 0.25, 160.),
            2 => (160. - field.range - unit_hit_size(other) * 0.5, 160.),
            _ => (129. + (i * 17 % 63) as f32, 132. + (i * 29 % 61) as f32),
        };
        let u = unit(500 + i, other, team, x, y);
        data.write_s(other).unwrap();
        data.write_b(team).unwrap();
        data.write_f(x).unwrap();
        data.write_f(y).unwrap();
        world.enemies.insert(u.id, u);
    }
    let mut touched = 0;
    for tick in 1..=1440 {
        let dt = if crowded {
            [0.5, 1.25, 1.75, 2., 1.][tick % 5]
        } else {
            1.
        };
        *world.game_state.simulation_time.write() = 2937. + tick as f32;
        data.write_f(dt).unwrap();
        let mut previous = vec![];
        for i in 0..i32::from(n) {
            let mut t = world.enemies.get_mut(&(500 + i)).unwrap();
            let damage = match tick {
                1 if i == 3 => 5.,
                392 | 704 | 1207 => ((i + 3) * 13) as f32,
                950 if i == 0 => 70.,
                _ => 0.,
            };
            if damage > 0. {
                t.health = (t.health - damage).max(1.);
            }
            data.write_f(damage).unwrap();
            if tick % 131 == 1 {
                t.shield = if i == 5 { 800. } else { (i * 2) as f32 };
                data.write_f(t.shield).unwrap();
            }
            previous.push((t.health, t.shield, t.status_duration));
        }
        advance(&world, &NOOP, dt);
        for i in 0..i32::from(n) {
            let t = world.enemies.get(&(500 + i)).unwrap();
            data.write_f(t.health).unwrap();
            data.write_f(t.shield).unwrap();
            data.write_f(
                t.statuses
                    .iter()
                    .find(|s| s.effect == 14)
                    .map_or(0., |s| s.time),
            )
            .unwrap();
            let old = previous[i as usize];
            if (t.health, t.shield, t.status_duration) != old {
                assert_ne!(i, 4, "opposing team");
                assert_ne!(i, 2, "exact radius");
                assert!(t.health >= old.0);
                if t.shield < old.1 {
                    assert_eq!((kind, i, tick % 131), (24, 0, 1));
                    assert_eq!(t.shield, -1920. + 4. * dt);
                } else {
                    assert!(t.shield >= old.1);
                }
                touched += 1;
            }
            if i == 5 && field.kind == SHIELD {
                assert_eq!(t.shield, 800.);
            }
        }
        let t = world.enemies.get(&500).unwrap().clone();
        let clock = t.ability_runtime.as_ref().unwrap();
        data.write_f(clock.timer).unwrap();
        if field.kind == REPAIR {
            data.write_f(clock.unchanged).unwrap();
            data.write_f(clock.missing).unwrap();
            data.write_f(clock.previous).unwrap();
        }
        if tick % 113 == 0 {
            let json = serde_json::to_vec(&t).unwrap();
            world
                .enemies
                .insert(500, serde_json::from_slice(&json).unwrap());
        }
    }
    assert!(touched > 0, "kind {kind} crowded {crowded}");
}

fn regeneration(data: &mut Vec<u8>, kind: i16) {
    let (world, _) = test_world();
    let mut t = unit(10, kind, 1, 128., 128.);
    t.health = 10.;
    let mut stock = vec![];
    for (dx, dy, liquid) in [
        (0, 0, 4),
        (1, 0, 4),
        (2, -1, 4),
        (3, 0, 4),
        (-1, 1, 0),
        (-2, -2, 4),
        (6, 1, 4),
    ] {
        let p = ((16 + dx) << 16) | (16 + dy);
        assert!(world.puddles.deposit(p, liquid, 19.25));
        stock.push((p, liquid));
    }
    data.write_s(kind).unwrap();
    data.write_b(stock.len() as u8).unwrap();
    for &(p, l) in &stock {
        data.write_i(p).unwrap();
        data.write_s(l).unwrap();
    }
    world.enemies.insert(10, t);
    for tick in 0..960 {
        let dt = [1.5, 1., 0.25, 1.25, 2.][tick % 5];
        let reset = tick % 93 == 0;
        data.write_f(dt).unwrap();
        data.write_bool(reset).unwrap();
        {
            let mut u = world.enemies.get_mut(&10).unwrap();
            u.elevation = if tick % 139 < 20 { 0.9 } else { 0. };
            u.x = 128. + ((tick / 71) % 4) as f32 * 8.;
            if reset {
                u.health = if tick % 2 == 0 {
                    10.
                } else {
                    unit_stats(kind).unwrap().health - 15.
                };
                for &(p, _) in &stock {
                    world.puddles.puddles.get_mut(&p).unwrap().amount = 19.25;
                }
            }
            data.write_f(u.x).unwrap();
            data.write_f(u.elevation).unwrap();
            data.write_f(u.health).unwrap();
        }
        advance(&world, &NOOP, dt);
        let hp = world.enemies.get(&10).unwrap().health;
        data.write_f(hp).unwrap();
        assert!(hp > 10.);
        for &(p, _) in &stock {
            data.write_f(world.puddles.puddles.get(&p).unwrap().amount)
                .unwrap();
        }
    }
}

#[test]
fn unit_fields_track_individual_reload_attachment_range_and_smart_healing() {
    let mut data = vec![];
    for crowded in [false, true] {
        for kind in [3, 5, 6, 21, 24, 27, 31] {
            group(&mut data, kind, crowded);
        }
    }
    for kind in [56, 57] {
        regeneration(&mut data, kind);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("unit-fields.bin"), data).unwrap();
    }
}

#[test]
fn team_tree_retains_traversal_order_after_subdivision_and_boundary_crossings() {
    let (mut world, _) = test_world();
    let mut stream = vec![];
    let mut seed = 1284913u32;
    let mut random = |span: i32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed as i32).rem_euclid(span)
    };
    for layout in 0..128 {
        world.width = 16 + random(184);
        world.height = 16 + random(184);
        stream.write_i(world.width).unwrap();
        stream.write_i(world.height).unwrap();
        let mut entries = vec![];
        for i in 0..128 {
            let size = 4. + random(39) as f32;
            let mut coord = |span: i32| match (i + layout) % 7 {
                0 => 4. * span as f32,
                1 => 4. * span as f32 + size * 0.5,
                2 => 4. * span as f32 - random(40) as f32,
                3 if layout % 2 == 0 => random((span + 150) * 8) as f32 - 600.,
                _ => random(span * 8) as f32,
            };
            let x = coord(world.width);
            let y = coord(world.height);
            stream.write_f(x).unwrap();
            stream.write_f(y).unwrap();
            stream.write_f(size).unwrap();
            entries.push(nearby::Entry {
                x,
                y,
                size,
                value: i,
            });
        }
        let ordered = nearby::order(&world, entries);
        stream.write_i(ordered.len() as i32).unwrap();
        for entry in ordered {
            stream.write_i(entry.value).unwrap();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("field-order.bin"), stream).unwrap();
    }
}

mod area;
mod turns;

mod barriers;

mod overlap;
mod restart;
