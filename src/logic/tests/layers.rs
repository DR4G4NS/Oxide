use super::*;
use crate::{
    engine::msav_roundtrip,
    game::block_names::block_id_from_name,
    network::{
        buildings::construction::{base_block, dynamic_at},
        codec::Writes,
        combat::{floor_at_tile, overlay_at_tile},
        outbound::NOOP,
        wire::persistence::{apply_loaded_tiles, load_tiles, persist_tiles},
        world::DynamicWorld,
    },
};

fn execute(world: &DynamicWorld, source: &str, chosen: i16) {
    let (program, warnings) = compile_report(source);
    assert!(warnings.is_empty(), "{warnings:?} {source}");
    let program = program.unwrap();
    let budget = program.instructions.len();
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = true;
    if let Some(id) = state.program.var_index("chosen") {
        state.vars[id] = LVar::new_obj("chosen", LObject::Block(chosen));
    }
    state.run_tick(
        Some(&WorldView {
            world,
            processor_pos: 0,
            out: &NOOP,
        }),
        budget,
    );
}

fn sample(world: &DynamicWorld, source: &str, chosen: i16, data: &mut Vec<u8>) {
    execute(world, source, chosen);
    data.write_utf(source).unwrap();
    data.write_s(chosen).unwrap();
    let calls = world.game_state.extras.take_calls();
    data.write_i(calls.len() as i32).unwrap();
    for frame in calls {
        data.write_i(frame.len() as i32).unwrap();
        data.extend_from_slice(&frame);
    }
    let markers = world.enemy_spawns.read().clone();
    data.write_i(markers.len() as i32).unwrap();
    for (x, y) in markers {
        data.write_s(x).unwrap();
        data.write_s(y).unwrap();
    }
    // Include proxy tiles. A change to one corner can retire the entire
    // previous structure, including the former origin.
    for (x, y) in (6..=11).flat_map(|x| (6..=11).map(move |y| (x, y))).chain([
        (0, 0),
        (0, 1),
        (1, 0),
        (1, 1),
        (31, 31),
    ]) {
        let pos = (x << 16) | y;
        data.write_s(floor_at_tile(world, x, y)).unwrap();
        data.write_s(overlay_at_tile(world, x, y)).unwrap();
        let building = dynamic_at(world, pos);
        let block = building
            .as_ref()
            .map_or_else(|| base_block(world, pos), |b| b.block);
        data.write_s(block).unwrap();
        let color = world
            .game_state
            .extras
            .terrain_data
            .get(&pos)
            .map(|d| i32::from_be_bytes([d[2], d[3], d[4], d[5]]))
            .unwrap_or_default();
        data.write_i(color).unwrap();
        if let Some(t) =
            building.filter(|t| crate::game::content::block_stats(t.block).has_building)
        {
            data.write_i(t.position).unwrap();
            data.write_b(t.team).unwrap();
            data.write_b(t.rotation).unwrap();
            data.write_f(t.health).unwrap();
        } else {
            data.write_i(-1).unwrap();
        }
    }
}

