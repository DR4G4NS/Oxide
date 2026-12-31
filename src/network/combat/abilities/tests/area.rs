use super::*;
use crate::network::{
    buildings::block_footprint, economy::building_heal_suppressed, world::DynamicTile,
};

pub(super) fn buildings(
    world: &DynamicWorld,
    data: &mut Vec<u8>,
    layout: &[(i32, i32, i16, u8)],
) -> Vec<i32> {
    data.write_b(layout.len() as u8).unwrap();
    let mut keys = vec![];
    for &(x, y, b, team) in layout {
        let p = x << 16 | y;
        let mut t: DynamicTile = serde_json::from_value(serde_json::json!({
            "position":p,"block":b,"rotation":0,"team":team,"config":[]
        }))
        .unwrap();
        t.occupied = block_footprint(world, p, b).unwrap();
        t.health = crate::game::content::block_health(b);
        world.tiles.insert(p, t);
        data.write_i(p).unwrap();
        data.write_s(b).unwrap();
        data.write_b(team).unwrap();
        keys.push(p);
    }
    keys
}

fn suppression(data: &mut Vec<u8>) {
    let (mut world, _) = test_world();
    world.core_position = -1;
    let keys = buildings(
        &world,
        data,
        &[
            (4, 7, 245, 2),
            (12, 19, 246, 2),
            (21, 10, 252, 2),
            (29, 21, 253, 2),
            (34, 32, 397, 2),
            (21, 31, 216, 2),
            (9, 30, 246, 1),
            (13, 11, 445, 2),
        ],
    );
    for (id, kind) in [(201, 34), (202, 52), (203, 54)] {
        world.enemies.insert(id, unit(id, kind, 1, 80., 80.));
    }
    let mut total = 0;
    for tick in 1..=2700 {
        let dt = if tick == 830 {
            98.5
        } else {
            [0.5, 1., 1.75, 2., 1.25][tick % 5]
        };
        data.write_f(dt).unwrap();
        for i in 0..3 {
            let id = 201 + i as i32;
            let active = tick < [1151, 1321, 1577][i];
            data.write_bool(active).unwrap();
            if !active {
                world.enemies.remove(&id);
                continue;
            }
            let mut u = world.enemies.get_mut(&id).unwrap();
            u.x = -240. + ((tick * (i + 5)) % 793) as f32;
            u.y = -170. + ((tick * (i + 3)) % 672) as f32;
            u.rotation = ((tick * 19 + i * 23) % 360) as f32;
            if (620..=810).contains(&tick) {
                u.x = 150.;
                u.y = 150.;
            }
            data.write_f(u.x).unwrap();
            data.write_f(u.y).unwrap();
            data.write_f(u.rotation).unwrap();
        }
        suppress(&world, dt);
        for &p in &keys {
            let t = world.tiles.get(&p).unwrap();
            let blocked = building_heal_suppressed(&world, p, t.block);
            if t.team == 1 || matches!(t.block, 216 | 445) {
                assert!(!blocked);
            }
            total += usize::from(blocked);
            data.write_bool(blocked).unwrap();
            data.write_f(world.heal_suppression.get(&p).map_or(-1., |a| *a))
                .unwrap();
        }
    }
    assert!(total > 3000);
    assert!(world.heal_suppression.is_empty());
    eprintln!("suppressed={total}");
}

