use super::*;
use crate::network::{
    buildings::{
        data::BuildingData,
        processor::{self, Processor},
    },
    codec::Writes,
    simulation::simulate_logic,
    world::DynamicTile,
};

const CELL: i32 = (14 << 16) | 14;

fn config(source: &str, names: &[(&str, i16, i16)]) -> Vec<u8> {
    let code = LogicContainer {
        source: source.into(),
        names: names.iter().map(|x| x.0.to_owned()).collect(),
        links: names.iter().map(|x| (x.1, x.2)).collect(),
    };
    let bytes = code.compress().unwrap();
    let mut raw = vec![14];
    raw.write_i(bytes.len() as i32).unwrap();
    raw.extend_from_slice(&bytes);
    raw
}

#[test]
fn live_logic_builds_keep_execution_and_absolute_save_links_across_480_ticks() {
    let program = "op add count count 1\nset step @counter\nset ref @lead\nset greeting \"Δ\"\nset speed @ipt\ngetlink alias 0\nwrite count cell1 5\nread copy cell1 5\nwait 0.05\nsetrate 1\nwait 0\nsetrate 2000\njump 0 always 0 0";
    let mut data = Vec::new();
    data.write_utf(program).unwrap();
    for block in [432, 433, 434, 443] {
        let (world, pos) = ubind_world(1);
        world.tiles.insert(
            CELL,
            DynamicTile {
                position: CELL,
                block: 435,
                team: 1,
                ..Default::default()
            },
        );
        {
            let mut tile = world.tiles.get_mut(&pos).unwrap();
            tile.block = block;
            tile.config = config(program, &[("cell1", 4, 4)]);
            tile.building_data = Some(Box::new(BuildingData::Processor(Processor {
                tag: Some("Áλ".into()),
                icon: 0xf07e,
                ..Processor::default()
            })));
        }
        let out = dashmap::DashMap::new();
        let mut saved_count = 0.;
        for tick in 0..480 {
            if block == 434 && tick % 100 == 0 {
                let mut tile = world.tiles.get_mut(&pos).unwrap();
                tile.stored_liquid = 3;
                tile.liquid_amount = 7.02;
                tile.liquid_inventory.clear();
            }
            world.tiles.get_mut(&pos).unwrap().enabled = !(98..111).contains(&tick);
            world.wave_rules.write().disable_world_processors = (174..191).contains(&tick);
            world.wave_rules.write().world_processor_player_link = !(220..241).contains(&tick);
            simulate_logic(&world, &out, 1.);
            let tile = world.tiles.get(&pos).unwrap().clone();
            let mut bytes = Vec::new();
            processor::write_tail(&mut bytes, &tile).unwrap();
            data.write_i(bytes.len() as i32).unwrap();
            data.extend_from_slice(&bytes);
            data.write_f(tile.liquid_amount).unwrap();
            let value = world
                .tiles
                .get(&CELL)
                .unwrap()
                .memory
                .get(5)
                .copied()
                .unwrap_or_default();
            data.write_d(value).unwrap();
            if tick == 0 {
                assert_eq!(
                    tile.processor().unwrap().accumulator,
                    f32::from(processor::budget(block))
                );
            }
            if tick == 359 {
                saved_count = value;
                assert!(saved_count > 1.);
                let mut restored = tile;
                restored.config.clear();
                restored.building_data = None;
                processor::read_tail(&mut restored, &bytes, 5).unwrap();
                let restored: DynamicTile =
                    serde_json::from_slice(&serde_json::to_vec(&restored).unwrap()).unwrap();
                assert_eq!(restored.config, config(program, &[("cell1", 4, 4)]));
                assert_eq!(restored.processor().unwrap().tag.as_deref(), Some("Áλ"));
                world.tiles.insert(pos, restored);
                world.logic_executors.remove(&pos);
            }
        }
        assert!(world.tiles.get(&CELL).unwrap().memory[5] > saved_count);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("logic-processors.bin"),
            data,
        )
        .unwrap();
    }
}

#[derive(Default)]
struct Capture(std::cell::RefCell<Vec<Vec<u8>>>);

