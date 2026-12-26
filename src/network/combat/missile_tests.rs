//! Exercise the complete TimedKillUnit update, including movement on the
//! creation tick and the tick at which a missile expires.
use super::{
    projectiles::spawn_launcher_unit, tests::test_world, unit_combat::simulate_missile_units,
};
use crate::{
    game::unit_types::unit_missile_spec,
    network::{codec::Writes, outbound::NOOP, units::spawn_unit_world},
};

#[test]
fn launched_missiles_follow_moving_aim_until_expiry_or_shooter_loss() {
    let mut bytes = Vec::new();
    let mut frames = 0;
    let mut routes = 0;
    for bullet in [92, 104, 106, 186, 189, 192, 194] {
        for (scenario, angle) in [339.6875, 61.5, 252.375, 3.25].into_iter().enumerate() {
            let (mut world, _) = test_world();
            world.width = 128;
            world.height = 128;
            world.floors = vec![33; 128 * 128];
            world.overlays = vec![0; 128 * 128];
            world.base_blocks = vec![0; 128 * 128];
            world.base_centers = vec![false; 128 * 128];
            world.core_position = -1;
            let owner = spawn_unit_world(&world, 45, 2, 500., 500., angle).unwrap();
            let id = spawn_launcher_unit(
                &world,
                bullet,
                2,
                (scenario != 0).then_some(owner),
                None,
                512.,
                512.,
                angle,
            )
            .unwrap();
            let kind = world.enemies.get(&id).unwrap().unit_type;
            let spec = unit_missile_spec(kind).unwrap();
            bytes.write_s(bullet).unwrap();
            bytes.write_s(kind).unwrap();
            bytes.write_i(id).unwrap();
            bytes.write_f(angle).unwrap();
            bytes.write_b(scenario as u8).unwrap();
            let mut age = 0.;
            let mut step = 0;
            loop {
                step += 1;
                let dt = if scenario == 3 {
                    [0.5, 1.25, 0.75, 1.][step % 4]
                } else {
                    1.
                };
                let aim = match scenario {
                    0 | 1 => (980., 200.),
                    _ => (
                        200. + (step % 191) as f32 * 3.,
                        900. - (step % 97) as f32 * 6.,
                    ),
                };
                if scenario == 2 && step == 32 {
                    world.enemies.remove(&owner);
                    world.unregister_unit_group(owner);
                }
                world.weapon_aims.insert((false, owner), aim);
                age += dt;
                *world.game_state.simulation_time.write() = 240. + age;
                assert!(simulate_missile_units(&world, &NOOP, dt));
                frames += 1;
                bytes.write_f(dt).unwrap();
                bytes.write_f(aim.0).unwrap();
                bytes.write_f(aim.1).unwrap();
                let body = world.enemies.get(&id);
                assert_eq!(
                    body.is_some(),
                    age < spec.lifetime,
                    "missile={kind} age={age}"
                );
                bytes.write_b(u8::from(body.is_some())).unwrap();
                let Some(m) = body else { break };
                for field in [
                    m.x,
                    m.y,
                    m.velocity_x,
                    m.velocity_y,
                    m.rotation,
                    spec.lifetime - m.missile_time,
                ] {
                    assert!(field.is_finite());
                    bytes.write_f(field).unwrap();
                }
            }
            routes += 1;
        }
    }
    assert_eq!((routes, frames), (28, 6130));
    eprintln!("Missile flights routes={routes} frames={frames}");
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("missiles.bin"), bytes).unwrap();
    }
}
