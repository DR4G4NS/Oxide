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
            health: crate::game::content::block_health(block),
            ..Default::default()
        },
    );
    crate::network::buildings::placement::after_placement(world, WALL, &[]);
}

pub(super) fn cargo(team: u8) -> CarriedPayload {
    CarriedPayload::Build(CarriedBuildPayload {
        tile: DynamicTile {
            block: 216,
            health: 80.,
            team,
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

fn write_controller(w: &DynamicWorld, unit: &EnemyUnit, out: &mut Vec<u8>) {
    let mut bytes = Vec::new();
    write_unit_controller_sync(&mut bytes, Some(w), unit).unwrap();
    out.write_s(i16::try_from(bytes.len()).unwrap()).unwrap();
    out.extend_from_slice(&bytes);
}

fn transition(w: &DynamicWorld, unit: &EnemyUnit, out: &mut Vec<u8>) {
    write_controller(w, unit, out);
    // Native reads resolve a building by tile again, including the
    // vacant interval. Continue the actual match with its old identity.
    let order = unit_orders::current_order(w, unit);
    roundtrip_controller_save(w, unit.id).unwrap();
    let restored = w.enemies.get(&unit.id).unwrap().clone();
    write_controller(w, &restored, out);
    w.unit_orders.insert(unit.id, order);
    w.enemies.insert(unit.id, unit.clone());
}

fn record(w: &DynamicWorld, actor: i32, out: &mut Vec<u8>) {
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
    out.write_f(state.target_x.unwrap_or(-1.)).unwrap();
    out.write_f(state.target_y.unwrap_or(-1.)).unwrap();
    out.write_bool(unit_has_active_rts_command(w, actor))
        .unwrap();
    out.write_bool(unit_is_logic_controllable(w, actor))
        .unwrap();
    write_controller(w, &unit, out);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Sequence {
    Direct,
    Queued,
    Redirect,
    AppendPoint,
}

fn trace(out: &mut Vec<u8>, kind: i16, target: i16, mode: u8, sequence: Sequence) {
    let queued = matches!(sequence, Sequence::Queued | Sequence::AppendPoint);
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
            ship.payloads.push(cargo(2));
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
    out.write_b(sequence as u8).unwrap();
    out.write_i(actor).unwrap();
    out.write_i(id).unwrap();
    out.write_s(floor).unwrap();
    if matches!(sequence, Sequence::Queued | Sequence::Redirect) {
        issue(&w, actor, -1, false, 96., 266.);
    }
    issue(&w, actor, id, queued, 141., 176.);
    if sequence == Sequence::Queued {
        issue(&w, actor, id, true, 141., 176.);
    }
    if sequence == Sequence::AppendPoint {
        for _ in 0..2 {
            issue(&w, actor, -1, true, 170., 240.);
        }
    }
    record(&w, actor, out);
    if kind == 0 && team == 2 {
        let attack = if id == WALL { 1 } else { 2 };
        let order = w.unit_orders.get(&actor).unwrap();
        if sequence == Sequence::Queued {
            assert_eq!(order.queue.len(), 1);
            assert_eq!((order.queue[0].kind, order.queue[0].id), (attack, id));
        } else {
            assert_eq!((order.target_kind, order.target_id), (attack, id));
            let previous = (sequence == Sequence::Redirect).then_some((96., 266.));
            assert_eq!(order.target_x.zip(order.target_y), previous);
            assert!(unit_order_has_active_rts_target(&order));
            if sequence == Sequence::AppendPoint {
                assert_eq!(order.queue.len(), 1);
                assert_eq!(order.queue[0].kind, 0);
            }
        }
    }
    if target > 200 && mode == 5 {
        // Keep the old instance in the controller between reception
        // and the first AI turn. Queue its replacement at the same tile.
        remove_building_from_world(&w, WALL).unwrap();
        let unit = w.enemies.get(&actor).unwrap().clone();
        transition(&w, &unit, out);
        wall(&w, team, target, 6);
        issue(&w, actor, WALL, true, 141., 176.);
        transition(&w, &unit, out);
    }
    for tick in 1_u8..=4 {
        if tick == 2 {
            if target > 200 && (2..=4).contains(&mode) {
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
                    4 => ship.payloads.push(cargo(2)),
                    _ => (),
                }
            }
        }
        if tick == 3 && sequence == Sequence::Queued {
            advance_unit_order(&w, actor);
        }
        *w.game_state.simulation_time.write() = 1000. + f32::from(tick);
        w.game_state
            .world_ticks
            .store(u64::from(tick), Ordering::Relaxed);
        collision::sample_motion(&w, 1.);
        let unit = w.enemies.get(&actor).unwrap().clone();
        unit_orders::drive_order(&w, &NOOP, &unit, 1.);
        record(&w, actor, out);
    }
    if kind == 0 && sequence != Sequence::AppendPoint {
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
                58..=60 | 216 | 217 => 6,
                _ => 3,
            };
            for mode in 0..events {
                for sequence in [
                    Sequence::Direct,
                    Sequence::Queued,
                    Sequence::Redirect,
                    Sequence::AppendPoint,
                ] {
                    trace(&mut out, kind, target, mode, sequence);
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("target-orders.bin"), out).unwrap();
    }
}

#[test]
fn a_retired_building_keeps_its_tile_but_never_tracks_the_replacement_in_json() {
    use crate::engine::msav_roundtrip::{load_msav_world, save_msav_world};
    use crate::network::wire::persistence::tile_tests::restarted;

    let mut w = authority_world();
    w.floors.fill(33);
    {
        let mut rules = w.wave_rules.write();
        rules.unit_cap = 100;
        rules.unit_cap_variable = false;
    }
    let actor = spawn_unit_world(&w, 0, 1, 64., 56., 0.).unwrap();
    wall(&w, 2, 216, 5);
    crate::network::buildings::construction::index_world(&mut w);
    let source = save_msav_world(&w).unwrap();
    let w = load_msav_world(&source, "order checkpoint").unwrap();
    issue(&w, actor, WALL, false, 141., 176.);
    issue(&w, actor, WALL, true, 141., 176.);
    issue(&w, actor, -1, true, 96., 266.);
    remove_building_from_world(&w, WALL).unwrap();
    wall(&w, 2, 216, 6);
    let resumed = restarted(&w, "retired orders", &source);
    for world in [&w, &resumed] {
        let pilot = world.enemies.get(&actor).unwrap().clone();
        let order = unit_orders::current_order(world, &pilot);
        let retired = UnitOrderTarget::RETIRED_BUILDING;
        assert_eq!((order.target_kind, order.target_id), (retired, WALL));
        assert_eq!(order.queue.len(), 2);
        assert_eq!((order.queue[0].kind, order.queue[0].id), (retired, WALL));
        assert!(unit_order_has_active_rts_target(&order));
        assert!(!unit_has_active_rts_command(world, actor));

        // Unlike the running game, a native save has only tile references.
        let bytes = save_msav_world(world).unwrap();
        let native = load_msav_world(&bytes, "native references").unwrap();
        let loaded = native.unit_orders.get(&actor).unwrap();
        assert_eq!((loaded.target_kind, loaded.target_id), (1, WALL));
        assert_eq!((loaded.queue[0].kind, loaded.queue[0].id), (1, WALL));

        unit_orders::drive_order(world, &NOOP, &pilot, 1.);
        let next = unit_orders::current_order(world, &pilot);
        assert_eq!(next.target_x.zip(next.target_y), Some((96., 266.)));
        assert_eq!((next.target_kind, next.target_id), (0, -1));
        assert!(next.queue.is_empty());
    }
}
