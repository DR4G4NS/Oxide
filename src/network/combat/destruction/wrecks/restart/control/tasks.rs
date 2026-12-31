//! A processor can give an aircraft work after a native save has
//! restored its controller in flight. A killed body rejects the same orders
//! but keeps the tile and work already assigned before the hit.
use super::*;
use crate::{
    game::unit_types::unit_stats,
    network::{
        buildings::construction::{dynamic_at, is_construct_block, replacement::set_block},
        economy::items_for_team,
        units::mining,
    },
};

const CORE: i32 = (15 << 16) | 20;
const WALL: i32 = (20 << 16) | 20;

fn order(mode: u8, tick: i32) -> Option<&'static str> {
    match (mode, tick) {
        (6 | 9 | 11 | 14, 0) => Some("ucontrol mine 11 20 0 0 0"),
        (7 | 10 | 12, 0) => Some("ucontrol build 20 20 @copper-wall 0 0"),
        (8 | 13, 0) => Some("ucontrol deconstruct 20 20 0 0 0"),
        (9 | 10, 16) => Some("ucontrol unbind 0 0 0 0 0"),
        (6..=14, 25) => Some("ucontrol mine -1 -1 0 0 0"),
        (0 | 5, 9 | 26) => Some("ucontrol build 20 20 @copper-wall 0 0"),
        (1, 9 | 26) => Some("ucontrol deconstruct 20 20 0 0 0"),
        (0 | 1, 20) => Some("ucontrol unbind 0 0 0 0 0"),
        (2, 0 | 12 | 31) => Some("ucontrol mine 11 20 0 0 0"),
        (2, 27) => Some("ucontrol mine -1 -1 0 0 0"),
        (3 | 5, 0 | 7 | 17 | 18) | (4, 17 | 18) => Some("ucontrol itemTake depot @copper 9 0 0"),
        (3 | 4, 2 | 29 | 30) | (4, 0) => Some("ucontrol itemDrop depot 5 0 0 0"),
        (3, 3) | (4, 31) => Some("ucontrol itemDrop @air 1 0 0 0"),
        (3 | 4, 6) => Some("ucontrol unbind 0 0 0 0 0"),
        (_, 39) => Some("ucontrol stop 0 0 0 0 0"),
        _ => None,
    }
}

pub(super) fn command(w: &DynamicWorld, id: i32, instruction: &str, out: &mut Vec<u8>) {
    let code = format!("ubind plane\n{instruction}");
    let program = compile_for(&code, false, false, w.game_state.simulation_version)
        .0
        .unwrap();
    let view = WorldView {
        world: w,
        processor_pos: SITE,
        out: &NOOP,
    };
    let mut exec = ExecutorState::new(program.clone(), vec![]);
    for (name, value) in [
        ("plane", LObject::Unit(id)),
        ("depot", LObject::Building(CORE)),
    ] {
        if let Some(slot) = program.var_index(name) {
            exec.vars[slot] = LVar::new_obj(name, value);
        }
    }
    assert_eq!(program.instructions.len(), 2);
    exec.run_tick(Some(&view), 2);
    out.write_utf(&code).unwrap();
    out.write_i(exec.bound_unit.unwrap_or(-1)).unwrap();
}

