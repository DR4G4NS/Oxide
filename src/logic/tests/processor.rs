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
    let program = "op add count count 1\nset step @counter\nset ref @lead\nset greeting \"Δ\"\nset speed @ipt\nset centerX @thisx\nset centerY @thisy\ngetlink alias 0\nwrite count cell1 5\nread copy cell1 5\nwait 0.05\nsetrate 1\nwait 0\nsetrate 2000\njump 0 always 0 0";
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
                processor::read_tail(&mut restored, &bytes, 5, &Default::default()).unwrap();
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
    let mut data = Vec::new();
    let shifted=format!("jump 7 always 0 0\nset dest first\ncutscene pan cx cy velocity spare\neffect warn x y scale tint data\nplaysound true sid volume pitch pan posX posY limit\nplaymusic track interrupt\nucontrol move first y u v w\n{source}");
    for (source, offset) in [(source, 0), (shifted.as_str(), 23)] {
        let (world, pos) = ubind_world(1);
        let out = Capture::default();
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
                assert_eq!(&packet[5..9], &((id + 1 + offset) as i32).to_be_bytes());
                assert_eq!(packet[9], [11, 4, 5, 12][id]);
                data.write_i((packet.len() - 1) as i32).unwrap();
                data.extend_from_slice(&packet[1..]);
            }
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

