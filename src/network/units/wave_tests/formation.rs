//! Wave aircraft and support ships sharing the live movement, fields,
//! weapon and projectile passes. The moving ally has a scripted controller.
use super::*;
use crate::network::{
    combat::{begin_unit_frame, simulate_projectiles},
    simulation::{simulate_enemy_statuses, simulate_waves_and_enemies},
    world::{CarriedPayload, UnitAuthority},
};

fn scripted() -> UnitAuthority {
    UnitAuthority::Logic {
        processor_pos: -1,
        processor_generation: 1,
        remaining_ticks: 600.,
    }
}

#[test]
fn wave_formations_retarget_heal_unload_and_guide_live_salvos() {
    for profile in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut totals = [0; 6];
        for kind in [24, 30, 45, 52, 54] {
            for scenario in 0..=4 {
                let support = matches!(kind, 24 | 52 | 54);
                if scenario == 1 && kind == 45
                    || matches!(scenario, 2 | 3) && !support
                    || scenario == 4 && !matches!(kind, 45 | 52 | 54)
                {
                    continue;
                }
                trace(&mut data, profile, kind, scenario, &mut totals);
            }
        }
        shore(&mut data);
        if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
            let path =
                std::path::Path::new(&dir).join(format!("formations-{}.bin", profile.name()));
            std::fs::write(path, data).unwrap();
        }
        // Routes, ticks, live missiles, damage ticks, repairs and unloaded poses.
        assert_eq!(totals, [18, 7470, 3566, 155, 138, 270], "{profile:?}");
    }
}

fn trace(
    data: &mut Vec<u8>,
    profile: SimulationVersion,
    kind: i16,
    scenario: u8,
    totals: &mut [usize; 6],
) {
    let mut world = authority_world();
    world.game_state.simulation_version = profile;
    let floor = if kind == 30 { 22 } else { 33 };
    world.width = 96;
    world.height = 96;
    world.floors = vec![floor; 96 * 96];
    world.base_blocks = vec![0; 96 * 96];
    world.base_centers = vec![false; 96 * 96];
    world.overlays = vec![0; 96 * 96];
    world.core_position = (62 << 16) | 46;
    world.wave_rules.write().waves_enabled = true;
    *world.game_state.wave_time.write() = 9999.;
    *world.game_state.core_health.write() = 50000.;
    world.core_max_health = 50000.;
    place(&world, world.core_position, 339, 1);
    register_team_core(
        &world,
        1,
        TeamCore {
            block: 339,
            position: world.core_position,
            health: 50000.,
            max_health: 50000.,
        },
    );
    let ally_kind = match scenario {
        1 => 4,
        2 if kind == 52 => 54,
        2 => 52,
        _ => -1,
    };
    let start = if scenario == 3 {
        (446., 375.)
    } else {
        (240., 314.)
    };
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1100 + i64::from(kind));
    let id = spawn_unit_world(&world, kind, 2, start.0, start.1, 35.).unwrap();
    let escort = if ally_kind >= 0 {
        let uid = spawn_unit_world(&world, ally_kind, 2, 274., 329., 0.).unwrap();
        let mut ally = world.enemies.get_mut(&uid).unwrap();
        ally.health = 115.;
        ally.authority = scripted();
        uid
    } else {
        -1
    };
    if scenario == 3 {
        let passenger = spawn_unit_world(&world, 0, 2, 0., 0., 0.).unwrap();
        let (_, unit) = world.enemies.remove(&passenger).unwrap();
        world.unregister_unit_group(passenger);
        world
            .enemies
            .get_mut(&id)
            .unwrap()
            .payloads
            .push(CarriedPayload::Unit(unit));
    }
    let duration = if scenario == 3 { 90 } else { 480 };
    data.write_s(kind).unwrap();
    data.write_b(scenario).unwrap();
    data.write_i(id).unwrap();
    data.write_s(ally_kind).unwrap();
    data.write_i(escort).unwrap();
    data.write_i(duration).unwrap();
    totals[0] += 1;
    let mut lost = 0;
    let mut last_health = 115.;
    let mut previous = 50000.;
    for tick in 1..=duration {
        *world.game_state.simulation_time.write() = 240. + tick as f32;
        world
            .game_state
            .world_ticks
            .store(tick as u64, Ordering::Relaxed);
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(9000 + i64::from(tick));
        if escort >= 0 {
            if tick == 137 {
                world.enemies.remove(&escort);
                world.unregister_unit_group(escort);
            } else if let Some(mut ally) = world.enemies.get_mut(&escort) {
                ally.x = 274. + tick as f32 * 0.7;
                ally.y = 329. + ((tick - 64) as f32).abs() * 0.5;
            }
        }
        if tick == lost {
            world.enemies.remove(&id);
            world.unregister_unit_group(id);
        }
        data.write_bool(tick == lost).unwrap();
        data.write_i(world.next_enemy_id.load(Ordering::Relaxed))
            .unwrap();
        collision::sample_motion(&world, 1.);
        mounts::advance_scheduled(&world, &NOOP, 1.);
        begin_unit_frame(&world, &NOOP, 1.);
        simulate_enemy_statuses(&world, &NOOP, 1.);
        assert!(simulate_waves_and_enemies(&world, &NOOP, 1.).0);
        simulate_projectiles(&world, &NOOP, 1.);
        let body = world.enemies.get(&id).map(|u| u.clone());
        if let Some(u) = body {
            for v in [u.x, u.y, u.velocity_x, u.velocity_y, u.rotation] {
                data.write_f(v).unwrap();
            }
            focus::write_pose(data, &world, &u, tick);
            if kind == 30 && scenario == 1 && tick == 1 {
                // A repair beam alone cannot reveal Retusa to enemies.
                assert!(
                    world.game_state.extras.weapons.get(&id).unwrap().mounts[0]
                        .command
                        .shoot
                );
                assert!(!crate::network::combat::aim::firing(&world, &u, None));
                focus::check_sensors(&world, id, false, (0., 0.));
            }
            let state = world.game_state.extras.weapons.get(&id).unwrap();
            data.write_i(target_key(state.tracking.main.map(|t| t.hit)))
                .unwrap();
            data.write_i(state.guidance.leader.unwrap_or(-1)).unwrap();
            data.write_b(u.payloads.len() as u8).unwrap();
        }
        let hp = *world.game_state.core_health.read();
        let ally = world.enemies.get(&escort).map_or(-1., |u| u.health);
        data.write_f(hp).unwrap();
        data.write_f(ally).unwrap();
        totals[3] += usize::from(hp < previous);
        totals[4] += usize::from(ally > last_health);
        previous = hp;
        last_health = ally;
        data.write_i(world.projectiles.len() as i32).unwrap();
        let mut missiles = Vec::new();
        let mut passenger = None;
        for m in world.enemies.iter() {
            if m.entity_class == 39 {
                missiles.push(m.clone());
            }
            if m.unit_type == 0 && scenario == 3 {
                passenger = Some((m.id, m.x, m.y, m.rotation));
            }
        }
        if let Some((uid, x, y, r)) = passenger {
            world.enemies.get_mut(&uid).unwrap().authority = scripted();
            data.write_bool(true).unwrap();
            for v in [x, y, r] {
                data.write_f(v).unwrap();
            }
            totals[5] += 1;
        } else {
            data.write_bool(false).unwrap();
        }
        missiles.sort_by_key(|m| m.id);
        if scenario == 4 && lost == 0 && !missiles.is_empty() {
            lost = tick + 2;
        }
        totals[1] += 1;
        totals[2] += missiles.len();
        data.write_b(missiles.len() as u8).unwrap();
        for m in missiles {
            data.write_i(m.id).unwrap();
            data.write_s(m.unit_type).unwrap();
            for v in [m.x, m.y, m.velocity_x, m.velocity_y, m.rotation] {
                data.write_f(v).unwrap();
            }
        }
    }
}