fn run(name: &str, native: &[u8], id: i32, seq: i32, mode: u8, resume: bool) -> Vec<u8> {
    let mut w = load_msav_world(native, name).unwrap();
    if mode == 5 {
        kill_enemy(&w, &NOOP, id);
    }
    assert_eq!(w.enemies.contains_key(&id), mode >= 6);
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(2981 + i64::from(seq));
    if matches!(mode, 12 | 13) {
        // Build time on an idle chassis survives both a processor taking
        // control and a lethal hit received before its first contribution.
        let mut u = w.enemies.get(&id).unwrap().clone();
        crate::network::simulation::units::builder::passive_work(&w, &NOOP, &mut u, 6.625);
    } else if mode == 14 {
        w.enemies.get_mut(&id).unwrap().mine_progress = 46.125;
    }
    let mut out = Vec::new();
    for tick in 0..=49 {
        if resume && (matches!(tick, 11 | 28 | 38) || mode >= 6 && tick == 1) {
            w = std::sync::Arc::new(restarted(&w, name, native));
        }
        // Step the global transfer clock independently to observe both
        // sides of a 90-tick cooldown during the same fall.
        let time = 1000 * (seq + 1)
            + tick
            + match tick {
                0..=16 => 0,
                17..=28 => 72,
                _ => 150,
            };
        *w.game_state.simulation_time.write() = time as f32;
        if tick > 0 {
            // The first short frame completes exactly the partial tick
            // saved by the idle builder. The next catches up the clock.
            let dt = match (mode, tick) {
                (12 | 13, 1) => 0.375,
                (12 | 13, 2) => 1.625,
                _ => 1.,
            };
            mining::advance_mining_transfers(&w, dt);
            simulate_logic_control_leases(&w, dt);
            advance_destruction(&w, &NOOP, dt);
        }
        let present = w.synced_units().iter().any(|u| u.id == id);
        assert_eq!(present, tick < 49, "{name} t={tick}");
        if present {
            if let Some(code) = order(mode, tick) {
                command(&w, id, code, &mut out);
            } else {
                out.write_utf("").unwrap();
            }
            if mode >= 6 && tick == 0 {
                kill_enemy(&w, &NOOP, id);
            }
            let u = w.synced_units().into_iter().find(|u| u.id == id).unwrap();
            let (item, count) = stack_record(&u);
            out.write_bool(matches!(u.authority, UnitAuthority::Logic { .. }))
                .unwrap();
            out.write_i(mining::active_mine_tile(&w, &u, None).unwrap_or(-1))
                .unwrap();
            out.write_f(u.mine_progress).unwrap();
            out.write_s(item).unwrap();
            out.write_i(count).unwrap();
            out.write_i(u.build_plans.first().map_or(-1, |p| p.position))
                .unwrap();
            out.write_bool(u.build_plans.first().is_some_and(|p| p.breaking))
                .unwrap();
            for v in [
                u.x,
                u.y,
                u.velocity_x,
                u.velocity_y,
                u.rotation,
                u.elevation,
            ] {
                out.write_f(v).unwrap();
            }
        } else {
            assert!(!w.game_state.extras.logic_controls.contains_key(&id));
            assert!(!w.game_state.extras.logic_transfer_times.contains_key(&id));
        }
        let stock = items_for_team(&w, 1);
        out.write_i(stock[0]).unwrap();
        out.write_i(stock[1]).unwrap();
        let site = dynamic_at(&w, WALL).unwrap_or_default();
        out.write_s(site.block).unwrap();
        out.write_f(if is_construct_block(site.block) {
            site.production_progress
        } else {
            0.
        })
        .unwrap();
    }
    out
}

