//! A native save writes the carrier and any already added product separately.
use super::*;
use crate::network::{
    buildings::placement::attach_building_to_world,
    codec::{read_packet, Writes},
    economy::unit_production_turn,
    outbound::FrameEmit,
    protocol::{UNIT_BLOCK_SPAWN_PACKET_ID, UNIT_SPAWN_PACKET_ID},
    units::passenger_body,
};
use crate::network::{
    buildings::{payload_conveyor, placement::remove_building_from_world},
    economy::payload,
};
use std::cell::Cell;

#[derive(Default)]
struct Spawns(Cell<u8>);
impl FrameEmit for Spawns {
    fn broadcast(&self, frame: Vec<u8>) {
        let n = match read_packet(&frame[2..]).unwrap()[0] {
            UNIT_SPAWN_PACKET_ID => 1,
            UNIT_BLOCK_SPAWN_PACKET_ID => 2,
            _ => return,
        };
        assert_eq!(n & self.0.get(), 0);
        self.0.set(n | self.0.get());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        true
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn make_start(kind: i16, active: bool, tmp: &Path) -> Vec<u8> {
    let w = boot(tmp, &source("[]"));
    {
        let mut r = w.wave_rules.write();
        r.unit_payload_update = true;
        r.unit_cap_variable = false;
        r.unit_cap = 1;
    }
    let block = if kind == 0 { 377 } else { 378 };
    let mut cargo = fresh_build(&w, 1, block).unwrap();
    let CarriedPayload::Build(b) = &mut cargo else {
        unreachable!()
    };
    b.sync.clear();
    b.tile.config = factory_plan_config(0);
    b.tile.payload_accum = vec![12., 0.];
    b.tile.stored_amount = 1;
    let body = passenger_body(&w, kind, 1, w.next_entity_id(), 0.).unwrap();
    b.tile.payload = Some(Box::new(CarriedPayload::Unit(body)));
    let id = spawn_unit_world(&w, 24, 1, 128., 128., 0.).unwrap();
    w.enemies.get_mut(&id).unwrap().payloads.push(cargo);
    if active {
        flight::tick(&w, 1.);
    }
    assert_eq!(team_unit_count(&w, 1, kind), usize::from(active));
    msav_roundtrip::save_msav_world(&w).unwrap()
}

const DROP: i32 = (22 << 16) | 16;

#[test]
fn placing_a_carried_factory_tracks_the_output_across_native_reload_and_cap_changes() {
    let save = std::path::PathBuf::from(format!("target/factory-land-{}.json", std::process::id()));
    let fixtures = std::env::var_os("OXIDE_FACTORY_RESUME").map(std::path::PathBuf::from);
    let mut trace = vec![];
    let mut totals = [0usize; 5];
    for kind in [0, 15] {
        for active in [false, true] {
            let image = make_start(kind, active, &save);
            if let Some(dir) = &fixtures {
                fs::write(dir.join(format!("factory-{kind}-{active}.msav")), &image).unwrap();
            }
            for land in [false, true] {
                let mut w = boot(&save, &image);
                let id = w.enemies.iter().find(|u| u.unit_type == 24).unwrap().id;
                let out = Spawns::default();
                let mut first = None;
                for tick in 0..16 {
                    let placed = land && tick >= 4;
                    w.wave_rules.write().unit_cap = if tick >= 8 { 4 } else { 1 };
                    if tick == 12 {
                        w.enemies.get_mut(&first.unwrap()).unwrap().x = 64.;
                    }
                    if land && tick == 4 {
                        let payload = w.enemies.get_mut(&id).unwrap().payloads.pop().unwrap();
                        let CarriedPayload::Build(b) = payload else {
                            unreachable!()
                        };
                        attach_building_to_world(&w, b.tile, DROP).unwrap();
                    }
                    let tile = if placed {
                        let t = w.tiles.get(&DROP).unwrap().clone();
                        unit_production_turn(&w, &out, t, 1., 0.);
                        w.tiles.get(&DROP).unwrap().clone()
                    } else {
                        flight::pilot(&w, &out, id, 1.);
                        cargo(&w, id).tile
                    };
                    let body = match tile.payload.as_deref() {
                        Some(CarriedPayload::Unit(u)) => Some(u),
                        _ => None,
                    };
                    if let Some(body) = body {
                        assert!(body.id > 0);
                    }
                    let added = body.is_some_and(|u| w.enemies.contains_key(&u.id));
                    let ids: Vec<_> = w
                        .active_unit_ids()
                        .into_iter()
                        .filter(|&i| i != id)
                        .collect();
                    assert!(
                        (1..=2).contains(&ids.len()),
                        "kind={kind} active={active} placed={placed} tick={tick}"
                    );
                    let initial = first.get_or_insert(ids[0]);
                    assert_eq!(ids[0], *initial);
                    let bits = out.0.take();
                    trace.write_b(ids.len() as u8).unwrap();
                    trace.write_bool(body.is_some()).unwrap();
                    trace.write_bool(added).unwrap();
                    trace.write_b(bits).unwrap();
                    trace.write_f(body.map_or(-1., |u| u.x)).unwrap();
                    for &i in &ids {
                        trace.write_f(w.enemies.get(&i).unwrap().x).unwrap();
                    }
                    totals[0] += 1;
                    totals[1] += usize::from(body.is_some());
                    totals[2] += usize::from(added);
                    totals[3] += usize::from(bits != 0);
                    totals[4] += usize::from(ids.len() == 2);
                    if tick == 5 {
                        w = restarted(&w, "factory landing", &image);
                    }
                }
            }
        }
    }
    assert_eq!(totals, [128, 104, 68, 24, 28]);
    for kind in [0, 15] {
        let image = make_start(kind, false, &save);
        for route in 0..3 {
            handoff(&save, &image, kind, route, &mut trace);
        }
    }
    if let Some(dir) = fixtures {
        fs::write(dir.join("factory-land.bin"), trace).unwrap();
    }
}

fn handoff(save: &Path, image: &[u8], kind: i16, route: u8, trace: &mut Vec<u8>) {
    const BELT: i32 = (25 << 16) | 16;
    let w = boot(save, image);
    let id = w.active_unit_ids()[0];
    let out = Spawns::default();
    *w.game_state.simulation_time.write() = 1.;
    flight::pilot(&w, &out, id, 1.);
    let original = w.active_unit_ids()[1];
    let CarriedPayload::Build(b) = w.enemies.get_mut(&id).unwrap().payloads.pop().unwrap() else {
        unreachable!()
    };
    if route == 1 {
        let CarriedPayload::Build(belt) = fresh_build(&w, 1, 398).unwrap() else {
            unreachable!()
        };
        attach_building_to_world(&w, belt.tile, BELT).unwrap();
    }
    attach_building_to_world(&w, b.tile, DROP).unwrap();
    out.0.take();
    let factory = w.tiles.get(&DROP).unwrap().clone();
    unit_production_turn(&w, &out, factory, 1., 0.);
    w.wave_rules.write().unit_cap = 4;
    let held = match route {
        0 => {
            remove_building_from_world(&w, DROP).unwrap();
            false
        }
        1 => {
            assert!(w.tiles.get(&BELT).unwrap().payload.is_some());
            for tick in 2..=48 {
                *w.game_state.simulation_time.write() = tick as f32;
                payload_conveyor::advance(&w, &out, 1.);
            }
            w.tiles.get(&BELT).unwrap().payload.is_some()
        }
        _ => {
            w.enemies.get_mut(&id).unwrap().x = 176.;
            payload::logic_unit_pickup_building(&w, id).unwrap();
            w.enemies.get_mut(&id).unwrap().x = 104.;
            flight::pilot(&w, &out, id, 1.);
            assert_eq!(w.enemies.get(&original).unwrap().x, 104.);
            let carrier = w.enemies.get(&id).unwrap().clone();
            assert!(payload::drop_last(&w, &carrier).unwrap().dropped);
            !w.enemies.get(&id).unwrap().payloads.is_empty()
        }
    };
    assert_eq!(w.enemies.len(), 2);
    let ids = w.active_unit_ids();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0], id);
    let body = w.enemies.get(&ids[1]).unwrap();
    assert_eq!(body.unit_type, kind);
    assert_eq!(held, route == 1 && kind == 0);
    assert_eq!(original != body.id, route == 2);
    assert_eq!(w.strategy.synced.occupied(original), route != 2);
    assert!(w.strategy.synced.occupied(body.id));
    trace.write_bool(held).unwrap();
    trace.write_bool(original != body.id).unwrap();
    if route != 2 {
        trace.write_f(body.x).unwrap();
    } else {
        assert!((body.x - 104.).hypot(body.y - 128.) <= 2.);
    }
}

