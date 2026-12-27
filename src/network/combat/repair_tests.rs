use super::*;
use crate::game::mounts::weapon_mounts;
use crate::network::{buildings::construction::block_footprint, outbound::NOOP};
use crate::state::weapons::Command;

#[test]
fn initialized_repair_beams_retarget_and_snap_across_all_nine_mounts() {
    let (mut world, _) = tests::test_world();
    world.core_position = (3 << 16) | 3;
    let mut data = Vec::new();
    let walls = [
        ((20 << 16) | 16, 216, 1, 260.0),
        ((23 << 16) | 16, 217, 1, 120.0),
        ((16 << 16) | 21, 216, 1, 80.0),
        ((18 << 16) | 16, 216, 2, 112.0),
    ];
    for kind in [8, 30, 32, 58, 59, 60] {
        world.enemies.clear();
        world.tiles.clear();
        world.game_state.extras.weapons.clear();
        world.building_last_damage.clear();
        let mut u = tests::enemy_unit(42);
        u.unit_type = kind;
        u.x = 128.0;
        u.y = 128.0;
        u.team = 1;
        world.enemies.insert(42, u.clone());
        for (id, health) in [(43, 9.0), (44, 41.0)] {
            let mut victim = tests::enemy_unit(id);
            victim.team = 1;
            victim.health = health;
            world.enemies.insert(id, victim);
        }
        for (pos, block, team, hp) in walls {
            tests::insert_wall_at_team(&world, pos, block, team, hp);
            let cells = block_footprint(&world, pos, block).unwrap();
            world.tiles.get_mut(&pos).unwrap().occupied = cells;
        }
        world.building_last_damage.insert(walls[1].0, 240.0);
        for tick in 1..=360 {
            *world.game_state.simulation_time.write() = 240.0 + tick as f32;
            let manual = kind >= 58;
            // A wall directly under the builder is behind its emitters.
            let above = manual && (165..=180).contains(&tick);
            if above && tick == 165 {
                world.tiles.get_mut(&walls[0].0).unwrap().health = 110.0;
            }
            u.x = if above { 160.0 } else { 128.0 };
            u.rotation = match tick {
                _ if above => 0.0,
                1..=90 => 0.0,
                91..=130 => 40.0,
                131..=194 => 90.0,
                _ => 0.0,
            };
            world.enemies.insert(42, u.clone());
            for (id, x, y) in [
                (
                    43,
                    if (61..=120).contains(&tick) {
                        290.0
                    } else {
                        148.0
                    },
                    148.0,
                ),
                (44, 158.0, 102.0),
            ] {
                let mut v = world.enemies.get_mut(&id).unwrap();
                v.x = x;
                v.y = y;
                if tick == 142 || tick == 241 {
                    v.health = 22.0;
                }
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
            }
            let shoot = !(45..=54).contains(&tick) && !(181..=220).contains(&tick);
            let aim = match tick {
                _ if above => (160.0, 128.0),
                131..=194 => (128.0, 240.0),
                221..=250 => (248.0, 152.0),
                _ => (248.0, 128.0),
            };
            data.write_f(u.rotation).unwrap();
            data.write_bool(shoot).unwrap();
            data.write_f(aim.0).unwrap();
            data.write_f(aim.1).unwrap();
            mounts::repair::update(
                &world,
                &NOOP,
                &u,
                manual.then_some(Command {
                    aim,
                    shoot,
                    rotate: shoot,
                }),
                1.0,
            );
            let state = world.game_state.extras.weapons.get(&42).unwrap().clone();
            for w in weapon_mounts(kind).iter().filter(|w| w.repair_beam) {
                let m = state.mounts[usize::from(w.index)];
                data.write_bool(m.command.shoot).unwrap();
                data.write_bool(m.command.rotate).unwrap();
                for f in [
                    m.command.aim.0,
                    m.command.aim.1,
                    m.reload,
                    m.retarget,
                    m.rotation,
                    m.warmup,
                    m.repair_strength,
                ] {
                    data.write_f(f).unwrap();
                }
                data.write_i(m.target.unwrap_or(-1)).unwrap();
                if manual {
                    data.write_f(m.repair_end.0).unwrap();
                    data.write_f(m.repair_end.1).unwrap();
                }
            }
            if above {
                assert_eq!(world.tiles.get(&walls[0].0).unwrap().health, 110.0);
            }
            for id in [43, 44] {
                data.write_f(world.enemies.get(&id).unwrap().health)
                    .unwrap();
            }
            for (pos, _, _, _) in walls {
                data.write_f(world.tiles.get(&pos).unwrap().health).unwrap();
            }
        }
        assert_eq!(world.tiles.get(&walls[3].0).unwrap().health, 112.0);
        let healed = world.tiles.get(&walls[1].0).unwrap().health > 120.0;
        assert_eq!(healed, kind >= 58, "repair mode {kind}");
        assert_eq!(
            world.enemies.get(&43).unwrap().health > 22.0,
            kind < 58,
            "unit repair {kind}"
        );
        assert!(world.projectiles.is_empty());
    }
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("bullet-repair.bin"), data).unwrap();
    }
}