#[test]
fn assembled_operand_slots_match_sync_and_processor_save_order() {
    use crate::compat_target::SimulationVersion;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut count = 0;
        let cases = [
            "set dst src",
            "op add dst a b",
            "op abs dst a b",
            "select dst equal test cmp a b",
            "read dst object addr",
            "write src object addr",
            "jump 0 equal a b",
            "jump 0 always a b",
            "wait delay",
            "getlink dst addr",
            "sensor dst object key",
            "print value",
            "printchar value",
            "format value",
            "draw clear a b c d e f",
            "draw print a b c d e f",
            "drawflush dest",
            "printflush dest",
            "packcolor dst a b c d",
            "unpackcolor a b c d src",
            "control enabled target a b c d",
            "control shoot target a b c d",
            "setrate speed",
            "ubind subject",
            "ucontrol move x y u v w",
            "ucontrol within x y range done extra",
            "ucontrol getBlock x y type building floor",
            "ucontrol stop a b c d e",
            "radar enemy any any distance radar order dst",
            "uradar enemy any any distance ignored order dst",
            "ulocate building core enemy ore x y found which",
            "ulocate ore core enemy ore x y found which",
            "query rect unit faction x y w h",
            "getblock block dest x y",
            "setblock block kind x y faction rotation",
            "spawn kind x y rotation faction dst",
            "bullet shot kind ammo x y angle faction owner damage scale life",
            "status false wet target duration",
            "weathersense dst weather",
            "weatherset weather enabled",
            "spawnwave x y natural",
            "setrule waves value faction x y width",
            "message mission time result",
            "cutscene pan x y velocity spare",
            "cutscene stop a b c d",
            "effect warn x y scale tint data",
            "explosion faction x y size damage air ground pierce effect",
            "fetch unit result faction n kind",
            "sync src",
            "clientdata channel value reliable",
            "getflag dst key",
            "setflag key value",
            "setprop key target value",
            "playsound true id volume pitch pan x y limit",
            "playsound false id volume pitch pan x y limit",
            "playmusic track interrupt",
            "setmarker pos id x y extra",
            "makemarker point id x y replace",
            "localeprint text",
            "stop",
            "end",
            "noop",
            "cutscene pan 0 0 0 0",
            "effect warn 0 0 2 %ffaaff",
            "playmusic \"game1\" true",
            "playsound true 1 1 1 0 @thisx @thisy true",
            "set label @lead",
            "control enabled switch1 true 0 0 0",
            "op add n @counter 5",
            "ubind @flare",
            "setprop @health recipient health",
            "set rgba %ffa500",
            "print @clientMusicPlaying",
            "print @clientCurrentMusic",
        ];
        for line in cases {
            for (privileged, allowed) in [(false, false), (true, false), (true, true)] {
                let source = format!("set firstVar 0\n{line}\nset lastVar 1\nsync lastVar");
                let (program, _) = compile_for(&source, privileged, allowed, version);
                let program = program.unwrap();
                data.write_utf(&source).unwrap();
                data.write_bool(privileged).unwrap();
                data.write_bool(allowed).unwrap();
                data.write_i(program.instructions.len() as i32).unwrap();
                let pool: Vec<_> = program
                    .vars
                    .iter()
                    .filter(|v| v.in_executor_pool())
                    .collect();
                assert_eq!(pool.first().unwrap().name, "@counter");
                assert_eq!(pool.last().unwrap().name, "lastVar");
                data.write_i(pool.len() as i32).unwrap();
                for var in pool {
                    data.write_utf(&var.name).unwrap();
                }
                count += 1;
            }
        }
        assert_eq!(count, 222);
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("logic-slots-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn status_operands_resolve_at_execution_time_and_respect_the_selected_revision() {
    use crate::{
        compat_target::SimulationVersion, game::status::STATUS_WET, network::outbound::NOOP,
    };
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (world, pos) = ubind_world(1);
        let view = WorldView {
            world: &world,
            processor_pos: pos,
            out: &NOOP,
        };
        let mut data = Vec::new();
        let mut count = 0;
        for effect in [
            "wet",
            "@status-wet",
            "choice",
            "null",
            "@wet",
            "0",
            "\"wet\"",
            "\"@status-wet\"",
        ] {
            for privileged in [true, false] {
                for clear in [false, true] {
                    for duration in ["0.05", "12.375", "lifetime"] {
                        let source=format!("set lifetime 3.125\nset choice @status-wet\nstatus {clear} {effect} body {duration}");
                        let program = compile_for(&source, privileged, true, version).0.unwrap();
                        let mut state = ExecutorState::new(program, vec![]);
                        state.privileged = privileged;
                        let id = 305;
                        ubind_insert_unit(&world, id, 1, 0, 0.);
                        if let Some(i) = state.program.var_index("body") {
                            state.vars[i] = LVar::new_obj("body", LObject::Unit(id));
                        }
                        if clear {
                            world
                                .enemies
                                .get_mut(&id)
                                .unwrap()
                                .statuses
                                .push(crate::game::status::ActiveStatus::simple(STATUS_WET, 500.));
                        }
                        state.run_tick(Some(&view), 3);
                        let time = world
                            .enemies
                            .remove(&id)
                            .unwrap()
                            .1
                            .statuses
                            .iter()
                            .find(|s| s.effect == STATUS_WET)
                            .map_or(0., |s| s.time);
                        let valid = privileged
                            && (matches!(effect, "@status-wet" | "choice")
                                || effect == "wet" && version == SimulationVersion::Current);
                        assert_eq!(time > 0., valid != clear, "{source} {version:?}");
                        data.write_utf(&source).unwrap();
                        data.write_bool(privileged).unwrap();
                        data.write_bool(clear).unwrap();
                        data.write_f(time).unwrap();
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 96);
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("logic-status-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn access_constants_survive_variable_sync_sensing_and_native_reload() {
    use crate::network::buildings::data::Object;
    let mut data = Vec::new();
    assert!(Object::try_from(vec![13, 0, 77]).is_err());
    assert!(Object::try_from(vec![13, 255, 255]).is_err());
    for index in 0..77 {
        let field = LAccess::from_id(index).unwrap();
        assert_eq!(field.id(), Some(index));
        let name = field.name().unwrap();
        let (world, pos) = ubind_world(1);
        let source=format!("set health @{name}\nset key @health\nsetprop key @this 37\nsensor first @this health\nsensor second @this @{name}\nsensor absent null health\nsensor content @copper health\nsensor text \"A😀\" health\nprint health\nsync health\nstop");
        data.write_utf(&source).unwrap();
        {
            let mut tile = world.tiles.get_mut(&pos).unwrap();
            tile.block = 443;
            tile.config = config(&source, &[]);
        }
        let out = Capture::default();
        simulate_logic(&world, &out, 120.);
        let frames = out.0.take();
        assert_eq!(frames.len(), 1, "{name}");
        let packet = crate::network::codec::read_tcp_packet(frames[0].as_slice()).unwrap();
        assert_eq!(packet[0], crate::network::protocol::SYNC_VARIABLE_PACKET_ID);
        assert_eq!(&packet[9..], &[13, 0, index as u8]);
        data.write_i((packet.len() - 1) as i32).unwrap();
        data.extend_from_slice(&packet[1..]);
        let mut tile = world.tiles.get(&pos).unwrap().clone();
        assert_eq!(tile.health, 37.);
        let mut bytes = Vec::new();
        processor::write_tail(&mut bytes, &tile).unwrap();
        data.write_i(bytes.len() as i32).unwrap();
        data.extend_from_slice(&bytes);
        tile.config.clear();
        tile.building_data = None;
        processor::read_tail(&mut tile, &bytes, 5, &Default::default()).unwrap();
        let tile: DynamicTile =
            serde_json::from_slice(&serde_json::to_vec(&tile).unwrap()).unwrap();
        let read = |key: &str| {
            tile.processor()
                .unwrap()
                .variables
                .iter()
                .find(|(s, _)| s == key)
                .map(|(_, value)| value.bytes())
        };
        assert_eq!(read("health"), Some(&packet[9..]));
        assert_eq!(read("first"), read("second"), "{name}");
        let e = world.logic_executors.get(&pos).unwrap();
        assert_eq!(e.text_buffer, name);
        data.write_utf(&e.text_buffer).unwrap();
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("access.bin"), data).unwrap();
    }
}

#[test]
fn processor_edits_keep_binding_indices_until_the_building_is_replaced() {
    let mut data = Vec::new();
    let first = "ubind @dagger\nset copy @unit\nprint \"x\"\nset cell1 @lead\nop add calls calls 1\nset n @links\nprint \"z\"";
    let second = first.replace("calls 1", "calls 3");
    let mut ticks = 0;
    for block in [432, 433, 434, 443] {
        let (world, pos) = ubind_world(1);
        world.wave_rules.write().allow_edit_world_processors = true;
        world.tiles.insert(
            CELL,
            DynamicTile {
                position: CELL,
                block: 435,
                team: 1,
                ..Default::default()
            },
        );
        for id in 101..=107 {
            ubind_insert_unit(&world, id, 1, 0, 0.);
        }
        data.write_s(block).unwrap();
        for tick in 0..480 {
            if matches!(tick, 0 | 323) {
                world.tiles.insert(
                    pos,
                    DynamicTile {
                        position: pos,
                        block,
                        team: 1,
                        generation: tick + 1,
                        ..Default::default()
                    },
                );
            }
            let source = match tick {
                0 | 22 | 23 | 147 | 323 | 424 => Some(first),
                62 | 163 | 223 | 288 | 335 | 373 | 457 => Some(second.as_str()),
                _ => None,
            };
            data.write_bool(matches!(tick, 0 | 323)).unwrap();
            if let Some(s) = source {
                let raw = config(s, &[]);
                let tile = world.tiles.get(&pos).unwrap().clone();
                assert!(processor::links::apply_config(&world, &tile, &raw));
                data.write_i((raw.len() - 5) as i32).unwrap();
                data.extend_from_slice(&raw[5..]);
            } else if tick % 13 == 7 || tick % 19 == 10 {
                assert!(toggle(&world, pos, CELL));
                data.write_i(-1).unwrap();
            } else {
                data.write_i(0).unwrap();
            }
            if block == 434 && tick % 100 == 0 {
                let mut t = world.tiles.get_mut(&pos).unwrap();
                t.stored_liquid = 3;
                t.liquid_amount = 7.02;
            }
            simulate_logic(&world, &crate::network::outbound::NOOP, 1.);
            let state = world.logic_executors.get(&pos).unwrap();
            let link = &state.vars[state.program.var_index("cell1").unwrap()];
            let copy = &state.vars[state.program.var_index("copy").unwrap()];
            assert_eq!(link.constant, !state.links.is_empty());
            let record = [
                state.counter as i32,
                state.bind_cursor(0) as i32,
                state.bound_unit.unwrap_or(-1),
                match copy.objval {
                    LObject::Unit(id) => id,
                    _ => -1,
                },
                state.text_buffer.len() as i32,
                var_num(&state, "calls") as i32,
                var_num(&state, "n") as i32,
                state.links.len() as i32,
                i32::from(link.constant),
                match link.objval {
                    LObject::Building(p) => p,
                    LObject::Item(i) => i32::from(i),
                    LObject::Null => -1,
                    _ => -2,
                },
            ];
            for v in record {
                data.write_i(v).unwrap();
            }
            ticks += 1;
        }
    }
    assert_eq!(ticks, 1920);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("binding-edits.bin"), data).unwrap();
    }
}

mod accelerator;
mod edits;
mod turns;

mod assembly;
mod cargo;
mod container_route;
mod display;
mod drivers;
mod freight;
mod heat;
mod pads;
mod payload_lines;
mod projectors;
mod stations;
mod support;
mod towers;
mod turn_order;
mod unit_production;
