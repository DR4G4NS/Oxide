//! Horizon and Quad may drop over a second enemy independently of
//! the processor's point and trigger. Observe both weapon mounts.
use super::*;
use crate::network::{
    combat::checkpoint::replay,
    world::{DynamicTile, ProjectileHit},
};

const SITE: i32 = (22 << 16) | 10;

fn fly(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    kind: i16,
    body: i16,
    mode: i16,
) -> [usize; 5] {
    let mut world = controller_tests::processor_world();
    world.game_state.simulation_version = version;
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    let block = [216, 217, 257, 266, 257, 266][mode as usize];
    world.tiles.insert(
        SITE,
        DynamicTile {
            position: SITE,
            block,
            team: 2,
            health: 200.,
            ..Default::default()
        },
    );
    ubind_insert_unit(&world, SHOOTER, 1, kind, 0.);
    world.register_unit_group(SHOOTER);
    ubind_insert_unit(&world, TARGET, 2, body, 0.);
    world.register_unit_group(TARGET);
    for id in [kind, body, block, mode] {
        data.write_s(id).unwrap();
    }
    let mut totals = [0; 5];
    for step in 0..64 {
        // Replace a nearby router without displacing the aircraft.
        if mode == 5 && matches!(step, 54 | 56) {
            let mut tile = world.tiles.get_mut(&SITE).unwrap();
            tile.generation += 1;
            tile.team = if step == 54 { 1 } else { 2 };
        }
        let px = if (48..=58).contains(&step) {
            176. + (step as f32 - 53.) * 5.
        } else {
            80.
        };
        let speed = match step {
            0..=8 => 0.,
            9..=17 => 0.01,
            18..=26 => 0.99,
            27..=41 => 1.,
            _ => 1.2,
        };
        let (x, y, height, team) = match step {
            5..=10 | 40..=43 => (81., 80., 0., 2),
            11..=14 | 37..=39 => (82., 80., 0.25, 2),
            18..=21 => (79., 84., 0.05, 2),
            22..=23 | 44..=47 => (79., 82., 0., 1),
            28..=36 => (80. + (step - 27) as f32 * 4., 80., 0., 2),
            _ => (234., 229., 0., 2),
        };
        {
            let mut foe = world.enemies.get_mut(&TARGET).unwrap();
            (foe.x, foe.y, foe.elevation, foe.team) = (x, y, height, team);
        }
        let vx = [0., 1.25, speed, -0.55, 0.45, 1.][mode as usize];
        {
            let mut unit = world.enemies.get_mut(&SHOOTER).unwrap();
            (unit.x, unit.y, unit.elevation) = (px, 80., 1.);
            unit.velocity_x = vx;
        }
        let dt = [0.5, 1., 1.25, 2.][step % 4];
        let dx = dt * speed;
        world.game_state.extras.unit_motion.lock().insert(
            SHOOTER,
            crate::state::game_state::MotionSample {
                position: (px, 80.),
                delta: (dx, 0.),
                ..Default::default()
            },
        );
        let clear = mode == 3 && matches!(step, 6 | 9 | 11 | 18 | 41 | 52 | 60);
        let direct = (mode == 2 && step % 3 == 0) || mode == 3 && step % 5 <= 1;
        let shoot = mode == 1 || mode >= 2 && step % 4 < 2;
        let (tx, ty) = if direct { (px + 5., 80.) } else { (60., 214.) };
        for v in [dt, px, vx, dx, x, y, height, tx, ty] {
            data.write_f(v).unwrap();
        }
        data.write_b(team).unwrap();
        data.write_bool(shoot).unwrap();
        data.write_bool(clear).unwrap();
        if clear {
            issue(&view, LObject::Null, shoot);
        } else if mode == 4 {
            issue(&view, LObject::Unit(TARGET), shoot);
        } else {
            let src = format!(
                "ucontrol target {} {} {} 0 0",
                tx / 8.,
                ty / 8.,
                u8::from(shoot)
            );
            let mut state = ExecutorState::new(compile(&src).unwrap(), vec![]);
            state.bound_unit = Some(SHOOTER);
            state.run_tick(Some(&view), 1);
        }
        if matches!(step, 11 | 19 | 23 | 38 | 45 | 54) {
            replay::interrupt(&world);
            totals[4] += 1;
        }
        let shooter = world.enemies.get(&SHOOTER).unwrap().clone();
        simulate_logic_fire(&world, &NOOP, &shooter, dt);
        sample(&view, data);
        let arm = world.game_state.extras.weapons.get(&SHOOTER).unwrap();
        let selected = match arm.tracking.bomber.map(|l| l.hit) {
            None => 0,
            Some(ProjectileHit::Unit(TARGET)) => 1,
            Some(ProjectileHit::Building(SITE)) => 2,
            x => panic!("unexpected bomb target {x:?}"),
        };
        data.write_b(selected).unwrap();
        totals[0] += usize::from(selected == 1);
        totals[1] += usize::from(selected == 2);
        data.write_b(arm.mounts.len() as u8).unwrap();
        for m in &arm.mounts {
            data.write_bool(m.command.rotate).unwrap();
            data.write_bool(m.command.shoot).unwrap();
            for v in [m.command.aim.0, m.command.aim.1, m.warmup, m.reload] {
                data.write_f(v).unwrap();
            }
            data.write_i(m.shots).unwrap();
            totals[2] += usize::from(m.command.shoot && !shoot);
            if step == 63 {
                totals[3] += m.shots as usize;
            }
        }
    }
    totals
}

#[test]
fn logic_bombers_also_check_the_enemy_underneath_the_aircraft() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = vec![];
        let mut totals = [0; 5];
        for kind in [16, 23] {
            for body in [0, 5, 7, 9, 10, 56] {
                for mode in 0..6 {
                    let counts = fly(&mut data, version, kind, body, mode);
                    for (total, n) in totals.iter_mut().zip(counts) {
                        *total += n;
                    }
                }
            }
        }
        // Unit and building locks, automatic triggers, launches and JSON interruptions.
        assert_eq!(totals, [2220, 564, 1992, 180, 432], "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("logic-bombers-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
