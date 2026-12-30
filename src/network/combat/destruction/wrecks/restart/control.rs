//! Compare processor ownership on the normal death path and on a native
//! reload that retains the aircraft but has lost its transient death flag.
mod entry;
mod freight;
mod guns;
mod pilot_work;
mod pilots;
mod properties;
mod tasks;
use super::*;
use crate::{
    game::content::block_health,
    logic::{compile_for, ExecutorState, LObject, LVar, WorldView},
    network::{
        buildings::placement::after_placement,
        simulation::simulate_logic_control_leases,
        world::{DynamicTile, UnitAuthority},
    },
};

const SITE: i32 = (14 << 16) | 14;

fn instructions(tick: i32) -> Option<String> {
    let action = match tick {
        0 => "ucontrol move 33.25 29.125 0 0 0",
        6 => "ucontrol approach 24.5 9.5 6 0 0",
        13 => "ucontrol pathfind 12 29 0 0 0",
        19 => "ucontrol idle 0 0 0 0 0",
        23 => "ucontrol unbind 0 0 0 0 0",
        26 => "ucontrol move 5 5 0 0 0",
        34 => "ucontrol stop 0 0 0 0 0",
        _ => return None,
    };
    let mut ops = vec![
        "ubind plane".to_owned(),
        "set near -1".to_owned(),
        "ucontrol within 10 20 4 near 0".to_owned(),
        action.to_owned(),
    ];
    if tick != 23 {
        ops.push(format!("ucontrol flag {tick}.25 0 0 0 0"));
        ops.push("uradar ally any any distance 0 1 ally".to_owned());
        ops.push("ucontrol getBlock 14 14 kind site ground".to_owned());
    }
    ops.push("sensor owning plane @controlled".to_owned());
    ops.push("sensor owner plane @controller".to_owned());
    Some(ops.join("\n"))
}

fn issue(w: &DynamicWorld, id: i32, mode: u8, tick: i32, out: &mut Vec<u8>) {
    let Some(code) = instructions(tick) else {
        out.write_utf("").unwrap();
        return;
    };
    let elevated = mode >= 2 && tick >= 6;
    let program = compile_for(&code, elevated, false, w.game_state.simulation_version)
        .0
        .unwrap();
    let view = WorldView {
        world: w,
        processor_pos: SITE,
        out: &NOOP,
    };
    let mut exec = ExecutorState::new(program.clone(), vec![]);
    exec.privileged = elevated;
    exec.vars[program.var_index("plane").unwrap()] = LVar::new_obj("plane", LObject::Unit(id));
    assert_eq!(program.instructions.len(), code.lines().count());
    exec.run_tick(Some(&view), program.instructions.len());
    let allowed = mode < 2 || elevated;
    assert_eq!(exec.bound_unit, allowed.then_some(id));
    out.write_utf(&code).unwrap();
    out.write_bool(elevated).unwrap();
    out.write_i(exec.bound_unit.unwrap_or(-1)).unwrap();
    for name in ["near", "ally", "site", "owning", "owner"] {
        let value = program.var_index(name).map(|slot| &exec.vars[slot]);
        let number = match value {
            None => -2.,
            Some(v) if !v.isobj => v.numval,
            Some(v) => match v.objval {
                LObject::Unit(id) | LObject::Building(id) => f64::from(id),
                LObject::Null => -1.,
                _ => panic!("unexpected {name} {v:?}"),
            },
        };
        out.write_d(number).unwrap();
    }
}

