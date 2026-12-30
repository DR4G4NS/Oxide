//! A negative-health unit without the transient death flag is still
//! registered when a processor selects the conveyor beneath it. During
//! transit it is a passenger, with no second copy in the descent group.
use super::*;
use crate::network::buildings::{construction::replacement::set_block, payload_conveyor};
const HOME: i32 = (15 << 16) | 20;

fn transfer(
    name: &str,
    native: &[u8],
    id: i32,
    mode: u8,
    start: i32,
    resume: bool,
) -> (Vec<u8>, usize, usize) {
    let mut w = load_msav_world(native, name).unwrap();
    // The AI wobble phase uses ID modulo ten. Reserve the same next
    // ID on both engines before LogicAI allocates its coordinate target.
    // Posted control selection then renumbers the passenger.
    w.next_enemy_id
        .store(start, std::sync::atomic::Ordering::Relaxed);
    if mode == 2 {
        kill_enemy(&w, &NOOP, id);
    }
    let mut bytes = Vec::new();
    let mut held = 0;
    let mut returned = 0;
    let mut ride = None;
    for tick in 0..=110 {
        if mode == 3 && tick == 9 {
            // A native save embeds the body in the building. Its old group
            // slot and transient controller state are absent on both reads.
            let saved = save_msav_world(&w).unwrap();
            if !resume {
                if let Some(root) = std::env::var_os("OXIDE_FALL_FREIGHT") {
                    fs::write(
                        PathBuf::from(root).join(format!("{name}.ride.msav")),
                        &saved,
                    )
                    .unwrap();
                }
            }
            w = load_msav_world(&saved, name).unwrap();
            assert!(w.synced_units().is_empty());
            ride = Some(saved);
        }
        if resume && matches!(tick, 9 | 24 | 42 | 61 | 78) {
            w = std::sync::Arc::new(restarted(&w, name, ride.as_deref().unwrap_or(native)));
        }
        let time = 275. + tick as f32;
        *w.game_state.simulation_time.write() = time;
        if tick > 0 {
            simulate_logic_control_leases(&w, 1.);
            advance_destruction(&w, &NOOP, 1.);
        }
        let instruction = if tick == if matches!(mode, 1 | 3) { 6 } else { 0 } {
            "ubind plane\nucontrol payEnter 0 0 0 0 0"
        } else {
            ""
        };
        bytes.write_utf(instruction).unwrap();
        if !instruction.is_empty() {
            super::freight::act(&w, id, instruction, &mut bytes);
        }
        w.game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(6510 + i64::from(tick));
        payload_conveyor::advance(&w, &NOOP, 1.);
        let passenger = w
            .tiles
            .get(&HOME)
            .and_then(|t| t.payload.as_deref().cloned());
        let units = w.synced_units();
        assert!(units.len() + usize::from(passenger.is_some()) <= 1);
        let (status, body) = if let Some(CarriedPayload::Unit(u)) = passenger {
            if mode != 3 || tick < 9 {
                assert_eq!(u.id, start + 1);
            }
            held += 1;
            (2, Some(u))
        } else if let Some(u) = units.into_iter().next() {
            if (mode == 3 && tick >= 9) || u.id != id {
                returned += 1;
            }
            (1, Some(u))
        } else {
            (0, None)
        };
        bytes.write_b(status).unwrap();
        if let Some(u) = body {
            bytes.write_i(u.id).unwrap();
            bytes
                .write_bool(matches!(u.authority, UnitAuthority::Logic { .. }))
                .unwrap();
            for v in [
                u.health,
                u.elevation,
                u.x,
                u.y,
                u.velocity_x,
                u.velocity_y,
                u.rotation,
            ] {
                bytes.write_f(v).unwrap();
            }
        }
    }
    (bytes, held, returned)
}

