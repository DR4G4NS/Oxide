//! Actual commandUnits requests to live core ships, possessed units and
//! buildings. The caller always supplies a distinct fallback position.
use super::*;
use crate::network::{
    buildings::placement::remove_building_from_world,
    decoders::{apply_player_commands, CommandUnitsRequest},
    world::{CarriedBuildPayload, CarriedPayload},
};

const OWNER: i32 = 1_000_052;
const SHIP: i32 = 2_000_077;
const WALL: i32 = (26 << 16) | 25;

fn wall(world: &DynamicWorld, team: u8, block: i16, generation: u64) {
    let occupied = block_footprint(world, WALL, block).unwrap();
    for p in &occupied {
        world.tile_footprint.insert(*p, WALL);
    }
    world.tiles.insert(
        WALL,
        DynamicTile {
            position: WALL,
            block,
            team,
            generation,
            occupied,
            health: 1000.,
            ..Default::default()
        },
    );
}

fn cargo() -> CarriedPayload {
    CarriedPayload::Build(CarriedBuildPayload {
        tile: DynamicTile {
            block: 216,
            health: 80.,
            team: 2,
            ..Default::default()
        },
        sync: Vec::new(),
        version: 0,
    })
}

fn issue(w: &DynamicWorld, unit: i32, target: i32, queued: bool, x: f32, y: f32) {
    let request = CommandUnitsRequest {
        unit_ids: vec![unit],
        build_target: if target == WALL { target } else { -1 },
        unit_target_type: if target != WALL && target > 0 { 2 } else { 0 },
        unit_target_id: target,
        pos_x: x,
        pos_y: y,
        queue_command: queued,
        final_batch: true,
    };
    apply_player_commands(w, OWNER, 1, &request);
}

fn record(w: &DynamicWorld, actor: i32, out: &mut Vec<u8>, tick: u8) {
    let unit = w.enemies.get(&actor).unwrap().clone();
    let state = unit_orders::current_order(w, &unit);
    out.write_b(state.target_kind).unwrap();
    out.write_i(state.target_id).unwrap();
    out.write_b(state.queue.len() as u8).unwrap();
    for target in &state.queue {
        out.write_b(target.kind).unwrap();
        out.write_i(target.id).unwrap();
        if target.kind == 0 {
            out.write_f(target.x).unwrap();
            out.write_f(target.y).unwrap();
        }
    }
    if tick != 0 || state.target_kind == 0 {
        out.write_f(state.target_x.unwrap_or(-1.)).unwrap();
        out.write_f(state.target_y.unwrap_or(-1.)).unwrap();
    }
}

