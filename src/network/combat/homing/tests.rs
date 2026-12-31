use super::*;
use crate::{
    game::content::block_health,
    network::{
        codec::Writes,
        combat::tests::{enemy_unit, insert_wall_at_team, lightning_test_projectile, test_world},
        world::{register_team_core, TeamCore},
    },
};

fn layout(world: &DynamicWorld, layout: usize, data: &mut Vec<u8>) {
    let mut walls = [
        (2, 216, 12, 12),
        (2, 216, 12, 18),
        (2, 217, 18, 18),
        (2, 349, 26, 15),
        (2, 339, 28, 26),
        (2, 250, 21, 10),
        (3, 216, 16, 23),
        (3, 216, 11, 24),
        (1, 216, 15, 15),
        (1, 217, 25, 23),
        (0, 216, 6, 16),
    ];
    // A built core has a generation like every placed block. Also
    // exercise a pre-existing core stored only in the team registry.
    let native = layout >= 4;
    if native {
        walls[..5].rotate_right(1);
    }
    data.write_b(walls.len() as u8).unwrap();
    for (i, (team, block, x, y)) in walls.into_iter().enumerate() {
        let position = x << 16 | y;
        let max_health = block_health(block);
        let health = if team == 1 && (layout & 1 != 0 || block == 217) {
            max_health - 1.
        } else {
            max_health
        };
        data.write_i(position).unwrap();
        data.write_s(block).unwrap();
        data.write_b(team).unwrap();
        data.write_f(health).unwrap();
        if block == 339 {
            register_team_core(
                world,
                team,
                TeamCore {
                    position,
                    block,
                    health,
                    max_health,
                },
            );
        }
        if block != 339 || !native {
            insert_wall_at_team(world, position, block, team, health);
            world.tiles.get_mut(&position).unwrap().generation = i as u64 + 1;
        }
    }
    let units = [
        (2, 0, 96., 120.),
        (2, 0, 144., 120.),
        (2, 15, 120., 136.),
        (2, 8, 112., 224.),
        (3, 1, 180., 156.),
        (1, 0, 120., 117.),
        (3, 15, 104., 216.),
        (2, 17, 236., 225.),
        (0, 0, 58., 124.),
        (2, 0, 105., 132.),
        (2, 0, 225., 79.),
        (2, 0, 94., 74.),
    ];
    let n = [0, 0, 2, units.len()][layout % 4];
    data.write_b(n as u8).unwrap();
    for (i, &(team, kind, x, y)) in units[..n].iter().enumerate() {
        let id = 301 - i as i32;
        let mut u = enemy_unit(id);
        u.team = team;
        u.unit_type = kind;
        u.x = x;
        u.y = y;
        u.elevation = if kind == 15 || kind == 17 { 1. } else { 0. };
        data.write_b(team).unwrap();
        data.write_s(kind).unwrap();
        for value in [x, y, u.elevation] {
            data.write_f(value).unwrap();
        }
        world.enemies.insert(id, u);
        world.register_unit_group(id);
    }
}

fn shot(x: f32, y: f32, range: f32, mask: u8) -> Projectile {
    let mut p = lightning_test_projectile(0, 67, 0.);
    p.source_x = 61.;
    p.source_y = 35.;
    p.aim_x = x;
    p.aim_y = y;
    p.homing_range = range;
    p.homing_power = 9.;
    p.heals = mask & 1 != 0;
    p.collides_air = mask % 6 < 4;
    p.collides_ground = !matches!(mask % 6, 2 | 3);
    if mask >= 6 {
        p.collided.push(ProjectileHit::Building((12 << 16) | 12));
        p.collided.push(ProjectileHit::Building((18 << 16) | 18));
        p.collided.push(ProjectileHit::Unit(301));
    }
    p
}