#[test]
fn processor_entry_suspends_the_native_fall_until_payload_discharge() {
    let dir = std::env::var_os("OXIDE_FALL_FREIGHT").map(PathBuf::from);
    let mut cases = 0;
    let mut held = 0;
    let mut returned = 0;
    let mut data = vec![];
    for kind in [15, 16, 17, 20, 21, 22, 35, 36, 37, 50, 58, 59, 60] {
        for mode in 0..4 {
            let (mut w, _) = test_world();
            w.floors.fill(33);
            {
                let mut rules = w.wave_rules.write();
                rules.unit_cap = 100;
                rules.unit_cap_variable = false;
                rules.unit_crash_damage_multiplier = 0.;
                rules.damage_explosions = false;
                rules.env = 1;
                rules.logic_unit_control = true;
            }
            set_block(&w, SITE, 432, 1, 0).unwrap();
            set_block(&w, HOME, if kind % 2 == 0 { 398 } else { 400 }, 1, 0).unwrap();
            let id = spawn_unit_world(&w, kind, 1, 120., 160., 90.).unwrap();
            {
                let mut u = w.enemies.get_mut(&id).unwrap();
                u.elevation = 0.875;
                if mode != 2 {
                    u.health = -11.5;
                }
            }
            let name = format!("airlift-{kind}-{mode}");
            let native = save_msav_world(&w).unwrap();
            let start = 5_000_000 + cases * 1_013;
            let (sample, n, m) = transfer(&name, &native, id, mode, start, false);
            let (resumed, n2, m2) = transfer(&name, &native, id, mode, start, true);
            assert_eq!((n, m), (n2, m2), "{name}");
            assert_eq!(sample.len(), resumed.len(), "{name}");
            if let Some(i) = sample.iter().zip(&resumed).position(|(a, b)| a != b) {
                panic!("{name} resume byte {i} {} vs {}", sample[i], resumed[i]);
            }
            data.write_s(kind).unwrap();
            data.write_b(mode).unwrap();
            data.write_i(id).unwrap();
            data.write_i(start).unwrap();
            data.extend(sample);
            cases += 1;
            held += n;
            returned += m;
            if let Some(path) = &dir {
                fs::write(path.join(format!("{name}.msav")), native).unwrap();
            }
        }
    }
    eprintln!("Falling entries cases={cases} held={held} returned={returned}");
    assert_eq!((cases, held, returned), (52, 1194, 1755));
    if let Some(path) = dir {
        fs::write(path.join("airlift.bin"), data).unwrap();
    }
}

#[test]
fn saved_descent_is_only_valid_for_a_suspended_aircraft() {
    let (w, _) = test_world();
    let id = spawn_unit_world(&w, 21, 1, 120., 160., 90.).unwrap();
    let mut u = w.enemies.remove(&id).unwrap().1;
    u.health = -11.5;
    u.authority = UnitAuthority::Logic {
        processor_pos: SITE,
        remaining_ticks: 600.,
        processor_generation: 0,
    };
    u.restore_passenger_descent();
    assert!(u.has_saved_descent());
    assert!(u.valid_activity(true));
    assert!(!u.valid_activity(false));
    for drag in [-1., f32::NAN, f32::INFINITY, 1001.] {
        let mut malformed = u.clone();
        malformed.store_descent(drag);
        assert!(!malformed.valid_activity(true));
    }
    let mut healed = u.clone();
    healed.health = 1.;
    assert!(!healed.valid_activity(true));
    healed.health = f32::NEG_INFINITY;
    assert!(!healed.valid_activity(true));
    for value in [601., f32::NAN, f32::INFINITY] {
        let mut invalid = u.clone();
        if let UnitAuthority::Logic {
            remaining_ticks, ..
        } = &mut invalid.authority
        {
            *remaining_ticks = value;
        }
        assert!(!invalid.valid_activity(true));
    }
    let mut walking = u.clone();
    walking.unit_type = 0;
    assert!(!walking.valid_activity(true));
    let mut core = u.clone();
    core.spawned_by_core = true;
    assert!(!core.valid_activity(true));
    u.authority = UnitAuthority::DefaultAi;
    assert!(!u.valid_activity(true));
}
