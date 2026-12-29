//! Compare symmetric targets across the team tree split (six bodies),
//! registration in reverse ID order and swap removal of the first unit.
use super::{enemy_unit, find_building, turret_unit};
use crate::{
    game::unit_types::unit_missile_spec,
    network::{
        codec::Writes,
        combat::{
            aim,
            tests::{enemy_unit as body, test_world},
            unit_combat::missile_proximity_target,
        },
        world::{DynamicTile, DynamicWorld, ProjectileHit},
    },
};
type Point = (f32, f32);

const RING: [(i32, i32); 12] = [
    (5, 0),
    (4, 3),
    (3, 4),
    (0, 5),
    (-3, 4),
    (-4, 3),
    (-5, 0),
    (-4, -3),
    (-3, -4),
    (0, -5),
    (3, -4),
    (4, -3),
];

fn id(hit: Option<ProjectileHit>) -> i32 {
    match hit {
        Some(ProjectileHit::Unit(id) | ProjectileHit::Player(id)) => id,
        _ => panic!("expected a unit, got {hit:?}"),
    }
}

fn scan(w: &DynamicWorld, at: Point, data: &mut Vec<u8>) -> [i32; 4] {
    let distance = |p: Point| (p.0 - at.0).powi(2) + (p.1 - at.1).powi(2);
    let nearest = enemy_unit(w, 1, true, true, |u, _, t| {
        Some(distance(t.point) - u.hit_size().powi(2))
    });
    let turret = turret_unit(w, 1, true, true, |_, _, t| Some(distance(t.point)));
    let free = aim::acquire_at(w, 1, at, 6., true, true).unwrap();
    let mut missile = body(99);
    missile.team = 1;
    missile.unit_type = 46;
    (missile.x, missile.y) = at;
    let lock = missile_proximity_target(w, &missile, unit_missile_spec(46).unwrap(), None);
    let targets = [id(nearest), id(turret), free.0, id(lock)];
    for target in targets {
        data.write_i(target).unwrap();
    }
    assert_eq!(targets[0], targets[2]);
    assert_eq!(targets[0], targets[3]);
    targets
}

#[test]
fn equal_cost_targets_follow_team_and_quadrant_order_after_unit_removal() {
    let mut data = Vec::new();
    let mut cases = 0;
    for (tx, ty) in [(80, 64), (45, 36), (90, 69)] {
        let at = ((tx * 8) as f32, (ty * 8) as f32);
        for n in [2, 5, 6, 8] {
            for shift in 0..12 {
                for mode in 0..5 {
                    let (mut w, _) = test_world();
                    w.width = 160;
                    w.height = 128;
                    w.core_position = -1;
                    data.write_f(at.0).unwrap();
                    data.write_f(at.1).unwrap();
                    data.write_b(n as u8).unwrap();
                    for i in 0..n {
                        let (dx, dy) = RING[(shift + i * 5) % 12];
                        let mut u = body(700 - i as i32);
                        u.unit_type = match mode {
                            2 => 15,
                            3 if i % 2 == 1 => 1,
                            4 => 35,
                            _ => 0,
                        };
                        u.elevation = if matches!(mode, 2 | 4) { 1. } else { 0. };
                        u.team = if mode == 1 && i % 2 == 0 { 3 } else { 2 };
                        u.x = at.0 + dx as f32;
                        u.y = at.1 + dy as f32;
                        let position = ((tx + dx) << 16) | (ty + dy);
                        let block = if mode == 3 && i % 2 == 0 { 349 } else { 216 };
                        data.write_i(u.id).unwrap();
                        data.write_s(u.unit_type).unwrap();
                        data.write_b(u.team).unwrap();
                        data.write_f(u.x).unwrap();
                        data.write_f(u.y).unwrap();
                        data.write_i(position).unwrap();
                        data.write_s(block).unwrap();
                        w.tiles.insert(
                            position,
                            DynamicTile {
                                position,
                                block,
                                team: u.team,
                                generation: 1 + i as u64,
                                health: 100.,
                                ..Default::default()
                            },
                        );
                        w.register_unit_group(u.id);
                        let pilot = mode == 4 && (shift + i) % 2 == 0;
                        data.write_bool(pilot).unwrap();
                        if pilot {
                            let mut p = crate::network::units::test_session(u.id + 1_000_000);
                            (p.x, p.y, p.unit_id) = (u.x, u.y, u.id);
                            let mut ship = crate::network::units::respawn::fresh_profile(
                                &w,
                                u.team,
                                p.id,
                                u.id,
                                p.uuid.clone(),
                            );
                            ship.core_kind = Some(u.unit_type);
                            (ship.x, ship.y, ship.health, ship.dead) = (p.x, p.y, u.health, false);
                            w.player_sessions.insert(u.id, p);
                            w.players.insert(u.id, ship);
                        } else {
                            w.enemies.insert(u.id, u);
                        }
                    }
                    let building = find_building(&w, 1, at, 48., false, true).unwrap();
                    data.write_i(building.pos).unwrap();
                    let initial = scan(&w, at, &mut data);
                    if n <= 5 && mode != 3 {
                        let (dx, dy) = RING[shift];
                        assert_eq!(building.pos, ((tx + dx) << 16) | (ty + dy));
                        let expected = if mode == 1 { 699 } else { 700 };
                        assert_eq!(initial, [expected; 4]);
                    }
                    w.enemies.remove(&700);
                    w.players.remove(&700);
                    w.player_sessions.remove(&700);
                    w.unregister_unit_group(700);
                    let after = scan(&w, at, &mut data);
                    assert!(!after.contains(&700));
                    if n <= 6 && !matches!(mode, 1 | 3) {
                        assert_eq!(after, [701 - n as i32; 4]);
                    }
                    assert!(initial.iter().all(|&i| (693..=700).contains(&i)));
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 720);
    if let Some(folder) = std::env::var_os("OXIDE_SQUAD_FIXTURES") {
        std::fs::write(std::path::Path::new(&folder).join("target-order.bin"), data).unwrap();
    }
}

mod sites;
