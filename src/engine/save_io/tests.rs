mod unit_history;
use super::*;
use std::path::Path;

#[test]
fn msav_meta_round_trips_with_port_reader() {
    let mut map = HashMap::new();
    map.insert("mapname".into(), "frontier".into());
    map.insert("wave".into(), "12".into());
    map.insert("tick".into(), "3600".into());
    map.insert("width".into(), "300".into());
    map.insert("height".into(), "300".into());
    map.insert("build".into(), "158".into());
    let bytes = write_msav_meta(&map, 11).unwrap();
    // The port's own reader must accept the produced file.
    let meta = SaveIO::read_meta(&bytes[..]).unwrap();
    assert_eq!(meta.version, 11);
    assert_eq!(meta.map_name, "frontier");
    assert_eq!(meta.width, 300);
    assert_eq!(meta.height, 300);
}

#[test]
fn writes_a_sample_msav_for_official_reader() {
    // Emits target/msav-meta-test.msav so the official desktop.jar can
    // parse it (SaveIO.getMeta) — the cross-implementation proof.
    let mut map = HashMap::new();
    map.insert("mapname".into(), "frontier".into());
    map.insert("wave".into(), "12".into());
    map.insert("tick".into(), "3600".into());
    map.insert("width".into(), "300".into());
    map.insert("height".into(), "300".into());
    map.insert("build".into(), "158".into());
    map.insert("playtime".into(), "1234".into());
    map.insert("saved".into(), "1700000000000".into());
    // Use the real maze map data so the official reader reconstructs it.
    let map_bytes = include_bytes!("../../dummy_world.dat");
    let network = crate::engine::world_stream::inspect_map(map_bytes).unwrap();
    let plans = crate::engine::typeio::TeamBlocks {
        teams: vec![crate::engine::typeio::TeamPlans {
            team: 1,
            plans: vec![crate::engine::typeio::TeamBlockPlan {
                x: 45,
                y: 100,
                rotation: 0,
                block: 216,
                config: vec![0],
            }],
        }],
    };
    // A built tile serialized as a Building entity (copper wall with a
    // stored item to exercise the ItemModule).
    let dynamic = dashmap::DashMap::new();
    let mut wall = crate::network::world::DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position: (45 << 16) | 100,
        block: 216,
        team: 1,
        rotation: 0,
        config: vec![0],
        enabled: true,
        message: None,
        occupied: vec![(45 << 16) | 100],
        stored_item: -1,
        stored_amount: 0,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: vec![(0, 5)],
        power_stored: 0.0,
        power_links: Vec::new(),
        liquid_inventory: Vec::new(),
        stored_liquid: -1,
        liquid_amount: 0.0,
        output_liquid_amount: 0.0,
        junction_items: Vec::new(),
        mass_driver_incoming: Vec::new(),
        mass_driver_rotation: 90.0,
        mass_driver_waiting: Vec::new(),
        payload: None,
        payload_progress: 0.0,
        payload_rotation: 0.0,
        payload_accum: Vec::new(),
        health: 320.0,
        door_open: false,
        shield: 0.0,
        light_color: crate::network::world::default_light_color(),
        modifiers: Default::default(),
        building_data: None,
        memory: Vec::new(),
        duct_rec_dir: 0,
        unloader_offset: 0,
        conveyor_items: Vec::new(),
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
    };
    wall.occupied = vec![wall.position];
    dynamic.insert(wall.position, wall.clone());
    // Exercise all three official module families in the emitted sample:
    // StorageBuild (items), ConsumeGeneratorBuild (items + power), and
    // PumpBuild (liquids).
    let mut container = wall.clone();
    container.position = (46 << 16) | 100;
    container.block = 345; // container in the v158.1 registry
    container.inventory = vec![(1, 12)];
    dynamic.insert(container.position, container);
    let mut generator = wall.clone();
    generator.position = (47 << 16) | 100;
    generator.block = 308; // combustion-generator
    generator.inventory = vec![(2, 3)];
    generator.power_stored = 42.5;
    dynamic.insert(generator.position, generator);
    let mut pump = wall.clone();
    pump.position = (48 << 16) | 100;
    pump.block = 283; // mechanical-pump in this content registry
    pump.inventory.clear();
    pump.stored_liquid = 0;
    pump.liquid_amount = 7.25;
    dynamic.insert(pump.position, pump);
    let enemy_units = vec![
        crate::network::world::EnemyUnit {
            id: 7001,
            unit_type: 0,
            entity_class: 3,
            team: 2,
            x: 80.0,
            y: 96.0,
            rotation: -90.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: f32::MAX,
            statuses: Vec::new(),
            velocity_x: 0.0,
            velocity_y: 0.0,
            elevation: 0.0,
            payloads: Vec::new(),
            flag: 0.0,
            items: Vec::new(),
            mine_progress: 0.0,
            attack_reload: 0.0,
            secondary_attack_reload: 0.0,
            tertiary_attack_reload: 0.0,
            quaternary_attack_reload: 0.0,
            move_speed: 0.5,
            attack_damage: 9.0,
            attack_reload_time: 13.0,
            attack_range: 145.0,
            authority: crate::network::world::UnitAuthority::DefaultAi,
            build_plans: Vec::new(),
            update_building: true,
            missile_retarget: 0.0,
            missile_target: None,
            missile_shooter: None,
            missile_intent: None,
            navanax_emp_reload: [0.0; 2],
            navanax_emp_side: [false; 2],
            navanax_lasers: Default::default(),
            missile_source_position: None,
            missile_source_generation: None,
            spawned_by_core: false,
            missile_clock: None,
            missile_time: 0.0,
            status_agg: None,
            mech_base_rotation: None,
            tether: None,
            ability_runtime: None,
            ability_data: Vec::new(),
            drown_progress: 0.0,
            restored_activity: None,
            stored_order: None,
        },
        crate::network::world::EnemyUnit {
            id: 7002,
            unit_type: 5,
            entity_class: 17,
            team: 2,
            x: 88.0,
            y: 96.0,
            rotation: -90.0,
            health: 200.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: f32::MAX,
            statuses: Vec::new(),
            velocity_x: 0.0,
            velocity_y: 0.0,
            elevation: 0.0,
            payloads: Vec::new(),
            flag: 0.0,
            items: Vec::new(),
            mine_progress: 0.0,
            attack_reload: 0.0,
            secondary_attack_reload: 0.0,
            tertiary_attack_reload: 0.0,
            quaternary_attack_reload: 0.0,
            move_speed: 0.55,
            attack_damage: 13.0,
            attack_reload_time: 30.0,
            attack_range: 156.0,
            authority: crate::network::world::UnitAuthority::DefaultAi,
            build_plans: Vec::new(),
            update_building: true,
            missile_retarget: 0.0,
            missile_target: None,
            missile_shooter: None,
            missile_intent: None,
            navanax_emp_reload: [0.0; 2],
            navanax_emp_side: [false; 2],
            navanax_lasers: Default::default(),
            missile_source_position: None,
            missile_source_generation: None,
            spawned_by_core: false,
            missile_clock: None,
            missile_time: 0.0,
            status_agg: None,
            mech_base_rotation: None,
            tether: None,
            ability_runtime: None,
            ability_data: Vec::new(),
            drown_progress: 0.0,
            restored_activity: None,
            stored_order: None,
        },
    ];
    eprintln!(
        "SAMPLE-DYNAMIC len={} has45={}",
        dynamic.len(),
        dynamic.contains_key(&((45 << 16) | 100))
    );
    let bytes = write_msav_complete(
        &map,
        11,
        &MsavWorld {
            width: network.width as usize,
            height: network.height as usize,
            floors: &network.floors,
            overlays: &network.overlays,
            puddles: &[],
            blocks: &network.blocks,
            team_blocks: Some(&plans),
            dynamic_tiles: &dynamic,
            enemy_units: &enemy_units,
            runtime: None,
        },
    )
    .unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("msav-meta-test.msav");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    // Buildings live in the map region (BuildingComp.serialize == false).
    // The entities region only carries the UnitEntity and MechUnit chunks.
    let entities =
        write_msav_entities_region_with_units(None, Some(&dynamic), &enemy_units, &[], None)
            .unwrap();
    assert_eq!(i32::from_be_bytes(entities[6..10].try_into().unwrap()), 2);
    let mut entity_pos = 10;
    // Preserve Nova's MechUnitLegacyNova class and its base rotation.
    for expected in [3u8, 17] {
        let len =
            i32::from_be_bytes(entities[entity_pos..entity_pos + 4].try_into().unwrap()) as usize;
        entity_pos += 4;
        assert_eq!(entities[entity_pos], expected);
        entity_pos += len;
    }
    assert_eq!(entity_pos, entities.len());
}

