use super::*;
use crate::compat_target::SimulationVersion;
use crate::{
    game::{abilities::barrier, bullet_catalog::bullet_stats},
    network::{
        combat::tests::lightning_test_projectile,
        units::{collision, spawn_unit_world},
    },
};

fn floats(output: &mut Vec<u8>, values: &[f32]) {
    for &v in values {
        output.write_f(v).unwrap();
    }
}

fn rounds(
    output: &mut Vec<u8>,
    kind: i16,
    scale: f32,
    version: SimulationVersion,
) -> (usize, usize) {
    let (mut world, _) = test_world();
    world.game_state.simulation_version = version;
    world.wave_rules.write().unit_health_multiplier = scale;
    let owner = spawn_unit_world(&world, kind, 1, 160., 160., 0.).unwrap();
    let s = barrier(kind).unwrap();
    output.write_s(kind).unwrap();
    output.write_f(scale).unwrap();
    let mut absorbed = 0;
    let mut reflected = 0;
    for tick in 0..960usize {
        let dt = [1., 0.25, 2., 0.75, 1., 1.][tick % 6];
        let angle = (tick * 7 % 360) as f32;
        let reset = match tick {
            80 => Some(3.),
            560 => Some(0.),
            625 => Some(s.maximum - 0.25),
            _ => None,
        };
        {
            let mut u = world.enemies.get_mut(&owner).unwrap();
            u.rotation = angle;
            if let Some(value) = reset {
                if s.sides == 0 {
                    u.ability_data[0] = value;
                } else {
                    u.shield = value;
                }
            }
        }
        floats(output, &[dt, angle]);
        output.write_bool(reset.is_some()).unwrap();
        if let Some(v) = reset {
            output.write_f(v).unwrap();
        }
        world.projectiles.clear();
        world.game_state.extras.projectile_order.lock().clear();
        let ids = [6, 14, 17, 21, 131, 130, 6, 6];
        for (i, &bullet) in ids.iter().enumerate() {
            let id = 1100 + i as i32;
            let mut p = lightning_test_projectile(id, bullet, 0.);
            p.team = if i == 6 { 1 } else { 2 };
            let bearing = angle
                + if i == 7 {
                    0.
                } else {
                    ((tick * 17 + i * 13) % 130) as f32 - 65.
                };
            let (sn, cs) = bearing.to_radians().sin_cos();
            let radius = if i == 7 {
                if s.sides == 0 {
                    45.
                } else if tick % 5 == 0 {
                    0.
                } else {
                    s.radius * 0.45
                }
            } else if s.sides == 0 {
                33. + ((tick * 7 + i * 11) % 25) as f32
            } else {
                s.radius * (0.62 + ((tick * 17 + i * 7) % 53) as f32 / 100.)
            };
            let (sin, cos) = angle.to_radians().sin_cos();
            let cx = 160. + s.y * cos;
            let cy = 160. + s.y * sin;
            p.source_x = cx + cs * radius;
            p.source_y = cy + sn * radius;
            p.damage = if tick == 80 {
                22.
            } else if i == 4 {
                1.25
            } else {
                0.125
            };
            let stats = bullet_stats(bullet).unwrap();
            p.initialize_motion(&world, id, 0., 1., (0., 0.), stats);
            p.total_ticks = 85.;
            let m = p.motion.as_mut().unwrap();
            m.delta = if i == 7 {
                (0., 0.)
            } else {
                (-cs * 7., -sn * 7.)
            };
            m.vx = if i == 5 { 0. } else { -cs * 4. };
            m.vy = if i == 5 { 0. } else { -sn * 3. };
            m.age = 12.;
            m.just_spawned = false;
            p.remaining_ticks = p.total_ticks - m.age;
            output.write_s(bullet).unwrap();
            output.write_b(p.team).unwrap();
            floats(
                output,
                &[p.damage, m.x, m.y, m.vx, m.vy, m.delta.0, m.delta.1],
            );
            world.projectiles.insert(id, p);
        }
        advance(&world, &NOOP, dt);
        let u = world.enemies.get(&owner).unwrap();
        let state = u.ability_runtime.as_ref().unwrap();
        floats(
            output,
            &[
                u.shield,
                u.ability_data.get(s.slot as usize).copied().unwrap_or(0.),
                state.radius_scale,
            ],
        );
        output.write_bool(state.active).unwrap();
        drop(u);
        for i in 0..8 {
            let Some(p) = world.projectiles.get(&(1100 + i)) else {
                output.write_b(0).unwrap();
                absorbed += 1;
                continue;
            };
            output.write_b(p.team).unwrap();
            output.write_bool(p.shooter_id == owner).unwrap();
            let m = p.motion.unwrap();
            floats(
                output,
                &[m.x, m.y, m.vx, m.vy, m.age, p.building_multiplier()],
            );
            reflected += usize::from(p.shooter_id == owner);
        }
    }
    (absorbed, reflected)
}