// The JAR turns a bullet from a known bearing toward the point found by Rust.
#[test]
fn homing_seeks_discovered_targets_and_obeys_aim_and_impact_history() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut count = 0;
        let mut locked = 0;
        for scene in 0..8 {
            let (mut world, _) = test_world();
            world.core_position = -1;
            world.game_state.simulation_version = version;
            layout(&world, scene, &mut data);
            for mode in 0..5 {
                {
                    let mut r = world.wave_rules.write();
                    r.pvp = true;
                    r.fog = matches!(mode, 1 | 2);
                    r.static_fog = mode == 1;
                    r.core_capture = mode == 3;
                    r.limit_map_area = mode == 4;
                    r.limit_x = 19;
                    r.limit_y = 7;
                    r.limit_width = 18;
                    r.limit_height = 30;
                }
                let view = FlightIndex::default();
                for (x, y) in [
                    (96., 120.),
                    (120., 120.),
                    (149., 152.),
                    (152., 144.),
                    (128., 184.),
                    (48., 130.),
                    (60., 94.),
                    (206., 192.),
                    (216., 218.),
                    (168., 80.),
                    (211., 78.),
                    (-1., -1.),
                ] {
                    for range in [15., 24., 50., 80.] {
                        for mask in 0..12 {
                            let p = shot(x, y, range, mask);
                            let target = aim(&world, &view, &p, 1.);
                            data.write_b(mode).unwrap();
                            for value in [x, y, range] {
                                data.write_f(value).unwrap();
                            }
                            data.write_b(mask).unwrap();
                            data.write_bool(target.is_some()).unwrap();
                            if let Some((a, b)) = target {
                                data.write_f(a).unwrap();
                                data.write_f(b).unwrap();
                                locked += 1;
                            }
                            count += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(count, 23040);
        assert_eq!(
            locked,
            if version == SimulationVersion::Current {
                11664
            } else {
                10796
            }
        );
        if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("homing-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

// Check full, damaged and almost-full cores, including a non-primary
// core that must not silently redirect the repair to the main spawn.
#[test]
fn allied_projectiles_repair_the_contacted_core_and_ignore_a_full_core() {
    use crate::network::{
        combat::{
            secondary::{Owner, Shot},
            simulate_projectiles,
        },
        outbound::NOOP,
        world::team_core_snapshot,
    };
    let mut data = Vec::new();
    let mut healed = 0;
    let mut stopped = 0;
    for block in 339..=344 {
        let max_health = block_health(block);
        for kind in [14, 16, 37, 38, 39, 51, 53, 57] {
            for secondary in [false, true] {
                for health in [max_health, 0.5 * max_health, max_health - 1.] {
                    let (mut w, _) = test_world();
                    w.core_max_health = max_health;
                    let mut core = TeamCore {
                        position: w.core_position,
                        block,
                        health,
                        max_health,
                    };
                    if secondary {
                        register_team_core(
                            &w,
                            1,
                            TeamCore {
                                health: max_health - 10.,
                                ..core
                            },
                        );
                        core.position = (11 << 16) | 11;
                    }
                    register_team_core(&w, 1, core);
                    let primary = if secondary { max_health - 10. } else { health };
                    *w.game_state.core_health.write() = primary;
                    let at = crate::network::buildings::construction::building_world_center(
                        core.position,
                        block,
                    );
                    let x = at.0
                        - if kind == 16 {
                            0.
                        } else {
                            f32::from(block_stats(block).size) * 4. + 0.5
                        };
                    let id = Shot {
                        owner: Owner::team(1),
                        kind,
                        at: (x, at.1),
                        angle: 0.,
                        speed: 1.,
                        life: 1.,
                        damage: Some(16.),
                    }
                    .create(&w, &NOOP)
                    .unwrap();
                    data.write_s(block).unwrap();
                    data.write_s(kind).unwrap();
                    data.write_bool(secondary).unwrap();
                    data.write_f(health).unwrap();
                    data.write_f(x).unwrap();
                    data.write_f(at.1).unwrap();
                    let mut after = health;
                    for _ in 0..4 {
                        simulate_projectiles(&w, &NOOP, 1.);
                        let cores = team_core_snapshot(&w, 1);
                        after = cores.last().unwrap().health;
                        assert_eq!(*w.game_state.core_health.read(), cores[0].health);
                        if secondary {
                            assert_eq!(cores[0].health, primary);
                        }
                        data.write_f(after).unwrap();
                        data.write_bool(w.projectiles.contains_key(&id)).unwrap();
                    }
                    stopped += usize::from(!w.projectiles.contains_key(&id));
                    if after > health {
                        healed += 1;
                    }
                }
            }
        }
    }
    assert_eq!((healed, stopped), (192, 168));
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("core-heals.bin"), data).unwrap();
    }
}

#[test]
fn projectile_repairs_reach_building_edges_except_privileged_blocks() {
    use crate::network::{
        buildings::construction::building_world_center,
        combat::{damage::apply_splash_building_heal_for_team, targeting::structure},
        outbound::NOOP,
    };
    let mut data = Vec::new();
    let mut healed = 0;
    for block in [216, 217, 245, 443, 339, 340, 341, 342, 343, 344] {
        let maximum = block_health(block);
        let half = f32::from(block_stats(block).size) * 4.;
        data.write_s(block).unwrap();
        for kind in [40, 52, 57, 60] {
            let bullet = crate::game::bullet_catalog::bullet_stats(kind).unwrap();
            let r = bullet.splash_damage_radius;
            let edge = r + half;
            for initial in [maximum, maximum - 0.0005, maximum - 1., maximum * 0.5] {
                for (dx, dy) in [
                    (0., 0.),
                    (r, 0.),
                    (edge - 0.125, 0.),
                    (0., -edge),
                    (edge + 0.125, 0.),
                    (edge * 0.7, edge * 0.7),
                    (-edge * 0.71, edge * 0.71),
                ] {
                    let (mut world, _) = test_world();
                    let pos = world.core_position;
                    let site = if (339..=344).contains(&block) {
                        world.core_max_health = maximum;
                        *world.game_state.core_health.write() = initial;
                        register_team_core(
                            &world,
                            1,
                            TeamCore {
                                position: pos,
                                block,
                                health: initial,
                                max_health: maximum,
                            },
                        );
                        ProjectileHit::Core(1, pos)
                    } else {
                        world.core_position = -1;
                        insert_wall_at_team(&world, pos, block, 1, initial);
                        ProjectileHit::Building(pos)
                    };
                    world.heal_suppression.insert(pos, 1000.);
                    let (x, y) = building_world_center(pos, block);
                    let changed = apply_splash_building_heal_for_team(
                        &world,
                        &NOOP,
                        1,
                        x + dx,
                        y + dy,
                        r,
                        bullet.heal_percent,
                    );
                    let after = structure(&world, site).unwrap().health;
                    assert_eq!(changed, after > initial);
                    healed += usize::from(changed);
                    data.write_s(kind).unwrap();
                    for v in [x + dx, y + dy, initial, after] {
                        data.write_f(v).unwrap();
                    }
                }
            }
        }
    }
    assert_eq!(healed, 288);
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("blast-heals.bin"), data).unwrap();
    }
}

#[test]
fn following_round_passes_a_destroyed_wall_a_switched_core_and_a_finished_repair() {
    use crate::network::{
        combat::{
            secondary::{Owner, Shot},
            simulate_projectiles,
        },
        outbound::NOOP,
        world::team_core_snapshot,
    };
    let mut data = Vec::new();
    for (block, side, kind) in [
        (216, 2, 67),
        (216, 2, 6),
        (339, 2, 6),
        (245, 1, 37),
        (339, 1, 37),
    ] {
        let (mut world, _) = test_world();
        let pos = world.core_position;
        let max_health = block_health(block);
        let health = if side == 1 { max_health - 1. } else { 1. };
        world.wave_rules.write().core_capture = true;
        if block == 339 {
            world.core_max_health = max_health;
            world.core_position = if side == 1 { pos } else { -1 };
            *world.game_state.core_health.write() = health;
            register_team_core(
                &world,
                side,
                TeamCore {
                    position: pos,
                    block,
                    health,
                    max_health,
                },
            );
        } else {
            world.core_position = -1;
            insert_wall_at_team(&world, pos, block, side, health);
            world.heal_suppression.insert(pos, 1000.);
        }
        let fire = || {
            Shot {
                owner: Owner::team(1),
                kind,
                at: (160., 160.),
                angle: 0.,
                speed: 1.,
                life: 1.,
                damage: Some(30.),
            }
            .create(&world, &NOOP)
            .unwrap()
        };
        let first = fire();
        let second = fire();
        assert!(simulate_projectiles(&world, &NOOP, 1.));
        assert!(!world.projectiles.contains_key(&first));
        let flying = world.projectiles.contains_key(&second);
        assert_eq!(flying, kind != 67, "block={block},team={side}");
        data.write_s(block).unwrap();
        data.write_b(side).unwrap();
        data.write_s(kind).unwrap();
        data.write_f(health).unwrap();
        data.write_bool(flying).unwrap();
        if kind == 67 {
            // Gamma's zero building multiplier leaves both shots blocked.
            assert_eq!(world.tiles.get(&pos).unwrap().health, health);
            data.write_s(i16::from(side)).unwrap();
            data.write_f(health).unwrap();
        } else if block == 339 {
            let captured = team_core_snapshot(&world, 1);
            assert_eq!(captured.len(), 1);
            assert_eq!(captured[0].health, max_health);
            data.write_s(1).unwrap();
            data.write_f(captured[0].health).unwrap();
        } else if side == 1 {
            let hp = world.tiles.get(&pos).unwrap().health;
            assert_eq!(hp, max_health);
            data.write_s(i16::from(side)).unwrap();
            data.write_f(hp).unwrap();
        } else {
            assert!(world.tiles.get(&pos).is_none_or(|t| t.block == 0));
            data.write_s(-1).unwrap();
            data.write_f(0.).unwrap();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("paired-shots.bin"), data).unwrap();
    }
}