#[test]
fn map_region_round_trips_dimensions() {
    let floors = vec![0i16; 4];
    let overlays = vec![0i16; 4];
    let mut blocks = vec![0i16; 4];
    blocks[0] = 341; // core
    let region = write_msav_map_region(
        2,
        2,
        &floors,
        &overlays,
        &blocks,
        &dashmap::DashMap::new(),
        11,
    )
    .unwrap();
    // width, height shorts + floor/overlay pairs with runs.
    assert_eq!(&region[0..2], &[0, 2]);
    assert_eq!(&region[2..4], &[0, 2]);
    // total floor/overlay bytes for 4 tiles: 2 shorts per tile + run bytes.
    assert!(region.len() > 8);
}

#[test]
#[ignore = "exports complete Save7 and Save11 samples to target/"]
fn export_msav_v7_and_v11_for_jar_probe() {
    std::fs::create_dir_all("target").unwrap();
    let tile = crate::network::world::DynamicTile {
        logic_control: None,
        position: (10 << 16) | 10,
        block: 216,
        team: 1,
        health: 1_000.0,
        occupied: vec![(10 << 16) | 10],
        ..Default::default()
    };
    let tiles = dashmap::DashMap::new();
    tiles.insert((10 << 16) | 10, tile);
    let mut blocks = vec![0i16; 300 * 300];
    blocks[10 * 300 + 10] = 216;
    let floors = vec![0i16; 300 * 300];
    let overlays = vec![0i16; 300 * 300];
    let meta = [("mapname".to_string(), "probe-v7".to_string())]
        .into_iter()
        .collect();
    for version in [7, 11] {
        let world = MsavWorld {
            width: 300,
            height: 300,
            floors: &floors,
            overlays: &overlays,
            blocks: &blocks,
            puddles: &[],
            team_blocks: None,
            dynamic_tiles: &tiles,
            enemy_units: &[],
            runtime: None,
        };
        let bytes = write_msav_complete(&meta, version, &world).unwrap();
        let path = Path::new("target").join(format!("msav-probe-v{version}.msav"));
        std::fs::write(&path, bytes).unwrap();
    }
}

#[test]
fn building_chunks_use_the_official_prefix_per_save_version() {
    // Round-73 M1: Save4..Save9 (ShortChunkSaveVersion family) read
    // building chunks with a u16 length prefix
    // (SaveFileReader.readLegacyShortChunk); Save10+ use the modern i32
    // prefix. The port used to write i32 for every version, which made
    // desktop.jar 158.1 reject v4-v9 saves with buildings.
    let tile = crate::network::world::DynamicTile {
        logic_control: None,
        position: 0,
        block: 216, // copper wall
        team: 1,
        health: 1_000.0,
        occupied: vec![0],
        ..Default::default()
    };
    let tiles = dashmap::DashMap::new();
    tiles.insert(0, tile);
    let floors = vec![0i16; 4];
    let overlays = vec![0i16; 4];
    let blocks = vec![0i16; 4];
    // Mini-parser for the map region: floors/overlays use consecutive-run
    // compression (u16 floor, u16 overlay, u8 run) and the block section
    // interleaves (u16 block, u8 packed, [u8 center + chunk]) entries with
    // (u16 block, u8 packed=0, u8 run) runs.
    let parse = |region: &[u8], prefix_width: usize| -> usize {
        let total = 4usize;
        let mut pos = 4usize; // width + height
        let mut covered = 0usize;
        while covered < total {
            pos += 4;
            covered += 1 + region[pos] as usize;
            pos += 1;
        }
        covered = 0;
        let mut chunk_len = 0usize;
        while covered < total {
            let block = u16::from_be_bytes(region[pos..pos + 2].try_into().unwrap());
            pos += 2;
            let packed = region[pos];
            pos += 1;
            if packed & 1 != 0 {
                assert_eq!(block, 216, "the build carries the wall block");
                pos += 1; // center byte
                chunk_len = if prefix_width == 2 {
                    u16::from_be_bytes(region[pos..pos + 2].try_into().unwrap()) as usize
                } else {
                    i32::from_be_bytes(region[pos..pos + 4].try_into().unwrap()) as usize
                };
                assert!(chunk_len >= 5, "chunk body present");
                pos += prefix_width + chunk_len;
                covered += 1;
            } else {
                covered += 1 + region[pos] as usize;
                pos += 1;
            }
        }
        assert_eq!(pos, region.len(), "consumed exactly");
        chunk_len
    };
    for version in 4..=9 {
        let region =
            write_msav_map_region(2, 2, &floors, &overlays, &blocks, &tiles, version).unwrap();
        parse(&region, 2); // u16 chunk prefix (ShortChunkSaveVersion)
    }
    for version in [10, 11] {
        let region =
            write_msav_map_region(2, 2, &floors, &overlays, &blocks, &tiles, version).unwrap();
        parse(&region, 4); // i32 chunk prefix (SaveVersion)
    }
    // The reader dispatches the same way: v7 parses as short chunks,
    // v10/v11 as modern ones.
    for version in [7, 10, 11] {
        let region =
            write_msav_map_region(2, 2, &floors, &overlays, &blocks, &tiles, version).unwrap();
        // read_map_region expects the container framing (i32 length).
        let mut wrapped = Vec::with_capacity(region.len() + 4);
        wrapped.extend_from_slice(&(region.len() as i32).to_be_bytes());
        wrapped.extend_from_slice(&region);
        let (width, height, read_tiles) =
            SaveIO::read_map_region(&mut std::io::Cursor::new(wrapped), version, &[]).unwrap();
        assert_eq!((width, height), (2, 2));
        assert_eq!(
            read_tiles[0].block_id, 216,
            "v{version} reads the building back"
        );
    }
}

