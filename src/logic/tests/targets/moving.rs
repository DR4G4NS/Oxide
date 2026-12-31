//! A Bullet and a Unit are both Teamc targets for LogicAI. Move the
//! bodies independently of their velocity, as happens after a collision.
use super::*;
use crate::network::{combat::checkpoint::replay, units::collision};

pub(super) fn projectile(view: &WorldView) -> i32 {
    let state = super::super::bullet::execute(
        view.world,
        "bullet mark @dagger 0 12 14 90 @crux null 12 1 1",
        true,
        LObject::Null,
    );
    let LObject::Bullet(id) = state.vars[state.program.var_index("mark").unwrap()].objval else {
        panic!("missing projectile")
    };
    id
}

fn trace_objects(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    kind: i16,
    mode: i16,
) -> [usize; 3] {
    let mut world = controller_tests::processor_world();
    world.game_state.simulation_version = version;
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    ubind_insert_unit(&world, SHOOTER, 1, kind, 0.);
    ubind_insert_unit(&world, TARGET, 2, 0, 0.);
    world.register_unit_group(SHOOTER);
    world.register_unit_group(TARGET);
    // This comparison runs the controller alone in Java. Hold the
    // weapons on cooldown on both sides so Vela does not apply slow.
    let mut arm = crate::state::weapons::Armament::new(kind);
    for mount in &mut arm.mounts {
        mount.reload = 60.;
    }
    world.game_state.extras.weapons.insert(SHOOTER, arm);
    let id = projectile(&view);
    let mut counts = [0; 3];
    let set_body = |id, x, y| {
        let mut u = world.enemies.get_mut(&id).unwrap();
        (u.x, u.y) = (x, y);
        (u.velocity_x, u.velocity_y) = (0.875, -1.125);
    };
    set_body(TARGET, 96., 112.);
    collision::sample_motion(&world, 1.);
    data.write_s(kind).unwrap();
    data.write_s(mode).unwrap();
    let mut prev = (96., 112.);
    for step in 0..32 {
        let t = step as f32 + 1.;
        let dt = match mode {
            0 => 1.,
            1 => 0.5,
            2 => 1.25,
            _ => [0.5, 1., 1.5, 0.75][step % 4],
        };
        let (x, y) = if mode == 0 {
            (80., 80.)
        } else {
            (80. + t * 0.375, 80. - t * 0.25)
        };
        let mut mark = (96. + t * 0.75, 112. - t * 0.5);
        if mode == 3 {
            mark = match step % 6 {
                0 => (340., 80.),
                1 => (100., 95.),
                2 => (98., 95.),
                3 => (99., 96.),
                _ => (101., 97.),
            };
        }
        for value in [dt, x, y, mark.0, mark.1] {
            data.write_f(value).unwrap();
        }
        set_body(SHOOTER, x, y);
        if step < 12 {
            let mut shot = world.projectiles.get_mut(&id).unwrap();
            let m = shot.motion.as_mut().unwrap();
            (m.x, m.y) = mark;
            m.delta = (mark.0 - prev.0, mark.1 - prev.1);
        } else if step == 12 {
            world.projectiles.remove(&id).unwrap();
        }
        if step < 26 {
            set_body(TARGET, mark.0, mark.1);
        } else if step == 26 {
            world.enemies.remove(&TARGET);
            world.unregister_unit_group(TARGET);
        }
        prev = mark;
        collision::sample_motion(&world, dt);
        if matches!(step, 4 | 11 | 12 | 14 | 20 | 27) {
            replay::interrupt(&world);
            let aim = world
                .game_state
                .extras
                .logic_controls
                .get(&SHOOTER)
                .unwrap()
                .aim
                .unwrap();
            assert_eq!(aim.bullet, (step < 12).then_some(id));
            assert_eq!(aim.unit, (15..26).contains(&step).then_some(TARGET));
            assert!(aim.target.is_some());
            counts[2] += 1;
        }
        sample(&view, data);
        match step {
            0 | 6 | 8 => issue(&view, LObject::Bullet(id), step != 6),
            15 | 21 | 24 => issue(&view, LObject::Unit(TARGET), step != 21),
            29 => issue(&view, LObject::Building(view.processor_pos), true),
            31 => issue(&view, LObject::Null, false),
            _ => {}
        }
        sample(&view, data);
        let shooter = world.enemies.get(&SHOOTER).unwrap().clone();
        simulate_logic_fire(&world, &NOOP, &shooter, dt);
        sample(&view, data);
        let rotation = world.enemies.get(&SHOOTER).unwrap().rotation;
        let arm = world.game_state.extras.weapons.get(&SHOOTER).unwrap();
        assert!(arm.mounts.iter().all(|m| m.shots == 0));
        let cmd = arm.mounts[0].command;
        if cmd.rotate && step < 29 {
            counts[usize::from(step >= 15)] += 1;
        }
        data.write_f(rotation).unwrap();
        data.write_bool(cmd.rotate).unwrap();
        data.write_f(cmd.aim.0).unwrap();
        data.write_f(cmd.aim.1).unwrap();
    }
    counts
}

