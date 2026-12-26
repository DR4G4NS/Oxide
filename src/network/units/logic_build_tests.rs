//! Drive compiled processor instructions through the ordinary unit tick.
use super::{builder_tests::builder_world, wave_tests::place, *};
use crate::{
    game::unit_types::unit_name_from_id,
    logic::{compile, ExecutorState, WorldView},
    network::{
        buildings::construction::is_construct_block,
        codec::{read_packet, Writes},
        core_inventory::core_item_capacity,
        economy::{items_for_team, items_for_team_mut},
        outbound::FrameEmit,
        protocol::*,
        simulation::{simulate_allied_units, simulate_unit_elevation},
    },
};

#[derive(Default)]
struct Frames(std::cell::RefCell<Vec<(u8, Vec<u8>)>>);
impl FrameEmit for Frames {
    fn broadcast(&self, frame: Vec<u8>) {
        let body = read_packet(&frame[2..]).unwrap();
        let key = match body[0] {
            BEGIN_PLACE_PACKET_ID => 0,
            CONSTRUCT_FINISH_PACKET_ID => 1,
            BEGIN_BREAK_PACKET_ID => 2,
            DECONSTRUCT_FINISH_PACKET_ID => 3,
            _ => return,
        };
        self.0.borrow_mut().push((key, body[1..].to_owned()));
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

const CORE: i32 = (20 << 16) | 20;
const PROCESSOR: i32 = (35 << 16) | 45;

fn execute(world: &DynamicWorld, out: &Frames, kind: i16, command: &str, privileged: bool) {
    let script = format!(
        "ubind @{}\n{command}\nstop",
        unit_name_from_id(kind).unwrap()
    );
    let mut state = ExecutorState::new(compile(&script).unwrap(), vec![]);
    state.privileged = privileged;
    let view = WorldView {
        world,
        processor_pos: PROCESSOR,
        out,
    };
    for _ in script.lines() {
        state.run_tick(Some(&view), 1);
    }
    assert!(state.bound_unit.is_some());
}

fn sample(world: &DynamicWorld, id: i32, team: u8, pos: i32, data: &mut Vec<u8>) -> i16 {
    let unit = world.enemies.get(&id).unwrap().clone();
    let plan = unit.build_plans.first();
    let tile = world.tiles.get(&pos).map(|t| t.clone()).unwrap_or_default();
    let p = if is_construct_block(tile.block) {
        tile.production_progress
    } else {
        0.
    };
    for val in [
        unit.x,
        unit.y,
        unit.velocity_x,
        unit.velocity_y,
        unit.rotation,
        unit.elevation,
        plan.map_or(-1., |p| p.position as f32),
        plan.map_or(0., |p| f32::from(p.breaking)),
        f32::from(tile.block),
        f32::from(tile.team),
        p,
        items_for_team(world, team)[0] as f32,
    ] {
        assert!(val.is_finite());
        data.write_f(val).unwrap();
    }
    tile.block
}

#[test]
fn logic_builders_keep_movement_typed_configs_team_payments_and_break_refunds() {
    let mut data = Vec::new();
    let mut counts = [0; 4];
    let mut outcomes = [0; 15];
    for kind in [5, 6, 7, 21, 22, 23, 35, 58] {
        for (mode, completions) in outcomes.iter_mut().enumerate() {
            let world = builder_world();
            let team = if (mode + kind as usize).is_multiple_of(2) {
                1
            } else {
                2
            };
            {
                let mut rules = world.wave_rules.write();
                rules.waves_enabled = false;
                rules.enemy_core_build_radius = 0.;
                rules.logic_unit_control = true;
                rules.logic_unit_build = !matches!(mode, 8 | 9);
                rules.logic_unit_deconstruct = mode != 13;
                rules.infinite_resources = mode == 11;
                if mode == 6 {
                    rules.build_cost_multiplier = 1.25;
                    rules.deconstruct_refund_multiplier = 0.75;
                    rules
                        .team_rules
                        .entry(team)
                        .or_default()
                        .build_speed_multiplier = 1.25;
                }
            }
            place(&world, CORE, 339, team);
            place(&world, PROCESSOR, 432, team);
            let far = matches!(mode, 1 | 2 | 11);
            let tx = if far { 112 } else { 72 };
            let at = (tx << 16) | 59;
            let block = if mode == 4 { 264 } else { 217 };
            let breaking = matches!(mode, 5..=7 | 12..=14);
            if breaking {
                place(&world, at, block, team);
            }
            let stock = match mode {
                3 => 5,
                7 => core_item_capacity(&world, team) - 2,
                _ => 500,
            };
            *items_for_team_mut(&world, team) = vec![stock; 22];
            let id = spawn_unit_world(&world, kind, team, 480., 445., 137.).unwrap();
            let out = Frames::default();
            let source = match mode {
                4 => "ucontrol build 72 59 @sorter 0 @lead".to_owned(),
                12 => "ucontrol build 73 62 @copper-wall-large 0 0\nucontrol deconstruct 72 59"
                    .to_owned(),
                5 | 6 | 13 | 14 => "ucontrol deconstruct 72 59".to_owned(),
                7 => "ucontrol deconstruct 73 60".to_owned(),
                _ => format!(
                    "{}set selected @copper-wall-large\nucontrol build {tx}.49 59.5 selected -1 42",
                    if mode == 1 {
                        "ucontrol move 92 57\n"
                    } else {
                        ""
                    }
                ),
            };
            execute(&world, &out, kind, &source, mode == 9);
            data.write_s(kind).unwrap();
            data.write_b(mode as u8).unwrap();
            data.write_b(team).unwrap();
            data.write_i(id).unwrap();
            let mut last = 0;
            for t in 1..=480 {
                if mode == 3 && t == 193 {
                    items_for_team_mut(&world, team)[0] = 500;
                }
                if mode == 14 && t % 23 == 0 {
                    execute(&world, &out, kind, "ucontrol deconstruct 72 59", false);
                }
                if mode == 10 && t == 11 {
                    execute(&world, &out, kind, "ucontrol stop", false);
                }
                *world.game_state.simulation_time.write() = t as f32;
                collision::sample_motion(&world, 1.);
                simulate_allied_units(&world, &out, 1.);
                simulate_unit_elevation(&world, 1.);
                last = sample(&world, id, team, at, &mut data);
            }
            if last == block {
                *completions += 1;
            }
            if mode == 4 && last == block {
                assert_eq!(world.tiles.get(&at).unwrap().config, vec![5, 0, 0, 1]);
            }
            let packets = out.0.into_inner();
            data.write_i(packets.len() as i32).unwrap();
            for (key, bytes) in packets {
                data.write_b(key).unwrap();
                data.write_i(bytes.len() as i32).unwrap();
                data.extend_from_slice(&bytes);
                counts[key as usize] += 1;
            }
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_BUILDER_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/logic-build.bin"), data).unwrap();
    }
    assert_eq!(outcomes, [8, 7, 0, 8, 8, 0, 0, 0, 0, 8, 0, 8, 0, 8, 0]);
    assert_eq!(counts, [56, 47, 40, 40]);
}