#[test]
fn processor_work_and_inventory_follow_a_native_descent_through_restarts() {
    let dir = std::env::var_os("OXIDE_FALL_ORDER_FIXTURES").map(PathBuf::from);
    let mut seq = 0;
    let mut data = Vec::new();
    let cold = targets::TYPES.into_iter().map(|kind| (kind, 0..6));
    let active = targets::TYPES.into_iter().map(|kind| (kind, 6..12));
    let warm = targets::TYPES.into_iter().map(|kind| (kind, 12..15));
    for (kind, modes) in cold.chain(active).chain(warm) {
        let stats = unit_stats(kind).unwrap();
        for mode in modes {
            if matches!(mode, 0 | 1 | 7 | 8 | 10 | 12 | 13) && stats.build_speed <= 0.
                || matches!(mode, 2 | 6 | 9 | 14) && stats.mine_tier < 0
                || mode == 11 && (!stats.mine_walls || stats.mine_tier < 0)
                || matches!(mode, 3 | 4) && stats.item_capacity <= 0
            {
                continue;
            }
            let (mut w, _) = test_world();
            w.floors.fill(33);
            let ore = 20 * 40 + 11;
            if mode == 11 {
                w.base_blocks[ore] = 92;
                w.overlays[ore] = 177;
            } else {
                w.overlays[ore] = 168;
            }
            {
                let mut r = w.wave_rules.write();
                r.unit_cap = 100;
                r.unit_cap_variable = false;
                r.unit_crash_damage_multiplier = 0.;
                r.damage_explosions = false;
                r.env = 1;
                r.logic_unit_control = true;
                r.logic_unit_build = true;
                r.logic_unit_deconstruct = true;
                r.enemy_core_build_radius = 0.;
            }
            set_block(&w, CORE, 339, 1, 0).unwrap();
            set_block(&w, SITE, 432, 1, 0).unwrap();
            if matches!(mode, 1 | 8 | 13) {
                set_block(&w, WALL, 216, 1, 0).unwrap();
            }
            *w.game_state.core_items.write() = vec![120; 22];
            let id = spawn_unit_world(&w, kind, 1, 80., 160., 90.).unwrap();
            {
                let mut unit = w.enemies.get_mut(&id).unwrap();
                unit.elevation = 0.875;
                if mode < 5 {
                    unit.health = -11.5;
                }
                if mode == 4 {
                    unit.set_stack(0, 11.min(stats.item_capacity));
                }
            }
            let name = format!("tasks-{kind}-{mode}");
            let native = save_msav_world(&w).unwrap();
            let bytes = run(&name, &native, id, seq, mode, false);
            let resumed = run(&name, &native, id, seq, mode, true);
            assert_eq!(bytes.len(), resumed.len(), "{name}");
            if let Some(i) = bytes.iter().zip(&resumed).position(|(a, b)| a != b) {
                panic!(
                    "{name} checkpoint byte {i} changed from {} to {}",
                    bytes[i], resumed[i]
                );
            }
            data.write_s(kind).unwrap();
            data.write_b(mode).unwrap();
            data.write_i(id).unwrap();
            data.extend_from_slice(&bytes);
            if let Some(path) = &dir {
                fs::write(path.join(format!("{name}.msav")), native).unwrap();
            }
            seq += 1;
        }
    }
    assert_eq!(seq, 163);
    if let Some(path) = dir {
        fs::write(path.join("tasks.bin"), data).unwrap();
    }
}

#[test]
fn processor_item_orders_require_an_editable_flight_before_changing_storage() {
    let (w, _) = test_world();
    w.wave_rules.write().unit_cap = 100;
    set_block(&w, CORE, 339, 1, 0).unwrap();
    set_block(&w, SITE, 432, 1, 0).unwrap();
    let id = spawn_unit_world(&w, 21, 1, 80., 160., 90.).unwrap();
    {
        let mut plane = w.enemies.get_mut(&id).unwrap();
        plane.health = -11.5;
        plane.elevation = 0.875;
        plane.set_stack(0, 6);
    }
    let native = save_msav_world(&w).unwrap();
    let w = load_msav_world(&native, "reserved-descent").unwrap();
    *w.game_state.core_items.write() = vec![120; 22];
    *w.game_state.simulation_time.write() = 500.;
    let mut state = ExecutorState::new(
        compile_for("end", false, false, w.game_state.simulation_version)
            .0
            .unwrap(),
        vec![],
    );
    state.bound_unit = Some(id);
    let depot = LVar::new_obj("depot", LObject::Building(CORE));
    let view = WorldView {
        world: &w,
        processor_pos: SITE,
        out: &NOOP,
    };

    // The read-only observation is still visible to radar. It cannot
    // receive items or supply them to storage until the turn is complete.
    let d = &w.game_state.extras.destruction;
    let flight = d.lock().begin_descent(id).unwrap();
    assert!(w.descending_controller(id).is_some());
    view.ucontrol_mine(&state, 11., 20.);
    assert!(!w.game_state.extras.logic_controls.contains_key(&id));
    view.ucontrol_itemtake(&state, &depot, 0, 4);
    assert_eq!(items_for_team(&w, 1)[0], 120);
    view.ucontrol_itemdrop(&state, &depot, 3);
    assert_eq!(items_for_team(&w, 1)[0], 120);
    assert!(!w.game_state.extras.logic_transfer_times.contains_key(&id));
    d.lock().finish_descent(Some(flight));
    view.ucontrol_itemtake(&state, &depot, 0, 4);
    assert_eq!(items_for_team(&w, 1)[0], 116);
    assert_eq!(w.descending_controller(id).unwrap().items, [(0, 10)]);
    *w.game_state.simulation_time.write() += 90.;
    view.ucontrol_itemdrop(&state, &depot, 3);
    assert_eq!(items_for_team(&w, 1)[0], 119);
    assert_eq!(w.descending_controller(id).unwrap().items, [(0, 7)]);
}
