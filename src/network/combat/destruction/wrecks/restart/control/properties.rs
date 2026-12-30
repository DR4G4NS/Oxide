//! World processors address a unit object directly. They can still
//! write during the descent when a new ucontrol binding would fail.
use super::*;
use crate::network::{
    buildings::construction::replacement::set_block, outbound::capture::CapturedPackets,
    simulation::remaining::simulate_remaining, units::StatusContainer,
};
use crate::{compat_target::SimulationVersion, engine::msav_roundtrip::load_msav_world_for};

fn code(mode: u8, tick: i32) -> String {
    // Four programs also run with explicit content operands. Both profiles
    // resolve these constants, while 160.5 treats bare names as variables.
    let program = match mode {
        12 => 6,
        13 => 7,
        14 => 9,
        15 => 10,
        _ => mode,
    };
    let code = line(program, tick);
    if tick == 0 && matches!(mode, 4 | 5 | 8) {
        return format!("{code}\nsetprop @armor plane 7.25\nsetprop @speed plane 12.75");
    }
    if mode >= 12 {
        code.replace("status false ", "status false @status-")
            .replace("status true ", "status true @status-")
    } else {
        code.into()
    }
}

fn line(mode: u8, tick: i32) -> &'static str {
    match (mode, tick) {
        (0 | 4 | 6, 0) => concat!(
            "setprop @shield plane 4.75\n",
            "setprop @flag plane 45.25\n",
            "setprop @lead plane 7"
        ),
        (_, 0) => concat!(
            "ubind plane\n",
            "ucontrol stop 0 0 0 0 0\n",
            "setprop @shield plane 4.75\n",
            "setprop @flag plane 45.25\n",
            "setprop @lead plane 7"
        ),
        (0 | 2, 2) => "setprop @health plane 22.125",
        (1, 2) | (0 | 2, 16) => "setprop @health plane 0",
        (1, 6) => "setprop @health plane 8.5",
        (3, 2) => concat!(
            "setprop @x plane 13.875\n",
            "setprop @y plane 17.125\n",
            "setprop @rotation plane 74.5"
        ),
        (3, 3) => concat!(
            "setprop @team plane @crux\n",
            "setprop @velocityX plane 3.25\n",
            "setprop @velocityY plane -1.25"
        ),
        (3, 10) => "setprop @team plane 1\nsetprop @shield plane -8",
        (4 | 5, 3) => concat!(
            "setprop @armor plane 11.25\n",
            "setprop @speed plane 6.5\n",
            "setprop @status-overclock plane 0.25"
        ),
        (4 | 5, 6) => "setprop @status-burning plane 0.5\nsetprop @shield plane 0.2",
        (6 | 7, 3) => "status false overclock plane 1\nstatus false burning plane 0.5",
        (6 | 7, 9) => "status true burning plane 0\nstatus true overclock plane 0",
        (6 | 7, 11) => "status false wet plane 2\nstatus false shocked plane 1",
        (8, 2) => "setprop @health plane 0\nsetprop @health plane 22.125",
        (9, 2) => concat!(
            "setprop @shield plane 0\n",
            "status false wet plane 2\n",
            "status false shocked plane 1\n",
            "setprop @health plane 22.125"
        ),
        (10, 2) => concat!(
            "setprop @shield plane 0\n",
            "status false wet plane 2\n",
            "status false shocked plane 1"
        ),
        (11, 2) => concat!(
            "setprop @shield plane 0\n",
            "setprop @status-wet plane 2\n",
            "setprop @status-shocked plane 1"
        ),
        (9..=11, 16) => "setprop @health plane 0",
        (_, 24) => "setprop @copper plane 10000\nsetprop @flag plane 11.125",
        _ => "",
    }
}

fn write(w: &DynamicWorld, id: i32, code: &str, out: &CapturedPackets) {
    let program = compile_for(code, true, false, w.game_state.simulation_version)
        .0
        .unwrap();
    let mut exec = ExecutorState::new(program.clone(), vec![]);
    exec.privileged = true;
    exec.vars[program.var_index("plane").unwrap()] = LVar::new_obj("plane", LObject::Unit(id));
    assert_eq!(program.instructions.len(), code.lines().count());
    exec.run_tick(
        Some(&WorldView {
            world: w,
            processor_pos: SITE,
            out,
        }),
        program.instructions.len(),
    );
    simulate_remaining(w, out, 1.);
}