#[test]
fn dropping_a_live_factory_passenger_keeps_the_pilot_and_both_group_slots() {
    use crate::{
        network::{
            units::test_session,
            world::{ControlledUnit, UnitAuthority},
        },
        state::strategy::sync::Member,
    };
    let save =
        std::path::PathBuf::from(format!("target/factory-pilot-{}.json", std::process::id()));
    let world = boot(&save, &source("[]"));
    let carrier = spawn_unit_world(&world, 24, 1, 128., 128., 0.).unwrap();
    let first = spawn_unit_world(&world, 15, 1, 160., 128., 0.).unwrap();
    let next = spawn_unit_world(&world, 15, 1, 208., 128., 0.).unwrap();
    let mut owner = test_session(7);
    let hull = owner.unit_id;
    owner.controlled_unit = ControlledUnit::Standard(first);
    world.enemies.get_mut(&first).unwrap().authority = UnitAuthority::Player {
        player_id: owner.id,
    };
    world.player_sessions.insert(hull, owner);
    let mut view = world.enemies.get(&first).unwrap().clone();
    view.mark_live_output();
    world
        .enemies
        .get_mut(&carrier)
        .unwrap()
        .payloads
        .push(CarriedPayload::Unit(view));
    let before = world.enemies.get(&carrier).unwrap().clone();
    {
        let mut group = world.unit_group_order.lock();
        group.begin();
        assert_eq!(group.next_turn(), Some(carrier));
        assert_eq!(group.next_turn(), Some(first));
    }
    assert!(payload::drop_last(&world, &before).unwrap().dropped);
    let ids = world.active_unit_ids();
    let replacement = ids[1];
    assert_ne!(replacement, first);
    assert_eq!(ids, [carrier, replacement, next]);
    assert_eq!(world.unit_group_order.lock().next_turn(), Some(next));
    assert_eq!(world.unit_group_order.lock().next_turn(), None);
    let mut order = [next, replacement, carrier];
    world
        .strategy
        .synced
        .order(&mut order, |i| Member::Unit(*i));
    assert_eq!(order, [carrier, replacement, next]);
    assert_eq!(
        world.player_sessions.get(&hull).unwrap().controlled_unit,
        ControlledUnit::Standard(replacement)
    );
    assert_eq!(
        world.enemies.get(&replacement).unwrap().authority,
        UnitAuthority::Player { player_id: 7 }
    );
    assert!(!world.enemies.contains_key(&first) && !world.unit_orders.contains_key(&replacement));
}
