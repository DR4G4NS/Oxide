//! A processor selects the footprint at the unit's coordinates. Even when
//! a command could enter a solid building from outside, payEnter cannot.
use super::*;
use crate::{
    logic::{compile_for, ExecutorState, WorldView},
    network::{buildings::payload::Motion, outbound::capture::CapturedPackets},
};

#[test]
fn logic_entry_compares_control_select_and_payload_motion_at_edges() {
    let pos = (20 << 16) | 20;
    let mut bytes = vec![];
    let mut accepted = 0;
    let mut attempts = 0;
    for block in (377..=383)
        .chain(386..=396)
        .chain(398..=405)
        .chain([408, 409, 417, 339])
    {
        let w = setup(block);
        let program = compile_for(
            "ucontrol payEnter 0 0 0 0 0",
            true,
            true,
            w.game_state.simulation_version,
        )
        .0
        .unwrap();
        let mut initial = w.tiles.get(&pos).unwrap().clone();
        initial.rotation = 3;
        let (cx, cy) = building_center(pos, block);
        let r = f32::from(crate::game::content::block_size(block)) * 4.;
        for kind in [
            0, 1, 2, 3, 6, 9, 15, 20, 24, 30, 35, 38, 42, 45, 49, 52, 54, 56, 57, 58,
        ] {
            for (case, dx, dy) in [
                (0, 0., 0.),
                (1, 3.25, -2.5),
                (2, r - 0.01, -r),
                (3, -r - 0.01, 0.),
                (4, 0., r),
                (5, -r, r - 0.01),
                (6, -r + 0.01, -r + 0.01),
                (7, 0., 0.),
                (8, 0., 0.),
            ] {
                if case == 8 && !is_core_ship_type(kind) {
                    continue;
                }
                w.tiles.insert(pos, initial.clone());
                let team = if case == 7 { 2 } else { 1 };
                let (x, y) = (cx + dx, cy + dy);
                let id = spawn_unit_world(&w, kind, team, x, y, 27.).unwrap();
                w.enemies.get_mut(&id).unwrap().spawned_by_core = case == 8;
                let out = CapturedPackets::default();
                let execute = |id: i32, out: &CapturedPackets| {
                    let mut state = ExecutorState::new(program.clone(), vec![]);
                    state.privileged = true;
                    state.bound_unit = Some(id);
                    state.run_tick(
                        Some(&WorldView {
                            world: &w,
                            processor_pos: 0,
                            out,
                        }),
                        1,
                    );
                };
                execute(id, &out);
                let sent = out.0.into_inner();
                let inside = !w.enemies.contains_key(&id);
                bytes.write_s(block).unwrap();
                bytes.write_s(kind).unwrap();
                bytes.write_b(case).unwrap();
                bytes.write_f(x).unwrap();
                bytes.write_f(y).unwrap();
                bytes.write_i(id).unwrap();
                bytes.write_bool(inside).unwrap();
                bytes.write_b(sent.len() as u8).unwrap();
                for packet in sent {
                    bytes.write_b(packet.len() as u8).unwrap();
                    bytes.extend(packet);
                }
                let t = w.tiles.get(&pos).unwrap().clone();
                assert_eq!(inside, t.payload.is_some());
                let (px, py) = if (402..=417).contains(&block) {
                    let m = Motion::get(&t);
                    (m.x, m.y)
                } else {
                    (
                        t.payload_accum.first().copied().unwrap_or_default(),
                        t.payload_accum.get(1).copied().unwrap_or_default(),
                    )
                };
                for f in [px, py, t.payload_rotation] {
                    bytes.write_f(f).unwrap();
                }
                bytes.write_i(t.stored_amount).unwrap();
                if inside {
                    let Some(CarriedPayload::Unit(passenger)) = t.payload.as_deref() else {
                        panic!()
                    };
                    assert_eq!(passenger.unit_type, kind);
                    assert_ne!(passenger.id, id);
                    assert!(matches!(passenger.authority, UnitAuthority::Logic { .. }));
                    assert!(!w.unit_orders.contains_key(&id));
                    assert!(!w.game_state.extras.logic_controls.contains_key(&id));
                    let next = spawn_unit_world(&w, kind, team, x, y, 27.).unwrap();
                    let busy = CapturedPackets::default();
                    execute(next, &busy);
                    assert!(busy.0.into_inner().is_empty());
                    assert!(w.enemies.remove(&next).is_some());
                    assert!(matches!(w.tiles.get(&pos).unwrap().payload.as_deref(),
                        Some(CarriedPayload::Unit(stored)) if stored.id==passenger.id));
                    w.unit_orders.remove(&next);
                    w.unregister_unit_group(next);
                    accepted += 1;
                } else {
                    w.enemies.remove(&id);
                    w.unit_orders.remove(&id);
                    w.unregister_unit_group(id);
                }
                attempts += 1;
            }
        }
    }
    eprintln!("Logic entry attempts={attempts} accepted={accepted}");
    assert_eq!((attempts, accepted), (4860, 690));
    trace("logic-entry.bin", bytes);
}
