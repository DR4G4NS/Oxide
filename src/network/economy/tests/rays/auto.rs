//! PowerNode.placed, Building.placed and BuildPayload.place have different
//! searches. Compare every endpoint after each individual mutation.
use super::*;
use crate::network::buildings::placement;

#[derive(Clone, Copy)]
enum Event {
    Build(i16, i32),
    Edit(i16, i32),
    Remove(i32),
    Pickup(i32),
    Drop(i32),
    Clear(i32),
    Team(i32, u8),
}
use Event::*;

fn scene(trace: &mut Vec<u8>, events: &[Event]) {
    let w = erekir_test_world();
    *w.game_state.core_health.write() = 0.;
    let mut cargo = None;
    trace.write_b(events.len() as u8).unwrap();
    for &event in events {
        let (op, origin, block) = match event {
            Build(b, p) => {
                place(&w, p, b, 1);
                rebuild_footprints(&w);
                placement::after_placement(&w, p, &[]);
                (0, p, b)
            }
            Edit(b, p) => {
                use crate::logic::{compile, ExecutorState, WorldView};
                let name = crate::game::block_names::block_name_from_id(b).unwrap();
                let code = format!("setblock block @{name} {} {} 1 0", p >> 16, p as i16);
                let mut processor = ExecutorState::new(compile(&code).unwrap(), vec![]);
                processor.privileged = true;
                let create = !w.tiles.contains_key(&p);
                let _ = w.game_state.extras.take_calls();
                processor.run_tick(
                    Some(&WorldView {
                        world: &w,
                        processor_pos: 0,
                        out: &crate::network::outbound::NOOP,
                    }),
                    1,
                );
                assert_eq!(w.tiles.get(&p).unwrap().block, b);
                let calls = w.game_state.extras.take_calls();
                if create {
                    let tile =
                        crate::network::wire::calls::encode_set_tile_frame(p, b, 1, 0).unwrap();
                    assert_eq!(calls, [tile]);
                } else {
                    assert!(calls.is_empty());
                }
                (6, p, b)
            }
            Remove(p) => {
                placement::remove_building_from_world(&w, p).unwrap();
                (1, p, 0)
            }
            Pickup(p) => {
                cargo = Some(placement::detach_building_from_world(&w, p).unwrap());
                (2, p, 0)
            }
            Drop(p) => {
                placement::attach_building_to_world(&w, cargo.take().unwrap(), p).unwrap();
                (3, p, 0)
            }
            Team(p, team) => {
                assert!(placement::change_building_team(&w, p, team));
                (5, p, i16::from(team))
            }
            Clear(p) => {
                power::apply_configuration(&w, p, &[8, 0]);
                (4, p, 0)
            }
        };
        trace.write_b(op).unwrap();
        trace.write_i(origin).unwrap();
        trace.write_s(block).unwrap();
        let mut live: Vec<_> = w
            .tiles
            .iter()
            .filter(|t| crate::game::content::block_stats(t.block).has_power)
            .map(|t| (t.position, t.power_links.clone()))
            .collect();
        live.sort_unstable();
        trace.write_b(live.len() as u8).unwrap();
        for (at, links) in live {
            trace.write_i(at).unwrap();
            trace.write_b(links.len() as u8).unwrap();
            for target in &links {
                assert_ne!(*target, at);
                assert!(w.tiles.get(target).unwrap().power_links.contains(&at));
                trace.write_i(*target).unwrap();
            }
        }
    }
}

#[test]
fn power_node_placement_uses_its_own_range_and_keeps_disconnected_grids_isolated() {
    let mut data = vec![];
    // Range asymmetry, node-to-node priority, dormant links, insulating
    // walls, same-component candidates and pickup in both directions.
    let p = CENTER;
    for node in [302, 303, 304, 319, 410] {
        for d in DIR {
            for peer in [302, 303, 304, 306, 319, 410] {
                for gap in [5, 12] {
                    scene(&mut data, &[Build(peer, p + d * gap), Build(node, p)]);
                }
            }
            for target in [p, p + d * 5] {
                scene(
                    &mut data,
                    &[
                        Build(node, p),
                        Build(306, p + d * 5),
                        Team(target, 2),
                        Team(target, 1),
                    ],
                );
            }
            // World edits initialize a new building without a construction
            // callback. A subsequent real placement can still find it.
            let q = p + d * 5;
            for (first, last) in [(node, 306), (306, node)] {
                scene(&mut data, &[Build(first, p), Edit(last, q)]);
                scene(&mut data, &[Edit(first, p), Build(last, q), Edit(last, q)]);
                scene(&mut data, &[Edit(first, p), Edit(last, q)]);
            }
            // The insulated ray starts at the newly placed building.
            // A ray in the opposite direction can visit different cells.
            for offset in [0, 1] {
                let m = p + d * 3 + if d.abs() == 1 { EAST * offset } else { offset };
                let target = p + d * 6 + if d.abs() == 1 { EAST } else { 1 };
                scene(
                    &mut data,
                    &[Build(node, p), Build(220, m), Build(306, target)],
                );
                scene(
                    &mut data,
                    &[Build(306, target), Build(220, m), Build(node, p)],
                );
            }
            for wall in [220, 221] {
                let m = p + d * 3;
                scene(
                    &mut data,
                    &[
                        Build(node, p),
                        Build(wall, m),
                        Build(306, p + d * 6),
                        Remove(m),
                        Build(306, p - d * 5),
                    ],
                );
            }
            for moving in [false, true] {
                let b = p + d * 5;
                let (from, to) = if moving { (p, p + d) } else { (b, b - d) };
                scene(
                    &mut data,
                    &[Build(node, p), Build(306, b), Pickup(from), Drop(to)],
                );
            }
            scene(
                &mut data,
                &[
                    Build(node, p),
                    Build(306, p + d * 5),
                    Clear(p),
                    Build(306, p - d * 5),
                ],
            );
            scene(
                &mut data,
                &[
                    Build(306, p + d * 4),
                    Build(306, p + d * 5),
                    Build(302, p - d * 5),
                    Build(node, p),
                ],
            );
        }
        for offset in 0..4 {
            let directions: Vec<_> = (0..4).map(|i| DIR[(i + offset) % 4]).collect();
            let mut orders = vec![];
            for r in [4, 8, 12] {
                for d in &directions {
                    orders.push(Build(306, p + d * r))
                }
            }
            orders.push(Build(node, p));
            scene(&mut data, &orders);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("auto-links.bin"), data).unwrap();
    }
}
