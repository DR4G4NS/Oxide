mod bombers;
mod harvest;
mod moving;
mod released;
mod reuse;
mod turns;

use super::*;
use crate::{
    compat_target::SimulationVersion,
    network::{
        codec::Writes,
        outbound::NOOP,
        simulation::logic::simulate_logic_fire,
        units::{respawn, test_session},
    },
};

const SHOOTER: i32 = 121;
const TARGET: i32 = 212;

fn sample(view: &WorldView, output: &mut Vec<u8>) {
    for access in [LAccess::Shooting, LAccess::ShootX, LAccess::ShootY] {
        let SensorValue::Num(n) = view.unit_sensor(SHOOTER, access) else {
            panic!("missing sensor")
        };
        output.write_f(n as f32).unwrap();
    }
}

fn issue(view: &WorldView, target: LObject, shoot: bool) {
    let src = format!("ucontrol targetp mark {} 0 0 0", i32::from(shoot));
    let program = crate::logic::compiler::compile_for(
        &src,
        false,
        true,
        view.world.game_state.simulation_version,
    )
    .0
    .unwrap();
    let index = program.var_index("mark").unwrap();
    let mut state = ExecutorState::new(program, vec![]);
    state.bound_unit = Some(SHOOTER);
    state.vars[index].isobj = true;
    state.vars[index].objval = target;
    state.run_tick(Some(view), 1);
}

fn trace(output: &mut Vec<u8>, version: SimulationVersion, kind: i16, ship: i16) {
    let mut world = controller_tests::processor_world();
    world.game_state.simulation_version = version;
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    ubind_insert_unit(&world, SHOOTER, 1, kind, 0.);
    world.register_unit_group(SHOOTER);
    let mut pilot = test_session(91);
    pilot.unit_id = TARGET;
    pilot.controlled_unit = crate::network::world::ControlledUnit::Core;
    pilot.velocity_x = 1.25;
    pilot.velocity_y = 0.5;
    let mut flyer = respawn::fresh_profile(&world, 2, pilot.id, TARGET, pilot.uuid.clone());
    flyer.dead = false;
    flyer.health = 50.;
    flyer.core_kind = Some(ship);
    world.players.insert(TARGET, flyer);
    world.player_sessions.insert(TARGET, pilot);
    output.write_s(kind).unwrap();
    output.write_s(ship).unwrap();
    for step in 0..18 {
        let x = if step == 2 { 1056. } else { 103. + step as f32 };
        let y = 120. - step as f32;
        if step < 6 {
            let mut target = world.players.get_mut(&TARGET).unwrap();
            (target.x, target.y) = (x, y);
        }
        if step == 6 {
            world.players.remove(&TARGET);
            world.player_sessions.remove(&TARGET);
        }
        if step == 9 {
            ubind_insert_unit(&world, TARGET + 1, 2, 0, 0.);
            world.register_unit_group(TARGET + 1);
        }
        if (9..12).contains(&step) {
            let mut target = world.enemies.get_mut(&(TARGET + 1)).unwrap();
            (target.x, target.y) = (x, y);
            (target.velocity_x, target.velocity_y) = (-1., 0.25);
        }
        if step == 12 {
            world.enemies.remove(&(TARGET + 1));
            world.unregister_unit_group(TARGET + 1);
        }
        // Interrupt a held command at both disappearance boundaries, with
        // a live moving target, and before switching to a building.
        if matches!(step, 6 | 10 | 12 | 14) {
            crate::network::combat::checkpoint::replay::interrupt(&world);
        }
        let previous = view.unit_sensor(SHOOTER, LAccess::Shooting);
        sample(&view, output);
        match step {
            0 | 4 | 5 => issue(&view, LObject::Unit(TARGET), step != 4),
            7 | 8 | 17 => issue(&view, LObject::Null, step == 7),
            9 => issue(&view, LObject::Unit(TARGET + 1), true),
            14..=16 => issue(&view, LObject::Building(view.processor_pos), step != 15),
            _ => {}
        }
        sample(&view, output);
        assert_eq!(view.unit_sensor(SHOOTER, LAccess::Shooting), previous);
        let snapshot = world.enemies.get(&SHOOTER).unwrap().clone();
        simulate_logic_fire(&world, &NOOP, &snapshot, 1.);
        sample(&view, output);
        if kind == 0 {
            let triggered = matches!(step, 0 | 1 | 3 | 5 | 6 | 9..=14 | 16);
            assert_eq!(
                view.unit_sensor(SHOOTER, LAccess::Shooting),
                SensorValue::Num(triggered.into()),
                "Dagger step {step}"
            );
        }
        output
            .write_f(world.enemies.get(&SHOOTER).unwrap().rotation)
            .unwrap();
        let weapons = world.game_state.extras.weapons.get(&SHOOTER);
        let point = weapons
            .as_ref()
            .map(|w| w.mounts[0].command)
            .unwrap_or_default();
        output.write_bool(point.rotate).unwrap();
        output.write_f(point.aim.0).unwrap();
        output.write_f(point.aim.1).unwrap();
    }
}

#[test]
fn targetp_tracks_core_ships_and_keeps_object_targets_until_replaced() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        for kind in [0, 1, 2, 5, 6, 7, 8, 11, 12, 38, 43, 45] {
            for ship in [35, 36, 37, 58, 59, 60] {
                trace(&mut data, version, kind, ship);
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
            let name = format!("logic-targets-{}.bin", version.name());
            std::fs::write(std::path::Path::new(&dir).join(name), data).unwrap();
        }
    }
}
