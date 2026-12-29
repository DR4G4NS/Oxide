//! A world processor can replace an earlier entry or retire itself.
//! Count program entries between yields and the first motion of a
//! newly placed conveyor, as well as the resulting slot order.
use super::*;
use crate::network::{
    buildings::placement::after_placement, outbound::NOOP, simulation::frame,
    world::stamp_new_building,
};

const POS: [i32; 3] = [(10 << 16) | 10, (12 << 16) | 10, (14 << 16) | 10];
const OBSERVE: &str = "op add calls calls 1\nwait 0";
const ACTIONS: [&str; 6] = [
    "setblock block @air 12 10 @derelict 0",
    "setblock block @air 10 10 @derelict 0",
    "setblock block @air 14 10 @derelict 0",
    "setblock block @titanium-conveyor 12 10 @sharded 0\ngetblock building belt 12 10\nsetprop @copper belt 1",
    "setblock block @air 12 10 @derelict 0\nsetblock block @conveyor 12 10 @sharded 0\ngetblock building belt 12 10\nsetprop @copper belt 1",
    "setblock block @air 12 10 @derelict 0\nsetblock block @air 14 10 @derelict 0",
];

#[test]
fn world_edits_update_the_live_building_cursor_including_replacements() {
    let mut data = Vec::new();
    data.write_utf(OBSERVE).unwrap();
    let mut extra = 0;
    let mut advanced = 0;
    for action in ACTIONS {
        let program = format!(
            "op add calls calls 1\njump {} notEqual calls 1\n{action}\nwait 0",
            2 + action.lines().count()
        );
        data.write_utf(&program).unwrap();
        for order in [
            [0usize, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let w = logic_test_world("logic-edits");
            w.wave_rules.write().can_game_over = false;
            for index in order {
                let position = POS[index];
                data.write_b(index as u8).unwrap();
                let mut tile = DynamicTile {
                    position,
                    block: if index == 1 { 257 } else { 443 },
                    team: 1,
                    occupied: vec![position],
                    config: match index {
                        0 => config(&program, &[]),
                        1 => vec![0],
                        _ => config(OBSERVE, &[]),
                    },
                    ..Default::default()
                };
                stamp_new_building(&w, &mut tile);
                w.tiles.insert(position, tile);
                after_placement(&w, position, &[]);
            }
            for tick in 0..8 {
                frame::update(&w, &NOOP, 1.);
                for pos in POS {
                    let (block, slot, progress) = if let Some(tile) = w.tiles.get(&pos) {
                        let slot = w
                            .game_state
                            .extras
                            .buildings
                            .lock()
                            .slot(pos, tile.generation);
                        (
                            tile.block,
                            slot.map_or(-1, |s| s as i32),
                            tile.conveyor_items.first().map_or(-1., |e| e.1),
                        )
                    } else {
                        (0, -1, -1.)
                    };
                    let calls = w
                        .logic_executors
                        .get(&pos)
                        .map_or(-1, |state| var_num(&state, "calls") as i32);
                    data.write_s(block).unwrap();
                    data.write_i(slot).unwrap();
                    data.write_i(calls).unwrap();
                    data.write_f(progress).unwrap();
                    if tick == 1 {
                        extra += i32::from(calls > 1);
                        advanced += i32::from(progress > 0.);
                    }
                }
            }
        }
    }
    assert_eq!((extra, advanced), (5, 12));
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-edits.bin"), data).unwrap();
    }
}

#[test]
fn repeated_earlier_replacements_cannot_keep_a_frame_open_indefinitely() {
    use crate::network::buildings::activity;
    let world = logic_test_world("cyclic-replacement");
    for (age, position) in POS.into_iter().enumerate() {
        world.tiles.insert(
            position,
            DynamicTile {
                position,
                block: 443,
                team: 1,
                generation: age as u64 + 1,
                ..Default::default()
            },
        );
    }
    let mut visits = 0;
    let cells = (world.width * world.height) as usize;
    activity::advance(
        &world,
        1.,
        |_| true,
        |tile| {
            visits += 1;
            assert!(visits <= cells + POS.len());
            if tile.position == POS[1] {
                // Swapping the two outside members over and over keeps
                // the cursor on the middle one until this pass is bounded.
                let pos = POS[2 * (visits % 2)];
                let next = {
                    let mut earlier = world.tiles.get_mut(&pos).unwrap();
                    earlier.generation += 3;
                    earlier.generation
                };
                world.game_state.extras.buildings.lock().placed(pos, next);
            }
            true
        },
    );
    assert_eq!(visits, cells + POS.len());
}
