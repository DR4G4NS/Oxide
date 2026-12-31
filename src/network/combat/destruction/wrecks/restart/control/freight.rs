//! LExecutor can still act on a reference while the aircraft remains
//! in the unit group. A controller lease and a world-processor write
//! have different admission rules after an ordinary death.
use super::*;
use crate::network::{
    buildings::construction::{effective_block, replacement::set_block},
    outbound::capture::CapturedPackets,
};
const HOME: i32 = (15 << 16) | 20;

fn op(mode: u8, tick: i32) -> Option<&'static str> {
    match (mode, tick) {
        (0 | 3, 0) => Some("ubind plane\nucontrol payTake 1 0 0 0 0"),
        (1, 0) => Some("ubind plane\nucontrol payTake 0 0 0 0 0"),
        (0 | 1 | 3, 1..=3) => Some("ubind plane\nucontrol payDrop 0 0 0 0 0"),
        (2 | 4, 0 | 7) => Some("setprop @payloadType plane @copper-wall"),
        (2 | 4, 2) => Some("setprop @payloadType plane @dagger"),
        (2 | 4, 3..=5) => Some("setprop @payloadType plane null"),
        _ => None,
    }
}

pub(super) fn act(w: &DynamicWorld, id: i32, code: &str, data: &mut Vec<u8>) -> usize {
    let elevated = code.starts_with("setprop");
    let compiled = compile_for(code, elevated, false, w.game_state.simulation_version)
        .0
        .unwrap();
    assert_eq!(compiled.instructions.len(), code.lines().count());
    let out = CapturedPackets::default();
    let view = WorldView {
        world: w,
        processor_pos: SITE,
        out: &out,
    };
    let mut exec = ExecutorState::new(compiled.clone(), vec![]);
    exec.privileged = elevated;
    exec.vars[compiled.var_index("plane").unwrap()] = LVar::new_obj("plane", LObject::Unit(id));
    exec.run_tick(Some(&view), compiled.instructions.len());
    let packets = out.0.into_inner();
    data.write_b(packets.len() as u8).unwrap();
    for packet in &packets {
        data.write_us(packet.len() as u16).unwrap();
        data.extend_from_slice(packet);
    }
    packets.len()
}

fn play(
    native: &[u8],
    name: &str,
    id: i32,
    seq: i32,
    mode: u8,
    reload: bool,
) -> (Vec<u8>, usize, usize) {
    let mut w = load_msav_world(native, name).unwrap();
    if mode >= 3 {
        kill_enemy(&w, &NOOP, id);
    }
    assert!(!w.enemies.contains_key(&id));
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(9811 + i64::from(seq));
    let mut data = Vec::new();
    let mut sent = 0;
    let mut cargo = 0;
    for tick in 0..=49 {
        if reload && matches!(tick, 1 | 3 | 9 | 39) {
            w = std::sync::Arc::new(restarted(&w, name, native));
        }
        let clock = 1000 * (seq + 1) + tick + if tick == 0 { 0 } else { 88 };
        *w.game_state.simulation_time.write() = clock as f32;
        if tick != 0 {
            simulate_logic_control_leases(&w, 1.);
            advance_destruction(&w, &NOOP, 1.);
        }
        let code = op(mode, tick).unwrap_or_default();
        data.write_utf(code).unwrap();
        if !code.is_empty() {
            sent += act(&w, id, code, &mut data);
        }
        let units = w.synced_units();
        let actor = units.iter().find(|u| u.id == id);
        assert_eq!(actor.is_some(), tick < 49, "{name} at {tick}");
        data.write_s(units.len() as i16).unwrap();
        data.write_s(effective_block(&w, HOME)).unwrap();
        if let Some(u) = actor {
            data.write_bool(matches!(u.authority, UnitAuthority::Logic { .. }))
                .unwrap();
            for v in [u.health, u.elevation, u.x, u.y] {
                data.write_f(v).unwrap();
            }
            let last = w
                .game_state
                .extras
                .logic_transfer_times
                .get(&id)
                .map_or(0., |v| *v);
            data.write_f(last as f32).unwrap();
            data.write_b(u.payloads.len() as u8).unwrap();
            cargo += usize::from(!u.payloads.is_empty());
            for payload in &u.payloads {
                let kind = match payload {
                    CarriedPayload::Build(b) => b.tile.block,
                    CarriedPayload::Unit(passenger) => -1 - passenger.unit_type,
                };
                data.write_s(kind).unwrap();
            }
        }
    }
    (data, sent, cargo)
}

#[test]
fn falling_carriers_observe_logic_transfer_clocks_and_privileged_cargo_changes() {
    let dir = std::env::var_os("OXIDE_FALL_FREIGHT").map(PathBuf::from);
    let mut seq = 0;
    let mut calls = 0;
    let mut carried = 0;
    let mut data = Vec::new();
    for kind in [15, 22, 23, 24, 52, 54, 58, 59, 60] {
        for mode in 0..5 {
            let (mut w, _) = test_world();
            w.floors.fill(33);
            {
                let mut r = w.wave_rules.write();
                r.unit_cap = 100;
                r.unit_cap_variable = false;
                r.unit_crash_damage_multiplier = 0.;
                r.damage_explosions = false;
                r.env = 1;
                r.logic_unit_control = true;
                r.enemy_core_build_radius = 0.;
            }
            set_block(&w, SITE, 432, 1, 0).unwrap();
            if mode == 1 {
                set_block(&w, HOME, 216, 1, 0).unwrap();
            }
            let id = spawn_unit_world(&w, kind, 1, 120., 160., 90.).unwrap();
            {
                let mut body = w.enemies.get_mut(&id).unwrap();
                body.elevation = 0.875;
                if mode < 3 {
                    body.health = -11.5;
                }
            }
            if matches!(mode, 0 | 3) {
                spawn_unit_world(&w, 0, 1, 125., 160., 0.).unwrap();
            }
            let name = format!("freight-{kind}-{mode}");
            let native = save_msav_world(&w).unwrap();
            let (bytes, n, m) = play(&native, &name, id, seq, mode, false);
            let (resumed, n2, m2) = play(&native, &name, id, seq, mode, true);
            assert_eq!((n, m), (n2, m2), "{name}");
            assert_eq!(bytes.len(), resumed.len(), "{name}");
            if let Some(i) = bytes.iter().zip(&resumed).position(|(a, b)| a != b) {
                panic!(
                    "{name} checkpoint byte {i} changed from {} to {}",
                    bytes[i], resumed[i]
                );
            }
            calls += n;
            carried += m;
            data.write_s(kind).unwrap();
            data.write_b(mode).unwrap();
            data.write_i(id).unwrap();
            data.extend(bytes);
            if let Some(path) = &dir {
                fs::write(path.join(format!("{name}.msav")), native).unwrap();
            }
            seq += 1;
        }
    }
    eprintln!("Falling freight cases={seq} calls={calls} held={carried}");
    assert_eq!((seq, calls, carried), (45, 26, 756));
    if let Some(path) = dir {
        fs::write(path.join("freight.bin"), data).unwrap();
    }
}
