use super::*;
use crate::{
    engine::{msav_roundtrip as save, world_stream},
    game::{block_names::block_id_from_name, content::block_health},
    network::{
        buildings::construction::{block_footprint, construct_block_id},
        outbound::NOOP,
        simulation::remaining::restore_pending_from_construct,
        world::{DynamicTile, DynamicWorld},
    },
};

fn edit(world: &DynamicWorld, code: &str) {
    let program = compile(code).unwrap();
    let ticks = program.instructions.len();
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = true;
    state.run_tick(
        Some(&WorldView {
            world,
            processor_pos: 0,
            out: &NOOP,
        }),
        ticks,
    );
}

fn pos(x: i32, y: i32) -> i32 {
    (x << 16) | y
}
fn id(name: &str) -> i16 {
    block_id_from_name(name).unwrap()
}

fn build_map() -> DynamicWorld {
    let mut world = logic_test_world("terrain-save");
    world.floors.fill(id("stone"));
    world.tile_data = vec![0; 32 * 32];
    for (n, x) in [3, 4, 5, 6].into_iter().enumerate() {
        let i = 2 * 32 + x;
        world.tile_data[i] = 0x91 + n as u8;
        world
            .tile_extras
            .push((i, [0x81, 0x7f, 0x12, 0x34, 0x56, 0x78 + n as u8]));
        world.floors[i] = id("colored-floor");
        world.overlays[i] = id("character-overlay");
    }
    world.base_blocks[2 * 32 + 4] = id("colored-wall");
    world.overlays[27 * 32 + 4] = id("ore-copper");
    edit(
        &world,
        "setblock block @conveyor 5 2 1 2
setblock block @vault 7 7 1 1
setblock block @titanium-wall-large 14 14 1 1
setblock block @copper-wall-large 19 19 2 2
setblock block @container 25 25 1 2
setblock block @message 21 7 1 0",
    );
    world
}

fn current_world() -> std::sync::Arc<DynamicWorld> {
    let initial = save::save_msav_world(&build_map()).unwrap();
    let w = save::load_msav_world(&initial, "world-projection").unwrap();
    edit(
        &w,
        "setblock block @air 8 8 0 0
setblock block @conveyor 14 14 @sharded 2
setblock block @vault 18 18 2 0
setblock floor @ice 4 27 0 0
setblock ore @ore-lead 4 26 0 0
setblock block @copper-wall-large 24 10 @sharded 1
setblock block @stone-wall 9 25 0 0",
    );
    {
        let mut store = w.tiles.get_mut(&pos(25, 25)).unwrap();
        store.inventory = vec![(0, 18), (1, 25)];
        store.health = 137.;
    }
    w.tiles.get_mut(&pos(21, 7)).unwrap().message = Some("Cargo 43 Ω".into());
    let site = pos(23, 16);
    let target = id("copper-wall-large");
    let construct = construct_block_id(target);
    w.tiles.insert(
        site,
        DynamicTile {
            position: site,
            block: construct,
            team: 1,
            rotation: 3,
            occupied: block_footprint(&w, site, construct).unwrap(),
            health: block_health(construct),
            production_progress: 0.375,
            stored_item: 0,
            stored_amount: i32::from(target),
            ..Default::default()
        },
    );
    restore_pending_from_construct(&w);
    assert!(w.pending_builds.contains_key(&site));
    w.tiles.remove(&site);
    w
}

fn verify(map: &world_stream::NetworkMap) {
    let index = |x: usize, y: usize| y * 32 + x;
    assert_eq!((map.width, map.height), (32, 32));
    for y in 6..=8 {
        for x in 6..=8 {
            assert_eq!(map.blocks[index(x, y)], 0);
        }
    }
    for y in 14..=15 {
        for x in 14..=15 {
            let expected = if x == 14 && y == 14 {
                id("conveyor")
            } else {
                0
            };
            assert_eq!(map.blocks[index(x, y)], expected);
        }
    }
    for y in 17..=20 {
        for x in 17..=20 {
            let expected = if x <= 19 && y <= 19 { id("vault") } else { 0 };
            assert_eq!(map.blocks[index(x, y)], expected);
        }
    }
    assert_eq!(map.overlays[index(4, 27)], 0);
    assert_eq!(map.floors[index(4, 27)], id("ice"));
    assert_eq!(map.overlays[index(4, 26)], id("ore-lead"));
    assert_eq!(map.blocks[index(9, 25)], id("stone-wall"));
    assert_eq!(map.buildings.len(), 7);
    let at = |x, y| {
        map.buildings
            .iter()
            .find(|b| b.position == pos(x, y))
            .unwrap()
    };
    assert_eq!(at(25, 25).inventory, [(0, 18), (1, 25)]);
    assert_eq!(at(25, 25).health, 137.);
    assert_eq!(
        at(23, 16).block,
        construct_block_id(id("copper-wall-large"))
    );
    assert_eq!(map.tile_extras.len(), 4);
    for (i, x) in (3..=6).enumerate() {
        assert_eq!(map.tile_data[index(x, 2)], 0x91 + i as u8);
        assert_eq!(
            map.tile_extras[i],
            (index(x, 2), [0x81, 0x7f, 0x12, 0x34, 0x56, 0x78 + i as u8])
        );
    }
}

