//! Player construction with all core ships and possessed builders.
use super::{authority_tests::session, builder_tests::builder_world, wave_tests::place};
use crate::{
    game::unit_types::RULES_ENV_DEFAULT,
    network::{
        buildings::construction::{
            apply_build_plans, is_construct_block, simulate_breaks, simulate_constructions,
        },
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
const KINDS: [i16; 15] = [35, 36, 37, 58, 59, 60, 5, 6, 7, 8, 21, 22, 23, 24, 30];

pub(super) fn snapshot(world: &crate::network::world::DynamicWorld, data: &mut Vec<u8>) {
    let packets = crate::network::wire::encode_block_snapshots(world, &Default::default()).unwrap();
    assert_eq!(packets.len(), 1);
    let packet = crate::network::codec::read_tcp_packet(packets[0].as_slice()).unwrap();
    data.write_s((packet.len() - 1) as i16).unwrap();
    data.extend_from_slice(&packet[1..]);
}

#[test]
fn signed_avatar_ids_keep_paused_plans_and_builder_references() {
    use crate::network::protocol::{initial_unit_for_connection, player_id_for_connection};
    use crate::network::wire::encode::player_builder_plans;
    use crate::network::wire::persistence::write_builder_ref;

    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-signed-builder-{}.json", std::process::id())),
    );
    let plans = vec![BuildPlan {
        position: CELL,
        block: 216,
        config: vec![0],
        ..Default::default()
    }];
    // Include the mixed-client session that lost its queue and a positive
    // connection whose derived unit ID wraps across the signed boundary.
    for connection in [-845_973_365, i32::MAX, 7] {
        let world = Arc::new(builder_world());
        let mut builder = session(7);
        builder.id = player_id_for_connection(connection);
        let unit_id = initial_unit_for_connection(connection);
        builder.unit_id = unit_id;
        builder.building = false;
        world.player_sessions.insert(unit_id, builder.clone());
        apply_build_plans(&mut builder, &plans, &world, &NOOP, &admin, false).unwrap();
        assert_eq!(player_builder_plans(&builder, Some(&world)), plans);

        let mut bytes = Vec::new();
        write_builder_ref(&mut bytes, &builder).unwrap();
        assert_eq!(bytes[0], 2);
        assert_eq!(bytes[1..], unit_id.to_be_bytes());
    }

    let mut absent = Vec::new();
    write_builder_ref(&mut absent, -1).unwrap();
    assert_eq!(absent, [0; 5]);
}

// Changes are applied after the initial ConstructBuild, during both
// placement and demolition. Leave at least one site active at tick 360.
fn change_rules(world: &crate::network::world::DynamicWorld, mode: u8, t: i32) {
    let (field, value) = match (mode, t) {
        (13, 11) => ("buildCostMultiplier", 1.5),
        (14, 11) => ("buildCostMultiplier", 0.75),
        (14, 63) => ("buildCostMultiplier", 1.25),
        (14, 121) => ("buildSpeedMultiplier", 0.75),
        (15, 13) => ("buildCostMultiplier", 2.),
        (15, 63) => ("buildSpeedMultiplier", 0.),
        (15, 65) => ("buildCostMultiplier", 1.),
        (15, 96) => ("buildSpeedMultiplier", 1.75),
        (16, 181) => ("buildCostMultiplier", 0.5),
        (16, 367) => ("buildSpeedMultiplier", 2.),
        (17, 9) => ("buildCostMultiplier", 0.),
        (17, 13) => ("deconstructRefundMultiplier", 0.75),
        (17, 43) => ("buildCostMultiplier", 1.),
        _ => return,
    };
    world
        .wave_rules
        .write()
        .set_global_rule(field, &serde_json::json!(value))
        .unwrap();
}

#[test]
fn player_build_speeds_material_stalls_and_ranges_use_the_live_builder() {
    let mut data = Vec::new();
    let mut ticks = 0;
    let mut finished = 0;
    let mut started = 0;
    let mut snapshots = 0;
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-player-build-{}.json", std::process::id())),
    );
    for breaking in [false, true] {
        for kind in KINDS {
            for mode in 0..18 {
                if mode >= 13 && !matches!(kind, 21 | 24 | 35 | 58 | 60) {
                    continue;
                }
                let mut world = Arc::new(builder_world());
                let mut builder = session(7);
                let erekir = matches!(kind, 58..=60);
                let core = match kind {
                    35..=37 => 339 + kind - 35,
                    58..=60 => 342 + kind - 58,
                    _ => 339,
                };
                let target = match (erekir, mode) {
                    (false, 1 | 2 | 11 | 12 | 15 | 16) => 221,
                    (true, 1 | 2 | 11 | 12 | 15 | 16) => 239,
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
                    if mode == 14 || mode == 16 {
                        r.build_cost_multiplier = 1.5;
                    }
                    if mode == 16 {
                        r.build_speed_multiplier = 0.25;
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
                let body = builder
                    .controlled_unit
                    .standard_id()
                    .unwrap_or(builder.unit_id);
                if builder.controlled_unit == ControlledUnit::Core {
                    let mut profile = super::respawn::fresh_profile(
                        &world,
                        1,
                        builder.id,
                        builder.unit_id,
                        builder.uuid.clone(),
                    );
                    assert!(!profile.dead);
                    profile.core_kind = Some(kind);
                    profile.x = builder.x;
                    profile.y = builder.y;
                    world.players.insert(body, profile);
                }
                if breaking {
                    place(&world, CELL, target, 1);
                    world.tiles.get_mut(&CELL).unwrap().health *= 0.375;
                    if mode == 2 {
                        world.wave_rules.write().deconstruct_refund_multiplier = 0.75;
                    }
                    if mode == 6 {
                        *world.game_state.core_items.write() = vec![
                            crate::network::core_inventory::core_item_capacity(&world, 1)
                                - 2;
                            22
                        ];
                    }
                }
                let plan = BuildPlan {
                    position: CELL,
                    block: if breaking { -1 } else { target },
                    rotation: 0,
                    breaking,
                    config: vec![0],
                };
                data.write_s(kind).unwrap();
                data.write_b(mode | if breaking { 128 } else { 0 }).unwrap();
                crate::network::buildings::construction::index_world(
                    Arc::get_mut(&mut world).unwrap(),
                );
                for t in 1..=480 {
                    if mode >= 13 {
                        change_rules(&world, mode, t);
                    }
                    if t == 61 && mode == 8 {
                        builder.x = 480.;
                        if let Some(mut p) = world.players.get_mut(&body) {
                            p.x = builder.x;
                        }
                        if let Some(mut u) = world.enemies.get_mut(&810) {
                            u.x = 480.;
                        }
                    }
                    if !breaking && t == 11 && mode == 11 {
                        world.game_state.core_items.write()[if erekir { 17 } else { 10 }] = 0;
                    }
                    if !breaking && t == 193 && matches!(mode, 5 | 6 | 11 | 12) {
                        *world.game_state.core_items.write() = vec![500; 22];
                    }
                    if mode >= 13 {
                        change_rules(&world, mode, t);
                    }
                    if t == 61 && mode == 8 {
                        world
                            .player_sessions
                            .insert(builder.unit_id, builder.clone());
                    }
                    if t == 1 || t == 61 && mode == 9 {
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
                    simulate_breaks(&world, &NOOP, 1.);
                    use crate::logic::{LAccess, LObject, SensorValue, WorldView};
                    let view = WorldView {
                        world: &world,
                        processor_pos: 0,
                        out: &NOOP,
                    };
                    for field in [
                        LAccess::BuildX,
                        LAccess::BuildY,
                        LAccess::Building,
                        LAccess::Breaking,
                    ] {
                        let value = match view.unit_sensor(body, field) {
                            SensorValue::Num(n) => n as i32,
                            SensorValue::Obj(LObject::Building(pos)) => pos,
                            SensorValue::Obj(LObject::Null) => -1,
                            result => panic!("{field:?}: {result:?}"),
                        };
                        data.write_i(value).unwrap();
                    }
                    let tile = world.tiles.get(&CELL);
                    let block = tile.as_ref().map_or(0, |b| b.block);
                    let active = tile.as_ref().filter(|b| is_construct_block(b.block));
                    ticks += 1;
                    started += usize::from(t == 1 && block != if breaking { target } else { 0 });
                    finished += usize::from(t == 480 && block == if breaking { 0 } else { target });
                    data.write_s(block).unwrap();
                    data.write_f(active.map_or(0., |b| b.health)).unwrap();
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
                    if t == 60 || t == 360 {
                        let record_snapshot = active.is_some();
                        drop(tile);
                        if record_snapshot {
                            snapshot(&world, &mut data);
                            snapshots += 1;
                        } else {
                            data.write_s(0).unwrap();
                        }
                    }
                }
            }
        }
        if !breaking {
            assert_eq!((ticks, started, finished), (105600, 175, 205));
        }
    }
    assert_eq!(
        (ticks, started, finished, snapshots),
        (211200, 365, 413, 296)
    );
    if let Ok(dir) = std::env::var("OXIDE_PLACEMENT_FIXTURES") {
        std::fs::write(format!("{dir}/player-sites.bin"), data).unwrap();
    }
}
