use super::super::tests::{enemy_unit, test_world};
use super::*;
use crate::{
    game::bullet_catalog::bullet_collision,
    network::{codec::Writes, units::collision::sample_motion},
};

fn write_point(data: &mut Vec<u8>, p: Point) {
    data.write_f(p.0).unwrap();
    data.write_f(p.1).unwrap();
}

#[test]
fn moving_contacts_preserve_masks_quadtree_order_and_precise_impact_points() {
    let mut data = Vec::new();
    let mut total = 0;
    let mut multiple = 0;
    let mut seed = 1479251u32;
    let mut jitter = |range: i32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 8) as i32 % (2 * range + 1) - range) as f32
    };
    let kinds = [0i16, 1, 2, 3, 4, 5, 7, 10, 11, 14, 15, 16, 20, 25, 26, 38];
    for count in [1, 4, 16, 48, 72] {
        let (w, _) = test_world();
        data.write_b(count as u8).unwrap();
        for i in 0..count {
            let id = 700 + i as i32;
            let mut u = enemy_unit(id);
            u.unit_type = kinds[(i * 7 + count) % kinds.len()];
            u.entity_class = unit_stats(u.unit_type).unwrap().entity_class;
            u.team = [2, 2, 3, 1, 2, 0, 3][i % 7];
            data.write_s(u.unit_type).unwrap();
            data.write_b(u.team).unwrap();
            w.enemies.insert(id, u);
            w.register_unit_group(id);
        }
        for tick in 0..360 {
            let scale = if tick % 2 == 0 { 0.125 } else { 0.101 };
            let spread = if tick % 4 == 1 { 1080 } else { 224 };
            for i in 0..count {
                let mut u = w.enemies.get_mut(&(700 + i as i32)).unwrap();
                u.x = 160. + jitter(spread) * scale;
                u.y = 160. + jitter(spread) * scale;
                write_point(&mut data, (u.x, u.y));
            }
            sample_motion(&w, 1.);
            let mut focus = (160., 160.);
            for i in 0..count {
                let mut u = w.enemies.get_mut(&(700 + i as i32)).unwrap();
                if tick % 6 != 0 {
                    u.x += jitter(80) * scale;
                    u.y += jitter(80) * scale;
                }
                u.elevation = [0., 0.0009, 0.001, 0.05, 0.09, 1.][(tick + i) % 6];
                write_point(&mut data, (u.x, u.y));
                data.write_f(u.elevation).unwrap();
                if i == tick % count {
                    focus = (u.x, u.y);
                }
            }
            let bodies = Frame::new(&w);
            for shot in 0..8 {
                let mut c = bullet_collision(0);
                c.hit_size = [2., 4., 7., 11.][(tick + shot) % 4];
                c.air = (tick + shot) % 3 != 1;
                c.ground = (tick + shot) % 3 != 2;
                let from = (focus.0 + jitter(200) * scale, focus.1 + jitter(200) * scale);
                let to = match shot {
                    0 => from,
                    1 => (focus.0, from.1),
                    2 => (from.0, focus.1),
                    3 => focus,
                    4 => (2. * focus.0 - from.0, 2. * focus.1 - from.1),
                    5 => (from.0 + jitter(45) * scale, from.1 + jitter(45) * scale),
                    _ => (160. + jitter(780) * scale, 160. + jitter(780) * scale),
                };
                data.write_f(c.hit_size).unwrap();
                data.write_bool(c.air).unwrap();
                data.write_bool(c.ground).unwrap();
                write_point(&mut data, from);
                write_point(&mut data, to);
                let hits = bodies.contacts(1, from, to, c);
                total += hits.len();
                multiple += usize::from(hits.len() > 1);
                data.write_b(hits.len() as u8).unwrap();
                for (point, hit) in hits {
                    let ProjectileHit::Unit(id) = hit else {
                        panic!()
                    };
                    data.write_i(id).unwrap();
                    write_point(&mut data, point);
                }
            }
        }
    }
    assert_eq!((total, multiple), (13837, 2995));
    if let Some(dir) = std::env::var_os("OXIDE_SWEEP_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("sweeps.bin"), data).unwrap();
    }
}
