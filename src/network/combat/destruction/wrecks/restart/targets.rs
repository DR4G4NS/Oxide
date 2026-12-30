//! Follow the same aircraft before and after its transient death flag
//! changes. Keep the pilot exercising the command separate from the fall.
use super::*;
use crate::network::{
    combat::targeting,
    decoders::{apply_command_units_for_team, CommandUnitsRequest},
    units::{advance_unit_order, fresh_command_order, unit_orders},
    world::ProjectileHit,
};

mod sensors;

pub(super) const TYPES: [i16; 20] = [
    15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 35, 36, 37, 50, 51, 52, 54, 58, 59, 60,
];

fn issue(w: &DynamicWorld, actor: i32, target: i32, queued: bool) {
    let mut request = CommandUnitsRequest {
        unit_ids: vec![actor],
        build_target: -1,
        unit_target_type: 0,
        unit_target_id: -1,
        pos_x: 70.,
        pos_y: 260.,
        queue_command: false,
        final_batch: true,
    };
    if queued {
        assert!(apply_command_units_for_team(w, 1, &request));
    }
    request.unit_target_type = 2;
    request.unit_target_id = target;
    request.pos_x = 212.;
    request.pos_y = 210.;
    request.queue_command = queued;
    assert!(apply_command_units_for_team(w, 1, &request));
}

struct Aircraft {
    id: i32,
    kind: i16,
    mode: u8,
}

fn observe(w: &DynamicWorld, actor: i32, foe: &Aircraft, tick: u8, data: &mut Vec<u8>) {
    let pilot = w.enemies.get(&actor).unwrap().clone();
    let order = unit_orders::current_order(w, &pilot);
    // The three unladen Erekir ships accept a reference but fail the
    // next targetability check. Native queue reads cannot look ahead.
    let eligible = foe.kind < 58 && !matches!(foe.mode, 2 | 3) && tick < 3;
    let queued = match foe.mode {
        1 | 5 => tick < 2,
        3 => tick == 0,
        _ => false,
    };
    let active = if foe.mode.is_multiple_of(2) {
        tick == 0 || eligible
    } else {
        matches!(foe.mode, 1 | 5) && tick == 2 && eligible
    };
    assert_eq!(order.queue.len(), usize::from(queued));
    if queued {
        assert_eq!(order.queue[0].id, foe.id);
    }
    assert_eq!(order.target_id, if active { foe.id } else { -1 });
    if active && tick > 0 {
        let x = if tick == 2 { 192. } else { 184. };
        assert_eq!(order.target_x.zip(order.target_y), Some((x, 160.)));
    }
    data.write_i(order.target_id).unwrap();
    data.write_f(order.target_x.unwrap_or(-1.)).unwrap();
    data.write_f(order.target_y.unwrap_or(-1.)).unwrap();
    data.write_b(order.queue.len() as u8).unwrap();
    data.write_i(order.queue.first().map_or(-1, |o| o.id))
        .unwrap();
    for (air, ground) in [(true, false), (false, true), (true, true)] {
        let id = match targeting::closest_unit(w, 1, (80., 160.), 210., air, ground) {
            Some(ProjectileHit::Unit(id)) => id,
            None => -1,
            other => panic!("unexpected opponent {other:?}"),
        };
        assert_eq!(id, if air && eligible { foe.id } else { -1 });
        data.write_i(id).unwrap();
    }
}

