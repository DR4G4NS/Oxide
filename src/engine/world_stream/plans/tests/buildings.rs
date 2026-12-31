use super::*;
use crate::{
    compat_target::SimulationVersion,
    engine::save_io::{apply_msav_building_tail, read_saved_payload},
    game::content::{block_health, block_stats},
    network::{
        buildings::{
            construction::block_footprint,
            data::{BuildingData, Object},
            processor::Processor,
            turret,
        },
        units::controller::write_carried_payload,
        wire::tile_config::factory_plan_config,
        world::{CarriedBuildPayload, CarriedPayload, DynamicTile, DynamicWorld},
    },
};

const SWAPS: &[(usize, usize, usize)] = &[
    (0, 0, 3),
    (0, 1, 9),
    (1, 182, 184),
    (1, 216, 218),
    (1, 236, 238),
    (1, 264, 265),
    (4, 1, 2),
    (6, 0, 1),
    (6, 38, 39),
    (16, 0, 4),
];

fn object(kind: u8, id: i16) -> Vec<u8> {
    let [a, b] = id.to_be_bytes();
    vec![5, kind, a, b]
}

fn cargo(tile: DynamicTile) -> CarriedPayload {
    CarriedPayload::Build(CarriedBuildPayload {
        version: block_stats(tile.block).revision,
        tile,
        sync: Vec::new(),
    })
}