fn play(
    version: SimulationVersion,
    native: &[u8],
    name: &str,
    id: i32,
    mode: u8,
    reload: bool,
) -> (Vec<u8>, usize, usize) {
    let mut w = load_msav_world_for(native, name, version).unwrap();
    w.game_state
        .start_hosting(name.into(), crate::state::game_state::GameMode::Survival);
    if matches!(mode, 0 | 4 | 6 | 12) {
        kill_enemy(&w, &NOOP, id);
    }
    let mut bytes = vec![];
    let mut calls = 0;
    let mut restored = 0;
    for tick in 0..=70 {
        if reload && matches!(tick, 4 | 8 | 19 | 34) {
            w = std::sync::Arc::new(restarted(&w, name, native));
        }
        *w.game_state.simulation_time.write() = tick as f32;
        let out = CapturedPackets::default();
        if tick > 0 {
            assert!(w.game_state.is_active(), "{name} tick {tick} paused");
            simulate_logic_control_leases(&w, 1.);
            crate::network::combat::begin_unit_frame(&w, &out, 1.);
            crate::network::simulation::waves::live(&w, &out, 1.);
        }
        let instruction = code(mode, tick);
        bytes.write_utf(&instruction).unwrap();
        if !instruction.is_empty() {
            write(&w, id, &instruction, &out);
        }
        let events = out.death_sequence(id);
        calls += usize::from(events == 1 || events == 12);
        bytes.write_b(events).unwrap();
        let bodies = w.synced_units();
        bytes.write_bool(!bodies.is_empty()).unwrap();
        if bodies.is_empty() {
            continue;
        }
        assert_eq!(bodies.len(), 1);
        let u = &bodies[0];
        assert_eq!(u.id, id);
        let live = w.enemies.contains_key(&id);
        restored += usize::from(live);
        bytes
            .write_bool(!live && w.descending_controller(id).is_none())
            .unwrap();
        bytes.write_b(u.team).unwrap();
        let a = u.status_aggregate();
        for n in [
            u.health,
            u.shield,
            u.elevation,
            u.x,
            u.y,
            u.rotation,
            u.velocity_x,
            u.velocity_y,
            u.flag as f32,
            a.speed,
            a.reload,
            a.armor_override.unwrap_or(-1.),
        ] {
            bytes.write_f(n).unwrap();
        }
        for status in [1, 14, 6] {
            bytes
                .write_f(
                    u.statuses
                        .iter()
                        .find(|s| s.effect == status)
                        .map_or(0., |s| s.time),
                )
                .unwrap();
        }
        let (item, n) = stack_record(u);
        bytes.write_s(item).unwrap();
        bytes.write_i(n).unwrap();
    }
    assert!(w.synced_units().is_empty(), "{name} still active");
    (bytes, calls, restored)
}

#[test]
fn world_processor_writes_follow_the_aircraft_until_impact() {
    let dir = std::env::var_os("OXIDE_FALL_EFFECTS").map(PathBuf::from);
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (mut cases, mut calls, mut restored) = (0, 0, 0);
        let mut data = vec![];
        for kind in [15, 21, 24, 35, 52, 58] {
            for mode in 0..16 {
                let (mut w, _) = test_world();
                w.floors.fill(33);
                {
                    let mut rules = w.wave_rules.write();
                    rules.unit_cap = 100;
                    rules.waves_enabled = false;
                    rules.unit_cap_variable = false;
                    rules.unit_crash_damage_multiplier = 0.;
                    rules.damage_explosions = false;
                    rules.env = 1;
                    rules.logic_unit_control = true;
                }
                set_block(&w, SITE, 443, 1, 0).unwrap();
                let id = spawn_unit_world(&w, kind, 1, 120., 160., 90.).unwrap();
                {
                    let mut u = w.enemies.get_mut(&id).unwrap();
                    u.elevation = 0.875;
                    if matches!(mode, 8..=11 | 14 | 15) {
                        u.health = 0.125;
                    } else if !matches!(mode, 0 | 4 | 6 | 12) {
                        u.health = -11.5;
                    }
                }
                let name = format!("properties-{}-{kind}-{mode}", version.name());
                let native = save_msav_world(&w).unwrap();
                let (sample, n, m) = play(version, &native, &name, id, mode, false);
                let (resumed, k, l) = play(version, &native, &name, id, mode, true);
                assert_eq!((n, m), (k, l), "{name}");
                assert_eq!(sample.len(), resumed.len(), "{name}");
                if let Some(i) = sample.iter().zip(&resumed).position(|(a, b)| a != b) {
                    panic!("{name} resume byte {i} {} vs {}", sample[i], resumed[i]);
                }
                data.write_s(kind).unwrap();
                data.write_b(mode).unwrap();
                data.write_i(id).unwrap();
                data.extend(sample);
                cases += 1;
                calls += n;
                restored += m;
                if let Some(path) = &dir {
                    fs::write(path.join(format!("{name}.msav")), native).unwrap();
                }
            }
        }
        eprintln!(
            "Flight properties {} cases={cases} deaths={calls} active={restored}",
            version.name()
        );
        let expected = match version {
            SimulationVersion::Current => (96, 63, 156),
            SimulationVersion::Previous => (96, 58, 324),
        };
        assert_eq!((cases, calls, restored), expected);
        if let Some(path) = &dir {
            fs::write(
                path.join(format!("properties-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