fn flight(native: &[u8], actor: i32, foe: &Aircraft, resume: bool) -> Vec<u8> {
    let (target, mode) = (foe.id, foe.mode);
    let mut w = load_msav_world(native, "flight target").unwrap();
    if matches!(mode, 2 | 3) {
        kill_enemy(&w, &NOOP, target);
    }
    assert!(!w.enemies.contains_key(&target));
    if mode < 4 {
        issue(&w, actor, target, !mode.is_multiple_of(2));
    }
    let mut data = Vec::new();
    let probe = sensors::Probe::new(&w);
    observe(&w, actor, foe, 0, &mut data);
    probe.sample(&w, foe, 0, &mut data);
    for tick in 1..=4 {
        if resume && tick == 2 {
            w = std::sync::Arc::new(restarted(&w, "flight target", native));
        }
        if tick == 2 {
            {
                let mut state = w.game_state.extras.destruction.lock();
                let plane = state
                    .wrecks
                    .iter_mut()
                    .find(|u| u.unit.id == target)
                    .unwrap();
                plane.unit.x += 8.;
                plane.vx = -0.5;
                plane.vy = 0.75;
                plane.shield = 4.25;
            }
            if !mode.is_multiple_of(2) {
                advance_unit_order(&w, actor);
            }
        }
        if tick == 3 {
            w.game_state
                .extras
                .destruction
                .lock()
                .wrecks
                .retain(|u| u.unit.id != target);
            w.unregister_unit_group(target);
        }
        *w.game_state.simulation_time.write() = 1000. + f32::from(tick);
        let unit = w.enemies.get(&actor).unwrap().clone();
        unit_orders::drive_order(&w, &NOOP, &unit, 1.);
        observe(&w, actor, foe, tick, &mut data);
        probe.sample(&w, foe, tick, &mut data);
    }
    data
}

fn scenario(kind: i16, mode: u8, dir: Option<&std::path::Path>, out: &mut Vec<u8>) {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    {
        let mut rules = w.wave_rules.write();
        rules.unit_cap = 100;
        rules.unit_cap_variable = false;
        rules.unit_crash_damage_multiplier = 0.;
        rules.damage_explosions = false;
        rules.env = 1;
    }
    sensors::setup(&w);
    // Queue references are read in entity order, while active attack
    // references also participate in the post-load controller callback.
    let add_target = || spawn_unit_world(&w, kind, 2, 184., 160., 0.).unwrap();
    let add_actor = || spawn_unit_world(&w, 0, 1, 80., 160., 0.).unwrap();
    let (actor, target) = if mode < 6 {
        let target = add_target();
        (add_actor(), target)
    } else {
        (add_actor(), add_target())
    };
    let mut order = fresh_command_order(actor, 0);
    order.stances = 1 << 1;
    w.unit_orders.insert(actor, order);
    if mode >= 4 {
        issue(&w, actor, target, !mode.is_multiple_of(2));
    }
    {
        let mut u = w.enemies.get_mut(&target).unwrap();
        u.elevation = 0.875;
        u.shield = 17.5;
        u.flag = f64::from(kind) + 0.25;
        u.items = vec![(1, 3)];
        u.velocity_x = 0.25;
        u.velocity_y = -0.125;
        if !matches!(mode, 2 | 3) {
            u.health = -11.5;
        }
    }
    let native = save_msav_world(&w).unwrap();
    let foe = Aircraft {
        id: target,
        kind,
        mode,
    };
    let initial = flight(&native, actor, &foe, false);
    let resumed = flight(&native, actor, &foe, true);
    assert_eq!(initial, resumed, "unit={kind} mode={mode}");
    out.write_s(kind).unwrap();
    out.write_b(mode).unwrap();
    out.write_i(actor).unwrap();
    out.write_i(target).unwrap();
    out.extend_from_slice(&initial);
    if let Some(dir) = dir {
        fs::write(dir.join(format!("flight-{kind}-{mode}.msav")), native).unwrap();
    }
}

#[test]
fn aircraft_identity_survives_native_read_until_kill_or_impact() {
    let dir = std::env::var_os("OXIDE_FALL_ORDER_FIXTURES").map(PathBuf::from);
    let mut out = Vec::new();
    out.write_utf(&sensors::source()).unwrap();
    for kind in TYPES {
        for mode in 0..8 {
            scenario(kind, mode, dir.as_deref(), &mut out);
        }
    }
    if let Some(dir) = dir {
        fs::write(dir.join("flight-targets.bin"), out).unwrap();
    }
}
