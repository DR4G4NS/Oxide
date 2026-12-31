//! Compare the mining component on both sides of a processor handoff.
use super::*;
use crate::{
    game::{content::unit_movement, unit_types::unit_stats},
    network::{
        combat::checkpoint::replay,
        economy::inventory_count,
        simulation::frame,
        units::mining,
        world::{next_building_generation, EnemyUnit, UnitAuthority},
    },
};
use std::sync::atomic::Ordering;

const HOST: i32 = (2 << 16) | 2;
const TURNS: usize = 80;
const RELEASE: usize = 14;

fn step_order(step: usize, mode: u8, moving: bool) -> &'static [&'static str] {
    match step {
        0 if moving => &["mine 12 13 0", "move 23 18 0"],
        0 => &["mine 12 13 0"],
        RELEASE if mode == 1 => &["unbind 0 0 0"],
        RELEASE if mode == 4 => &["stop 0 0 0"],
        49 if mode != 2 => &["idle 0 0 0"],
        57 if mode != 2 => &["mine 12 13 0"],
        _ => &[],
    }
}

fn run(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    kind: i16,
    mode: u8,
    moving: bool,
) -> [usize; 4] {
    let mut world = controller_tests::processor_world();
    world.game_state.simulation_version = version;
    *world.game_state.core_health.write() = 0.;
    world.game_state.is_hosting.store(true, Ordering::Relaxed);
    world.wave_rules.write().can_game_over = false;
    world.wave_rules.write().waves_enabled = false;
    let stats = unit_stats(kind).unwrap();
    let id = 1380 + i32::from(kind);
    if stats.mine_walls {
        let index = 13 * 32 + 12;
        world.base_blocks[index] = 92;
        world.overlays[index] = 177;
    }
    world.enemies.insert(
        id,
        EnemyUnit {
            id,
            unit_type: kind,
            team: 1,
            entity_class: stats.entity_class,
            health: stats.health,
            move_speed: stats.speed,
            elevation: f32::from(unit_movement(kind).flying),
            x: 96.,
            y: 128.,
            rotation: 0.,
            status_effect: -1,
            ..Default::default()
        },
    );
    world.register_unit_group(id);
    let view = WorldView {
        world: &world,
        processor_pos: HOST,
        out: &NOOP,
    };
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    data.write_bool(moving).unwrap();
    let mut totals = [0; 4];
    for step in 0..TURNS {
        let dt = if moving {
            [0.5, 1., 0.75, 1.75][step % 4]
        } else {
            1.
        };
        data.write_f(dt).unwrap();
        world.game_state.extras.destruction.lock().rand =
            crate::engine::arc_rand::ArcRand::new(76 + step as i64);
        if step == RELEASE {
            match mode {
                0 => {
                    let mut unit = world.enemies.get_mut(&id).unwrap();
                    let UnitAuthority::Logic {
                        remaining_ticks, ..
                    } = &mut unit.authority
                    else {
                        panic!("missing {kind} controller")
                    };
                    *remaining_ticks = 0.;
                }
                2 => {
                    world.tiles.remove(&HOST).unwrap();
                }
                3 => world.tiles.get_mut(&HOST).unwrap().generation = next_building_generation(),
                _ => (),
            }
        }
        let orders = step_order(step, mode, moving);
        data.write_b(orders.len() as u8).unwrap();
        for order in orders {
            data.write_utf(order).unwrap();
            controller_tests::issue(&view, id, &format!("ucontrol {order} 0 0"));
        }
        world
            .game_state
            .world_ticks
            .store(step as u64 + 1, Ordering::Relaxed);
        *world.game_state.simulation_time.write() += dt;
        frame::update(&world, &NOOP, dt);
        if matches!(step, RELEASE | 53) {
            replay::reload_body(&world, id);
            replay::interrupt(&world);
        }
        let u = world.enemies.get(&id).unwrap().clone();
        let tile = mining::active_mine_tile(&world, &u, None);
        let amount = inventory_count(&u.items, if stats.mine_walls { 16 } else { 0 });
        let bound = matches!(u.authority, UnitAuthority::Logic { .. });
        data.write_bool(bound).unwrap();
        data.write_i(tile.unwrap_or(-1)).unwrap();
        data.write_i(amount).unwrap();
        for val in [
            u.mine_progress,
            u.x,
            u.y,
            u.velocity_x,
            u.velocity_y,
            u.rotation,
        ] {
            data.write_f(val).unwrap();
        }
        totals[0] += 1;
        totals[1] += usize::from(tile.is_some());
        totals[2] += usize::from(tile.is_some() && !bound);
        totals[3] += amount as usize;
    }
    totals
}

#[test]
fn mining_beams_and_clocks_at_controller_handoff() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut totals = [0; 4];
        for kind in [6, 7, 20, 21, 22, 35, 36, 37, 58, 59, 60] {
            for mode in 0..5 {
                for moving in [false, true] {
                    let sample = run(&mut data, version, kind, mode, moving);
                    for (n, extra) in totals.iter_mut().zip(sample) {
                        *n += extra;
                    }
                }
            }
        }
        assert_eq!(totals, [8800, 5770, 2942, 11913], "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("logic-harvest-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
