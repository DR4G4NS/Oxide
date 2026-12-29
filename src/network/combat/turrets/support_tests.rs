mod flight;
use super::{simulate_turrets, tests::save};
use crate::game::turrets::SUPPORT;
use crate::network::{
    buildings::{
        construction::building_world_center, snapshot::encode_dynamic_tile_sync,
        turret::TurretTarget,
    },
    codec::Writes,
    combat::{
        secondary::{Owner, Shot},
        tests::{enemy_unit, test_world},
    },
    economy::should_consume_power,
    outbound::NOOP,
    world::{DynamicTile, ProjectileHit},
};
use std::collections::HashMap;

#[test]
fn tractor_and_point_defense_track_turns_hits_and_power_over_two_sync_periods() {
    let mut data = Vec::new();
    for s in SUPPORT {
        let (world, _) = test_world();
        let position = (48 << 16) | 48;
        let (x, y) = building_world_center(position, s.block);
        let tile = DynamicTile {
            position,
            block: s.block,
            health: 320.,
            team: 1,
            ..Default::default()
        };
        world.tiles.insert(position, tile);
        data.write_s(s.block).unwrap();
        {
            let mut rules = world.wave_rules.write();
            rules.block_damage_multiplier = 0.75;
            rules
                .team_rules
                .entry(1)
                .or_default()
                .block_damage_multiplier = 1.5;
            rules.unit_health_multiplier = 1.25;
        }
        let kinds = [0, 15, 15, 18, 17];
        for (i, kind) in kinds.into_iter().enumerate() {
            let mut u = enemy_unit(41 + i as i32);
            u.team = if i == 1 { 1 } else { 2 };
            u.unit_type = kind;
            u.health = 750.;
            u.shield = 6.25;
            u.elevation = if i == 0 { 0. } else { 1. };
            world.enemies.insert(u.id, u);
        }
        let ids: Vec<_> = [400., 400., 13., 133., 48., 480., 400.]
            .into_iter()
            .enumerate()
            .map(|(i, damage)| {
                Shot {
                    owner: Owner::team(if i == 0 { 1 } else { 2 }),
                    kind: if i == 1 { 7 } else { 6 },
                    at: (x, y),
                    angle: 0.,
                    speed: 1.,
                    life: 1.,
                    damage: Some(damage),
                }
                .create(&world, &NOOP)
                .unwrap()
            })
            .collect();
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        let mut fired = 0;
        for tick in 1..=720 {
            *world.game_state.simulation_time.write() = (240 + tick) as f32;
            let power = match tick {
                20..=55 | 302..=335 => 0.,
                105..=178 => 0.5,
                361..=374 => 0.02,
                430..=453 => 0.75,
                _ => 1.,
            };
            let enabled = !(200..=243).contains(&tick);
            let scale = if (247..=382).contains(&tick) {
                1.5
            } else {
                1.0
            };
            {
                let mut live = world.tiles.get_mut(&position).unwrap();
                if scale > 1. {
                    live.modifiers.apply_boost(scale, 1.5);
                }
                live.modifiers.update(1.);
                live.enabled = enabled;
            }
            let tile = world.tiles.get(&position).unwrap().clone();
            data.write_f(power).unwrap();
            data.write_f(scale).unwrap();
            data.write_bool(enabled).unwrap();
            data.write_bool(should_consume_power(&world, &tile))
                .unwrap();
            let t = tick as f32;
            let dir = if tick % 240 < 120 { 1. } else { -1. };
            let far = if (478..=519).contains(&tick) {
                340.
            } else {
                0.
            };
            for (i, (dx, dy)) in [
                (0., 0.),
                (1., 1.),
                (45. + t * 0.20, 20. * dir),
                (97. * dir, (t % 173.) - 90.),
                (-90., (t % 209.) - 108.),
            ]
            .into_iter()
            .enumerate()
            {
                let mut u = world.enemies.get_mut(&(41 + i as i32)).unwrap();
                u.x = x + dx;
                u.y = y + dy + far * 1.2;
                data.write_f(u.x).unwrap();
                data.write_f(u.y).unwrap();
            }
            for (&id, (dx, dy)) in ids.iter().zip([
                (0., 0.),
                (2., 2.),
                (70., -10.),
                (85. * dir, 0.),
                (-80., 60. * dir),
                (132., -112. + t % 210.),
                (-140., t % 215. - 110.),
            ]) {
                let px = x + dx;
                let py = y + dy + far;
                if let Some(mut p) = world.projectiles.get_mut(&id) {
                    let m = p.motion.as_mut().unwrap();
                    (m.x, m.y) = (px, py);
                }
                data.write_f(px).unwrap();
                data.write_f(py).unwrap();
            }
            let supply = HashMap::from([(position, power)]);
            crate::network::combat::contacts::begin(&world);
            simulate_turrets(&world, &NOOP, 1., &supply);
            let live = world.tiles.get(&position).unwrap().clone();
            let state = live.turret.as_deref().unwrap();
            let c = &state.control;
            let lock = match c.target {
                Some(TurretTarget::Body(ProjectileHit::Unit(id))) => id - 41,
                _ => c
                    .threat
                    .and_then(|id| ids.iter().position(|&b| b == id))
                    .map_or(-1, |idx| idx as i32),
            };
            data.write_i(lock).unwrap();
            for v in [
                state.rotation,
                live.production_progress,
                c.efficiency,
                c.potential,
            ] {
                data.write_f(v).unwrap();
            }
            if c.fired {
                fired += 1;
            }
            for id in 41..=45 {
                let u = world.enemies.get(&id).unwrap();
                for v in [u.health, u.shield, u.velocity_x, u.velocity_y] {
                    data.write_f(v).unwrap();
                }
            }
            for id in &ids {
                data.write_f(world.projectiles.get(id).map_or(-1., |p| p.damage))
                    .unwrap();
            }
            let mut rng = world.game_state.extras.destruction.lock().rand.clone();
            data.write_l(rng.next_long()).unwrap();
            if tick == 1 || tick % 90 == 0 {
                let mut body = Vec::new();
                encode_dynamic_tile_sync(&mut body, &live, &supply, Some(&world)).unwrap();
                let saved = crate::engine::save_io::write_msav_building_chunk(&live).unwrap();
                assert_eq!(body, &saved[5..]);
                assert_eq!(body.len(), if scale == 1.0 { 21 } else { 29 });
                data.write_i(body.len() as i32).unwrap();
                data.extend_from_slice(&body);
                let mut restored = DynamicTile {
                    block: s.block,
                    ..Default::default()
                };
                crate::engine::save_io::apply_msav_building_tail(
                    &mut restored,
                    &body[body.len() - 4..],
                )
                .unwrap();
                assert_eq!(restored.turret.as_ref().unwrap().rotation, state.rotation);
                assert_eq!(restored.production_progress, 0.);
            }
        }
        assert!(fired > 8, "no sustained fire from {}", s.block);
        if s.point_defense {
            assert_eq!(world.projectiles.get(&ids[0]).unwrap().damage, 400.);
            assert_eq!(world.projectiles.get(&ids[1]).unwrap().damage, 400.);
            assert!(!world.projectiles.contains_key(&ids[2]));
        } else {
            assert_eq!(world.enemies.get(&41).unwrap().shield, 6.25);
            assert_eq!(world.enemies.get(&42).unwrap().shield, 6.25);
            assert!(world.enemies.get(&43).unwrap().health < 750.);
        }
        eprintln!("support {} fired {fired}", s.block);
    }
    save("support-turrets.bin", data);
}

#[test]
fn support_rotation_rejects_malformed_data_before_mutating_the_turret() {
    let mut tile = DynamicTile {
        block: 356,
        ..Default::default()
    };
    for invalid in [&[0u8; 3][..], &f32::NAN.to_be_bytes(), &[0u8; 5]] {
        assert!(crate::engine::save_io::apply_msav_building_tail(&mut tile, invalid).is_err());
        assert!(tile.turret.is_none());
    }
}
