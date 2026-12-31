use super::*;
use crate::network::simulation::{simulate_allied_units, simulate_logic_control_leases};
use crate::network::{
    codec::Writes,
    world::{logic_control, DynamicTile, EnemyUnit},
};

pub(super) fn processor_world() -> crate::network::world::DynamicWorld {
    let mut world = logic_test_world("logic-ai");
    world.floors.fill(33);
    for (x, y, overlay) in [(12, 13, 167), (13, 10, 168), (19, 10, 167), (9, 10, 174)] {
        world.overlays[y * 32 + x] = overlay;
    }
    let position = (2 << 16) | 2;
    world.tiles.insert(
        position,
        DynamicTile {
            position,
            block: 432,
            team: 1,
            health: 100.0,
            ..Default::default()
        },
    );
    world
}

pub(super) fn issue(view: &WorldView, id: i32, source: &str) {
    let mut state = ExecutorState::new(compile(source).unwrap(), vec![]);
    state.bound_unit = Some(id);
    state.run_tick(Some(view), 1);
}

#[test]
fn logic_movement_mining_boost_and_aim_survive_interleaved_orders() {
    let world = processor_world();
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &crate::network::outbound::NOOP,
    };
    let mut data = Vec::new();
    let commands = [
        "move 12 14 0",
        "target 15 17 1",
        "mine 12 13 0",
        "approach 14 12 2.5",
        "boost 1 0 0",
        "mine 19 10 0",
        "mine 13 10 0",
        "target 8.25 7.5 0",
        "pathfind 27 15 0",
        "idle 0 0 0",
        "mine 9 10 0",
        "boost 0 0 0",
        "mine 12.48 13.2 0",
        "move 4 8 0",
        "target 5 7 1",
        "stop 0 0 0",
        "autoPathfind 0 0 0",
        "mine -1 4 0",
        "approach 10 11 1.25",
        "mine 13 10 0",
    ];
    let mut count = 0;
    for kind in [0, 5, 6, 7, 8, 9, 20, 21, 22, 23, 24, 48] {
        let id = 500 + i32::from(kind);
        ubind_insert_unit(&world, id, 1, kind, 0.0);
        data.write_s(kind).unwrap();
        for cmd in commands {
            issue(&view, id, &format!("ucontrol {cmd} 0 0"));
            let order = world.unit_orders.get(&id).unwrap().clone();
            let control = world.game_state.extras.logic_controls.get(&id).unwrap();
            data.write_utf(cmd).unwrap();
            data.write_utf(match order.logic_control {
                logic_control::IDLE => "idle",
                logic_control::STOP => "stop",
                logic_control::MOVE => "move",
                logic_control::PATHFIND => "pathfind",
                logic_control::APPROACH => "approach",
                logic_control::AUTO_PATHFIND => "autoPathfind",
                _ => unreachable!(),
            })
            .unwrap();
            if matches!(
                order.logic_control,
                logic_control::MOVE | logic_control::APPROACH | logic_control::PATHFIND
            ) {
                data.write_f(order.target_x.unwrap()).unwrap();
                data.write_f(order.target_y.unwrap()).unwrap();
            }
            if order.logic_control == logic_control::APPROACH {
                data.write_f(f32::from_bits(order.target_id as u32))
                    .unwrap();
            }
            data.write_i(control.mine_tile.unwrap_or(-1)).unwrap();
            data.write_bool(control.boost).unwrap();
            data.write_bool(control.aim.is_some()).unwrap();
            if let Some(aim) = control.aim {
                let (x, y) = aim.target.unwrap().point;
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
                data.write_bool(aim.shoot).unwrap();
            }
            count += 1;
        }
    }
    assert_eq!(count, 240);
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-actions.bin"), data).unwrap();
    }
}

#[test]
fn logic_mono_keeps_mining_in_flight_for_480_ticks() {
    let world = processor_world();
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &crate::network::outbound::NOOP,
    };
    let id = 1300;
    let stats = crate::game::unit_types::unit_stats(20).unwrap();
    world.enemies.insert(
        id,
        EnemyUnit {
            id,
            unit_type: 20,
            entity_class: stats.entity_class,
            team: 1,
            health: stats.health,
            move_speed: stats.speed,
            elevation: 1.0,
            status_effect: -1,
            x: 80.0,
            y: 80.0,
            ..Default::default()
        },
    );
    issue(&view, id, "ucontrol mine 13 10 0 0 0");
    issue(&view, id, "ucontrol move 15 10 0 0 0");
    let mut data = Vec::new();
    for tick in 1..=480 {
        *world.game_state.simulation_time.write() = tick as f32;
        crate::network::units::mining::advance_mining_transfers(&world, 1.0);
        simulate_logic_control_leases(&world, 1.0);
        simulate_allied_units(&world, view.out, 1.0);
        let unit = world.enemies.get(&id).unwrap().clone();
        if tick == 40 {
            assert!(unit.x > 90.0);
            assert!(!unit.items.is_empty());
        }
        data.write_f(unit.x).unwrap();
        data.write_f(unit.y).unwrap();
        data.write_f(unit.velocity_x).unwrap();
        data.write_f(unit.velocity_y).unwrap();
        data.write_f(unit.mine_progress).unwrap();
        data.write_i(
            crate::network::units::mining::active_mine_tile(&world, &unit, None).unwrap_or(-1),
        )
        .unwrap();
        data.write_i(crate::network::economy::inventory_count(&unit.items, 1))
            .unwrap();
    }
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-flight.bin"), data).unwrap();
    }
}