fn bodies(output: &mut Vec<u8>) -> (usize, usize) {
    let (world, _) = test_world();
    world.wave_rules.write().unit_damage_multiplier = 1.5;
    let owner = spawn_unit_world(&world, 47, 1, 160., 160., 0.).unwrap();
    let mut pushed = 0;
    let mut safe = 0;
    for tick in 0..960usize {
        let kind = [0, 2, 20, 31, 46, 53, 55, 65, 66, 67, 68, 35, 64][tick % 13];
        let rot = (tick * 7 % 360) as f32;
        let team = if tick % 11 == 0 { 1 } else { 2 };
        let (s, c) = rot.to_radians().sin_cos();
        let bearing = rot + ((tick * 7) % 106) as f32 - 53.;
        let (sn, cs) = bearing.to_radians().sin_cos();
        let r = 29. + ((tick * 3) % 31) as f32;
        let x = 160. - 20. * c + r * cs;
        let y = 160. - 20. * s + r * sn;
        let dir = if tick % 2 == 0 { -8. } else { 5. };
        let mut body = unit(1400, kind, team, x - dir * cs, y - dir * sn);
        body.velocity_x = dir * cs;
        body.velocity_y = dir * sn;
        body.health = if tick % 4 == 0 { 5. } else { 17. };
        let limit = if tick % 3 == 0 { 10. } else { 2500. };
        output.write_s(kind).unwrap();
        output.write_b(team).unwrap();
        floats(
            output,
            &[
                rot,
                limit,
                x,
                y,
                body.velocity_x,
                body.velocity_y,
                body.health,
                x - body.x,
                y - body.y,
            ],
        );
        world.enemies.insert(1400, body);
        collision::sample_motion(&world, 1.);
        {
            let mut body = world.enemies.get_mut(&1400).unwrap();
            body.x = x;
            body.y = y;
        }
        collision::sample_motion(&world, 1.);
        {
            let mut u = world.enemies.get_mut(&owner).unwrap();
            u.rotation = rot;
            u.ability_data[0] = limit;
        }
        let dt = [1., 2., 0.5, 3.][tick % 4];
        output.write_f(dt).unwrap();
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(125);
        super::super::barriers::update(&world, &NOOP, owner, barrier(47).unwrap(), &[], dt);
        output
            .write_f(world.enemies.get(&owner).unwrap().ability_data[0])
            .unwrap();
        let result = world.enemies.remove(&1400);
        output.write_bool(result.is_some()).unwrap();
        if let Some((_, u)) = result {
            floats(output, &[u.x, u.y, u.velocity_x, u.velocity_y]);
            output
                .write_f(world.game_state.extras.destruction.lock().rand.next_float())
                .unwrap();
            if u.x != x || u.y != y {
                pushed += 1;
            }
        } else {
            safe += 1;
            assert!(
                world.projectiles.is_empty(),
                "a missile must leave without detonating"
            );
        }
    }
    (pushed, safe)
}

#[test]
fn unit_barriers_regenerate_intercept_reflect_push_and_remove_missiles() {
    for v in [SimulationVersion::Current, SimulationVersion::Previous] {
        trace(v);
    }
}
fn trace(version: SimulationVersion) {
    let mut data = Vec::new();
    let (mut absorbed, mut reflected) = (0, 0);
    for kind in [7, 24, 47, 66] {
        for scale in [1., 1.75] {
            let (a, b) = rounds(&mut data, kind, scale, version);
            absorbed += a;
            reflected += b;
        }
    }
    let (pushed, safe) = bodies(&mut data);
    eprintln!("absorbed={absorbed} reflected={reflected} pushed={pushed} safe={safe}");
    assert!(absorbed > 1000 && reflected > 200 && pushed > 60 && safe > 60);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("barriers-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}
