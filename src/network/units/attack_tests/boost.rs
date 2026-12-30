//! Exercise active weapons while CommandAI chooses when to land.
use super::*;
use crate::network::{combat::aim, simulation::units::finish_elevation};

fn trace(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    kind: i16,
    mode: u8,
    variable: bool,
) -> [usize; 4] {
    let mut world = authority_world();
    world.game_state.simulation_version = version;
    world.width = 112;
    world.height = 112;
    world.floors = vec![33; 112 * 112];
    world.base_blocks = vec![0; 112 * 112];
    world.overlays = vec![0; 112 * 112];
    world.base_centers = vec![false; 112 * 112];
    let id = spawn_unit_world(&world, kind, 1, 248., 425., 0.).unwrap();
    let foe = spawn_unit_world(&world, 0, 2, 284., 425., 0.).unwrap();
    let mut order = fresh_command_order(id, 0);
    let high = matches!(mode, 2 | 3 | 6..=9);
    world.enemies.get_mut(&id).unwrap().elevation = f32::from(high);
    if mode != 3 {
        order.stances |= 1 << 5;
    }
    if matches!(mode, 1 | 5 | 8) {
        order.stances |= 1 << 3;
    }
    if matches!(mode, 2 | 6 | 7 | 9) {
        order.target_kind = 2;
        order.target_id = foe;
        order.target_x = Some(284.);
        order.target_y = Some(425.);
    } else if matches!(mode, 4 | 5 | 8) {
        order.target_x = Some(if mode == 5 { 258. } else { 710. });
        order.target_y = Some(425.);
    }
    if mode == 9 {
        order.stances |= 1 << 1;
    }
    data.write_s(kind).unwrap();
    data.write_i(id).unwrap();
    data.write_i(foe).unwrap();
    data.write_b(mode).unwrap();
    data.write_bool(high).unwrap();
    data.write_i(order.stances as i32).unwrap();
    data.write_b(order.target_kind).unwrap();
    data.write_f(order.target_x.unwrap_or(-1.)).unwrap();
    world.unit_orders.insert(id, order);
    crate::network::buildings::construction::index_world(&mut world);
    *world.game_state.simulation_time.write() = 1000.;
    let range = unit_stats(kind).unwrap().range;
    let mut counts = [0; 4];
    for step in 0..144 {
        let dt = if variable {
            [0.25, 0.75, 2., 1.][step % 4]
        } else {
            1.
        };
        *world.game_state.simulation_time.write() += dt;
        world
            .game_state
            .world_ticks
            .store((step + 1) as u64, Ordering::Relaxed);
        mounts::advance_scheduled(&world, &NOOP, dt);
        let x = match mode {
            1 | 8 if !(34..98).contains(&step) => 803.,
            5 => 777.,
            6 => 530. - (step as f32).min(108.) * 1.5,
            7 => 248. + range + [0., -0.01, 0.01, 2., -2., 0.][step / 24],
            _ => 284.,
        };
        data.write_f(dt).unwrap();
        data.write_f(x).unwrap();
        world.enemies.get_mut(&foe).unwrap().x = x;
        collision::sample_motion(&world, dt);
        {
            let mut u = world.enemies.get_mut(&id).unwrap();
            tick_unit_statuses_with_floor(&mut u, &world, dt);
        }
        let before = world.enemies.get(&id).unwrap().clone();
        unit_orders::drive_order(&world, &NOOP, &before, dt);
        finish_elevation(&world, dt);
        let u = world.enemies.get(&id).unwrap().clone();
        let point = aim::focus(&world, id, None);
        for v in [
            u.x,
            u.y,
            u.velocity_x,
            u.velocity_y,
            u.rotation,
            u.elevation,
            point.0,
            point.1,
        ] {
            data.write_f(v).unwrap();
        }
        let shooting = aim::firing(&world, &u, None);
        data.write_bool(shooting).unwrap();
        let arm = world.game_state.extras.weapons.get(&id).unwrap();
        data.write_bool(arm.tracking.main.is_some()).unwrap();
        counts[0] += 1;
        counts[1] += usize::from(u.elevation >= 0.09);
        counts[2] += usize::from(shooting);
        for m in &arm.mounts {
            data.write_bool(m.command.rotate).unwrap();
            data.write_bool(m.command.shoot).unwrap();
            for value in [
                m.command.aim.0,
                m.command.aim.1,
                m.rotation,
                m.warmup,
                m.reload,
            ] {
                data.write_f(value).unwrap();
            }
            data.write_i(m.shots).unwrap();
            if step == 143 {
                counts[3] += m.shots as usize;
            }
        }
    }
    counts
}

#[test]
fn boost_orders_follow_attack_and_patrol_locks_through_landing_and_firing() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut totals = [0; 4];
        for kind in 5..=8 {
            for mode in 0..10 {
                for variable in [false, true] {
                    let counts = trace(&mut data, version, kind, mode, variable);
                    for (t, v) in totals.iter_mut().zip(counts) {
                        *t += v;
                    }
                }
            }
        }
        assert_eq!(totals, [11520, 6546, 7260, 216], "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("boost-orders-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