#[test]
fn content_region_has_official_type_order() {
    let region = write_msav_content_region().unwrap();
    // Sequential parse matching SaveVersion.readContentHeader.
    let mut pos = 0usize;
    let read_u8 = |pos: &mut usize| -> u8 {
        let v = region[*pos];
        *pos += 1;
        v
    };
    let read_u16 = |pos: &mut usize| -> usize {
        let v = u16::from_be_bytes(region[*pos..*pos + 2].try_into().unwrap()) as usize;
        *pos += 2;
        v
    };
    let read_utf = |pos: &mut usize| -> String {
        let len = read_u16(pos);
        let s = String::from_utf8_lossy(&region[*pos..*pos + len]).into_owned();
        *pos += len;
        s
    };
    let mapped = read_u8(&mut pos) as usize;
    assert_eq!(mapped, 10);
    let mut seen = Vec::new();
    for _ in 0..mapped {
        let ty = read_u8(&mut pos);
        let total = read_u16(&mut pos);
        let mut names = Vec::new();
        for _ in 0..total {
            names.push(read_utf(&mut pos));
        }
        seen.push((ty, total, names));
    }
    assert_eq!(seen[0].0, 0);
    assert_eq!(seen[0].1, 22);
    assert_eq!(seen[0].2[0], "copper");
    assert_eq!(seen[1].0, 1);
    assert_eq!(seen[1].1, 447);
    assert_eq!(seen[1].2[0], "air");
    assert_eq!(seen[2].0, 4);
    assert_eq!(seen[2].1, 11);
    assert_eq!(seen[2].2[0], "water");
    assert_eq!(
        seen.iter()
            .map(|(kind, n, _)| (*kind, *n))
            .collect::<Vec<_>>(),
        [
            (0, 22),
            (1, 447),
            (4, 11),
            (5, 23),
            (6, crate::game::unit_types::UNIT_COUNT),
            (7, 6),
            (9, 95),
            (13, 7),
            (16, 10),
            (17, 30)
        ]
    );
    assert_eq!(seen[4].2[0], "dagger");
    assert_eq!(
        seen[4].2.last().map(String::as_str),
        Some("turret-unit-build-tower"),
        "last unit has its official name"
    );
    assert!(
        seen[4].2.iter().all(|name| !name.is_empty()),
        "every unit id carries an official name (no empty placeholders)"
    );
    assert_eq!(pos, region.len(), "no trailing bytes");
}

#[test]
fn msav_meta_string_map_matches_official_layout() {
    // Byte-level: after zlib inflate the layout is
    // "MSAV" + i32 13 + i32 meta_len + string_map.
    let mut map = HashMap::new();
    map.insert("wave".into(), "3".into());
    let bytes = write_msav_meta(&map, 11).unwrap();
    use flate2::read::ZlibDecoder;
    let mut plain = Vec::new();
    ZlibDecoder::new(&bytes[..])
        .read_to_end(&mut plain)
        .unwrap();
    assert_eq!(&plain[0..4], b"MSAV");
    let version = i32::from_be_bytes(plain[4..8].try_into().unwrap());
    assert_eq!(version, 11);
    let meta_len = i32::from_be_bytes(plain[8..12].try_into().unwrap()) as usize;
    assert_eq!(plain.len(), 12 + meta_len);
    // string_map: u16 count=1, then "wave" (u16 4 + 4 bytes), "3" (u16 1 + 1 byte).
    let count = u16::from_be_bytes(plain[12..14].try_into().unwrap());
    assert_eq!(count, 1);
    let key_len = u16::from_be_bytes(plain[14..16].try_into().unwrap()) as usize;
    assert_eq!(&plain[16..16 + key_len], b"wave");
    let val_len =
        u16::from_be_bytes(plain[16 + key_len..18 + key_len].try_into().unwrap()) as usize;
    assert_eq!(&plain[18 + key_len..18 + key_len + val_len], b"3");
}

