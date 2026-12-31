//! Compare the server side of BuildingControlSelect. Record all nested
//! calls in order, including the ID of the unit before any reassignment.
use super::*;
use crate::network::{
    buildings::{construction::block_footprint, payload::Motion, turret::TurretState},
    wire::unit_control::select,
    world::{CarriedPayload, UnitAuthority},
};

#[derive(Default)]
struct Calls(RefCell<Vec<u8>>);
impl FrameEmit for Calls {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0
            .borrow_mut()
            .extend(read_packet(&frame[2..]).unwrap());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        panic!("unexpected direct reply")
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn selecting_a_core_or_entering_a_payload_keeps_the_previous_unit_reference() {
    let mut data = Vec::new();
    let mut counts = [0; 3];
    for block in [
        339, 340, 341, 342, 343, 344, 349, 266, 380, 381, 389, 393, 394, 395, 398, 399, 400, 401,
        402, 403, 404, 405, 408, 417,
    ] {
        for pilot in [-2, -1, 0, 1, 15, 24, 35, 40, 58] {
            for scenario in 0..6 {
                let status = run_case(&mut data, block, pilot, scenario);
                counts[status] += 1;
            }
        }
    }
    assert!(counts.iter().all(|&v| v > 50), "{counts:?}");
    if let Some(dir) = std::env::var_os("OXIDE_SELECT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("select.bin"), data).unwrap();
    }
}

fn run_case(data: &mut Vec<u8>, block: i16, pilot: i16, scenario: u8) -> usize {
    let mut w = authority_world();
    w.floors.fill(33);
    let team = if scenario == 1 { 2 } else { 1 };
    w.wave_rules.write().env = if scenario == 4 { 0 } else { 1 };
    w.wave_rules.write().possession_allowed = scenario != 2;
    core(&w, 1, MAIN, 341);
    if (339..=344).contains(&block) {
        core(&w, team, SITE, block);
    }
    let tile = DynamicTile {
        position: SITE,
        block,
        team,
        health: 200.,
        rotation: 2,
        occupied: block_footprint(&w, SITE, block).unwrap(),
        enabled: scenario != 5,
        ..Default::default()
    };
    w.tiles.insert(SITE, tile);
    let mut p = session(1);
    let avatar = p.unit_id;
    let x = match scenario {
        3 => 264.,
        5 => 177.,
        _ => 163.,
    };
    let y = 166.;
    p.x = x;
    p.y = y;
    register_pilot(&w, &p, 1, 35);
    w.player_sessions.insert(avatar, p.clone());
    let previous = match pilot {
        -2 => {
            w.tiles.insert(
                SECOND,
                DynamicTile {
                    position: SECOND,
                    team: 1,
                    block: 349,
                    health: 200.,
                    occupied: vec![SECOND],
                    turret: Some(Box::<TurretState>::default()),
                    ..Default::default()
                },
            );
            apply_unit_control(&w, &mut p, 1, SECOND).unwrap();
            SECOND
        }
        -1 => avatar,
        _ => {
            let id = spawn_unit_world(&w, pilot, 1, x, y, 67.).unwrap();
            apply_unit_control(&w, &mut p, 2, id).unwrap();
            id
        }
    };
    data.write_s(block).unwrap();
    data.write_s(pilot).unwrap();
    data.write_b(scenario).unwrap();
    data.write_i(previous).unwrap();
    let calls = Calls::default();
    let candidate = select::candidate(&w, &p, SITE);
    data.write_b(candidate.is_some() as u8).unwrap();
    let changed = candidate
        .as_ref()
        .is_some_and(|t| select::apply(&w, &mut p, t, &calls).unwrap());
    let body = calls.0.into_inner();
    assert_eq!(changed, !body.is_empty());
    data.write_s(body.len() as i16).unwrap();
    data.extend(body);
    let state = w.players.get(&p.unit_id).unwrap().clone();
    let kind = if state.dead {
        -1
    } else {
        match p.controlled_unit {
            ControlledUnit::Building(_) => -2,
            ControlledUnit::Standard(id) => w.enemies.get(&id).unwrap().unit_type,
            ControlledUnit::Core => state.core_kind.unwrap(),
        }
    };
    data.write_s(kind).unwrap();
    assert_eq!(w.player_sessions.len(), 1);
    assert_eq!(w.players.len(), 1);
    if changed && !state.dead {
        assert_ne!(avatar, p.unit_id);
        data.write_f(state.x).unwrap();
        data.write_f(state.y).unwrap();
    }
    data.write_b(match pilot {
        -2 => true,
        -1 => !changed,
        _ => w.enemies.contains_key(&previous),
    } as u8)
        .unwrap();
    let t = w.tiles.get(&SITE).unwrap().clone();
    if let Some(CarriedPayload::Unit(u)) = t.payload.as_deref() {
        assert!(state.dead);
        assert_ne!(u.id, previous);
        assert!(!matches!(u.authority, UnitAuthority::Player { .. }));
        assert!(!w.active_unit_ids().contains(&previous));
        assert_eq!(state.respawn_timer, 60.);
        data.write_s(u.unit_type).unwrap();
        if !matches!(block, 398..=401) {
            let (dx, dy) = if matches!(block, 402..=405 | 417) {
                let motion = Motion::get(&t);
                (motion.x, motion.y)
            } else {
                (
                    t.payload_accum.first().copied().unwrap_or(0.),
                    t.payload_accum.get(1).copied().unwrap_or(0.),
                )
            };
            for v in [dx, dy, t.payload_rotation] {
                data.write_f(v).unwrap();
            }
        }
        return 2;
    }
    data.write_s(-1).unwrap();
    usize::from(changed)
}
