//! Sensors after actual updates, including members without input modules.
//! The initialized-content fixture covers the zero state separately.
use super::*;
use crate::{
    game::content::{block_health, block_stats, BLOCK_COUNT},
    network::{
        buildings::{base::read_battery, block_footprint, placement::after_placement},
        codec::Writes,
        outbound::NOOP,
        simulation::frame,
        world::{DynamicTile, DynamicWorld},
    },
};

mod turns;

fn place(world: &DynamicWorld, position: i32, block: i16, generation: u64) {
    let occupied = block_footprint(world, position, block).unwrap();
    for &cell in &occupied {
        assert!(world.tile_footprint.insert(cell, position).is_none());
    }
    world.tiles.insert(
        position,
        DynamicTile {
            position,
            team: 1,
            block,
            generation,
            occupied,
            health: block_health(block),
            config: vec![0],
            ..Default::default()
        },
    );
    after_placement(world, position, &[0]);
}

#[test]
fn updated_buildings_report_consumption_to_logic_before_and_after_disable() {
    let mut bytes = vec![];
    let mut totals = [0; 5];
    // 5..20 are temporary construction sites.
    for block in 21..BLOCK_COUNT as i16 {
        let stats = block_stats(block);
        if !stats.update || !stats.has_building {
            continue;
        }
        let world = logic_test_world("active efficiency");
        world.wave_rules.write().can_game_over = false;
        let position = (16 << 16) | 16;
        let cell = position - ((1 + i32::from(stats.size - 1) / 2) << 16);
        place(&world, cell, 306, 1);
        place(&world, position, block, 2);
        read_battery(&mut world.tiles.get_mut(&cell).unwrap(), 0.5);
        let view = WorldView {
            world: &world,
            processor_pos: 0,
            out: &NOOP,
        };
        let target = LVar::new_obj("target", LObject::Building(position));
        bytes.write_s(block).unwrap();
        totals[0] += 1;
        for tick in 0..8 {
            world.tiles.get_mut(&position).unwrap().enabled = !(3..5).contains(&tick);
            world.game_state.simulation_time.advance(1.);
            frame::update(&world, &NOOP, 1.);
            let value = match view.sensor(&target, LAccess::Efficiency) {
                SensorValue::Num(value) => value,
                SensorValue::Obj(LObject::Null) => {
                    totals[3] += 1;
                    f64::NAN
                }
                _ => panic!("invalid efficiency for {block}"),
            };
            bytes.write_f(value as f32).unwrap();
            totals[1] += 1;
            totals[2] += i32::from(value > 0.);
            // A different building changes the switch after this turn.
            // No consumption takes place between that edit and the save.
            if matches!(tick, 2 | 4 | 7)
                && (crate::game::building::base_demand(block).is_some() || block == 209)
            {
                let mut tile = world.tiles.get(&position).unwrap().clone();
                if tick != 7 {
                    tile.enabled = !tile.enabled;
                }
                let json = serde_json::to_vec(&tile).unwrap();
                let restored: DynamicTile = serde_json::from_slice(&json).unwrap();
                assert!(restored.modifiers.valid());
                let active = world.tiles.insert(position, restored).unwrap();
                let reading = view.sensor(&target, LAccess::Efficiency);
                world.tiles.insert(position, active);
                assert_eq!(
                    reading,
                    if value.is_nan() {
                        SensorValue::Obj(LObject::Null)
                    } else {
                        SensorValue::Num(value)
                    }
                );
                if block != 209 {
                    write_sample(&mut bytes, &tile);
                    totals[4] += 1;
                    continue;
                }
            }
            bytes.write_i(0).unwrap();
        }
    }
    assert_eq!(totals, [213, 1704, 507, 6, 225]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("live-efficiency.bin"),
            bytes,
        )
        .unwrap();
    }
}

fn write_sample(bytes: &mut Vec<u8>, t: &DynamicTile) {
    use crate::{
        engine::save_io::{read_carried_payload, write_msav_building_chunk_for_version},
        network::world::CarriedPayload,
    };
    let chunk = write_msav_building_chunk_for_version(t, 13).unwrap();
    let mut payload = vec![1, 1];
    payload.write_s(t.block).unwrap();
    payload.extend_from_slice(&chunk[4..]);
    let mut input = std::io::Cursor::new(payload.as_slice());
    let Some(CarriedPayload::Build(b)) = read_carried_payload(&mut input).unwrap() else {
        panic!()
    };
    assert_eq!(input.position() as usize, payload.len());
    bytes.extend_from_slice(&chunk);
    let reloaded = b.tile.into_world_tile();
    bytes
        .write_f(reloaded.modifiers.base_efficiency.unwrap())
        .unwrap();
}
