//! Edit through the player queue, including the single BeginPlace packet.
//! The JAR independently runs BuilderComp against the same initial map.
use super::super::{authority_tests::session, builder_tests::builder_world};
use super::*;
use crate::{
    engine::msav_roundtrip::{export_msav_world, load_msav_world},
    game::content::{block_navigation, block_placement, BLOCK_COUNT},
    network::{
        buildings::construction::{
            apply_build_plans, effective_block, simulate_constructions, work,
        },
        combat::{floor_at_tile, overlay_at_tile},
        world::{TerrainEdits, UnitBuildPlan},
    },
    state::administration::Administration,
};

fn cell(w: &DynamicWorld, pos: i32) -> Vec<u8> {
    let (x, y) = (pos >> 16, i32::from(pos as i16));
    let mut row = Vec::new();
    let mut keep = false;
    for b in [
        floor_at_tile(w, x, y),
        overlay_at_tile(w, x, y),
        effective_block(w, pos),
    ] {
        row.write_s(b).unwrap();
        keep |= block_navigation(b).save_data;
    }
    let mut data = w
        .game_state
        .extras
        .terrain_data
        .get(&pos)
        .map(|v| *v)
        .unwrap_or_else(|| TerrainEdits::base_data(w, (y * w.width + x) as usize));
    // Native files omit metadata when no layer requests it.
    if !keep {
        data = [0; 6];
    }
    row.extend(data);
    row
}

fn action(pos: i32, block: i16, rotation: u8, value: Option<i32>) -> UnitBuildPlan {
    let mut config = vec![u8::from(value.is_some())];
    if let Some(v) = value {
        config.write_i(v).unwrap();
    }
    UnitBuildPlan {
        position: pos,
        block,
        rotation,
        config,
        ..Default::default()
    }
}

fn scenarios(w: &mut DynamicWorld) -> Vec<(bool, UnitBuildPlan)> {
    let mut steps = Vec::new();
    let blocks: Vec<_> = (1..BLOCK_COUNT as i16)
        .filter(|&id| block_placement(id).instant_build)
        .collect();
    assert_eq!(blocks.len(), 138);
    for case in 0..8 {
        for (i, &block) in blocks.iter().enumerate() {
            let x = 3 + i as i32;
            let y = 10 + case * 5;
            let pos = (x << 16) | y;
            let idx = (y * w.width + x) as usize;
            match case {
                1 => w.overlays[idx] = 167,
                2 => {
                    w.overlays[idx] = 176;
                    w.base_blocks[idx] = 80;
                }
                3 => w.base_blocks[idx] = 107,
                4 => w.floors[idx] = 21,
                5 => place(w, pos, 257, 1),
                6 => {
                    let spec = block_navigation(block);
                    if spec.overlay && block != 3 {
                        w.overlays[idx] = block;
                    } else if spec.placeable_floor {
                        w.floors[idx] = block;
                    } else if !spec.floor && block != 2 {
                        w.base_blocks[idx] = block;
                    }
                }
                _ => {}
            }
            let cfg = match case {
                0 => None,
                1 => Some(0),
                _ => Some(-0x0123_4568 + i as i32),
            };
            steps.push((case != 7, action(pos, block, case as u8 % 4, cfg)));
        }
    }
    let p = (50 << 16) | 58;
    for (k, id) in [
        159, 160, 161, 163, 164, 3, 167, 33, 176, 2, 159, 160, 162, 164,
    ]
    .into_iter()
    .enumerate()
    {
        let cfg = (k % 3 != 0).then_some(0x2266_44af);
        steps.push((true, action(p, id, k as u8 % 4, cfg)));
    }
    let at = |x| (x << 16) | 66;
    for (x, b) in [(9, 1), (8, 1), (7, 1), (8, 3), (9, 167), (6, 1), (8, 1)] {
        steps.push((true, action(at(x), b, 0, None)));
    }
    steps
}