fn energy(data: &mut Vec<u8>, dense: bool) {
    use crate::game::content::block_health;
    let (mut world, _) = test_world();
    world.core_position = -1;
    let keys = buildings(
        &world,
        data,
        &[
            (14, 23, 216, 1),
            (10, 12, 246, 1),
            (20, 29, 217, 2),
            (27, 20, 221, 2),
            (35, 20, 216, 2),
            (35, 35, 216, 2),
            (5, 24, 216, 0),
        ],
    );
    world.heal_suppression.insert(keys[1], 10_000.);
    let n = if dense { 37 } else { 12 };
    data.write_b(n as u8).unwrap();
    for i in 0..n {
        let kind = if i == 0 || i == 5 {
            33
        } else {
            [1, 2, 3, 4, 7, 13, 14, 19, 24, 26, 28, 29, 32, 47][i as usize % 14]
        };
        let team = if i == 0 || i % 5 == 0 { 1 } else { 2 };
        let (x, y) = match i {
            0 => (160., 160.),
            1 => (268., 163.),
            2 => (341., 160.),
            3 => (160., 347.),
            _ => (
                25. + ((i * 63) % 218) as f32 + 0.25,
                26. + ((i * 53) % 248) as f32 + 0.5,
            ),
        };
        let t = unit(100 + i, kind, team, x, y);
        data.write_s(kind).unwrap();
        data.write_b(team).unwrap();
        data.write_f(x).unwrap();
        data.write_f(y).unwrap();
        world.enemies.insert(t.id, t);
    }
    let mut pulses = 0;
    let mut changes = 0;
    let mut healed_projector = false;
    for tick in 1..=2160 {
        let dt = if dense {
            [1.25, 0.75, 2., 1., 0.5][tick % 5]
        } else {
            1.
        };
        let damage = if tick % 400 < 200 { 1. } else { 1.25 };
        let health = if tick % 309 < 120 { 1. } else { 1.5 };
        let reset = tick % 41 == 1;
        let capture = tick % 192 >= 80;
        data.write_f(dt).unwrap();
        data.write_f(damage).unwrap();
        data.write_f(health).unwrap();
        data.write_bool(reset).unwrap();
        data.write_bool(capture).unwrap();
        {
            let mut rules = world.wave_rules.write();
            rules.unit_damage_multiplier = damage;
            rules.unit_health_multiplier = health;
            rules.core_capture = capture;
        }
        if reset {
            for i in 0..n {
                let mut t = world.enemies.get_mut(&(100 + i)).unwrap();
                let max = unit_stats(t.unit_type).unwrap().health;
                t.health = max * 0.75;
                t.shield = ((i * 17 + tick as i32 * 13) % 84) as f32;
                data.write_f(t.health).unwrap();
                data.write_f(t.shield).unwrap();
            }
            for &p in &keys {
                let mut t = world.tiles.get_mut(&p).unwrap();
                t.health = block_health(t.block) * if t.team == 1 { 0.5 } else { 1. };
                data.write_f(t.health).unwrap();
            }
        }
        let fired = super::super::energy::advance(&world, &NOOP, dt);
        if fired {
            pulses += 1;
        }
        data.write_bool(fired).unwrap();
        for i in 0..n {
            let t = world.enemies.get(&(100 + i)).unwrap();
            let status = t
                .statuses
                .iter()
                .find(|s| s.effect == 10)
                .map_or(0., |s| s.time);
            changes += usize::from(status > 0.);
            data.write_f(t.health).unwrap();
            data.write_f(t.shield).unwrap();
            data.write_f(status).unwrap();
            if i == 0 || i == 5 {
                data.write_f(t.ability_runtime.as_ref().unwrap().timer)
                    .unwrap();
            }
        }
        for &p in &keys {
            let t = world.tiles.get(&p).unwrap();
            assert!(t.block != 0 && t.health > 0.);
            if p == keys[1] && t.health > block_health(t.block) * 0.5 {
                assert!(building_heal_suppressed(&world, p, t.block));
                healed_projector = true;
            }
            data.write_f(t.health).unwrap();
        }
    }
    assert!(pulses > 30 && changes > 5000 && healed_projector);
    eprintln!("fired={pulses} entries={changes}");
}

#[test]
fn offensive_fields_follow_offsets_suppression_boundaries_and_energy_interception() {
    let mut data = vec![];
    suppression(&mut data);
    energy(&mut data, false);
    energy(&mut data, true);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("area-fields.bin"), data).unwrap();
    }
}