fn building(block: i16) -> DynamicTile {
    let mut t = DynamicTile {
        block,
        team: 1,
        health: block_health(block),
        config: vec![0],
        ..Default::default()
    };
    match block {
        5 => {
            t.production_progress = 0.25;
            t.stored_item = 216;
            t.stored_amount = 264;
        }
        216 => {}
        252 => {
            let mut tail = vec![];
            tail.write_f(90.).unwrap();
            tail.write_s(1).unwrap();
            tail.push(0);
            tail.write_i((31 << 16) | 90).unwrap();
            tail.write_s(264).unwrap();
            tail.extend([0, 1]);
            tail.extend(object(0, 1));
            apply_msav_building_tail(&mut t, &tail).unwrap();
        }
        257 | 258 | 260 => t.conveyor_items = vec![(1, 0.4)],
        264 | 265 | 270 | 274 | 278 | 280 | 282 | 412 => {
            t.config = object(0, 1);
            if block == 282 {
                t.stored_item = 1;
            }
        }
        290 => {
            t.stored_liquid = 1;
            t.liquid_amount = 6.25;
            t.liquid_inventory = vec![(1, 6.25)];
        }
        345 => {
            t.inventory = vec![(1, 17)];
        }
        349 => {
            assert!(turret::insert(&mut t, 0));
        }
        377..=383 | 386..=392 => {
            t.factory_command = Some(0);
            if matches!(block,377..=379 | 386..=388) {
                t.config = factory_plan_config(0);
            }
        }
        393..=395 => {
            t.payload_inventory = vec![(38, 2)];
        }
        398 | 400 | 408 | 409 => {
            let inner = match block {
                398 => 264,
                400 => 398,
                408 => 345,
                _ => 290,
            };
            t.payload = Some(Box::new(cargo(building(inner))));
        }
        399 | 401 => {
            t.config = object(6, 0);
            t.stored_amount = 2;
        }
        406 => t.config = object(1, 236),
        407 => t.config = object(1, 182),
        414 => t.config = object(4, 1),
        416 => t.config = object(6, 0),
        428 => {
            let mut tail = Vec::new();
            tail.write_s(1).unwrap();
            tail.write_i(42).unwrap();
            tail.write_f(0.5).unwrap();
            tail.write_s(0).unwrap();
            tail.write_f(0.25).unwrap();
            tail.write_f(12.).unwrap();
            apply_msav_building_tail(&mut t, &tail).unwrap();
        }
        432..=436 | 443 | 444 => {
            let objects = [(0, 1), (1, 264), (4, 1), (6, 0)]
                .map(|(k, id)| Object::try_from(object(k, id)).unwrap());
            let data = if matches!(block, 435 | 436 | 444) {
                BuildingData::Memory(
                    objects
                        .into_iter()
                        .enumerate()
                        .map(|(idx, o)| (idx as u16, o))
                        .collect(),
                )
            } else {
                let code = crate::logic::LogicContainer {
                    source: "set v0 1\nset v1 1\nset v2 1\nset v3 1".into(),
                    ..Default::default()
                }
                .compress()
                .unwrap();
                t.config = vec![14];
                t.config.write_i(code.len() as i32).unwrap();
                t.config.extend(code);
                let mut p = Processor::default();
                p.variables.push((
                    "@counter".into(),
                    Object::try_from(vec![11, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap(),
                ));
                p.variables.extend(
                    objects
                        .into_iter()
                        .enumerate()
                        .map(|(idx, o)| (format!("v{idx}"), o)),
                );
                BuildingData::Processor(p)
            };
            t.building_data = Some(Box::new(data));
        }
        _ => unreachable!(),
    }
    t
}

fn encode(payload: &CarriedPayload) -> Vec<u8> {
    let mut bytes = vec![];
    write_carried_payload(&mut bytes, payload).unwrap();
    bytes
}

fn trace_record(bytes: &mut Vec<u8>, t: DynamicTile, ids: &EntityContent) {
    let block = t.block;
    let raw = encode(&cargo(t));
    let mut input = Cursor::new(raw.as_slice());
    let decoded = read_saved_payload(&mut input, 0, ids)
        .unwrap_or_else(|e| panic!("block {block}: {e}"))
        .unwrap();
    assert_eq!(input.position(), raw.len() as u64);
    let canonical = encode(&decoded);
    if block == 278 && ids.profile == crate::compat_target::SimulationVersion::Previous {
        assert_eq!(
            raw, canonical,
            "160.5 directional unloader keeps the live slot"
        );
    } else {
        assert_ne!(raw, canonical, "no remap for {block}");
    }
    bytes.write_s(block).unwrap();
    for b in [raw, canonical] {
        bytes.write_i(b.len() as i32).unwrap();
        bytes.extend(b);
    }
}

fn start(template: Vec<u8>, simulation_version: SimulationVersion) -> DynamicWorld {
    fresh_world_from_template(
        &GameState {
            simulation_version,
            ..GameState::new()
        },
        template,
        "registry".into(),
        PathBuf::new(),
    )
    .unwrap()
}

fn world_records() -> Vec<u8> {
    let world = start(embedded_map_template().unwrap(), SimulationVersion::Current);
    let positions = [264, 349, 378, 380, 400, 408, 409, 416, 428, 435, 278];
    for (i, block) in positions.into_iter().enumerate() {
        let p = ((30 + 8 * (i % 5) as i32) << 16) | (91 - 10 * (i / 5) as i32);
        let mut t = building(block);
        t.position = p;
        t.occupied = block_footprint(&world, p, block).unwrap();
        assert!(
            !world
                .tiles
                .iter()
                .any(|old| old.occupied.iter().any(|cell| t.occupied.contains(cell))),
            "overlap at {p}"
        );
        world.tiles.insert(p, t);
    }
    orders::remap_header(&export_msav_world(&world).unwrap(), SWAPS)
}

fn verify_registry(source: &[u8], profile: SimulationVersion) -> (Vec<u8>, Vec<u8>) {
    use crate::engine::msav_roundtrip::load_msav_world_for;
    let restored = load_msav_world_for(source, "registry", profile).unwrap();
    let normalized = export_msav_world(&restored).unwrap();
    let join = player_world(&restored);
    for w in [
        restored,
        load_msav_world_for(&normalized, "canonical", profile).unwrap(),
        std::sync::Arc::new(start(join.clone(), profile)),
    ] {
        assert_eq!(w.game_state.simulation_version, profile);
        let get = |x, y| w.tiles.get(&((x << 16) | y)).unwrap().clone();
        assert_eq!(get(30, 91).block, 265);
        assert_eq!(get(30, 91).config, object(0, 9));
        assert_eq!(get(38, 91).stored_item, 3);
        assert_eq!(get(46, 91).factory_command, Some(4));
        assert_eq!(get(54, 91).factory_command, Some(4));
        assert_eq!(get(46, 81).config, object(6, 1));
        assert_eq!(get(54, 81).config, object(0, 9));
        let item = match profile {
            SimulationVersion::Current => 9,
            SimulationVersion::Previous => 1,
        };
        assert_eq!(
            get(30, 71).config,
            object(0, item),
            "{profile:?} directional unloader"
        );
    }
    (normalized, join)
}

#[test]
fn remap_building_records_and_recursive_cargo_before_sync() {
    use crate::compat_target::SimulationVersion::{Current, Previous};
    for profile in [Current, Previous] {
        let mut bytes = orders::permuted(SWAPS);
        let mut ids = EntityContent::read(&bytes).unwrap();
        ids.profile = profile;
        for block in [
            5, 216, 252, 257, 258, 260, 264, 265, 270, 274, 278, 280, 282, 290, 345, 349, 398, 399,
            400, 401, 406, 407, 408, 409, 412, 414, 416, 428, 432, 433, 434, 435, 436, 443, 444,
        ]
        .into_iter()
        .chain(377..=383)
        .chain(386..=395)
        {
            trace_record(&mut bytes, building(block), &ids);
        }
        if let Some(dir) = std::env::var_os("OXIDE_SAVED_PLANS") {
            fs::write(
                PathBuf::from(dir).join(format!("mapped-buildings-{}.bin", profile.name())),
                bytes,
            )
            .unwrap();
        }
    }
    let original = world_records();
    let out = std::env::var_os("OXIDE_SAVED_PLANS").map(PathBuf::from);
    for profile in [Current, Previous] {
        let (normalized, join) = verify_registry(&original, profile);
        if let Some(dir) = &out {
            fs::write(
                dir.join(format!("mapped-{}.msav", profile.name())),
                normalized,
            )
            .unwrap();
            fs::write(dir.join(format!("mapped-{}.net", profile.name())), join).unwrap();
        }
    }
    let belts = read_steps();
    if let Some(dir) = out {
        fs::write(dir.join("mapped.msav"), original).unwrap();
        for (name, trace) in belts {
            fs::write(dir.join(format!("belt-read-{name}.bin")), trace).unwrap();
        }
    }
}

fn read_steps() -> Vec<(&'static str, Vec<u8>)> {
    use crate::{
        compat_target::SimulationVersion::{Current, Previous},
        network::buildings::conveyor::Belt,
    };
    [Current, Previous]
        .into_iter()
        .map(|profile| {
            let mut ids = EntityContent::default();
            ids.profile = profile;
            let mut trace = Vec::new();
            for block in [257, 258, 260] {
                for enabled in [false, true] {
                    for speed in [1., 1.5, 2.25] {
                        for offset in [-1., 0., 0.65] {
                            for placement in 0..16 {
                                let mut t = building(block);
                                t.enabled = enabled;
                                t.modifiers.apply_boost(speed, 60.);
                                let mut items = vec![(1, placement as f32 / 15.)];
                                if placement >= 7 {
                                    items.push((9, 0.05));
                                }
                                Belt::default().store(&mut t, items);
                                Belt::set_rear_offset(&mut t, offset);
                                let raw = encode(&cargo(t));
                                let mut input = Cursor::new(&raw);
                                let next =
                                    read_saved_payload(&mut input, 0, &ids).unwrap().unwrap();
                                assert_eq!(input.position(), raw.len() as u64);
                                trace.extend(raw);
                                let bytes = encode(&next);
                                trace.write_i(bytes.len() as i32).unwrap();
                                trace.extend(bytes);
                                let CarriedPayload::Build(b) = next else {
                                    unreachable!()
                                };
                                let belt = Belt::live(&b.tile).unwrap();
                                trace.write_f(belt.minimum).unwrap();
                                for (index, &(item, y)) in
                                    b.tile.conveyor_items.iter().enumerate().rev()
                                {
                                    trace.write_s(item).unwrap();
                                    trace.write_f(belt.offset(index)).unwrap();
                                    trace.write_f(y).unwrap();
                                }
                            }
                        }
                    }
                }
            }
            (profile.name(), trace)
        })
        .collect()
}