fn restart(world: &DynamicWorld, initial: &[u8], admin: &Administration) -> DynamicWorld {
    use crate::{
        engine::world_stream,
        network::wire::{
            bootstrap::checkpoint::startup,
            persistence::{checkpoint_rules_json, persist_tiles},
        },
        state::game_state::{GameMode, GameState},
    };
    let dir = std::path::PathBuf::from(format!(
        "target/terrain-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("terrain.json");
    let name = "terrain".to_owned();
    *world.game_state.map_name.write() = name.clone();
    persist_tiles(
        &save,
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        world,
        &world.logic_flags,
        &world.puddles,
        checkpoint_rules_json(world),
    )
    .unwrap();
    let state = GameState::new();
    state.start_hosting(name.clone(), GameMode::Editor);
    let template =
        world_stream::replace_map_from_msav(world_stream::embedded_template(), initial).unwrap();
    let loaded = startup(&state, template, name, &save, Some(initial), admin).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    loaded
}

#[test]
fn editor_terrain_changes_only_the_requested_layer_and_replays_native_data() {
    let mut map = builder_world();
    let steps = scenarios(&mut map);
    let initial = export_msav_world(&map).unwrap();
    let w = load_msav_world(&initial, "terrain").unwrap();
    let mut actor = session(7);
    w.player_sessions.insert(actor.unit_id, actor.clone());
    let admin = Administration::with_file(std::path::PathBuf::from(format!(
        "target/terrain-{}.json",
        std::process::id()
    )));
    let sink = Frames::default();
    let mut trace = Vec::new();
    let mut placed = 0;
    trace.write_i(steps.len() as i32).unwrap();
    for (editing, plan) in &steps {
        {
            let mut rules = w.wave_rules.write();
            rules.editor = *editing;
            rules.infinite_resources = true;
            rules.instant_build = true;
            rules.enemy_core_build_radius = 0.;
            rules.waves_enabled = false;
        }
        trace.write_b(u8::from(*editing)).unwrap();
        trace.write_i(plan.position).unwrap();
        trace.write_s(plan.block).unwrap();
        trace.write_b(plan.rotation).unwrap();
        trace.extend(&plan.config);
        let valid = work::valid(&w, 1, plan);
        trace.write_b(u8::from(valid)).unwrap();
        apply_build_plans(
            &mut actor,
            std::slice::from_ref(plan),
            &w,
            &sink,
            &admin,
            true,
        )
        .unwrap();
        simulate_constructions(&w, &sink, 1.);
        let mut sent = sink.0.take();
        assert!(sent.len() <= 1, "extra finish for {plan:?}");
        let frame = sent.pop().unwrap_or_default();
        if !frame.is_empty() {
            assert_eq!(frame[0], BEGIN_PLACE_PACKET_ID);
            assert!(valid && *editing);
            placed += 1;
        }
        assert!(w.pending_builds.is_empty());
        assert!(w
            .strategy
            .player_plans
            .get(&actor.unit_id)
            .is_none_or(|q| q.plans.is_empty()));
        trace.write_us(frame.len() as u16).unwrap();
        trace.extend(frame);
        trace.extend(cell(&w, plan.position));
    }
    assert_eq!(placed, 781);
    assert_eq!(w.game_state.game_stats.read().buildings_built, placed);
    let markers = w.enemy_spawns.read().clone();
    trace.write_i(markers.len() as i32).unwrap();
    for &(x, y) in &markers {
        trace.write_s(x).unwrap();
        trace.write_s(y).unwrap();
    }
    assert_eq!(markers.last(), Some(&(8, 66)));
    let result = export_msav_world(&w).unwrap();
    let restored = load_msav_world(&result, "edited").unwrap();
    let continued = restart(&w, &initial, &admin);
    assert_eq!(*continued.enemy_spawns.read(), markers);
    let mut native = markers;
    native.sort_unstable_by_key(|&(x, y)| (y, x));
    assert_eq!(*restored.enemy_spawns.read(), native);
    for (_, plan) in &steps {
        assert_eq!(
            cell(&w, plan.position),
            cell(&continued, plan.position),
            "checkpoint {plan:?}"
        );
        assert_eq!(
            cell(&w, plan.position),
            cell(&restored, plan.position),
            "{plan:?}"
        );
    }
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        let dir = std::path::PathBuf::from(dir);
        for (name, bytes) in [
            ("terrain-start.msav", initial),
            ("terrain-final.msav", result),
            ("terrain.bin", trace),
        ] {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
    }
}