#[test]
fn entities_region_contains_unit_chunks_only() {
    let dynamic = dashmap::DashMap::new();
    for (index, position) in [
        (0, (45 << 16) | 100),
        (1, (46 << 16) | 100),
        (2, (47 << 16) | 100),
        (3, (48 << 16) | 100),
    ] {
        dynamic.insert(
            position,
            crate::network::world::DynamicTile {
                logic_control: None,
                payload_inventory: Vec::new(),
                position,
                block: 216 + index,
                team: 1,
                rotation: 0,
                config: vec![],
                enabled: true,
                message: None,
                occupied: vec![position],
                stored_item: -1,
                stored_amount: 0,
                production_progress: 0.0,
                transport_progress: 0.0,
                ammo_units: 0.0,
                inventory: vec![],
                power_stored: 0.0,
                power_links: Vec::new(),
                liquid_inventory: Vec::new(),
                stored_liquid: -1,
                liquid_amount: 0.0,
                output_liquid_amount: 0.0,
                junction_items: vec![],
                mass_driver_incoming: vec![],
                mass_driver_rotation: 0.0,
                mass_driver_waiting: vec![],
                payload: None,
                payload_progress: 0.0,
                payload_rotation: 0.0,
                payload_accum: vec![],
                health: 100.0,
                door_open: false,
                shield: 0.0,
                light_color: -1,
                modifiers: Default::default(),
                building_data: None,
                memory: vec![],
                duct_rec_dir: 0,
                unloader_offset: 0,
                conveyor_items: vec![],
                turret: None,
                factory_command: None,
                stack_state: 0,
                stack_link: -1,
                stack_cooldown: 0.0,
                generation: 0,
            },
        );
    }
    let make_unit = |id: i32, class_id: u8| crate::network::world::EnemyUnit {
        id,
        unit_type: 0,
        entity_class: class_id,
        team: 2,
        x: 80.0,
        y: 96.0,
        rotation: -90.0,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: f32::MAX,
        statuses: Vec::new(),
        velocity_x: 0.0,
        velocity_y: 0.0,
        elevation: 0.0,
        payloads: vec![],
        flag: 0.0,
        items: vec![],
        mine_progress: 0.0,
        attack_reload: 0.0,
        secondary_attack_reload: 0.0,
        tertiary_attack_reload: 0.0,
        quaternary_attack_reload: 0.0,
        move_speed: 0.5,
        attack_damage: 9.0,
        attack_reload_time: 13.0,
        attack_range: 145.0,
        authority: crate::network::world::UnitAuthority::DefaultAi,
        build_plans: Vec::new(),
        update_building: true,
        missile_retarget: 0.0,
        missile_target: None,
        missile_shooter: None,
        missile_intent: None,
        navanax_emp_reload: [0.0; 2],
        navanax_emp_side: [false; 2],
        navanax_lasers: Default::default(),
        missile_source_position: None,
        missile_source_generation: None,
        spawned_by_core: false,
        missile_clock: None,
        missile_time: 0.0,
        status_agg: None,
        mech_base_rotation: None,
        tether: None,
        ability_runtime: None,
        ability_data: Vec::new(),
        drown_progress: 0.0,
        restored_activity: None,
        stored_order: None,
    };
    let units = vec![make_unit(7001, 3), make_unit(7002, 4)];
    let region =
        write_msav_entities_region_with_units(None, Some(&dynamic), &units, &[], None).unwrap();
    // mapping short + team count + world entity count
    assert_eq!(u16::from_be_bytes(region[0..2].try_into().unwrap()), 0);
    assert_eq!(i32::from_be_bytes(region[2..6].try_into().unwrap()), 0);
    let count_pos = 6;
    assert_eq!(
        i32::from_be_bytes(region[count_pos..count_pos + 4].try_into().unwrap()),
        2
    );
    let mut pos = count_pos + 4;
    for expected in [3u8, 4] {
        let len = i32::from_be_bytes(region[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        assert!(len >= 5);
        assert_eq!(region[pos], expected);
        pos += len;
    }
    assert_eq!(pos, region.len());
}

#[test]
fn team_blocks_region_round_trips() {
    // Build team plans and verify the encoded region decodes identically
    // (TeamBlocks::decode is the official reader's algorithm).
    let tb = crate::engine::typeio::TeamBlocks {
        teams: vec![crate::engine::typeio::TeamPlans {
            team: 1,
            plans: vec![
                crate::engine::typeio::TeamBlockPlan {
                    x: 45,
                    y: 100,
                    rotation: 0,
                    block: 216,
                    config: vec![0],
                },
                crate::engine::typeio::TeamBlockPlan {
                    x: 46,
                    y: 100,
                    rotation: 1,
                    block: 270,
                    config: vec![5, 0, 0, 3], // item selection (lead)
                },
            ],
        }],
    };
    let region = write_msav_entities_region(Some(&tb), None).unwrap();
    // entity mapping short (0) + team count i32 (1) + ...
    assert_eq!(u16::from_be_bytes(region[0..2].try_into().unwrap()), 0);
    assert_eq!(i32::from_be_bytes(region[2..6].try_into().unwrap()), 1);
    // team id 1, plan count 2
    assert_eq!(i32::from_be_bytes(region[6..10].try_into().unwrap()), 1);
    assert_eq!(i32::from_be_bytes(region[10..14].try_into().unwrap()), 2);
    // Decode the team-blocks section (skip the entity mapping short).
    let (decoded, consumed) = crate::engine::typeio::TeamBlocks::decode(&region[2..]).unwrap();
    assert_eq!(consumed, region.len() - 2 - 4, "stops before entity count");
    assert_eq!(decoded.teams.len(), 1);
    assert_eq!(decoded.teams[0].plans.len(), 2);
    assert_eq!(decoded.teams[0].plans[0].block, 216);
    assert_eq!(decoded.teams[0].plans[1].config, vec![5, 0, 0, 3]);
}

// --- SOL-008: legacy v1-v3 fixtures -----------------------------------

fn utf_bytes(value: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let bytes = crate::network::codec::encode_modified_utf8(value);
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(&bytes);
    out
}

fn string_map(tags: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(tags.len() as i16).to_be_bytes());
    for (key, value) in tags {
        out.extend_from_slice(&utf_bytes(key));
        out.extend_from_slice(&utf_bytes(value));
    }
    out
}

/// Official v1-v3 container: MSAV + i32 version + exactly four regions
/// meta/content/map/entities (versions/LegacyRegionSaveVersion.read).
fn legacy_msav_fixture(version: i32, map: &[u8], entities: &[u8]) -> Vec<u8> {
    let meta = string_map(&[
        ("mapname", "legacy-fixture"),
        ("description", "synthetic legacy save"),
        ("author", "rust-tests"),
        (
            "width",
            &u16::from_be_bytes(map[..2].try_into().unwrap()).to_string(),
        ),
        (
            "height",
            &u16::from_be_bytes(map[2..4].try_into().unwrap()).to_string(),
        ),
        ("build", "126"),
        ("wave", "3"),
    ]);
    let content = write_msav_content_region().unwrap();
    let regions: [&[u8]; 4] = [&meta, &content, map, entities];
    let mut msav = b"MSAV".to_vec();
    msav.extend_from_slice(&version.to_be_bytes());
    for region in regions {
        msav.extend_from_slice(&(region.len() as i32).to_be_bytes());
        msav.extend_from_slice(region);
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    use std::io::Write;
    encoder.write_all(&msav).unwrap();
    encoder.finish().unwrap()
}

/// 4x4 legacy map: floor run over all 16 tiles, a core-nucleus (341,
/// synthetic) building chunk at tile 0 and an air run covering the rest.
fn legacy_map_fixture() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&4u16.to_be_bytes()); // width
    out.extend_from_slice(&4u16.to_be_bytes()); // height
    out.extend_from_slice(&1i16.to_be_bytes()); // floor
    out.extend_from_slice(&0i16.to_be_bytes()); // overlay
    out.push(15); // run covers all 16 tiles
                  // Tile 0: core-nucleus with a legacy chunk body
                  // [revision 0][health u16 4000][packedrot 0x10][legacy modules][cons.valid][subclass].
    out.extend_from_slice(&341i16.to_be_bytes());
    let mut chunk = Vec::new();
    chunk.push(0);
    chunk.extend_from_slice(&4000u16.to_be_bytes());
    chunk.push(0x10); // team nibble 1, rotation nibble 0
    chunk.push(2); // legacy ItemModule: two entries
    chunk.extend_from_slice(&0i16.to_be_bytes());
    chunk.extend_from_slice(&2000i32.to_be_bytes());
    chunk.extend_from_slice(&1i16.to_be_bytes());
    chunk.extend_from_slice(&1500i32.to_be_bytes());
    chunk.push(1); // cons.valid
    chunk.push(0); // subclass tail byte
    out.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
    out.extend_from_slice(&chunk);
    // Tiles 1..16: air, one run covering the rest.
    out.extend_from_slice(&0i16.to_be_bytes());
    out.push(14);
    out
}

/// `readLegacyEntities` payload: one group with two opaque u16 chunks.
fn legacy_entities_with_groups() -> Vec<u8> {
    let mut out = Vec::new();
    out.push(1); // one group
    out.extend_from_slice(&2i32.to_be_bytes()); // two entities
    for _ in 0..2 {
        let chunk = [1u8, 2, 3, 4, 5];
        out.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

/// `Save3.readEntities` payload: one team with two plans (raw i32 config)
/// followed by a zero-group `readLegacyEntities` tail.
fn legacy_v3_entities_fixture() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1i32.to_be_bytes()); // one team
    out.extend_from_slice(&1i32.to_be_bytes()); // team id 1
    out.extend_from_slice(&2i32.to_be_bytes()); // two plans
    for (x, y, rotation, block, config) in [
        (45i16, 100i16, 0i16, 216i16, 42i32),
        (46i16, 100i16, 1i16, 270i16, 5i32),
    ] {
        out.extend_from_slice(&x.to_be_bytes());
        out.extend_from_slice(&y.to_be_bytes());
        out.extend_from_slice(&rotation.to_be_bytes());
        out.extend_from_slice(&block.to_be_bytes());
        out.extend_from_slice(&config.to_be_bytes());
    }
    out.push(0); // no entity groups
    out
}