fn shore(data: &mut Vec<u8>) {
    use crate::network::combat::{spawn_unit_projectile_for_team, RETUSA_MINE};
    for (floor, block, team) in [
        (22, 0, 0),
        (33, 0, 0),
        (21, 0, 0),
        (32, 0, 0),
        (22, 216, 1),
        (22, 216, 2),
        (22, 257, 2),
    ] {
        let mut w = authority_world();
        w.floors.fill(22);
        w.core_position = -1;
        *w.game_state.core_health.write() = 0.;
        let pos = (16 << 16) | 16;
        w.floors[16 * 40 + 16] = floor;
        if block != 0 {
            place(&w, pos, block, team);
        }
        let shot = spawn_unit_projectile_for_team(
            &w,
            &NOOP,
            -1,
            -1,
            None,
            RETUSA_MINE,
            122.5,
            128.,
            220.,
            128.,
            0.,
            0,
            2,
        );
        data.write_s(floor).unwrap();
        data.write_s(block).unwrap();
        data.write_b(team).unwrap();
        for tick in 1..=12 {
            *w.game_state.simulation_time.write() = tick as f32;
            begin_unit_frame(&w, &NOOP, 1.);
            simulate_projectiles(&w, &NOOP, 1.);
            let live = w.projectiles.contains_key(&shot);
            data.write_bool(live).unwrap();
            data.write_f(w.tiles.get(&pos).map_or(-1., |t| t.health))
                .unwrap();
            if tick == 12 {
                assert_eq!(live, block == 0 && floor != 33);
            }
        }
    }
}