#[test]
fn processor_layer_edits_replace_footprints_and_persist_ore_clearing() {
    let mut world = logic_test_world("logic-terrain");
    world.floors.fill(33);
    let origin = (8 << 16) | 8;
    let copper = block_id_from_name("ore-copper").unwrap();
    world.overlays[8 * 32 + 8] = copper;
    let before = msav_roundtrip::save_msav_world(&world).unwrap();
    let mut data = Vec::new();
    for layer in ["floor", "ore"] {
        let code = format!("setblock {layer} chosen 8.75 8.25 @crux 2");
        for block in 0..447 {
            sample(&world, &code, block, &mut data);
        }
    }
    for program in [
        "setblock ore @ore-copper 8 8 @sharded 0",
        "setblock floor @shallow-water 8 8 @sharded 0",
        "setblock ore @ore-lead 8 8 @sharded 0",
        "setblock floor @shallow-water 8 8 @sharded 0",
        "setblock floor 22 8 8 1 0",
        "setblock floor @conveyor 8 8 1 0",
        "setblock floor @ore-lead 8 8 1 0",
        "setblock ore @water 8 8 1 0",
        "setblock ore @air 8 8 1 0",
        "setblock floor @stone 8 8 @sharded 0",
        "setblock block conveyor 8 8 1 0",
        "setblock block @dagger 8 8 @sharded 0",
        "setblock block @stone 8 8 @sharded 0",
        "setblock block @copper-wall-large 8 8 @sharded 2",
        "setblock block @copper-wall-large 9 9 @sharded 1",
        "setblock block @conveyor 9 9 @crux 9",
        "setblock block @conveyor 9 9 @crux 0",
        "setblock block @conveyor 9 9 @sharded 0",
        "setblock block @air 9 9 @derelict 0",
        "setblock block @container 8 8 @sharded 1",
        "setblock block @titanium-wall-large 7 7 2 3",
        "setblock block @air 8 8 0 0",
        "setblock block @stone-wall 8 8 1 1",
        "setblock block @air 8 8 1 0",
        "setblock block @conveyor 9 10 55 2",
        "setblock block @copper-wall-large 31 31 @sharded 0",
        "setblock block @air 31 31 @sharded 0",
        "setblock block @container 0 0 @sharded 0",
        "setblock block @air 1 1 0 0",
        "setblock floor @ice 8 8 0 0",
        "setblock ore @ore-lead 10 9 0 0",
        "setblock block @copper-wall-large 7 7 @sharded 2",
    ] {
        sample(&world, program, -1, &mut data);
    }
    for program in [
        "setblock ore chosen 11 9 0 0",
        "setblock ore chosen 10 10 0 0",
        "setblock ore chosen 10 10 0 0",
        "setblock ore chosen 9 9 0 0",
        "setblock ore chosen 8 9 0 0",
        "setblock floor @ice 10 10 0 0",
        "setblock ore @ore-copper 11 9 0 0",
        "setblock ore chosen 7 9 0 0",
    ] {
        sample(
            &world,
            program,
            if program.contains("chosen") { 1 } else { -1 },
            &mut data,
        );
    }
    assert_eq!(*world.enemy_spawns.read(), [(9, 9), (8, 9), (7, 9)]);
    assert_eq!(
        floor_at_tile(&world, 8, 8),
        block_id_from_name("ice").unwrap()
    );
    assert_eq!(overlay_at_tile(&world, 8, 8), 0);
    assert_eq!(
        overlay_at_tile(&world, 10, 9),
        block_id_from_name("ore-lead").unwrap()
    );
    assert_eq!(dynamic_at(&world, origin).unwrap().position, (7 << 16) | 7);
    persist_tiles(
        &world.save_path,
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        &world,
        &world.logic_flags,
        &world.puddles,
        msav_roundtrip::rules_json_from_world(&world),
    )
    .unwrap();
    let loaded = load_tiles(&world.save_path, Some((32, 32))).unwrap();
    assert_eq!(loaded.terrain.spawn_order, [(9, 9), (8, 9), (7, 9)]);
    let bytes = std::fs::read(&world.save_path).unwrap();
    let mut invalid: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for (layer, bad) in [
        ("overlays", serde_json::json!([-1, copper])),
        ("data", serde_json::json!([1 << 28, [1, 2, 3, 4, 5, 6]])),
        ("spawn_order", serde_json::json!([32, 9])),
    ] {
        let data = &mut invalid["terrain"][layer][0];
        let old = std::mem::replace(data, bad);
        std::fs::write(&world.save_path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(load_tiles(&world.save_path, Some((32, 32))).is_err());
        invalid["terrain"][layer][0] = old;
    }
    std::fs::remove_file(&world.save_path).unwrap();
    execute(
        &world,
        "setblock ore @ore-copper 8 8 0 0\nsetblock floor @sand 10 9 0 0",
        -1,
    );
    drop(crate::network::units::mining::ore_index(&world));
    apply_loaded_tiles(&world, &loaded);
    assert_eq!(overlay_at_tile(&world, 8, 8), 0);
    assert_eq!(
        overlay_at_tile(&world, 10, 9),
        block_id_from_name("ore-lead").unwrap()
    );
    assert_eq!(floor_at_tile(&world, 10, 9), 33);
    assert_eq!(world.tiles.len(), 2);
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        let dir = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("layers.bin"), data).unwrap();
        std::fs::write(dir.join("layers-before.msav"), before).unwrap();
    }
}