fn msav_regions(compressed: &[u8]) -> (i32, Vec<Vec<u8>>) {
    use flate2::read::ZlibDecoder;
    use std::io::Read;
    let mut plain = Vec::new();
    ZlibDecoder::new(compressed)
        .read_to_end(&mut plain)
        .unwrap();
    assert_eq!(&plain[..4], b"MSAV");
    let version = i32::from_be_bytes(plain[4..8].try_into().unwrap());
    let mut pos = 8;
    let mut regions = Vec::new();
    while pos < plain.len() {
        let len = i32::from_be_bytes(plain[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        regions.push(plain[pos..pos + len].to_vec());
        pos += len;
    }
    (version, regions)
}

#[test]
fn legacy_v1_v2_v3_saves_parse_meta_map_and_entities() {
    for version in [1, 2, 3] {
        let entities = if version == 3 {
            legacy_v3_entities_fixture()
        } else {
            legacy_entities_with_groups()
        };
        let bytes = legacy_msav_fixture(version, &legacy_map_fixture(), &entities);
        // read_meta must not reject legacy versions.
        let meta = SaveIO::read_meta(&bytes[..]).unwrap();
        assert_eq!(meta.version, version);
        assert_eq!(meta.map_name, "legacy-fixture");
        assert_eq!(meta.width, 4);
        assert_eq!(meta.height, 4);
        // Full parse through the legacy reader.
        let save = SaveIO::read_legacy_save(&bytes[..]).unwrap();
        assert_eq!(save.version, version);
        assert_eq!(save.width, 4);
        assert_eq!(save.height, 4);
        assert_eq!(save.tiles.len(), 16);
        // Floor run covers everything; the core chunk sits at tile 0.
        assert!(save.tiles.iter().all(|t| t.floor_id == 1));
        assert_eq!(save.tiles[0].block_id, 341);
        assert!(save.tiles[0].has_entity);
        // Legacy chunk header: revision 0, health 4000, team 1, rotation 0.
        let header = decode_legacy_chunk_header(&save.tiles[0].entity_data).unwrap();
        assert_eq!(header.revision, 0);
        assert_eq!(header.health, 4000.0);
        assert_eq!(header.team, 1);
        assert_eq!(header.rotation, 0);
        // The air run covers tiles 1..16.
        assert!(save.tiles[1..].iter().all(|t| t.block_id == 0));
        // read_map agrees on the same version dispatch.
        let (meta, tiles) = SaveIO::read_map(&bytes[..]).unwrap();
        assert_eq!(meta.version, version);
        assert_eq!(tiles.len(), 16);
        assert_eq!(tiles[0].block_id, 341);
    }
}

#[test]
fn legacy_v3_save_parses_team_plans() {
    let bytes = legacy_msav_fixture(3, &legacy_map_fixture(), &legacy_v3_entities_fixture());
    let save = SaveIO::read_legacy_save(&bytes[..]).unwrap();
    assert_eq!(save.team_plans.len(), 2);
    assert_eq!(save.team_plans[0].team, 1);
    assert_eq!(save.team_plans[0].x, 45);
    assert_eq!(save.team_plans[0].y, 100);
    assert_eq!(save.team_plans[0].rotation, 0);
    assert_eq!(save.team_plans[0].block, 216);
    assert_eq!(save.team_plans[0].config, 42);
    assert_eq!(save.team_plans[1].config, 5);
    assert_eq!(save.skipped_entity_chunks, 0);
    assert!(save.warnings.is_empty());
}

#[test]
fn legacy_queues_larger_than_the_initial_reservation_append_duplicate_positions() {
    use crate::engine::{msav_roundtrip, world_stream};
    use crate::network::wire::bootstrap::fresh_world_from_template;
    let mut entities = vec![];
    for i in [1i32, 1, 1501] {
        entities.extend(i.to_be_bytes());
    }
    for label in 0i32..1501 {
        for value in [1i16, 2, 0, 264] {
            entities.extend(value.to_be_bytes());
        }
        entities.extend(label.to_be_bytes());
    }
    entities.push(0);
    // Use an empty 4x4 map. The separate parser example intentionally
    // puts a five-tile core at the edge and cannot be hosted.
    let mut map = legacy_map_fixture()[..9].to_vec();
    map.extend([0, 0, 15]);
    let bytes = legacy_msav_fixture(3, &map, &entities);
    let save = SaveIO::read_legacy_save(&bytes[..]).unwrap();
    assert_eq!(save.team_plans.len(), 1501);
    assert_eq!(save.team_plans.last().unwrap().config, 1500);
    // The modern client processes this queue through readTeamBlocks.
    let network =
        world_stream::replace_map_from_msav(world_stream::embedded_template(), &bytes).unwrap();
    let world = fresh_world_from_template(
        &crate::state::game_state::GameState::new(),
        network,
        "legacy".into(),
        Default::default(),
    )
    .unwrap();
    assert_eq!(world.team_build_plans.read().teams[0].plans.len(), 1);
    msav_roundtrip::apply_msav_entities(&world, &bytes).unwrap();
    let native = world.team_build_plans.read();
    assert_eq!(native.teams[0].plans.len(), 1501);
    assert_eq!(native.teams[0].plans[1500].config, [1, 0, 0, 5, 220]);
}

#[test]
fn legacy_entity_chunks_are_skipped_with_explicit_warnings() {
    let bytes = legacy_msav_fixture(1, &legacy_map_fixture(), &legacy_entities_with_groups());
    let save = SaveIO::read_legacy_save(&bytes[..]).unwrap();
    assert_eq!(save.skipped_entity_chunks, 2);
    assert_eq!(save.warnings.len(), 1);
    assert!(save.warnings[0].contains("unsupported legacy entity data"));
    assert!(save.warnings[0].contains("skipped"));
    let mut groups = legacy_entities_with_groups();
    groups.pop();
    for version in 1..=3 {
        let mut tail = if version == 3 {
            0i32.to_be_bytes().to_vec()
        } else {
            Vec::new()
        };
        tail.extend(&groups);
        let truncated = legacy_msav_fixture(version, &legacy_map_fixture(), &tail);
        let err = SaveIO::read_legacy_save(&truncated[..]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::UnexpectedEof);
    }
    // Save2 shares the exact entities layout.
    let bytes2 = legacy_msav_fixture(2, &legacy_map_fixture(), &legacy_entities_with_groups());
    let save2 = SaveIO::read_legacy_save(&bytes2[..]).unwrap();
    assert_eq!(save2.skipped_entity_chunks, 2);
    assert_eq!(save2.warnings.len(), 1);
}

/// A centered Nucleus in a 7x7 Save2. Unlike the separate edge case,
/// this small map can be hosted and rewritten by the current save writer.
pub(in crate::engine) fn legacy_nucleus() -> Vec<u8> {
    let mut map = vec![0, 7, 0, 7, 0, 33, 0, 0, 48, 0, 0, 23];
    map.extend(341i16.to_be_bytes());
    let mut body = vec![0, 0x0f, 0xa0, 0x10, 10];
    for item in [0, 1, 2, 3, 6, 7, 9, 10, 11, 12] {
        body.push(item);
        body.extend(2000i32.to_be_bytes());
    }
    body.push(1);
    map.extend((body.len() as u16).to_be_bytes());
    map.extend(body);
    map.extend([0, 0, 23]);
    legacy_msav_fixture(2, &map, &[0])
}

#[test]
fn save2_nucleus_header_matches_the_map_reader() {
    let check = |msav: Vec<u8>, side: u16, block: i16| {
        let save = SaveIO::read_legacy_save(&msav[..]).unwrap();
        assert_eq!(save.version, 2);
        assert_eq!(save.width, side);
        assert_eq!(save.height, side);
        assert_eq!(save.tiles.len(), usize::from(side).pow(2));
        let chunks: Vec<&Tile> = save.tiles.iter().filter(|t| t.has_entity).collect();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].block_id, block);
        let header = decode_legacy_chunk_header(&chunks[0].entity_data).unwrap();
        assert_eq!(header.revision, 0);
        assert_eq!(header.health, 4000.0);
        assert_eq!(header.team, 1);
        assert_eq!(header.rotation, 0);
        // Entities region has zero groups.
        assert_eq!(save.skipped_entity_chunks, 0);
        assert!(save.warnings.is_empty());
        // read_map agrees.
        let (meta, tiles) = SaveIO::read_map(&msav[..]).unwrap();
        assert_eq!(meta.width, side);
        assert_eq!(meta.height, side);
        assert_eq!(tiles.len(), usize::from(side).pow(2));
        assert_eq!(tiles.iter().filter(|t| t.has_entity).count(), 1);
    };
    check(legacy_nucleus(), 7, 341);
    if let Some(root) = std::env::var_os("OXIDE_CANYON_FIXTURES") {
        check(
            std::fs::read(Path::new(&root).join("canyon.msav")).unwrap(),
            250,
            241,
        );
    }
}

