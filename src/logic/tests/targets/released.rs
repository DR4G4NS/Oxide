//! A weapon mount can outlive its controller. Exercise both the single
//! main target and independent targets until the next automatic scan.
use super::*;
use crate::{
    game::{content::unit_movement, unit_types::unit_stats},
    network::{
        combat::{aim, checkpoint::replay},
        simulation::{simulate_allied_units, simulate_logic_control_leases},
        units::collision,
        world::{DynamicTile, EnemyUnit, UnitAuthority},
    },
    state::weapons::Armament,
};

const WALL: i32 = (15 << 16) | 12;
const STEPS: usize = 24;

fn run(data: &mut Vec<u8>, version: SimulationVersion, kind: i16, mode: u8) -> [usize; 4] {
    let mut world = controller_tests::processor_world();
    world.game_state.simulation_version = version;
    *world.game_state.core_health.write() = 0.;
    let stats = unit_stats(kind).unwrap();
    if stats.water_move {
        world.floors.fill(22);
    }
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    let unit = EnemyUnit {
        id: SHOOTER,
        unit_type: kind,
        team: 1,
        entity_class: stats.entity_class,
        health: stats.health,
        move_speed: stats.speed,
        elevation: f32::from(unit_movement(kind).flying),
        x: 80.,
        y: 80.,
        rotation: 0.,
        status_effect: -1,
        ..Default::default()
    };
    world.enemies.insert(SHOOTER, unit);
    world.register_unit_group(SHOOTER);
    if kind == 34 {
        for m in &mut world.enemies.get_mut(&SHOOTER).unwrap().navanax_lasers {
            m.reload = 90.;
        }
    }
    let mut arm = Armament::new(kind);
    for m in &mut arm.mounts {
        m.reload = 90.;
    }
    world.game_state.extras.weapons.insert(SHOOTER, arm);
    let wall = |team| {
        world.tiles.insert(
            WALL,
            DynamicTile {
                position: WALL,
                block: 216,
                generation: crate::network::world::next_building_generation(),
                team,
                health: 320.,
                ..Default::default()
            },
        );
    };
    let target = match mode {
        0..=3 | 9 => {
            ubind_insert_unit(&world, TARGET, if mode == 3 { 1 } else { 2 }, 0, 0.);
            world.register_unit_group(TARGET);
            let mut t = world.enemies.get_mut(&TARGET).unwrap();
            (t.x, t.y) = (96., 112.);
            LObject::Unit(TARGET)
        }
        4 | 5 | 10 | 11 => {
            wall(2);
            LObject::Building(WALL)
        }
        6 | 7 => LObject::Bullet(moving::projectile(&view)),
        8 => LObject::Null,
        _ => unreachable!(),
    };
    collision::sample_motion(&world, 1.);
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    let mut totals = [0; 4];
    let mut prev = (96., 112.);
    for step in 0..STEPS {
        let dt = if mode == 1 {
            [0.5, 1.25, 1., 0.5][step % 4]
        } else {
            1.
        };
        let t = step as f32;
        let p = match mode {
            9 if step == 5 => (230., 226.),
            0 | 3 => prev,
            _ => (96. + 0.625 * t, 112. - 0.25 * t),
        };
        data.write_f(dt).unwrap();
        data.write_f(p.0).unwrap();
        data.write_f(p.1).unwrap();
        match target {
            LObject::Unit(_) if mode == 2 && step == 5 => {
                world.enemies.remove(&TARGET).unwrap();
                world.unregister_unit_group(TARGET);
            }
            LObject::Unit(_) => {
                if let Some(mut u) = world.enemies.get_mut(&TARGET) {
                    (u.x, u.y) = p;
                }
            }
            LObject::Building(_) if matches!((mode, step), (5 | 10, 5) | (11, 1)) => {
                wall(if mode == 5 { 1 } else { 2 });
            }
            LObject::Bullet(id) => {
                let mut bullet = world.projectiles.get_mut(&id).unwrap();
                if mode == 7 {
                    bullet.team = 1;
                }
                let m = bullet.motion.as_mut().unwrap();
                (m.x, m.y) = p;
                m.delta = (p.0 - prev.0, p.1 - prev.1);
            }
            _ => (),
        }
        prev = p;
        collision::sample_motion(&world, dt);
        world.game_state.extras.destruction.lock().rand = crate::engine::arc_rand::ArcRand::new(1);
        if step == 0 {
            if mode == 8 {
                controller_tests::issue(&view, SHOOTER, "ucontrol target 12 14 1 0 0");
            } else {
                issue(&view, target.clone(), true);
            }
        }
        if step == 2 {
            controller_tests::issue(&view, SHOOTER, "ucontrol unbind 0 0 0 0 0");
        }
        *world.game_state.simulation_time.write() += dt;
        simulate_logic_control_leases(&world, dt);
        simulate_allied_units(&world, &NOOP, dt);
        // BuilderAI owns the normal slot on the Erekir core ship.
        let body = world.enemies.get(&SHOOTER).unwrap().clone();
        if body.authority == UnitAuthority::DefaultAi {
            assert!(crate::network::simulation::units::builder::autonomous(
                &world, &NOOP, &body, dt
            ));
        }
        if kind == 34 {
            crate::network::combat::mounts::plasma::update(&world, &NOOP, dt);
        }
        if matches!(step, 0 | 2 | 6 | 13) {
            replay::interrupt(&world);
        }
        let u = world.enemies.get(&SHOOTER).unwrap().clone();
        assert_eq!(matches!(u.authority, UnitAuthority::Logic { .. }), step < 2);
        let firing = aim::firing(&world, &u, None);
        let point = aim::focus(&world, SHOOTER, None);
        data.write_bool(firing).unwrap();
        for v in [u.x, u.y, u.rotation, point.0, point.1] {
            data.write_f(v).unwrap();
        }
        totals[0] += 1;
        totals[1] += usize::from(firing);
        totals[2] += usize::from(firing && step >= 2);
        let arm = world.game_state.extras.weapons.get(&SHOOTER).unwrap();
        data.write_b(arm.mounts.len() as u8).unwrap();
        for m in &arm.mounts {
            data.write_bool(m.command.shoot).unwrap();
            data.write_bool(m.command.rotate).unwrap();
            for v in [m.command.aim.0, m.command.aim.1, m.rotation, m.warmup] {
                data.write_f(v).unwrap();
            }
            totals[3] += 1;
        }
    }
    totals
}

#[test]
fn independent_mounts_track_released_logic_targets() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut totals = [0; 4];
        let mut data = Vec::new();
        for kind in [
            0, 12, 13, 14, 17, 18, 19, 22, 25, 26, 27, 28, 30, 31, 32, 33, 34, 41, 44, 45, 52, 54,
            59,
        ] {
            for mode in 0..12 {
                let sample = run(&mut data, version, kind, mode);
                for (n, extra) in totals.iter_mut().zip(sample) {
                    *n += extra;
                }
            }
        }
        assert_eq!(totals, [6624, 2936, 2432, 25056], "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("released-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