fn trace(native: &[u8], id: i32, kind: i16, mode: u8, resume: bool) -> Vec<u8> {
    let mut w = load_msav_world(native, "processor flight").unwrap();
    if mode == 0 {
        kill_enemy(&w, &NOOP, id);
    }
    assert!(!w.enemies.contains_key(&id));
    let seed = 7023 + i64::from(kind) * 1000 + i64::from(mode);
    w.game_state.extras.destruction.lock().rand.set_seed(seed);
    let mut data = Vec::new();
    for tick in 0..100 {
        if resume && matches!(tick, 12 | 31) {
            w = std::sync::Arc::new(restarted(&w, "logic controller", native));
        }
        if tick == 39 {
            crate::network::buildings::construction::replacement::set_block(&w, SITE, 0, 0, 0)
                .unwrap();
            assert!(!w.base_buildings.contains_key(&SITE));
        }
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        if tick > 0 {
            simulate_logic_control_leases(&w, 1.);
            advance_destruction(&w, &NOOP, 1.);
        }
        let present = w
            .game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .any(|b| b.unit.id == id);
        data.write_bool(present).unwrap();
        if !present {
            assert!(tick > 39);
            assert!(!w.unit_orders.contains_key(&id));
            assert!(!w.game_state.extras.logic_controls.contains_key(&id));
            return data;
        }
        issue(&w, id, mode, tick, &mut data);
        let u = w.synced_units().into_iter().find(|b| b.id == id).unwrap();
        let (pos, time) = match u.authority {
            UnitAuthority::Logic {
                processor_pos,
                remaining_ticks,
                ..
            } => (processor_pos, remaining_ticks),
            _ => (-1, -1.),
        };
        let mut rng = w.game_state.extras.destruction.lock().rand.clone();
        data.write_l(rng.next_long()).unwrap();
        let owns =
            (mode == 1 || (mode > 1 && tick >= 6)) && (tick < 23 || (26..39).contains(&tick));
        assert_eq!(
            pos,
            if owns { SITE } else { -1 },
            "mode={mode}, tick={tick}"
        );
        if owns {
            let since = [0, 6, 13, 19, 26, 34]
                .into_iter()
                .rev()
                .find(|&t| tick >= t)
                .unwrap();
            assert_eq!(time, 600. - (tick - since) as f32);
            assert_eq!(u.flag, f64::from(since) + 0.25);
        }
        data.write_i(pos).unwrap();
        data.write_f(time).unwrap();
        data.write_d(u.flag).unwrap();
        for number in [
            u.x,
            u.y,
            u.velocity_x,
            u.velocity_y,
            u.rotation,
            u.elevation,
            u.health,
            u.shield,
        ] {
            data.write_f(number).unwrap();
        }
    }
    panic!("aircraft still present")
}

fn departure(kind: i16, mode: u8) -> (Vec<u8>, i32) {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    {
        let mut rules = w.wave_rules.write();
        rules.unit_cap = 100;
        rules.unit_cap_variable = false;
        rules.unit_crash_damage_multiplier = 0.;
        rules.damage_explosions = false;
        rules.env = 1;
        rules.logic_unit_control = mode != 3;
    }
    w.tiles.insert(
        SITE,
        DynamicTile {
            position: SITE,
            team: if mode == 2 { 2 } else { 1 },
            occupied: vec![SITE],
            enabled: true,
            health: block_health(432),
            block: 432,
            generation: 1,
            ..Default::default()
        },
    );
    w.tile_footprint.insert(SITE, SITE);
    after_placement(&w, SITE, &[]);
    let id = spawn_unit_world(&w, kind, 1, 80., 160., 90.).unwrap();
    spawn_unit_world(&w, 0, 1, 89., 168., 0.).unwrap();
    {
        let mut u = w.enemies.get_mut(&id).unwrap();
        u.elevation = 0.875;
        u.velocity_x = 0.53125;
        u.velocity_y = -0.125;
        u.flag = 398.5;
        if mode != 0 {
            u.health = -11.5;
        }
    }
    (save_msav_world(&w).unwrap(), id)
}

fn scenario(kind: i16, mode: u8, dir: Option<&std::path::Path>, out: &mut Vec<u8>) {
    let (native, id) = departure(kind, mode);
    let data = trace(&native, id, kind, mode, false);
    let resumed = trace(&native, id, kind, mode, true);
    assert_eq!(data.len(), resumed.len(), "type={kind}, mode={mode}");
    if let Some(i) = data.iter().zip(&resumed).position(|(a, b)| a != b) {
        panic!(
            "type={kind}, mode={mode}, checkpoint byte {i}: {} vs {}",
            data[i], resumed[i]
        );
    }
    out.write_s(kind).unwrap();
    out.write_b(mode).unwrap();
    out.write_i(id).unwrap();
    out.extend_from_slice(&data);
    if let Some(dir) = dir {
        fs::write(dir.join(format!("control-{kind}-{mode}.msav")), native).unwrap();
    }
}

#[test]
fn processors_bind_command_and_release_aircraft_through_descent() {
    let dir = std::env::var_os("OXIDE_FALL_ORDER_FIXTURES").map(PathBuf::from);
    let mut out = Vec::new();
    for kind in targets::TYPES {
        for mode in 0..4 {
            scenario(kind, mode, dir.as_deref(), &mut out);
        }
    }
    if let Some(dir) = dir {
        fs::write(dir.join("control.bin"), out).unwrap();
    }
}