#[test]
fn live_maps_keep_terrain_data_building_modules_and_pending_work_without_mutation() {
    let w = current_world();
    for (x, y) in [(7, 7), (6, 6), (15, 14), (14, 15), (15, 15), (20, 20)] {
        assert_eq!(
            crate::network::buildings::construction::effective_block(&w, pos(x, y)),
            0,
            "stale base tile {x},{y}"
        );
    }
    let size = w.tiles.len();
    let projection = crate::network::buildings::construction::project_world(&w).unwrap();
    let stream = personalize(&projection.template);
    verify(&world_stream::inspect_map(&stream).unwrap());
    let bytes = save::export_msav_world(&w).unwrap();
    let fresh = save::load_msav_world(&bytes, "fresh-save").unwrap();
    verify(&world_stream::inspect_map(&fresh.network_template).unwrap());
    assert!(!w.tiles.contains_key(&pos(23, 16)));
    assert_eq!(w.tiles.len(), size);
    assert_eq!(
        fresh.tiles.get(&pos(21, 7)).unwrap().message.as_deref(),
        Some("Cargo 43 Ω")
    );
    assert!(fresh.pending_builds.contains_key(&pos(23, 16)));
    let second = save::save_msav_world(&fresh).unwrap();
    let template =
        world_stream::replace_map_from_msav(world_stream::embedded_template(), &second).unwrap();
    verify(&world_stream::inspect_map(&template).unwrap());
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        let dir = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("edited.net"), stream).unwrap();
        std::fs::write(dir.join("edited.msav"), bytes).unwrap();
        std::fs::write(dir.join("edited-reload.msav"), second).unwrap();
    }
}

#[test]
fn bundled_maps_stream_with_current_ids_and_one_body_per_center() {
    use crate::network::{
        buildings::construction::project_world, wire::bootstrap::fresh_world_from_template,
    };
    let save_dir = std::env::var_os("OXIDE_LOGIC_FIXTURES").map(std::path::PathBuf::from);
    for name in [
        "maze",
        "archipelago",
        "frontier",
        "frozenForest",
        "groundZero",
    ] {
        let original = if name == "maze" {
            world_stream::embedded_map_template().unwrap()
        } else {
            let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("third_party/mindustry-maps")
                .join(format!("{name}.msav"));
            world_stream::replace_map_from_msav(
                world_stream::embedded_template(),
                &std::fs::read(file).unwrap(),
            )
            .unwrap()
        };
        let base = world_stream::inspect_map(&original).unwrap();
        let w = fresh_world_from_template(
            &crate::state::game_state::GameState::new(),
            original,
            name.to_owned(),
            std::env::temp_dir().join(format!("map-{name}.json")),
        )
        .unwrap();
        let projection = project_world(&w).unwrap();
        let stream = personalize(&projection.template);
        let decoded = world_stream::inspect_map(&stream).unwrap();
        assert_eq!(base.floors, decoded.floors, "{name} floors");
        assert_eq!(base.overlays, decoded.overlays, "{name} overlays");
        assert_eq!(
            decoded.buildings.len(),
            base.buildings.len(),
            "{name} missing centers"
        );
        for t in &base.buildings {
            assert_eq!(
                projection.map.buildings.get(&t.position).unwrap().block,
                t.block
            );
        }
        if let Some(dir) = &save_dir {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("projection-{name}.net")), stream).unwrap();
            let mut cells = Vec::new();
            use crate::network::codec::Writes;
            cells.write_s(decoded.width as i16).unwrap();
            cells.write_s(decoded.height as i16).unwrap();
            cells.write_i(decoded.buildings.len() as i32).unwrap();
            for i in 0..decoded.blocks.len() {
                cells.write_s(decoded.floors[i]).unwrap();
                cells.write_s(decoded.overlays[i]).unwrap();
                cells.write_s(decoded.blocks[i]).unwrap();
            }
            std::fs::write(dir.join(format!("projection-{name}.bin")), cells).unwrap();
        }
    }
}

