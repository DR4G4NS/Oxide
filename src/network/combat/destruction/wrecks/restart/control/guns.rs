//! A native reload resets the death flag while the aircraft continues
//! descending. Ask its controller to fire before and after a handoff.
use super::*;
use crate::{network::combat::aim, state::weapons::Armament};

fn order(tick: i32) -> Option<&'static str> {
    Some(match tick {
        0 => "ucontrol target 10 30 1 0 0",
        9 => "ucontrol target 20 24 0 0 0",
        13 => "ucontrol target 20 24 1 0 0",
        17 => "ucontrol unbind 0 0 0 0 0",
        25 => "ucontrol targetp plane 1 0 0 0",
        30 => "ucontrol target 14 30 1 0 0",
        _ => return None,
    })
}

pub(super) fn launches(w: &DynamicWorld, data: &mut Vec<u8>, seen: usize) -> usize {
    // The bullet group is not advanced in this isolated weapons pass.
    // Record each new round exactly once, on its creation tick.
    let mut shots: Vec<_> = w.projectiles.iter().map(|p| *p.key()).collect();
    shots.sort_unstable();
    data.write_i(shots.len() as i32).unwrap();
    data.write_i(seen as i32).unwrap();
    for key in shots.iter().skip(seen) {
        let p = w.projectiles.get(key).unwrap();
        data.write_s(p.bullet_id).unwrap();
        data.write_i(p.shooter_id).unwrap();
        let velocity = p.motion.as_ref().map_or((0., 0.), |m| (m.vx, m.vy));
        for v in [
            p.damage,
            p.total_ticks,
            p.source_x,
            p.source_y,
            velocity.0,
            velocity.1,
        ] {
            data.write_f(v).unwrap();
        }
    }
    shots.len()
}

