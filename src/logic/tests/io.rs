use super::*;
use crate::network::{
    buildings::{logic_io, snapshot},
    codec::Writes,
    wire::tile_config::valid_tile_config,
    world::DynamicTile,
};

const POS: i32 = (14 << 16) | 14;

fn number(value: Option<SensorValue>) -> i32 {
    match value {
        Some(SensorValue::Num(n)) => n as i32,
        Some(SensorValue::Obj(LObject::Null)) | None => -1,
        other => panic!("unexpected object {}", other.is_some()),
    }
}

fn sized(out: &mut Vec<u8>, bytes: &[u8]) {
    out.write_i(bytes.len() as i32).unwrap();
    out.extend_from_slice(bytes);
}

#[test]
fn logic_io_matches_packed_canvases_messages_and_displays_after_reload() {
    let (world, processor_pos) = ubind_world(1);
    let out = dashmap::DashMap::new();
    let view = WorldView {
        world: &world,
        processor_pos,
        out: &out,
    };
    let mut data = Vec::new();
    let target = LVar::new_obj("", LObject::Building(POS));
    let sensor = |access| number(Some(view.sensor(&target, access)));
    for (block, side, bytes) in [(440, 12, 54), (441, 24, 288)] {
        world.tiles.insert(
            POS,
            DynamicTile {
                position: POS,
                block,
                team: 1,
                ..Default::default()
            },
        );
        data.write_i(sensor(LAccess::DisplayWidth)).unwrap();
        data.write_i(sensor(LAccess::DisplayHeight)).unwrap();
        for tick in 0..480i32 {
            let position = match tick % 23 {
                0 => -1,
                1 => side * side,
                2 => side * side - 1,
                _ => (tick * 37) % (side * side),
            };
            let pos = LVar::new_num("", f64::from(position));
            let value = LVar::new_num("", f64::from(tick % 19 - 1));
            world.tiles.get_mut(&POS).unwrap().team = if tick % 7 < 3 { 2 } else { 1 };
            let privileged = tick % 3 == 0;
            view.write_value(&target, &pos, &value, privileged);
            data.write_i(number(view.read_value(&target, &pos, privileged)))
                .unwrap();
            if (tick + 1) % 60 == 0 {
                let mut raw = vec![];
                let mut tile = world.tiles.remove(&POS).unwrap().1;
                logic_io::write_canvas(&mut raw, &tile).unwrap();
                assert_eq!(raw.len(), 4 + bytes);
                sized(&mut data, &raw);
                if tick == 359 {
                    let old = tile.config.clone();
                    tile.config.clear();
                    crate::engine::save_io::apply_msav_building_tail(&mut tile, &raw).unwrap();
                    assert_eq!(tile.config, old);
                }
                assert!(valid_tile_config(block, &tile.config));
                world.tiles.insert(POS, tile);
            }
        }
    }
    for block in [430, 442, 445] {
        let text = format!("   😀N\0á{}fin\n  ", "\nL".repeat(30));
        data.write_utf(&text).unwrap();
        let mut config = vec![4];
        config.write_typeio_string(Some(&text)).unwrap();
        assert!(valid_tile_config(block, &config));
        let value = logic_io::message_config(block, &config).unwrap();
        let mut raw = Vec::new();
        raw.write_utf(&value).unwrap();
        let mut tile = DynamicTile {
            position: POS,
            block,
            team: 2,
            ..Default::default()
        };
        crate::engine::save_io::apply_msav_building_tail(&mut tile, &raw).unwrap();
        assert_eq!(tile.message.as_deref(), Some(value.as_str()));
        world.tiles.insert(POS, tile);
        sized(&mut data, &raw);
        data.write_i(sensor(LAccess::BufferSize)).unwrap();
        for index in -1..75 {
            data.write_i(number(view.read_value(
                &target,
                &LVar::new_num("", f64::from(index)),
                false,
            )))
            .unwrap();
        }
    }
    for block in [437, 438, 439] {
        let mut tile = DynamicTile {
            position: POS,
            block,
            health: crate::game::content::block_health(block),
            team: 1,
            ..Default::default()
        };
        let mut matrix = vec![1];
        for i in 0..9 {
            matrix.write_f(i as f32 * 0.25 - 1.).unwrap();
        }
        crate::engine::save_io::apply_msav_building_tail(&mut tile, &matrix).unwrap();
        let mut bytes = vec![];
        logic_io::write_display(&mut bytes, &tile).unwrap();
        assert_eq!(bytes, matrix);
        sized(&mut data, &bytes);
        world.logic_display_commands.clear();
        world.tiles.insert(POS, tile);
        let code =
            r#"print "a";draw print 2 3 @center 0 0 0;draw line 1 2 3 4 0 0;drawflush screen"#;
        data.write_utf(code).unwrap();
        let mut exec = ExecutorState::new(compile(code).unwrap(), vec![]);
        let slot = exec.program.var_index("screen").unwrap();
        exec.vars[slot].objval = LObject::Building(POS);
        exec.vars[slot].isobj = true;
        for tick in 1..=480 {
            exec.run_tick(Some(&view), 4);
            let operations = sensor(LAccess::Operations);
            assert_eq!(operations, tick);
            assert_eq!(sensor(LAccess::BufferSize), 0);
            data.write_i(operations).unwrap();
            data.write_i(exec.text_buffer.len() as i32).unwrap();
            data.write_i(sensor(LAccess::BufferSize)).unwrap();
            if tick == 360 {
                let tile = world.tiles.get(&POS).unwrap().clone();
                let frame =
                    crate::network::wire::encode_block_snapshot(&world, &tile, &Default::default())
                        .unwrap()
                        .unwrap();
                let packet = crate::network::codec::read_tcp_packet(frame.as_slice()).unwrap();
                sized(&mut data, &packet[11..]);
            }
        }
        for added in [3, 256, 256, 256, 256, 3, 0] {
            view.draw_flush(&target, &vec![1; added], false);
            data.write_i(sensor(LAccess::Operations)).unwrap();
            data.write_i(sensor(LAccess::BufferSize)).unwrap();
        }
        assert_eq!(sensor(LAccess::BufferSize), 1024);
        for key in [
            LAccess::DisplayWidth,
            LAccess::DisplayHeight,
            LAccess::BufferSize,
        ] {
            data.write_i(sensor(key)).unwrap();
        }
        world.tiles.get_mut(&POS).unwrap().generation += 1;
        assert_eq!(sensor(LAccess::Operations), 0);
        assert_eq!(sensor(LAccess::BufferSize), 0);
    }
    for block in [431, 446] {
        let mut tile = DynamicTile {
            position: POS,
            block,
            team: 1,
            ..Default::default()
        };
        crate::engine::save_io::apply_msav_building_tail(&mut tile, &[0]).unwrap();
        assert!(!tile.enabled);
        assert_eq!(tile.config, [10, 0]);
        let mut bytes = Vec::new();
        snapshot::encode_switch_sync(&mut bytes, &tile).unwrap();
        sized(&mut data, &bytes);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-io.bin"), data).unwrap();
    }
}