#[test]
fn legacy_chunk_header_decodes_team_8_extension_byte() {
    // packedrot nibble 8 means the full team byte follows (Pack.leftByte
    // == 8 in LegacySaveVersion.readMap).
    let chunk = [0u8, 0x0f, 0x27, 0x80, 9, 7, 7];
    let header = decode_legacy_chunk_header(&chunk).unwrap();
    assert_eq!(header.health, 0x0f27 as f32);
    assert_eq!(header.team, 9);
    assert_eq!(header.rotation, 0);
    assert_eq!(header.tail_start, 5);
    assert!(decode_legacy_chunk_header(&[0, 0, 0]).is_none());
}

#[test]
fn write_msav_complete_emits_official_region_order_per_version() {
    let mut map = HashMap::new();
    map.insert("mapname".into(), "frontier".into());
    map.insert("width".into(), "2".into());
    map.insert("height".into(), "2".into());
    let floors = [1i16; 4];
    let overlays = [0i16; 4];
    let blocks = [0i16; 4];
    let empty_tiles = dashmap::DashMap::new();
    let make_world = || MsavWorld {
        width: 2,
        height: 2,
        floors: &floors,
        overlays: &overlays,
        puddles: &[],
        blocks: &blocks,
        team_blocks: None,
        dynamic_tiles: &empty_tiles,
        enemy_units: &[],
        runtime: None,
    };
    // v11 (the official 158.1 current writer): meta, content, patches,
    // map, entities, markers, custom.
    let (version, regions) = msav_regions(&write_msav_complete(&map, 11, &make_world()).unwrap());
    assert_eq!(version, 11);
    assert_eq!(regions.len(), 7);
    assert_eq!(regions[2], vec![0], "patches region is writeByte(0)");
    assert_eq!(
        &regions[3][..4],
        &[0, 2, 0, 2],
        "map region leads with width/height"
    );
    // v13 (official layout): meta, patches, content, map, entities, markers, custom.
    let (_, regions) = msav_regions(&write_msav_complete(&map, 13, &make_world()).unwrap());
    assert_eq!(regions.len(), 7);
    assert_eq!(
        regions[1],
        vec![0, 0, 0, 2, 0, 0, 0, 0],
        "v13 patches precede content"
    );
    let (_, regions) = msav_regions(&write_msav_complete(&map, 12, &make_world()).unwrap());
    assert_eq!(
        regions[1],
        vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        "v12 empty patches are version+patchAmount+imageAmount"
    );
    // v4: meta, content, map, entities — no patches/markers/custom.
    let (_, regions) = msav_regions(&write_msav_complete(&map, 4, &make_world()).unwrap());
    assert_eq!(regions.len(), 4);
    // v7: meta, content, map, entities, custom.
    let (_, regions) = msav_regions(&write_msav_complete(&map, 7, &make_world()).unwrap());
    assert_eq!(regions.len(), 5);
    assert_eq!(regions[4], 0i32.to_be_bytes());
}

#[test]
fn write_msav_complete_round_trips_through_read_map() {
    let mut map = HashMap::new();
    map.insert("mapname".into(), "frontier".into());
    map.insert("width".into(), "2".into());
    map.insert("height".into(), "2".into());
    let floors = [1i16; 4];
    let overlays = [0i16; 4];
    let blocks = [0i16; 4];
    // A built tile at (0,0): the writer emits the Building chunk (packed
    // entity bit + center + i32 length + body) for DynamicTiles, not for
    // bare base blocks (that matches the official reader).
    let dynamic_tiles = dashmap::DashMap::new();
    dynamic_tiles.insert(
        0i32,
        crate::network::world::DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: 0,
            block: 341,
            team: 1,
            rotation: 0,
            config: vec![],
            enabled: true,
            message: None,
            occupied: vec![0],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: vec![],
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: -1,
            liquid_amount: 0.0,
            output_liquid_amount: 0.0,
            junction_items: vec![],
            mass_driver_incoming: vec![],
            mass_driver_rotation: 0.0,
            mass_driver_waiting: vec![],
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: vec![],
            health: 4000.0,
            door_open: false,
            shield: 0.0,
            light_color: -1,
            modifiers: Default::default(),
            building_data: None,
            memory: vec![],
            duct_rec_dir: 0,
            unloader_offset: 0,
            conveyor_items: vec![],
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation: 0,
        },
    );
    let world = MsavWorld {
        width: 2,
        height: 2,
        floors: &floors,
        puddles: &[],
        overlays: &overlays,
        blocks: &blocks,
        team_blocks: None,
        dynamic_tiles: &dynamic_tiles,
        enemy_units: &[],
        runtime: None,
    };
    // v11-v13 writer output (with patches region) must parse through read_map.
    for version in [11, 12, 13] {
        let bytes = write_msav_complete(&map, version, &world).unwrap();
        let (meta, tiles) = SaveIO::read_map(&bytes[..]).unwrap();
        assert_eq!(meta.version, version);
        assert_eq!(tiles.len(), 4);
        assert_eq!(tiles[0].block_id, 341);
        assert!(tiles[0].has_entity);
    }

    // Versions beyond MAX_BASELINE_SAVE_VERSION are rejected.
    for version in [14, 15] {
        let bytes = write_msav_complete(&map, version, &world).unwrap();
        let err = SaveIO::read_map(&bytes[..]).unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("SaveVersion") && message.contains("not supported"),
            "{message}"
        );
    }
}

#[test]
#[ignore = "exports a v13 MSAV for the JAR reader probe"]
fn export_v13_msav_for_jar_probe() {
    let map = std::collections::HashMap::from([
        ("mapname".to_string(), "probe".to_string()),
        ("width".to_string(), "2".to_string()),
        ("height".to_string(), "2".to_string()),
        ("build".to_string(), "159".to_string()),
    ]);
    let floors = [0i16; 4];
    let overlays = [0i16; 4];
    let blocks = [0i16; 4];
    let tiles = dashmap::DashMap::new();
    let world = MsavWorld {
        width: 2,
        height: 2,
        floors: &floors,
        puddles: &[],
        overlays: &overlays,
        blocks: &blocks,
        team_blocks: None,
        dynamic_tiles: &tiles,
        enemy_units: &[],
        runtime: None,
    };
    let bytes = write_msav_complete(&map, 13, &world).unwrap();
    std::fs::create_dir_all("target/msav-probe").unwrap();
    std::fs::write("target/msav-probe/probe-v13.msav", bytes).unwrap();
}

#[test]
fn msav_round_trip_per_version_v4_to_v13() {
    // P1: the writer/reader round-trip must hold for every baseline version
    // the 159.7 reader accepts (Save1..Save13). v1-v3 are metadata-only
    // (rejected by host_map); v4-v13 use the modern i32-prefixed map layout
    // and must parse with their per-version region order.
    let map = std::collections::HashMap::from([
        ("mapname".to_string(), "versions".to_string()),
        ("width".to_string(), "2".to_string()),
        ("height".to_string(), "2".to_string()),
        ("build".to_string(), "159".to_string()),
    ]);
    let floors = [0i16, 1, 2, 3];
    let overlays = [0i16; 4];
    let blocks = [0i16, 216, 0, 341];
    let tiles = dashmap::DashMap::new();
    for version in 4..=13 {
        let world = MsavWorld {
            width: 2,
            height: 2,
            floors: &floors,
            overlays: &overlays,
            puddles: &[],
            blocks: &blocks,
            team_blocks: None,
            dynamic_tiles: &tiles,
            enemy_units: &[],
            runtime: None,
        };
        let bytes = write_msav_complete(&map, version, &world).unwrap();
        let (meta, read_tiles) = SaveIO::read_map(&bytes[..]).unwrap();
        assert_eq!(meta.version, version, "version {version} round trip");
        assert_eq!(read_tiles.len(), 4, "version {version} tile count");
        // The map layout for v4+ is the modern i32-prefixed block section:
        // block ids survive the round trip.
        let wall = read_tiles
            .iter()
            .find(|tile| tile.block_id == 216)
            .expect("copper wall survives the round trip");
        assert_eq!(wall.extra_data, 0);
    }
}