// Let the primary weapon run through charge and beam creation with
// the target moving across the muzzle. The shoot status slows turning
// from the next unit update. This sample stops before beam damage.
fn vela(data: &mut Vec<u8>, version: SimulationVersion) -> [usize; 3] {
    use crate::network::{
        combat::mounts,
        units::{tick_unit_statuses_with_floor, StatusContainer},
    };
    let mut world = controller_tests::processor_world();
    world.game_state.simulation_version = version;
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    ubind_insert_unit(&world, SHOOTER, 1, 8, 0.);
    world.register_unit_group(SHOOTER);
    let id = projectile(&view);
    let mut prev = (144., 80.);
    let mut counts = [0; 3];
    for step in 0..64 {
        *world.game_state.simulation_time.write() = 240. + step as f32;
        mounts::advance_scheduled(&world, &NOOP, 1.);
        let mark = match step {
            0..=2 => prev,
            3..=36 => (130. - (step as f32 - 2.) * 2., 126.),
            _ => (65., 57. + (step as f32 - 37.) * 0.5),
        };
        {
            let mut shot = world.projectiles.get_mut(&id).unwrap();
            let m = shot.motion.as_mut().unwrap();
            (m.x, m.y) = mark;
            m.delta = (mark.0 - prev.0, mark.1 - prev.1);
        }
        data.write_f(mark.0).unwrap();
        data.write_f(mark.1).unwrap();
        prev = mark;
        collision::sample_motion(&world, 1.);
        if step == 0 {
            issue(&view, LObject::Bullet(id), true);
        }
        if matches!(step, 1 | 38 | 39 | 43) {
            replay::interrupt(&world);
        }
        let mut shooter = world.enemies.get(&SHOOTER).unwrap().clone();
        tick_unit_statuses_with_floor(&mut shooter, &world, 1.);
        let speed = shooter.status_aggregate().speed;
        world.enemies.insert(SHOOTER, shooter.clone());
        simulate_logic_fire(&world, &NOOP, &shooter, 1.);
        sample(&view, data);
        let rotation = world.enemies.get(&SHOOTER).unwrap().rotation;
        let arm = world.game_state.extras.weapons.get(&SHOOTER).unwrap();
        let m = &arm.mounts[0];
        for v in [
            rotation,
            speed,
            m.command.aim.0,
            m.command.aim.1,
            m.reload,
            m.warmup,
        ] {
            data.write_f(v).unwrap();
        }
        data.write_bool(m.charging).unwrap();
        data.write_bool(m.continuous.is_some()).unwrap();
        data.write_i(m.shots).unwrap();
        counts[0] += usize::from(speed < 1.);
        counts[1] += usize::from(m.charging);
        counts[2] += usize::from(m.continuous.is_some());
    }
    counts
}

#[test]
fn targetp_samples_bullets_and_displacement_at_fractional_ticks() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = vec![];
        let mut total = [0; 3];
        for kind in [0, 1, 2, 5, 6, 7, 8, 11, 12, 38, 43, 45] {
            for mode in 0..4 {
                let counts = trace_objects(&mut data, version, kind, mode);
                for (n, v) in total.iter_mut().zip(counts) {
                    *n += v;
                }
            }
        }
        assert_eq!(total, [613, 506, 288]);
        let mut live = Vec::new();
        assert_eq!(vela(&mut live, version), [63, 39, 25]);
        if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
            let name = format!("logic-vela-{}.bin", version.name());
            std::fs::write(std::path::Path::new(&dir).join(name), live).unwrap();
            let name = format!("logic-motion-{}.bin", version.name());
            std::fs::write(std::path::Path::new(&dir).join(name), data).unwrap();
        }
    }
}
