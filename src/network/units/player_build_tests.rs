//! Player construction with all core ships and possessed builders.
use super::{authority_tests::session, builder_tests::builder_world, wave_tests::place};
use crate::{
    game::unit_types::RULES_ENV_DEFAULT,
    network::{
        buildings::construction::{apply_build_plans, is_construct_block, simulate_constructions},
        codec::Writes,
        decoders::BuildPlan,
        outbound::NOOP,
        world::{ControlledUnit, EnemyUnit, UnitAuthority},
    },
    state::administration::Administration,
};
use std::sync::{atomic::Ordering, Arc};

const CELL: i32 = (72 << 16) | 59;
const CORE: i32 = (20 << 16) | 20;
const KINDS: [i16; 14] = [35, 36, 37, 58, 59, 60, 5, 6, 7, 8, 21, 22, 23, 24];

#[test]
fn player_build_speeds_material_stalls_and_ranges_use_the_live_builder() {
    let mut data = Vec::new();
    let mut ticks = 0;
    let mut finished = 0;
    let mut started = 0;
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-player-build-{}.json", std::process::id())),
    );
    for kind in KINDS {
        for mode in 0..13 {
            let world = Arc::new(builder_world());
            let mut builder = session(7);
            let erekir = matches!(kind, 58..=60);
            let core = match kind {
                35..=37 => 339 + kind - 35,
                58..=60 => 342 + kind - 58,
                _ => 339,
            };
            let target = match (erekir, mode) {
                (false, 1 | 2 | 11 | 12) => 221,
                (true, 1 | 2 | 11 | 12) => 239,
                (false, _) => 217,
                (true, _) => 236,
            };
            {
                let mut r = world.wave_rules.write();
                r.waves_enabled = false;
                r.enemy_core_build_radius = 0.;
                r.planet = if erekir { "erekir" } else { "serpulo" }.to_owned();
                r.env = if erekir { 17 } else { RULES_ENV_DEFAULT };
                r.instant_build = mode == 7;
                r.infinite_resources = mode == 4;
                r.team_rules.entry(1).or_default().infinite_resources = mode == 3;
                if mode == 2 {
                    r.build_cost_multiplier = 1.25;
                    r.build_speed_multiplier = 1.25;
                    r.team_rules.entry(1).or_default().build_speed_multiplier = 0.75;
                }
                if mode == 10 {
                    r.build_speed_multiplier = 1.75;
                }
                if mode == 12 {
                    r.build_speed_multiplier = 30.;
                }
            }
            world
                .game_state
                .infinite_resources
                .store(mode == 4, Ordering::Relaxed);
            place(&world, CORE, core, 1);
            *world.game_state.core_items.write() = vec![
                match mode {
                    3..=5 => 0,
                    6 => 5,
                    12 => 2,
                    _ => 500,
                };
                22
            ];
            builder.x = if mode == 8 { 320. } else { 480. };
            builder.y = 445.;
            if core == 339 && kind != 35 {
                builder.controlled_unit = ControlledUnit::Standard(810);
                world.enemies.insert(
                    810,
                    EnemyUnit {
                        id: 810,
                        team: 1,
                        unit_type: kind,
                        authority: UnitAuthority::Player {
                            player_id: builder.id,
                        },
                        health: 100.,
                        x: builder.x,
                        y: builder.y,
                        ..Default::default()
                    },
                );
            }
            let plan = BuildPlan {
                position: CELL,
                block: target,
                rotation: 0,
                breaking: false,
                config: vec![0],
            };
            data.write_s(kind).unwrap();
            data.write_b(mode).unwrap();
            for t in 1..=480 {
                if t == 61 && mode == 8 {
                    builder.x = 480.;
                    if let Some(mut u) = world.enemies.get_mut(&810) {
                        u.x = 480.;
                    }
                }
                if t == 11 && mode == 11 {
                    world.game_state.core_items.write()[if erekir { 17 } else { 10 }] = 0;
                }
                if t == 193 && matches!(mode, 5 | 6 | 11 | 12) {
                    *world.game_state.core_items.write() = vec![500; 22];
                }
                if t == 1 || t == 61 && matches!(mode, 8 | 9) || t == 193 && mode == 5 {
                    world
                        .player_sessions
                        .insert(builder.unit_id, builder.clone());
                    apply_build_plans(
                        &mut builder,
                        std::slice::from_ref(&plan),
                        &world,
                        &NOOP,
                        &admin,
                        t != 1 || mode != 9,
                    )
                    .unwrap();
                }
                simulate_constructions(&world, &NOOP, 1.);
                let tile = world.tiles.get(&CELL);
                let block = tile.as_ref().map_or(0, |b| b.block);
                let active = tile.as_ref().filter(|b| is_construct_block(b.block));
                ticks += 1;
                started += usize::from(t == 1 && block != 0);
                finished += usize::from(t == 480 && block == target);
                data.write_s(block).unwrap();
                data.write_f(active.map_or(0., |b| b.production_progress))
                    .unwrap();
                for idx in [0, 2, 10, 16, 9, 17] {
                    data.write_i(world.game_state.core_items.read()[idx])
                        .unwrap();
                }
                for i in 0..6 {
                    data.write_f(
                        active
                            .and_then(|b| b.payload_accum.get(i))
                            .copied()
                            .unwrap_or(0.),
                    )
                    .unwrap();
                }
            }
        }
    }
    assert_eq!((ticks, started, finished), (87360, 140, 171));
    if let Ok(dir) = std::env::var("OXIDE_PLACEMENT_FIXTURES") {
        std::fs::write(format!("{dir}/player-sites.bin"), data).unwrap();
    }
}