fn trace(out: &mut Vec<u8>, kind: i16, target: i16, mode: u8, queued: bool) {
    let mut w = authority_world();
    let floor = if unit_stats(kind).unwrap().water_move {
        22
    } else {
        33
    };
    w.floors.fill(floor);
    let actor = spawn_unit_world(&w, kind, 1, 64., 56., 0.).unwrap();
    let mut order = fresh_command_order(actor, 0);
    order.stances = 1 << 1;
    w.unit_orders.insert(actor, order);
    let team = if mode == 1 { 1 } else { 2 };
    let id = if target > 200 {
        wall(&w, team, target, 5);
        WALL
    } else if target == 15 {
        let id = spawn_unit_world(&w, target, team, 208., 200., 0.).unwrap();
        w.enemies.get_mut(&id).unwrap().authority = UnitAuthority::Player {
            player_id: OWNER + 1,
        };
        id
    } else {
        let mut p = test_session(OWNER + 1);
        (p.x, p.y, p.unit_id) = (208., 200., SHIP);
        let mut ship = respawn::fresh_profile(&w, team, p.id, SHIP, p.uuid.clone());
        ship.core_kind = Some(target);
        (ship.x, ship.y, ship.health, ship.dead) = (p.x, p.y, 400., false);
        if matches!(mode, 3 | 5) {
            ship.payloads.push(cargo());
        }
        w.player_sessions.insert(SHIP, p);
        w.players.insert(SHIP, ship);
        w.register_unit_group(SHIP);
        SHIP
    };
    crate::network::buildings::construction::index_world(&mut w);
    out.write_s(kind).unwrap();
    out.write_s(target).unwrap();
    out.write_b(mode).unwrap();
    out.write_bool(queued).unwrap();
    out.write_i(actor).unwrap();
    out.write_i(id).unwrap();
    out.write_s(floor).unwrap();
    if queued {
        issue(&w, actor, -1, false, 96., 266.);
    }
    issue(&w, actor, id, queued, 141., 176.);
    if queued {
        issue(&w, actor, id, queued, 141., 176.);
    }
    record(&w, actor, out, 0);
    if kind == 0 && team == 2 {
        let attack = if id == WALL { 1 } else { 2 };
        let order = w.unit_orders.get(&actor).unwrap();
        if queued {
            assert_eq!(order.queue.len(), 1);
            assert_eq!((order.queue[0].kind, order.queue[0].id), (attack, id));
        } else {
            assert_eq!((order.target_kind, order.target_id), (attack, id));
        }
    }
    for tick in 1..=4 {
        if tick == 2 {
            if target > 200 && mode >= 2 {
                remove_building_from_world(&w, WALL).unwrap();
                if mode >= 3 {
                    wall(&w, team, target, 6);
                    if mode == 4 {
                        issue(&w, actor, WALL, queued, 141., 176.);
                    }
                }
            } else if target == 15 {
                if mode == 2 {
                    w.enemies.remove(&id);
                } else {
                    let mut fighter = w.enemies.get_mut(&id).unwrap();
                    fighter.x += 16.;
                    fighter.authority = UnitAuthority::Command;
                }
            } else if let Some(mut ship) = w.players.get_mut(&id) {
                ship.x += 16.;
                match mode {
                    2 => ship.dead = true,
                    3 => ship.payloads.clear(),
                    4 => ship.payloads.push(cargo()),
                    _ => (),
                }
            }
        }
        if tick == 3 && queued {
            advance_unit_order(&w, actor);
        }
        *w.game_state.simulation_time.write() = 1000. + f32::from(tick);
        w.game_state
            .world_ticks
            .store(u64::from(tick), Ordering::Relaxed);
        collision::sample_motion(&w, 1.);
        let unit = w.enemies.get(&actor).unwrap().clone();
        unit_orders::drive_order(&w, &NOOP, &unit, 1.);
        record(&w, actor, out, tick);
    }
    if kind == 0 {
        let order = w.unit_orders.get(&actor).unwrap();
        assert!(order.queue.is_empty());
        // A bare Erekir ship loses an active lock. The same ship in
        // the queue can pick up cargo before the order becomes active.
        let expected = match (target, mode) {
            (_, 1 | 2) | (216 | 217, 3) => -1,
            (58..=60, 0 | 3) => -1,
            (58..=60, 4) if !queued => -1,
            _ => id,
        };
        assert_eq!(
            order.target_id, expected,
            "target={target} mode={mode} queued={queued}"
        );
        if expected == SHIP {
            assert_eq!(order.target_x.zip(order.target_y), Some((224., 200.)));
        }
    }
}

#[test]
fn command_targets_follow_live_pilots_cargo_and_building_instances() {
    let mut out = Vec::new();
    for kind in [0, 15, 16, 17, 24, 30, 45, 52, 54] {
        for target in [15, 35, 36, 37, 58, 59, 60, 216, 217] {
            let events = match target {
                58..=60 => 6,
                216 | 217 => 5,
                _ => 3,
            };
            for mode in 0..events {
                for queued in [false, true] {
                    trace(&mut out, kind, target, mode, queued);
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("target-orders.bin"), out).unwrap();
    }
}