/// The compatibility gate supplies the official maps and compares both
/// projections with an independent SaveIO load in each supported JAR.
#[test]
fn every_stock_map_can_resume_save_and_send_a_client_world() {
    let Some(dir) = std::env::var_os("OXIDE_CATALOG_FIXTURES") else {
        // A full save and network projection even in a checkout without JARs.
        let raw = std::fs::read("third_party/mindustry-maps/groundZero.msav").unwrap();
        let world = save::load_msav_world(&raw, "groundZero").unwrap();
        let projection = crate::network::buildings::construction::project_world(&world).unwrap();
        let sent = world_stream::inspect_map(&personalize(&projection.template)).unwrap();
        let saved = save::save_msav_world(&world).unwrap();
        let restored = save::load_msav_world(&saved, "groundZero").unwrap();
        let reload = crate::network::buildings::construction::project_world(&restored).unwrap();
        assert_eq!(sent, world_stream::inspect_map(&reload.template).unwrap());
        return;
    };
    let root = std::path::Path::new(&dir);
    let profile = std::env::var("OXIDE_CATALOG_PROFILE").expect("select the catalog JAR profile");
    let version =
        <crate::compat_target::SimulationVersion as clap::ValueEnum>::from_str(&profile, false)
            .unwrap();
    let catalog = std::fs::read_to_string(root.join("catalog.txt")).unwrap();
    assert_eq!(catalog.lines().count(), 114);
    for (index, name) in catalog.lines().enumerate() {
        let raw = std::fs::read(root.join(format!("{index}.msav"))).unwrap();
        let world = save::load_msav_world_for(&raw, "catalog", version)
            .unwrap_or_else(|error| panic!("load {name}: {error}"));
        assert_eq!(
            world.game_state.simulation_version, version,
            "profile on {name}"
        );
        let projection = crate::network::buildings::construction::project_world(&world)
            .unwrap_or_else(|error| panic!("project {name}: {error}"));
        std::fs::write(
            root.join(format!("{index}.net")),
            personalize(&projection.template),
        )
        .unwrap();
        let saved =
            save::save_msav_world(&world).unwrap_or_else(|error| panic!("save {name}: {error}"));
        std::fs::write(root.join(format!("{index}.save")), saved).unwrap();
        if std::env::var_os("OXIDE_EXHAUSTIVE_CHECKPOINTS").is_some()
            || matches!(
                name,
                "maps/serpulo/cruxscape.msav"
                    | "maps/serpulo/hidden/92.msav"
                    | "maps/serpulo/hidden/242.msav"
                    | "maps/serpulo/hidden/263.msav"
            )
        {
            let restored =
                crate::network::wire::persistence::tile_tests::reboot(&world, name, &raw);
            std::fs::write(root.join(format!("{index}.restored")), restored).unwrap();
        }
    }
    std::fs::write(root.join("catalog.profile"), version.name()).unwrap();
}

#[test]
fn stock_map_profile_is_selected_before_load_and_preserved_by_json() {
    use crate::compat_target::SimulationVersion::{Current, Previous};
    let source = std::fs::read("third_party/mindustry-maps/groundZero.msav").unwrap();
    assert_eq!(
        save::load_msav_world(&source, "groundZero")
            .unwrap()
            .game_state
            .simulation_version,
        Current
    );
    for version in [Current, Previous] {
        let world = save::load_msav_world_for(&source, "groundZero", version).unwrap();
        assert_eq!(world.game_state.simulation_version, version);
        let restored =
            crate::network::wire::persistence::tile_tests::restarted(&world, "groundZero", &source);
        assert_eq!(restored.game_state.simulation_version, version);
    }
}

fn personalize(template: &[u8]) -> Vec<u8> {
    world_stream::personalize_current_with_state_mode(
        template,
        1_000_001,
        "Explorer",
        -1,
        (80., 80.),
        11,
        77.,
        913.,
    )
    .unwrap()
}