fn trace_arms(native: &[u8], id: i32, kind: i16, mode: u8, resume: bool) -> (Vec<u8>, [usize; 4]) {
    let mut w = load_msav_world(native, "armed fall").unwrap();
    let replacement = (mode == 4).then(|| w.enemies.get(&id).unwrap().clone());
    if mode == 4 {
        // Keep the fixed mounts in cone and Flare above its speed threshold.
        let mut u = w.enemies.get_mut(&id).unwrap();
        u.y = 48.;
        u.velocity_x = 0.;
        u.velocity_y = 4.;
    }
    if matches!(mode, 2 | 4) {
        let aim = if mode == 4 { (80., 310.) } else { (80., 240.) };
        crate::network::combat::mounts::accept_input(&w, id, kind, aim, true);
        w.weapon_aims.insert((false, id), aim);
    }
    if mode == 4 {
        let mut arms = w.game_state.extras.weapons.get_mut(&id).unwrap();
        for m in &mut arms.mounts {
            m.reload = 47.;
        }
    }
    if matches!(mode, 0 | 2 | 4) {
        kill_enemy(&w, &NOOP, id);
    }
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1620 + i64::from(kind));
    let mut data = Vec::new();
    let mut totals = [0; 4];
    let mut seen = 0;
    let landing = if mode == 3 { 50 } else { 49 };
    for tick in 0..=landing {
        if resume && matches!(tick, 4 | 18 | 28 | 40 | 48) {
            w = std::sync::Arc::new(restarted(&w, "armed fall", native));
        }
        if tick == 39 {
            crate::network::buildings::construction::replacement::set_block(&w, SITE, 0, 0, 0)
                .unwrap();
        }
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        if tick > 0 {
            crate::network::units::collision::sample_motion(&w, 1.);
            crate::network::combat::mounts::advance_scheduled(&w, &NOOP, 1.);
            if mode == 3 && tick == 1 {
                crate::network::simulation::simulate_allied_units(&w, &NOOP, 1.);
                kill_enemy(&w, &NOOP, id);
            } else {
                advance_destruction(&w, &NOOP, 1.);
            }
        }
        if tick == landing {
            assert!(!w.synced_units().iter().any(|u| u.id == id));
            assert!(!w.game_state.extras.weapons.contains_key(&id));
            assert!(!w.weapon_aims.contains_key(&(false, id)));
            assert!(!w.game_state.extras.logic_controls.contains_key(&id));
            let previous = w.projectiles.len();
            data.write_i(previous as i32).unwrap();
            if let Some(fresh) = &replacement {
                // A different body with the same numeric ID and type must
                // not inherit any queued rounds from the retired hull.
                w.enemies.insert(id, fresh.clone());
                w.register_unit_group(id);
                w.game_state.extras.weapons.insert(id, Armament::new(kind));
            }
            let population = w.synced_units().len();
            for _ in 0..30 {
                crate::network::combat::mounts::advance_scheduled(&w, &NOOP, 1.);
            }
            assert_eq!(previous, w.projectiles.len());
            assert_eq!(population, w.synced_units().len());
            data.write_i(w.projectiles.len() as i32).unwrap();
            data.write_i(w.synced_units().len() as i32).unwrap();
            break;
        }
        if let Some(text) = order(tick) {
            tasks::command(&w, id, text, &mut data);
        } else {
            data.write_utf("").unwrap();
        }
        let u = w.synced_units().into_iter().find(|u| u.id == id).unwrap();
        data.write_bool(matches!(u.authority, UnitAuthority::Logic { .. }))
            .unwrap();
        let firing = aim::firing(&w, &u, None);
        let (x, y) = aim::focus(&w, id, None);
        data.write_bool(firing).unwrap();
        for f in [u.x, u.y, u.velocity_x, u.velocity_y, u.rotation, x, y] {
            data.write_f(f).unwrap();
        }
        totals[0] += usize::from(firing);
        let arm = w
            .game_state
            .extras
            .weapons
            .get(&id)
            .map(|a| a.clone())
            .unwrap_or_else(|| Armament::new(kind));
        data.write_b(arm.mounts.len() as u8).unwrap();
        for m in &arm.mounts {
            data.write_bool(m.command.shoot).unwrap();
            data.write_bool(m.command.rotate).unwrap();
            for f in [
                m.command.aim.0,
                m.command.aim.1,
                m.rotation,
                m.warmup,
                m.reload,
            ] {
                data.write_f(f).unwrap();
            }
            data.write_i(m.shots).unwrap();
            totals[1] += 1;
            if tick + 1 == landing {
                totals[2] += m.shots as usize;
            }
        }
        let n = launches(&w, &mut data, seen);
        totals[3] += n - seen;
        seen = n;
        if mode == 4 && tick == 48 {
            assert!(w.game_state.extras.rounds.lock().iter().any(|shot|
                matches!(shot, crate::state::weapons::ScheduledShot::Unit(r) if r.unit == id)),
                "expected burst still queued before impact for {kind}");
        }
        let mut random = w.game_state.extras.destruction.lock().rand.clone();
        data.write_l(random.next_long()).unwrap();
        sync(&w, &mut data);
    }
    (data, totals)
}

#[test]
fn logic_guns_during_descent() {
    let dir = std::env::var_os("OXIDE_FALL_ORDER_FIXTURES").map(PathBuf::from);
    let mut out = Vec::new();
    let mut totals = [0; 4];
    for kind in targets::TYPES {
        let armed = crate::game::mounts::weapon_mounts(kind)
            .iter()
            .any(|w| w.controllable && !w.no_attack);
        let delayed = crate::game::mounts::weapon_mounts(kind)
            .iter()
            .any(|w| w.controllable && w.shot_delay > 0.);
        let modes = if delayed {
            5
        } else if armed {
            4
        } else {
            2
        };
        for mode in 0..modes {
            let (native, id) = departure(kind, u8::from(mode == 1));
            let (data, counts) = trace_arms(&native, id, kind, mode, false);
            for (v, count) in totals.iter_mut().zip(counts) {
                *v += count;
            }
            let (resumed, _) = trace_arms(&native, id, kind, mode, true);
            assert_eq!(data.len(), resumed.len());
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
            if let Some(dir) = &dir {
                fs::write(dir.join(format!("guns-{kind}-{mode}.msav")), native).unwrap();
            }
        }
    }
    assert_eq!(totals, [1932, 8023, 121, 108]);
    if let Some(dir) = dir {
        fs::write(dir.join("guns.bin"), out).unwrap();
    }
}