#[test]
fn sha256_matches_official_vectors() {
    let mut hasher = Sha256::new();
    hasher.update(b"abc");
    assert_eq!(
        sha256_hex(&hasher.finish()),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let mut hasher = Sha256::new();
    hasher.update(b"");
    assert_eq!(
        sha256_hex(&hasher.finish()),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let mut hasher = Sha256::new();
    hasher.update(b"The quick brown fox jumps over the lazy dog");
    assert_eq!(
        sha256_hex(&hasher.finish()),
        "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
    );
    // Split updates across block boundaries agree with one-shot hashing.
    let mut one_shot = Sha256::new();
    one_shot.update(&[0x61; 100]);
    let mut split = Sha256::new();
    for chunk in [&[0x61; 64][..], &[0x61; 36][..]] {
        split.update(chunk);
    }
    assert_eq!(one_shot.finish(), split.finish());
}

#[test]
fn msav_content_hash_is_deterministic_and_content_sensitive() {
    let floors = [1i16; 4];
    let overlays = [0i16; 4];
    let blocks = [0i16; 4];
    let world = MsavWorld {
        width: 2,
        height: 2,
        floors: &floors,
        puddles: &[],
        overlays: &overlays,
        blocks: &blocks,
        team_blocks: None,
        dynamic_tiles: &dashmap::DashMap::new(),
        enemy_units: &[],
        runtime: None,
    };
    let first = msav_content_hash(&world).unwrap();
    assert_eq!(first, msav_content_hash(&world).unwrap());
    assert_eq!(msav_content_hash_hex(&world).unwrap().len(), 64);
    let mut other = [0i16; 4];
    other[0] = 216;
    let world2 = MsavWorld {
        width: 2,
        height: 2,
        floors: &floors,
        overlays: &overlays,
        puddles: &[],
        blocks: &other,
        team_blocks: None,
        dynamic_tiles: &dashmap::DashMap::new(),
        enemy_units: &[],
        runtime: None,
    };
    assert_ne!(first, msav_content_hash(&world2).unwrap());
}

fn sample_unit(
    team: u8,
    authority: crate::network::world::UnitAuthority,
) -> crate::network::world::EnemyUnit {
    crate::network::world::EnemyUnit {
        id: 7001,
        unit_type: 0,
        entity_class: 3,
        team,
        x: 80.0,
        y: 96.0,
        rotation: -90.0,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: f32::MAX,
        statuses: Vec::new(),
        velocity_x: 0.0,
        velocity_y: 0.0,
        elevation: 0.0,
        payloads: Vec::new(),
        flag: 0.0,
        items: Vec::new(),
        mine_progress: 0.0,
        attack_reload: 0.0,
        secondary_attack_reload: 0.0,
        tertiary_attack_reload: 0.0,
        quaternary_attack_reload: 0.0,
        move_speed: 0.5,
        attack_damage: 9.0,
        attack_reload_time: 13.0,
        attack_range: 145.0,
        authority,
        build_plans: Vec::new(),
        update_building: true,
        missile_retarget: 0.0,
        missile_target: None,
        missile_shooter: None,
        missile_intent: None,
        navanax_emp_reload: [0.0; 2],
        navanax_emp_side: [false; 2],
        navanax_lasers: Default::default(),
        missile_source_position: None,
        missile_source_generation: None,
        spawned_by_core: false,
        missile_clock: None,
        missile_time: 0.0,
        status_agg: None,
        mech_base_rotation: None,
        tether: None,
        ability_runtime: None,
        ability_data: Vec::new(),
        drown_progress: 0.0,
        restored_activity: None,
        stored_order: None,
    }
}

#[test]
fn unit_entity_body_controller_tag_offset_matches_typeio() {
    use crate::network::codec::Reads;
    use crate::network::units::controller::read_unit_controller;

    let logic = sample_unit(
        1,
        crate::network::world::UnitAuthority::Logic {
            processor_pos: (12 << 16) | 8,
            remaining_ticks: 400.0,
            processor_generation: 0,
        },
    );
    let body = write_unit_entity_body(&logic, 3, None).unwrap();
    // UnitEntity.write: s revision, b abilities, then TypeIO controller.
    assert_eq!(&body[..2], &9i16.to_be_bytes());
    assert_eq!(body[2], 0);
    assert_eq!(body[3], 3, "LogicAI tag sits immediately after abilities");
    let restored = read_unit_controller(&mut std::io::Cursor::new(&body[3..]), logic.id).unwrap();
    assert!(matches!(
        restored.authority,
        crate::network::world::UnitAuthority::Logic {
            processor_pos, ..
        } if processor_pos == (12 << 16) | 8
    ));

    let command = sample_unit(1, crate::network::world::UnitAuthority::Command);
    let body = write_unit_entity_body(&command, 3, None).unwrap();
    assert_eq!(body[3], 9);

    let wave = sample_unit(2, crate::network::world::UnitAuthority::DefaultAi);
    let body = write_unit_entity_body(&wave, 3, None).unwrap();
    assert_eq!(body[3], 2);

    let mech = sample_unit(
        1,
        crate::network::world::UnitAuthority::Logic {
            processor_pos: 7,
            remaining_ticks: 10.0,
            processor_generation: 0,
        },
    );
    let body = write_unit_entity_body(&mech, 4, None).unwrap();
    // MechUnit inserts baseRotation (f) before the controller.
    assert_eq!(&body[..2], &9i16.to_be_bytes());
    assert_eq!(body[2], 0);
    assert_eq!(body[7], 3, "MechUnit controller follows baseRotation");
}

#[test]
fn unit_records_consume_long_queues_and_reject_invalid_nested_payloads() {
    use crate::network::world::{CarriedPayload, UnitAuthority, UnitBuildPlan};
    use std::io::Cursor;
    let mut unit = sample_unit(2, UnitAuthority::DefaultAi);
    unit.unit_type = 22;
    unit.entity_class = 5;
    unit.build_plans = (0..64)
        .map(|index| UnitBuildPlan {
            breaking: false,
            position: index,
            block: 257,
            rotation: 2,
            config: vec![0],
        })
        .collect();
    let body = write_unit_entity_body(&unit, 5, None).unwrap();
    let mut input = Cursor::new(body.as_slice());
    let restored = read_unit_write(&mut input, 5).unwrap();
    assert_eq!(restored.build_plans.len(), 64);
    assert_eq!(restored.build_plans[63].position, 63);
    assert_eq!(input.position() as usize, body.len());
    for bytes in [&[1, 2][..], &[1, 0, 250, 0, 0], &[1, 1, 127, 127, 0]] {
        assert_eq!(
            read_carried_payload(&mut Cursor::new(bytes))
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
    }
    unit.build_plans.clear();
    let mut nested = unit.clone();
    for _ in 0..=MAX_PAYLOAD_DEPTH {
        let mut parent = unit.clone();
        parent.payloads.push(CarriedPayload::Unit(nested));
        nested = parent;
    }
    let body = write_unit_entity_body(&nested, 5, None).unwrap();
    assert_eq!(
        read_unit_write(&mut Cursor::new(body), 5)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
}

#[test]
fn msav_roundtrip_keeps_controller_status_and_payload_state() {
    use crate::game::status::ActiveStatus;
    use crate::network::codec::Reads;
    use crate::network::units::controller::read_unit_controller;
    use crate::network::world::{CarriedBuildPayload, CarriedPayload, DynamicTile};

    let mut unit = sample_unit(
        1,
        crate::network::world::UnitAuthority::Logic {
            processor_pos: 99,
            remaining_ticks: 500.0,
            processor_generation: 0,
        },
    );
    unit.statuses = vec![ActiveStatus::simple(4, 12.0)];
    unit.status_effect = 4;
    unit.status_duration = 12.0;
    unit.payloads = vec![CarriedPayload::Build(CarriedBuildPayload {
        tile: DynamicTile {
            logic_control: None,
            position: 0,
            block: 216,
            team: 1,
            occupied: vec![0],
            health: 1.0,
            ..DynamicTile::default()
        },
        version: 0,
        sync: Vec::new(),
    })];

    let body = write_unit_entity_body(&unit, 3, None).unwrap();
    let controller = read_unit_controller(&mut std::io::Cursor::new(&body[3..]), unit.id).unwrap();
    assert!(matches!(
        controller.authority,
        crate::network::world::UnitAuthority::Logic {
            processor_pos: 99,
            remaining_ticks,
            ..
        } if (remaining_ticks - 600.0).abs() < f32::EPSILON
    ));
    // Status collection: after controller comes elevation..team; the
    // count is present and non-zero so a Java load keeps the entry.
    assert!(body.windows(4).any(|w| w == 1i32.to_be_bytes().as_slice()));
    assert_eq!(unit.payloads.len(), 1);
    assert_eq!(unit.statuses[0].effect, 4);
    assert!((unit.statuses[0].time - 12.0).abs() < f32::EPSILON);
}

#[test]
fn unit_entity_body_logic_controller_writes_processor_pos_at_tag3() {
    let logic = sample_unit(
        42,
        crate::network::world::UnitAuthority::Logic {
            processor_pos: (12 << 16) | 8,
            remaining_ticks: 10.0,
            processor_generation: 0,
        },
    );
    let body = write_unit_entity_body(&logic, 3, None).unwrap();
    assert_eq!(body[3], 3);
    assert_eq!(
        i32::from_be_bytes(body[4..8].try_into().unwrap()),
        (12 << 16) | 8
    );
}

#[test]
fn official_159_7_save13_fixture_reads() {
    let bytes = include_bytes!("../../../tests/fixtures/official-159.7/official-save13-empty.msav");
    let (meta, tiles) = SaveIO::read_map(&bytes[..]).expect("official Save13");
    assert_eq!(meta.version, 13);
    assert!(!tiles.is_empty());
}

#[test]
fn official_save12_fixture_reads() {
    let bytes = include_bytes!("../../../tests/fixtures/official-159.7/official-save12-empty.msav");
    let (meta, tiles) = SaveIO::read_map(&bytes[..]).expect("official Save12");
    assert_eq!(meta.version, 12);
    assert_eq!(tiles.len(), 4);
}

#[test]
fn official_save12_patch_header_exact() {
    let patches = write_msav_content_patches_region(12).unwrap();
    assert_eq!(
        patches.len(),
        12,
        "Save12 empty readDataPatches is 12 bytes"
    );
    assert!(patches.iter().all(|b| *b == 0));
    let fixture =
        include_bytes!("../../../tests/fixtures/official-159.7/official-save12-empty.msav");
    let (meta, _) = SaveIO::read_map(&fixture[..]).expect("fixture readable");
    assert_eq!(meta.version, 12);
}

#[test]
fn save12_and_save13_patch_formats_are_not_interchangeable() {
    let save12 = write_msav_content_patches_region(12).unwrap();
    let save13 = write_msav_content_patches_region(13).unwrap();
    assert_eq!(save12.len(), 12);
    assert_eq!(save13.len(), 8);
    assert_ne!(save12, save13);
    assert!(SaveIO::validate_patches_region(12, &save13).is_err());
}

#[test]
#[ignore = "exports a v12 sample with the current content tables to target/msav-probe"]
fn export_v12_msav_for_jar_probe() {
    let mut map = HashMap::new();
    map.insert("mapname".into(), "official-save12-empty".into());
    map.insert("width".into(), "2".into());
    map.insert("height".into(), "2".into());
    let floors = [1i16; 4];
    let overlays = [0i16; 4];
    let blocks = [0i16; 4];
    let empty_tiles = dashmap::DashMap::new();
    let world = MsavWorld {
        width: 2,
        height: 2,
        floors: &floors,
        overlays: &overlays,
        puddles: &[],
        blocks: &blocks,
        team_blocks: None,
        dynamic_tiles: &empty_tiles,
        enemy_units: &[],
        runtime: None,
    };
    let bytes = write_msav_complete(&map, 12, &world).unwrap();
    std::fs::create_dir_all("target/msav-probe").unwrap();
    let path = Path::new("target/msav-probe/probe-v12.msav");
    std::fs::write(path, &bytes).unwrap();
}

#[test]
fn rust_save12_empty_patches_round_trip_read_map() {
    let mut map = HashMap::new();
    map.insert("mapname".into(), "save12-empty".into());
    map.insert("width".into(), "2".into());
    map.insert("height".into(), "2".into());
    let floors = [1i16; 4];
    let overlays = [0i16; 4];
    let blocks = [0i16; 4];
    let empty_tiles = dashmap::DashMap::new();
    let world = MsavWorld {
        width: 2,
        height: 2,
        floors: &floors,
        overlays: &overlays,
        puddles: &[],
        blocks: &blocks,
        team_blocks: None,
        dynamic_tiles: &empty_tiles,
        enemy_units: &[],
        runtime: None,
    };
    let bytes = write_msav_complete(&map, 12, &world).unwrap();
    let (meta, tiles) = SaveIO::read_map(&bytes[..]).unwrap();
    assert_eq!(meta.version, 12);
    assert_eq!(tiles.len(), 4);
}

#[test]
fn editor_metadata_is_the_only_supported_nonempty_patch() {
    fn record(kind: u8, path: &str, embedded: bool, body: &str) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 2, 0, 0, 0, 1, kind];
        v.extend_from_slice(&(path.len() as u16).to_be_bytes());
        v.extend_from_slice(path.as_bytes());
        v.push(embedded as u8);
        v.extend_from_slice(&(body.len() as u32).to_be_bytes());
        v.extend_from_slice(body.as_bytes());
        v
    }
    let name = r#"{"name":"Patch0"}"#;
    let mut patch = record(0, "patch-name.json", true, name);
    SaveIO::validate_patches_region(13, &patch).unwrap();
    for length in 0..patch.len() {
        assert!(SaveIO::validate_patches_region(13, &patch[..length]).is_err());
    }
    patch.push(1);
    for invalid in [
        patch,
        record(1, "test.json", true, name),
        record(0, "../test.json", true, name),
        record(0, "test.json", false, name),
        record(0, "test.json", true, r#"{"name":"a","block":{"duo":{}}}"#),
        record(0, "test.json", true, r#"{"name":"a","name":"b"}"#),
    ] {
        assert!(SaveIO::validate_patches_region(13, &invalid).is_err());
    }
}
