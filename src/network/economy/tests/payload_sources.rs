use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    game::{building::SOURCES, content::block_stats},
    network::{
        buildings::{
            block_footprint,
            payload_source::{advance, allowed},
        },
        codec::Writes,
        decoders::apply_command_building_for_team,
        outbound::NOOP,
        world::{DynamicTile, DynamicWorld},
    },
};
const AT: i32 = (16 << 16) | 16;
const END: i32 = (21 << 16) | 16;
fn selection(kind: u8, id: i16) -> Vec<u8> {
    let [h, l] = id.to_be_bytes();
    vec![5, kind, h, l]
}
fn add(world: &DynamicWorld, mut tile: DynamicTile) {
    tile.occupied = block_footprint(world, tile.position, tile.block).unwrap();
    for &p in &tile.occupied {
        world.tile_footprint.insert(p, tile.position);
    }
    world.tiles.insert(tile.position, tile);
}
fn setup(out: &mut Vec<u8>) {
    let world = erekir_test_world();
    for planet in ["serpulo", "erekir", "sun"] {
        for mode in 0..8 {
            let env = [1, 19, 127][mode % 3];
            {
                let mut r = world.wave_rules.write();
                r.planet = planet.into();
                r.infinite_resources = mode == 1;
                r.fog = mode == 2;
                r.lighting = mode == 3;
                r.editor = mode == 4;
                r.allow_edit_world_processors = mode == 5;
                r.block_whitelist = mode == 6;
                r.unit_whitelist = mode == 7;
                r.banned_blocks = vec![236, 307, 398];
                r.banned_units = vec![0, 20, 43];
                r.env = env;
            }
            out.write_i(env).unwrap();
            for (kind, n) in [(1, 447), (6, 70)] {
                for id in 0..n {
                    out.write_bool(allowed(&world, &selection(kind, id)))
                        .unwrap();
                }
            }
        }
    }
}
fn trace(
    out: &mut Vec<u8>,
    world: &DynamicWorld,
    kind: u8,
    id: i16,
    rot: u8,
    steps: i32,
    sink: bool,
) {
    world.tiles.clear();
    world.tile_footprint.clear();
    world.building_commands.clear();
    let mut src = erekir_tile(AT, 416, rot);
    src.config = selection(kind, id);
    add(world, src);
    let command = sink && kind == 6;
    if command {
        assert!(!apply_command_building_for_team(
            world,
            2,
            &[AT],
            188.,
            169.
        ));
        assert!(apply_command_building_for_team(world, 1, &[AT], 188., 169.));
    }
    if sink {
        add(world, erekir_tile(END, 417, 0));
    }
    out.write_b(kind).unwrap();
    out.write_s(id).unwrap();
    out.write_b(rot).unwrap();
    out.write_i(steps).unwrap();
    out.write_bool(sink).unwrap();
    out.write_bool(command).unwrap();
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(221);
    let mut now = 240.;
    let mut consumed = 0;
    for tick in 1..=steps {
        let dt = if steps < 5 {
            1.
        } else {
            [0.5, 1., 1.5, 2., 3.][tick as usize % 5]
        };
        now += dt;
        *world.game_state.simulation_time.write() = now;
        out.write_f(dt).unwrap();
        for pos in [AT, END] {
            if let Some(mut t) = world.tiles.get_mut(&pos) {
                let disabled = steps > 5 && (tick + pos % 47) % 109 <= 10;
                let boost = steps > 5 && tick % 137 > 98;
                t.enabled = !disabled;
                if boost && block_stats(t.block).can_overdrive {
                    t.modifiers.apply_boost(1.5, 2.);
                }
                t.modifiers.update(dt);
                out.write_bool(t.enabled).unwrap();
                out.write_bool(boost).unwrap();
            }
        }
        let occupied = sink && world.tiles.get(&END).unwrap().payload.is_some();
        advance(world, &NOOP, dt);
        // Exercise the later world pass as well. It must leave the in-flight
        // payload in the sink until the slide has actually reached the center.
        crate::network::simulation::remaining::simulate_remaining(
            world,
            &NOOP,
            dt,
            &Default::default(),
        );
        assert_eq!(world.tiles.get(&AT).unwrap().production_progress, 0.);
        record(out, world, AT, tick);
        if sink {
            record(out, world, END, tick);
            if occupied && world.tiles.get(&END).unwrap().payload.is_none() {
                consumed += 1;
            }
        } else {
            assert!(
                world.tiles.get(&AT).unwrap().payload.is_some(),
                "source {kind}/{id}"
            );
        }
    }
    if sink {
        assert!(consumed >= 8, "source {kind}/{id} consumed {consumed}");
    }
}