#[test]
fn legacy_large_canvas_indices_survive_expansion_and_text_uses_java_lengths() {
    let mut config = vec![14];
    config.write_i(216).unwrap();
    config.extend_from_slice(&[0x9d; 216]);
    let mut tile = DynamicTile {
        block: 441,
        config,
        ..Default::default()
    };
    assert!(!valid_tile_config(tile.block, &tile.config));
    logic_io::restore_canvas(&mut tile);
    assert_eq!(tile.config.len(), 293);
    assert!(valid_tile_config(tile.block, &tile.config));
    for index in 0..576 {
        let expected = (0x009d9d9d >> ((index * 3) % 8)) & 7;
        assert_eq!(logic_io::pixel(&tile, index), Some(expected as u8));
    }
    for n in [200, 201] {
        let mut bytes = vec![4];
        bytes.write_typeio_string(Some(&"😀".repeat(n))).unwrap();
        assert_eq!(valid_tile_config(430, &bytes), n == 200);
        bytes.push(0);
        assert!(!valid_tile_config(430, &bytes));
    }
    let mut message = DynamicTile {
        block: 430,
        ..Default::default()
    };
    assert!(logic_io::read_tail(&mut message, &[0, 2, 0], 0).is_err());
    assert!(logic_io::read_tail(&mut message, &[0, 0, 0], 0).is_err());
}
