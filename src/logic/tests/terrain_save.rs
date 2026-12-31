mod flights;
mod identities;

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

/// Native saves contain the heat but not the random charge of a pulse
/// projector. This optional replay gives both hosts the same initial draw
/// at each origin without changing the normal unmodified map comparison.
fn match_projector_charges(world: &DynamicWorld, seed: i64) -> Vec<u8> {
    use crate::network::{
        buildings::{data::BuildingData, projector::Projector},
        codec::Writes,
    };
    let mut charges = Vec::new();
    for mut t in world.tiles.iter_mut() {
        let Some(spec) = crate::game::building::projector(t.block) else {
            continue;
        };
        let mut pulse = Projector::of(&t);
        let mut rng =
            crate::engine::arc_rand::ArcRand::new((seed << 32) | i64::from(t.position as u32));
        let charge = rng.next_float() * spec.reload;
        pulse.charge = Some(charge);
        t.building_data = Some(Box::new(BuildingData::Projector(pulse)));
        charges.push((t.position, charge));
    }
    charges.sort_unstable_by_key(|v| v.0);
    let mut bytes = Vec::new();
    bytes
        .write_i(i32::try_from(charges.len()).unwrap())
        .unwrap();
    for (pos, charge) in charges {
        bytes.write_i(pos).unwrap();
        bytes.write_f(charge).unwrap();
    }
    bytes
}

/// Exercise the production simulation and startup path on a live map.
/// Keep both native projections for an independent SaveIO comparison.
fn save_running_map(
    world: &DynamicWorld,
    root: &std::path::Path,
    index: usize,
    name: &str,
    raw: &[u8],
) {
    use crate::network::{
        buildings::construction::project_world,
        codec::Writes,
        combat::limits,
        economy::{compute_power_efficiency, is_core_ship_type},
        outbound::capture::CapturedPackets,
        protocol::SPAWN_EFFECT_PACKET_ID,
        simulation::frame,
        wire::{encode::encode_block_snapshots, persistence::tile_tests::restarted},
    };
    let write = |suffix: &str, bytes: Vec<u8>| {
        std::fs::write(root.join(format!("{index}.{suffix}")), bytes).unwrap();
    };
    // Native maps carry no seeds for deployment spread or overlapping
    // bodies. Use independent, reproducible streams for each map and
    // collision layer in this fixture only, shared by the two profiles.
    let seed = (index as i64 + 1) * 5;
    if std::env::var("OXIDE_MATCH_PROJECTORS").as_deref() == Ok("1") {
        write("charges", match_projector_charges(world, seed));
    }
    if let Some(dir) = std::env::var_os("OXIDE_OBSERVED_IDENTITIES") {
        let data = identities::restore(world, index, name, std::path::Path::new(&dir));
        write("identities", data);
    }
    let state = &world.game_state.extras;
    state.destruction.lock().rand = crate::engine::arc_rand::ArcRand::new(seed);
    for (layer, bodies) in state.physics.lock().layers.iter_mut().enumerate() {
        bodies.rng = crate::engine::arc_rand::ArcRand::new(seed + 1 + layer as i64);
    }
    // The standalone SaveIO reader does not start hosting. Enable the
    // same gate the live unit and wave pass checks on every update.
    world
        .game_state
        .is_hosting
        .store(true, std::sync::atomic::Ordering::SeqCst);
    crate::network::combat::assert_registered(world);
    limits::native_caps(world, &NOOP);
    let avatars: Vec<_> = world
        .enemies
        .iter()
        .filter_map(|u| u.spawned_by_core.then_some(u.id))
        .collect();
    eprintln!(
        "Hosting map {index} {name} buildings={} units={} avatars={}",
        world.tiles.len(),
        world.enemies.len(),
        avatars.len()
    );
    let mut grid = identities::grid(world, name);
    let mut flights = flights::Flights::start(world, name);
    let mut power = None;
    let mut turns = Vec::new();
    let outgoing = CapturedPackets::default();
    for step in 0..420 {
        limits::drain_cap_deaths(world, &NOOP);
        assert!(
            world.game_state.is_active(),
            "inactive host on {name} step {step}"
        );
        let dt = world.game_state.simulation_time.advance(1.);
        power = frame::update(world, &outgoing, dt).power;
        if let Some(data) = &mut grid {
            identities::sample_grid(world, data);
        }
        if let Some(trace) = &mut flights {
            trace.observe(world, step + 1);
        }
        // Count actual network deployments before combat removes any
        // units. A survivor count cannot distinguish a death from a
        // missing spawn, and depends on the physics random stream.
        let state = &world.game_state;
        let order = std::sync::atomic::Ordering::Relaxed;
        turns.write_d(state.simulation_time.tick()).unwrap();
        turns.write_f(*state.simulation_time.read()).unwrap();
        turns.write_i(state.wave.load(order) as i32).unwrap();
        turns.write_f(*state.wave_time.read()).unwrap();
        turns.write_bool(state.game_over.load(order)).unwrap();
        let mut packets = outgoing.0.lock();
        packets.retain(|p| p[0] == SPAWN_EFFECT_PACKET_ID);
        turns
            .write_i(i32::try_from(packets.len()).unwrap())
            .unwrap();
        for p in packets.drain(..) {
            assert_eq!(p.len(), 15);
            turns.extend_from_slice(&p[13..]);
        }
        if step == 0 {
            for &id in &avatars {
                assert!(
                    !world.enemies.contains_key(&id),
                    "unowned core ship {id} on {name}"
                );
            }
        }
    }
    let mut ships: Vec<_> = world
        .enemies
        .iter()
        .filter(|u| is_core_ship_type(u.unit_type))
        .map(|u| (u.team, u.unit_type))
        .collect();
    ships.sort_unstable();
    turns.write_i(i32::try_from(ships.len()).unwrap()).unwrap();
    for (team, kind) in ships {
        turns.write_b(team).unwrap();
        turns.write_s(kind).unwrap();
    }
    write("turns", turns);
    if let Some(data) = grid {
        write("grid", data);
    }
    if let Some(flights) = flights {
        write("flights", flights.bytes);
    }
    crate::network::combat::assert_registered(world);
    let supply = power.unwrap_or_else(|| compute_power_efficiency(world));
    let frames =
        encode_block_snapshots(world, &supply).unwrap_or_else(|e| panic!("snapshot {name}: {e}"));
    write("blocks", frames.concat());
    write(
        "live",
        save::save_msav_world(world).unwrap_or_else(|e| panic!("live {name}: {e}")),
    );
    let loaded = restarted(world, name, raw);
    crate::network::combat::assert_registered(&loaded);
    write(
        "resume",
        save::save_msav_world(&loaded).unwrap_or_else(|e| panic!("resume {name}: {e}")),
    );
    let projection = project_world(&loaded).unwrap_or_else(|e| panic!("join {name}: {e}"));
    write("rejoin", personalize(&projection.template));
    eprintln!(
        "Running map {index} {name} ticks=420 buildings={} units={} packets={}",
        loaded.tiles.len(),
        loaded.enemies.len(),
        frames.len()
    );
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
    let active = std::env::var("OXIDE_ACTIVE_CHECKPOINTS").ok();
    if let Some(query) = active.as_deref() {
        assert!(
            query == "all" || catalog.lines().any(|name| name == query),
            "unknown map {query}"
        );
    }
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
        if active.as_deref().is_some_and(|q| q == "all" || name == q) {
            save_running_map(&world, root, index, name, &raw);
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