#[test]
fn sandbox_payload_sources_create_buildings_and_units_and_feed_voids() {
    let mut out = Vec::new();
    setup(&mut out);
    let world = erekir_test_world();
    for row in SOURCES {
        trace(
            &mut out,
            &world,
            row.kind,
            row.content,
            (row.content % 4) as u8,
            2,
            false,
        );
    }
    for (kind, id) in [
        (1, 216),
        (1, 236),
        (1, 307),
        (1, 347),
        (6, 0),
        (6, 15),
        (6, 20),
        (6, 38),
        (6, 49),
    ] {
        trace(&mut out, &world, kind, id, 0, 720, true);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("payload-sources.bin"), out).unwrap();
    }
}

#[test]
fn sandbox_payload_sources_create_resumable_rally_orders_on_mechs() {
    use crate::network::buildings::{payload, snapshot::encode_dynamic_tile_sync, unit_block};
    use crate::network::world::CarriedPayload;
    let world = erekir_test_world();
    let mut src = erekir_tile(AT, 416, 1);
    src.config = selection(6, 1);
    add(&world, src);
    assert!(apply_command_building_for_team(
        &world,
        1,
        &[AT],
        188.,
        169.
    ));
    advance(&world, &NOOP, 1.);
    let live = world.tiles.get(&AT).unwrap().clone();
    let mut body = vec![];
    encode_dynamic_tile_sync(&mut body, &live, &Default::default(), Some(&world)).unwrap();
    let mut tail = vec![];
    payload::write(&mut tail, &live, Some(&world)).unwrap();
    assert!(body.ends_with(&tail));
    let mut tile = erekir_tile(AT, 416, 1);
    crate::engine::save_io::apply_msav_building_tail(&mut tile, &tail).unwrap();
    let Some(CarriedPayload::Unit(unit)) = tile.payload.as_deref() else {
        panic!("missing mech")
    };
    assert_eq!(unit.rotation, 90.);
    assert_eq!(unit.mech_base_rotation, Some(0.));
    assert_eq!(unit.unit_type, 1);
    assert_eq!(tile.config, selection(6, 1));
    assert_eq!(
        crate::engine::save_io::write_msav_building_chunk(&tile).unwrap()[5..],
        body
    );
    let links = unit_block::UnitBlockLinks::from_source(&tile).unwrap();
    world.building_commands.clear();
    world.tiles.insert(AT, tile);
    unit_block::restore_links(&world, AT, links);
    let restored = world.building_commands.get(&AT).unwrap();
    assert_eq!((restored.target_x, restored.target_y), (188., 169.));
}

#[test]
fn sandbox_payload_sources_create_roundtrippable_heat_and_transparent_lights() {
    use crate::engine::save_io::{apply_msav_building_tail, write_msav_building_chunk};
    for (id, size) in [(251, 4), (418, 12), (420, 4)] {
        let mut t = erekir_tile(AT, id, 0);
        t.light_color = 0;
        t.production_progress = 0.25;
        if id == 418 {
            crate::network::economy::update_heat_source(&mut t, 0.5);
            assert_eq!(t.output_liquid_amount, 250.);
            assert_eq!(t.transport_progress, 0.0095);
        }
        let data = write_msav_building_chunk(&t).unwrap();
        let mut r = erekir_tile(AT, id, 0);
        apply_msav_building_tail(&mut r, &data[data.len() - size..]).unwrap();
        assert_eq!(data, write_msav_building_chunk(&r).unwrap());
        if id == 420 {
            assert_eq!(r.light_color, 0)
        }
    }
}