impl crate::network::outbound::FrameEmit for Capture {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().push(frame);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn sync_instruction_sends_typed_variables_by_executor_id_only_when_requested() {
    let source="set amount 1.5\nsync amount\nset title \"ácido😀\"\nsync title\nset material @lead\nsync material\nset owner @this\nsync owner\nstop";
    let (world, pos) = ubind_world(1);
    let out = Capture::default();
    let mut data = Vec::new();
    data.write_utf(source).unwrap();
    for block in [432, 443] {
        {
            let mut tile = world.tiles.get_mut(&pos).unwrap();
            tile.block = block;
            tile.config = config(source, &[]);
            tile.building_data = None;
        }
        simulate_logic(&world, &out, 120.);
        let frames = out.0.take();
        if block == 432 {
            assert!(frames.is_empty());
            continue;
        }
        assert_eq!(frames.len(), 4);
        for (id, frame) in frames.into_iter().enumerate() {
            let packet = crate::network::codec::read_tcp_packet(frame.as_slice()).unwrap();
            assert_eq!(packet[0], crate::network::protocol::SYNC_VARIABLE_PACKET_ID);
            assert_eq!(&packet[1..5], &pos.to_be_bytes());
            assert_eq!(&packet[5..9], &((id + 1) as i32).to_be_bytes());
            assert_eq!(packet[9], [11, 4, 5, 12][id]);
            data.write_i((packet.len() - 1) as i32).unwrap();
            data.extend_from_slice(&packet[1..]);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-variables.bin"), data).unwrap();
    }
}

fn toggle(world: &crate::network::world::DynamicWorld, pos: i32, target: i32) -> bool {
    let tile = world.tiles.get(&pos).unwrap().clone();
    let mut raw = vec![1];
    raw.write_i(target).unwrap();
    assert!(crate::network::wire::tile_config::valid_tile_config(
        tile.block, &raw
    ));
    processor::links::apply_config(world, &tile, &raw)
}

#[test]
fn link_toggle_preserves_variables_validates_team_range_and_resets_only_owned_disables() {
    let (world, pos) = ubind_world(1);
    let out = Capture::default();
    world.tiles.get_mut(&pos).unwrap().config =
        config("set foo 9\ncontrol enabled cell1 0 0 0 0\nstop", &[]);
    let second = CELL + 1;
    for (position, block, team) in [
        (CELL, 435, 1),
        (second, 435, 1),
        (CELL + 2, 435, 2),
        (CELL + 3, 444, 1),
        ((30 << 16) | 14, 435, 1),
    ] {
        world.tiles.insert(
            position,
            DynamicTile {
                position,
                block,
                team,
                ..Default::default()
            },
        );
    }
    assert!(!toggle(&world, pos, CELL + 2));
    assert!(!toggle(&world, pos, CELL + 3));
    assert!(!toggle(&world, pos, (30 << 16) | 14));
    assert!(toggle(&world, pos, CELL));
    assert!(toggle(&world, pos, second));
    simulate_logic(&world, &out, 4.);
    assert!(!world.tiles.get(&CELL).unwrap().enabled);
    assert_eq!(
        world.tiles.get(&CELL).unwrap().modifiers.disabled_by,
        Some(pos)
    );
    assert_eq!(
        world.logic_executors.get(&pos).unwrap().links,
        [CELL, second]
    );
    assert!(toggle(&world, pos, CELL));
    assert!(world.tiles.get(&CELL).unwrap().enabled);
    simulate_logic(&world, &out, 1.);
    let state = world.logic_executors.get(&pos).unwrap();
    assert_eq!(state.links, [second]);
    assert_eq!(var_num(&state, "foo"), 9.);
    drop(state);
    assert!(toggle(&world, pos, CELL));
    let saved = world.tiles.get(&pos).unwrap().clone();
    let code = parse_logic_container(&saved.config[5..]).unwrap();
    assert_eq!(code.names, ["cell2", "cell1"]);
    assert_eq!(code.links, [(4, 5), (4, 4)]);
    {
        let mut target = world.tiles.get_mut(&CELL).unwrap();
        target.enabled = false;
        target.modifiers.disabled_by = Some(second);
    }
    assert!(toggle(&world, pos, CELL));
    assert!(!world.tiles.get(&CELL).unwrap().enabled);
    let mut tile = world.tiles.get(&pos).unwrap().clone();
    tile.block = 443;
    world.tiles.insert(pos, tile.clone());
    assert!(!toggle(&world, pos, CELL));
    world.wave_rules.write().allow_edit_world_processors = true;
    world.wave_rules.write().world_processor_player_link = false;
    assert!(!toggle(&world, pos, CELL));
    assert!(toggle(&world, pos, CELL + 2));
    let tile = world.tiles.get(&pos).unwrap().clone();
    let mut tag = vec![4];
    tag.write_typeio_string(Some("Δ😀")).unwrap();
    assert!(processor::links::apply_config(&world, &tile, &tag));
    assert_eq!(
        world
            .tiles
            .get(&pos)
            .unwrap()
            .processor()
            .unwrap()
            .tag
            .as_deref(),
        Some("Δ😀")
    );
}

#[test]
fn processor_reads_and_writes_cross_shards_and_self_without_permitting_enemy_changes() {
    let (world, pos) = ubind_world(1);
    let out = Capture::default();
    world.tiles.get_mut(&pos).unwrap().config=config("set value 13\nwrite 24 @this \"value\"\nread self @this \"value\"\nwrite 7 processor1 \"x\"\nread got processor1 \"x\"\nread link processor1 0\nstop",&[("processor1",4,4)]);
    world.tiles.insert(
        CELL,
        DynamicTile {
            position: CELL,
            block: 432,
            team: 1,
            config: config("set x 44\nstop", &[("processor1", -4, -4)]),
            ..Default::default()
        },
    );
    simulate_logic(&world, &out, 8.);
    let state = world.logic_executors.get(&pos).unwrap();
    assert_eq!(var_num(&state, "self"), 24.);
    assert_eq!(var_num(&state, "got"), 7.);
    assert_eq!(
        state.vars[state.program.var_index("link").unwrap()].objval,
        LObject::Building(pos)
    );
    drop(state);
    let view = WorldView {
        world: &world,
        processor_pos: pos,
        out: &out,
    };
    world.tiles.get_mut(&CELL).unwrap().team = 2;
    let target = LVar::new_obj("", LObject::Building(CELL));
    let key = LVar::new_obj("", LObject::Str("x".into()));
    view.write_value(&target, &key, &LVar::new_num("", 998.), false);
    assert!(view.read_value(&target, &key, false).is_none());
    assert!(matches!(
        view.read_value(&target, &key, true),
        Some(SensorValue::Num(7.))
    ));
}
