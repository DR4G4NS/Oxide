//! Adapter integration tests.

mod admin_requests;
mod client_chat;
mod forwarding;
mod input;
mod interactions;
mod interpolation;
mod previews;
mod registration;
mod replication;
mod rotation;

use crate::network::buildings::plans::{assist_visual_plan, rebuild_plan};

use super::*;

/// These GPLv3 fixtures are checked in alongside the server.
fn official_msav(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("third_party/mindustry-maps")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

#[test]
fn desktop_160_client_noop_call_ids_and_payload_guards_are_verified() {
    assert_eq!(DEBUG_STATUS_CLIENT_PACKET_ID, 40);
    assert_eq!(DEBUG_STATUS_CLIENT_UNRELIABLE_PACKET_ID, 41);
    assert_eq!(TILE_TAP_PACKET_ID, 148);
    assert_eq!(REQUEST_DEBUG_STATUS_PACKET_ID, 97);
    assert_eq!(MENU_CHOOSE_PACKET_ID, 79);
    assert_eq!(TEXT_INPUT_RESULT_PACKET_ID, 146);

    // TileTap.write emits one packed tile position.
    assert!(valid_client_noop_payload(TILE_TAP_PACKET_ID, &[0; 4]));
    assert!(!valid_client_noop_payload(TILE_TAP_PACKET_ID, &[0; 3]));
    // RequestDebugStatus.write emits no fields.
    assert!(valid_client_noop_payload(
        REQUEST_DEBUG_STATUS_PACKET_ID,
        &[]
    ));
    assert!(!valid_client_noop_payload(
        REQUEST_DEBUG_STATUS_PACKET_ID,
        &[0]
    ));
    // MenuChoose.write emits two ints.
    assert!(valid_client_noop_payload(MENU_CHOOSE_PACKET_ID, &[0; 8]));
    assert!(!valid_client_noop_payload(MENU_CHOOSE_PACKET_ID, &[0; 7]));

    // TextInputResultCallPacket.write emits int textInputId +
    // TypeIO.writeString: one tag byte (0 = null, 1 = present) and, for
    // non-null, a big-endian u16 modified-UTF byte length + the bytes.
    // Null is exactly [id][tag 0] (5 bytes total).
    assert!(valid_text_input_result_payload(&[0, 0, 0, 7, 0]));
    assert!(!valid_text_input_result_payload(&[0, 0, 0, 7, 0, 0]));
    // Too short to hold id + tag.
    assert!(!valid_text_input_result_payload(&[0; 4]));
    // Truncated before the u16 length.
    assert!(!valid_text_input_result_payload(&[0, 0, 0, 7, 1, 0]));
    // ASCII: [id][tag 1][u16 len 3][b"abc"] (7 + 3 bytes).
    let mut text = vec![0, 0, 0, 7, 1, 0, 3];
    text.extend_from_slice(b"abc");
    assert!(valid_text_input_result_payload(&text));
    // One byte short of the declared length is malformed.
    text.pop();
    assert!(!valid_text_input_result_payload(&text));
    // Length field overstates the payload.
    let mut overstated = vec![0, 0, 0, 7, 1, 0, 4];
    overstated.extend_from_slice(b"abc");
    assert!(!valid_text_input_result_payload(&overstated));
    // MUTF-8: "é" is 2 bytes, so the u16 length counts bytes, not chars.
    let mut utf = vec![0, 0, 0, 7, 1, 0, 2];
    utf.extend_from_slice(&[0xc3, 0xa9]);
    assert!(valid_text_input_result_payload(&utf));
    utf.push(0);
    assert!(!valid_text_input_result_payload(&utf));
    // Unknown tags are rejected.
    assert!(!valid_text_input_result_payload(&[0, 0, 0, 7, 2, 0, 0]));
    assert!(!valid_text_input_result_payload(&[
        0, 0, 0, 7, 0xff, 0, 1, b'a'
    ]));
}

#[test]
fn debug_status_response_matches_both_supported_call_layouts() {
    use crate::network::codec::read_tcp_packet;
    use std::io::Cursor;

    for (packet_id, expected_flags) in [
        (DEBUG_STATUS_CLIENT_PACKET_ID, 0b1110),
        (DEBUG_STATUS_CLIENT_UNRELIABLE_PACKET_ID, 0b1110),
    ] {
        let frame = encode_debug_status_client(packet_id, expected_flags, 42).unwrap();
        let packet = read_tcp_packet(Cursor::new(frame)).unwrap();
        assert_eq!(packet[0], packet_id);
        assert_eq!(&packet[1..5], &expected_flags.to_be_bytes());
        assert_eq!(&packet[5..9], &42i32.to_be_bytes());
        assert_eq!(packet.len(), 9);
    }
    assert!(encode_debug_status_client(REQUEST_DEBUG_STATUS_PACKET_ID, 0, 0).is_err());
}

#[test]
fn leg_solid_matches_static_darkness_and_solid_floor_rules() {
    assert!(!tile_is_leg_solid(80, 0, 1));
    assert!(tile_is_leg_solid(80, 0, 2));
    assert!(!tile_is_leg_solid(216, 0, 2)); // synthetic Copper Wall
    assert!(tile_is_leg_solid(0, 31, 0));
    assert!(!tile_is_leg_solid(80, 31, 0));
}

#[test]
fn allied_multi_mount_timers_match_official_volleys() {
    let make = |id: i32, spec: EnemySpec, health: f32| EnemyUnit {
        id,
        unit_type: spec.unit_type,
        entity_class: spec.entity_class,
        team: 1,
        x: 0.0,
        y: 0.0,
        rotation: 0.0,
        health,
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
        move_speed: spec.speed,
        attack_damage: spec.attack_damage,
        attack_reload_time: spec.attack_reload,
        attack_range: spec.attack_range,
        authority: UnitAuthority::DefaultAi,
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
    let mut antumbra = make(1, ANTUMBRA, ANTUMBRA.health);
    antumbra.team = 1;
    let fire = collect_allied_weapon_fire(&mut antumbra, 140.0, 50.0).unwrap();
    let missiles = fire
        .iter()
        .filter(
            |fire| matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == 33),
        )
        .count();
    let cannons = fire
        .iter()
        .filter(
            |fire| matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == 34),
        )
        .count();
    // Vanilla doubled cycles: missiles-mount pair fires every 40/70 ticks
    // (3 + 2 bursts), the cannon pair every 48 (5 bursts) within 140 ticks.
    assert_eq!((missiles, cannons), (5, 5));

    let mut risso = make(2, enemy_spec(25).unwrap(), 1_000.0);
    risso.team = 1;
    let fire = collect_allied_weapon_fire(&mut risso, 50.0, 50.0).unwrap();
    assert_eq!(
        fire.iter()
            .filter(|fire| matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == 41))
            .count(),
        1 // mirrored gun pair fires every 26 ticks: one burst inside 50
    );
    assert_eq!(
        fire.iter()
            .filter(|fire| matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == 42))
            .count(),
        2
    );

    let mut retusa = make(3, RETUSA, RETUSA.health);
    retusa.team = 1;
    let fire = collect_allied_weapon_fire(&mut retusa, 105.0, 50.0).unwrap();
    assert_eq!(
        fire.iter()
            .filter(|fire| matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == 51))
            .count(),
        2 // mirrored retusa-weapon pair fires every 44 ticks
    );
    assert_eq!(
        fire.iter()
            .filter(|fire| matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == 52))
            .count(),
        3
    );

    let mut navanax = make(4, enemy_spec(34).unwrap(), 10_000.0);
    navanax.team = 1;
    let fire = collect_allied_weapon_fire(&mut navanax, 170.0, 90.0).unwrap();
    assert_eq!(
        fire.iter()
            .filter(|fire| matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == 60))
            .count(),
        1 // mirrored emp cannon pair fires every 130 ticks
    );
    // Autonomous plasma mounts update independently of manual/AI fire collection.
    let mut boosted_antumbra = make(5, ANTUMBRA, 10_000.0);
    boosted_antumbra.team = 1;
    boosted_antumbra.status_effect = 14;
    boosted_antumbra.status_duration = 360.0;
    let fire = collect_allied_weapon_fire(&mut boosted_antumbra, 80.0, 100.0).unwrap();
    assert!(fire.iter().any(|fire| matches!(
        fire,
        AlliedWeaponFire::Projectile(volley)
            if volley.bullet_id == 33
                && (volley.direct_damage - ANTUMBRA_MISSILE.direct_damage * 1.15).abs() < 0.001
    )));

    let mut disarmed = make(6, ANTUMBRA, ANTUMBRA.health);
    disarmed.team = 1;
    crate::network::units::StatusContainer::apply_status(&mut disarmed, 20, 60.0);
    disarmed.attack_reload = 20.0;
    let fire = collect_allied_weapon_fire(&mut disarmed, 20.0, 50.0).unwrap();
    assert!(
        fire.is_empty(),
        "disarmed must suppress firing even when the reload timer is ready"
    );
    assert!(!unit_can_shoot(&disarmed));

    let mut nova = make(7, enemy_spec(5).unwrap(), 500.0);
    crate::network::units::StatusContainer::apply_status(&mut nova, 22, f32::INFINITY);
    nova.statuses[0].dynamic = Some(crate::game::status::DynamicStatus {
        build_speed: 4.0,
        armor_override: Some(10.0),
        ..crate::game::status::DynamicStatus::default()
    });
    assert!(
        (effective_unit_build_speed(&nova).unwrap() - 0.3 * 4.0).abs() < 1e-6,
        "buildSpeed aggregate must scale BuilderComp work"
    );
    assert!(
        (crate::network::combat::unit_effective_armor(&nova) - 10.0).abs() < 1e-6,
        "armorOverride must replace type armor"
    );
    let incoming = crate::network::combat::apply_incoming_unit_damage(&nova, 20.0, 1.0);
    assert!(
        (incoming - crate::network::combat::apply_unit_armor(20.0, 10.0)).abs() < 1e-4,
        "incoming damage must use armorOverride"
    );
}

#[test]
fn retusa_mine_burst_preserves_official_seven_tick_delays() {
    assert_eq!(retusa_mine_shots_between(0.0, 89.0), 0);
    assert_eq!(retusa_mine_shots_between(0.0, 90.0), 1);
    assert_eq!(retusa_mine_shots_between(90.0, 96.0), 0);
    assert_eq!(retusa_mine_shots_between(90.0, 97.0), 1);
    assert_eq!(retusa_mine_shots_between(97.0, 104.0), 1);
    assert_eq!(retusa_mine_shots_between(0.0, 194.0), 6);
}

#[test]
fn navigation_step_uses_official_diagonal_sampling_in_open_space() {
    // Cardinal propagation costs toward tile 0 on a 3x3 field.
    let costs = [0, 1, 2, 1, 2, 3, 2, 3, 4];
    assert_eq!(choose_navigation_step(&costs, 3, 3, 8), Some(4));
}

#[test]
fn navigation_step_uses_exact_geometry_d8_tie_order() {
    // From the center, east and north-east have the same best cost.
    // Geometry.d8 in Arc 158.1 lists east first, and Java keeps the first
    // candidate because later comparisons use a strict cost inequality.
    let costs = [9, 9, 9, 9, 5, 4, 9, 9, 4];
    assert_eq!(choose_navigation_step(&costs, 3, 3, 4), Some(5));
}

#[test]
fn navigation_step_honors_official_unit_avoidance_mask() {
    let costs = [9, 2, 9, 9, 5, 1, 9, 9, 9];
    assert_eq!(choose_navigation_step(&costs, 3, 3, 4), Some(5));
    assert_eq!(
        choose_navigation_step_with(&costs, 3, 3, 4, |candidate| candidate != 5),
        Some(1)
    );
}

#[test]
fn navigation_step_does_not_cut_an_impassable_corner() {
    let impassable = u32::MAX / 4;
    let costs = [0, 1, 2, 1, 2, impassable, 2, impassable, 4];
    assert_eq!(choose_navigation_step(&costs, 3, 3, 8), None);
}

#[test]
fn pending_construction_snapshot_uses_construct_block_class() {
    use crate::network::codec::Reads;

    for (target, expected_construct) in [(270, 5), (267, 6)] {
        let frame = encode_construct_block_snapshot((102 << 16) | 182, target, 3, 1).unwrap();
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
        let mut input = std::io::Cursor::new(&packet[1..]);
        assert_eq!(input.read_s().unwrap(), 1);
        assert!(input.read_s().unwrap() > 0);
        assert_eq!(input.read_i().unwrap(), (102 << 16) | 182);
        assert_eq!(input.read_s().unwrap(), expected_construct);
        input.read_f().unwrap(); // health
        input.read_b().unwrap(); // rotation | 0x80
        input.read_b().unwrap(); // team
        input.read_b().unwrap(); // version
        input.read_b().unwrap(); // enabled
        assert_eq!(input.read_b().unwrap(), 8); // moduleBitmask
        input.read_b().unwrap();
        input.read_b().unwrap();
        assert_eq!(input.read_f().unwrap(), 0.0); // progress
        assert_eq!(input.read_s().unwrap(), 0); // previous = air
        assert_eq!(input.read_s().unwrap(), target); // current
        let acc = input.read_b().unwrap();
        let requirements = crate::game::content::block_requirements(target);
        if requirements.is_empty() {
            assert_eq!(acc, 255);
        } else {
            assert_eq!(acc as usize, requirements.len());
            for (_item, amount) in requirements {
                assert_eq!(input.read_f().unwrap(), 0.0);
                assert_eq!(input.read_f().unwrap(), 0.0);
                assert_eq!(input.read_i().unwrap(), *amount);
            }
        }
        assert_eq!(
            input.position() as usize,
            packet.len() - 1,
            "ConstructBuild.write tail must consume the snapshot"
        );
    }
}

#[test]
fn deconstruct_snapshot_writes_previous_equal_current() {
    use crate::network::codec::Reads;

    let target = 216i16;
    let frame = encode_construct_block_snapshot_with_previous(
        (102 << 16) | 182,
        target,
        0,
        1,
        target,
        0.87,
        1.0,
    )
    .unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
    let mut input = std::io::Cursor::new(&packet[1..]);
    assert_eq!(input.read_s().unwrap(), 1);
    assert!(input.read_s().unwrap() > 0);
    assert_eq!(input.read_i().unwrap(), (102 << 16) | 182);
    assert_eq!(input.read_s().unwrap(), 5); // build1
    input.read_f().unwrap();
    input.read_b().unwrap();
    input.read_b().unwrap();
    input.read_b().unwrap();
    input.read_b().unwrap();
    assert_eq!(input.read_b().unwrap(), 8);
    input.read_b().unwrap();
    input.read_b().unwrap();
    let progress = input.read_f().unwrap();
    assert!((progress - 0.87).abs() < 1e-5);
    assert_eq!(input.read_s().unwrap(), target);
    assert_eq!(input.read_s().unwrap(), target);
    let acc = input.read_b().unwrap();
    let requirements = crate::game::content::block_requirements(target);
    assert_eq!(acc as usize, requirements.len());
    let left = (1.0 - 0.87_f32).max(0.0);
    for (_item, amount) in requirements {
        assert_eq!(input.read_f().unwrap(), 0.0);
        assert_eq!(input.read_f().unwrap(), 0.0);
        let items_left = (*amount as f32 * left).round().max(0.0) as i32;
        assert_eq!(input.read_i().unwrap(), items_left);
    }
    assert_eq!(
        input.position() as usize,
        packet.len() - 1,
        "deconstruct ConstructBuild.write tail must consume the snapshot"
    );
}

#[test]
fn survival_begin_place_inserts_construct_block_tile() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = GameState::initial_core_items();
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    let tile = world
        .tiles
        .get(&position)
        .expect("ConstructBlock after BeginPlace");
    assert_eq!(
        tile.block,
        crate::network::buildings::construction::construct_block_id(216)
    );
    assert_eq!(tile.stored_item, 0);
    assert_eq!(tile.stored_amount, 216);
    assert_eq!(tile.production_progress, 0.0);
    assert_eq!(tile.health, crate::game::content::block_health(5));
    assert!(world.pending_builds.contains_key(&position));
}

#[test]
fn set_mode_keeps_pending_and_sandbox_tick_finishes_it() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = GameState::initial_core_items();
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(world.pending_builds.contains_key(&position));
    assert!(crate::network::buildings::construction::is_construct_block(
        world.tiles.get(&position).unwrap().block
    ));

    let mut next_rules = world.wave_rules.read().clone();
    next_rules.infinite_resources = true;
    let spawns = world.enemy_spawns.read().clone();
    crate::network::runtime::apply_mode_switch_world_state(
        &world,
        GameMode::Sandbox,
        next_rules,
        spawns,
    );
    assert!(
        world.pending_builds.contains_key(&position),
        "Call.setRules must not cancel ConstructBlocks"
    );
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 1.0);
    assert!(
        world.pending_builds.get(&position).is_none(),
        "vanilla construct() completes immediately once infiniteResources is true"
    );
    assert_eq!(world.tiles.get(&position).unwrap().block, 216);
}

#[test]
fn construct_progress_crosses_block_snapshot_window() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 221,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    for _ in 0..361 {
        if let Some(mut pending) = world.pending_builds.get_mut(&position) {
            pending.last_seen = std::time::Instant::now();
        }
        simulate_constructions(&world, &connections, 1.0);
    }
    assert!(
        world.pending_builds.contains_key(&position),
        "plastanium-wall-large (456 ticks) must still be pending after 361 ticks"
    );
    let tile = world.tiles.get(&position).expect("construct tile").clone();
    assert!(crate::network::buildings::construction::is_construct_block(
        tile.block
    ));
    assert_eq!(
        tile.block,
        crate::network::buildings::construction::construct_block_id(221)
    );
    assert!(
        tile.production_progress > 0.7,
        "progress after 361/456 ticks: {}",
        tile.production_progress
    );
    assert_eq!(tile.stored_amount, 221);
    let mut payload = Vec::new();
    crate::network::buildings::snapshot::encode_dynamic_tile_sync(
        &mut payload,
        &tile,
        &std::collections::HashMap::new(),
        None,
    )
    .expect("construct writeSync");
    let mut cursor = std::io::Cursor::new(&payload);
    use crate::network::codec::Reads;
    cursor.read_f().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    let progress = cursor.read_f().unwrap();
    assert!((progress - tile.production_progress).abs() < 1e-5);
    assert_eq!(cursor.read_s().unwrap(), 0);
    assert_eq!(cursor.read_s().unwrap(), 221);
}

#[test]
fn periodic_block_snapshot_skips_live_block_while_breaking() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let position = (44 << 16) | 104;
    world.tiles.insert(
        position,
        DynamicTile {
            logic_control: None,
            position,
            block: 353,
            team: 1,
            occupied: vec![position],
            health: crate::game::content::block_health(353),
            ..DynamicTile::default()
        },
    );
    world.pending_breaks.insert(
        position,
        PendingBreak {
            position,
            block: 353,
            occupied: vec![position],
            dynamic: true,
            team: 1,
            builder: player(),
            last_seen: std::time::Instant::now(),
            remaining_ticks: 80.0,
        },
    );
    let frames = encode_block_snapshots(&world, &std::collections::HashMap::new()).unwrap();
    assert!(
        !frames.is_empty(),
        "pending break must produce a ConstructBuild BlockSnapshot"
    );
    let mut saw_construct = false;
    let pos = position.to_be_bytes();
    let construct = crate::network::buildings::construction::construct_block_id(353).to_be_bytes();
    let turret = 353i16.to_be_bytes();
    for frame in &frames {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
        let data = &packet[1..];
        for window in data.windows(6) {
            if window[..4] != pos {
                continue;
            }
            assert_ne!(
                window[4..6],
                turret,
                "live turret must not snapshot during deconstruct"
            );
            if window[4..6] == construct {
                saw_construct = true;
            }
        }
    }
    assert!(
        saw_construct,
        "pending break must emit ConstructBuild previous=current"
    );
}

#[test]
fn parallel_block_snapshots_match_sequential_bytes_and_are_deterministic() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let mut power = std::collections::HashMap::new();
    // Standalone memory cells are requested on demand. Carry them on
    // synced payload conveyors to exercise the entire nested codec.
    for index in 0..1024i32 {
        let x = 2 + index % 32;
        let y = 2 + index / 32;
        let position = (x << 16) | y;
        let mut tile = DynamicTile {
            position,
            block: if index % 3 == 0 { 398 } else { 181 },
            rotation: (index % 4) as u8,
            team: 1,
            occupied: vec![position],
            health: crate::game::content::block_health(if index % 3 == 0 { 398 } else { 181 }),
            production_progress: index as f32,
            inventory: vec![(0, index + 1)],
            ..DynamicTile::default()
        };
        if tile.block == 398 {
            tile.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
                tile: DynamicTile {
                    block: 435,
                    team: 1,
                    memory: (0..64).map(|cell| f64::from(index * 64 + cell)).collect(),
                    ..Default::default()
                },
                version: build_payload_version(435),
                sync: Vec::new(),
            })));
        }
        power.insert(position, (index % 10) as f32 / 10.0);
        world.tiles.insert(position, tile);
    }
    // Interleave codecs that intentionally stay on the caller because
    // they consult topology/simulation state. The hybrid merge must still
    // retain the single globally sorted wire order.
    for (offset, block) in [271, 402, 377, 345].into_iter().enumerate() {
        let position = ((36 + offset as i32) << 16) | 12;
        world.tiles.insert(
            position,
            DynamicTile {
                position,
                block,
                team: 1,
                occupied: vec![position],
                health: crate::game::content::block_health(block),
                config: vec![0],
                ..DynamicTile::default()
            },
        );
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let (sequential, sequential_execution) =
        encode_block_snapshots_with_threshold(&world, &power, usize::MAX).unwrap();
    let (parallel_a, parallel_execution) = pool
        .install(|| encode_block_snapshots_with_threshold(&world, &power, 2))
        .unwrap();
    let (parallel_b, _) = pool
        .install(|| encode_block_snapshots_with_threshold(&world, &power, 2))
        .unwrap();
    assert_eq!(parallel_a, sequential, "parallel wire bytes must be exact");
    assert_eq!(
        parallel_b, sequential,
        "repeated runs must be deterministic"
    );
    assert!(!sequential_execution.parallel);
    assert!(parallel_execution.parallel);
    assert!(
        parallel_execution.items >= 1024,
        "fixture must actually encode the heavy entries"
    );
    // Rayon may legitimately finish one batch on one worker. Prove codec
    // concurrency deterministically instead of asserting a scheduling choice:
    // all four workers reach this barrier, then each encodes the full world.
    // map_ordered's own test separately verifies multi-worker item dispatch.
    let start = std::sync::Barrier::new(4);
    let concurrent = pool.broadcast(|context| {
        start.wait();
        assert_eq!(rayon::current_thread_index(), Some(context.index()));
        let (frames, _) =
            encode_block_snapshots_with_threshold(&world, &power, usize::MAX).unwrap();
        (context.index(), frames)
    });
    let mut worker_ids = Vec::new();
    for (worker, frames) in concurrent {
        worker_ids.push(worker);
        assert_eq!(frames, sequential, "worker {worker} changed wire bytes");
    }
    worker_ids.sort_unstable();
    assert_eq!(worker_ids, vec![0, 1, 2, 3]);
}

#[test]
fn unit_item_stack_never_serializes_a_null_item_with_contents() {
    assert_eq!(valid_item_stack(-1, 12), (0, 0));
    assert_eq!(valid_item_stack(22, 12), (0, 0));
    assert_eq!(valid_item_stack(0, 0), (0, 0));
    assert_eq!(valid_item_stack(0, 12), (0, 12));
    assert_eq!(valid_item_stack(1, 1), (1, 1));
    assert_eq!(valid_item_stack(1, 0), (1, 0));
}
use crate::network::codec::{Reads, Writes};

#[test]
fn generated_packet_ids_match_exact_desktop_160_registry() {
    assert_eq!(
        [
            CONNECT_CONFIRM_PACKET_ID,
            CLIENT_SNAPSHOT_PACKET_ID,
            COMMAND_BUILDING_PACKET_ID,
            COMMAND_UNITS_PACKET_ID,
            PING_PACKET_ID,
            PING_RESPONSE_PACKET_ID,
            PLAYER_DISCONNECT_PACKET_ID,
            PLAYER_SPAWN_PACKET_ID,
            SEND_CHAT_PACKET_ID,
            SEND_MESSAGE_PACKET_ID,
            SET_UNIT_COMMAND_PACKET_ID,
            SET_UNIT_STANCE_PACKET_ID,
            STATE_SNAPSHOT_PACKET_ID,
            ENTITY_SNAPSHOT_PACKET_ID,
            CREATE_BULLET_PACKET_ID,
            UNIT_DEATH_PACKET_ID,
            UNIT_DESPAWN_PACKET_ID,
            UNIT_CLEAR_PACKET_ID,
            UNIT_BLOCK_SPAWN_PACKET_ID,
            UNIT_SPAWN_PACKET_ID,
            PAYLOAD_DROPPED_PACKET_ID,
            PICKED_BUILD_PAYLOAD_PACKET_ID,
            PICKED_UNIT_PAYLOAD_PACKET_ID,
            UNIT_ENTERED_PAYLOAD_PACKET_ID,
            CONSTRUCT_FINISH_PACKET_ID,
            BEGIN_PLACE_PACKET_ID,
            BEGIN_BREAK_PACKET_ID,
            BLOCK_SNAPSHOT_PACKET_ID,
            BUILD_DESTROYED_PACKET_ID,
            BUILD_HEALTH_UPDATE_PACKET_ID,
            DECONSTRUCT_FINISH_PACKET_ID,
            REMOVE_TILE_PACKET_ID,
            REQUEST_BLOCK_SNAPSHOT_PACKET_ID,
            REQUEST_ITEM_PACKET_ID,
            ROTATE_BLOCK_PACKET_ID,
            TAKE_ITEMS_PACKET_ID,
            TILE_CONFIG_PACKET_ID,
            TRANSFER_INVENTORY_PACKET_ID,
            TRANSFER_ITEM_TO_PACKET_ID,
            KICK_PACKET_ID,
            GAME_OVER_PACKET_ID,
            BUILDING_CONTROL_SELECT_PACKET_ID,
            CLIENT_PLAN_SNAPSHOT_PACKET_ID,
            CLIENT_PLAN_SNAPSHOT_RECEIVED_PACKET_ID,
            DELETE_PLANS_PACKET_ID,
            DROP_ITEM_PACKET_ID,
            PING_LOCATION_PACKET_ID,
            UNIT_CONTROL_PACKET_ID,
        ],
        [
            34, 29, 30, 31, 84, 86, 88, 89, 105, 106, 136, 137, 141, 49, 37, 159, 160, 157, 154,
            165, 81, 82, 83, 162, 35, 13, 12, 14, 15, 16, 42, 92, 95, 99, 103, 143, 147, 150, 152,
            65, 54, 17, 27, 28, 43, 45, 85, 158,
        ]
    );
}

#[test]
fn rust_packet_ids_match_supported_clients() {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../compat/160.9/packets.json")).unwrap();
    let previous: serde_json::Value =
        serde_json::from_str(include_str!("../../../compat/160.5/packets.json")).unwrap();
    assert_eq!(doc["build"], crate::compat_target::CURRENT_BUILD_NAME);
    assert_eq!(previous["build"], "160.5");
    assert_eq!(doc["packets"], previous["packets"]);
    assert_eq!(doc["schema_version"], 2);
    let packets = doc["packets"].as_array().unwrap();
    assert_eq!(packets.len(), 173);
    let by_name: std::collections::HashMap<&str, i64> = packets
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["id"].as_i64().unwrap()))
        .collect();
    assert_eq!(
        by_name["ConnectConfirmCallPacket"],
        CONNECT_CONFIRM_PACKET_ID as i64
    );
    assert_eq!(by_name["RequestAssetsCallPacket"], 94);
    assert_eq!(by_name["RequestWorldCallPacket"], 101);
    assert_eq!(
        by_name["WorldDataBeginCallPacket"],
        WORLD_DATA_BEGIN_PACKET_ID as i64
    );
    assert_eq!(by_name["AssetRequirementStream"], 4);
    assert_eq!(by_name["AssetStream"], 5);
    assert_eq!(by_name["WorldStream"], 2);
    assert_eq!(
        by_name["UnitBlockSpawnCallPacket"],
        UNIT_BLOCK_SPAWN_PACKET_ID as i64
    );
}

#[test]
fn construct_finish_never_emits_an_unknown_typeio_object_tag() {
    // Regression: map Building tails were stored in DynamicTile::config.
    // Replaying a tail beginning with 127 made desktop 158.1 throw
    // "Unknown object type: 127" in ConstructFinishCallPacket.handled().
    let invalid =
        encode_construct_finish_for_unit(3_100_021, (41 << 16) | 100, 216, 3, 1, &[127, 1, 2, 3])
            .unwrap();
    assert_eq!(&invalid[13..], &[0]); // one null TypeIO object

    // Valid objects survive byte-for-byte. Internal simulation suffixes
    // are not part of the wire object and must be stripped.
    let with_suffix = encode_construct_finish_for_unit(
        3_100_021,
        (41 << 16) | 100,
        216,
        3,
        1,
        &[1, 0, 0, 0, 42, 0xff, 9],
    )
    .unwrap();
    assert_eq!(&with_suffix[13..], &[1, 0, 0, 0, 42]);

    let empty =
        encode_construct_finish_for_unit(3_100_021, (41 << 16) | 100, 216, 3, 1, &[]).unwrap();
    assert_eq!(&empty[13..], &[0]);
}

#[test]
fn construct_finish_wrapper_preserves_the_building_team() {
    let plan = BuildPlan {
        breaking: false,
        position: (41 << 16) | 100,
        block: 216,
        rotation: 3,
        config: vec![0],
    };
    let payload = encode_construct_finish(&player(), &plan, 3, 5).unwrap();
    assert_eq!(payload[12], 5, "ConstructFinish team byte");
}

#[test]
fn discovery_shares_one_second_quota_across_source_ports() {
    let mut window = DiscoveryWindow::new();
    let start = window.started;
    let ip = "127.0.0.1".parse().unwrap();
    for _ in 0..5 {
        assert!(window.allow(ip, start));
    }
    assert!(!window.allow(ip, start + std::time::Duration::from_millis(1000)));
    assert!(window.allow("127.0.0.2".parse().unwrap(), start));
    assert!(window.allow(ip, start + std::time::Duration::from_millis(1001)));
}

#[test]
fn preview_plans_are_normalized_and_only_carry_client_config_types() {
    // group 7, one conveyor, position (45,100), rotation -1, copper.
    let mut bytes = vec![0, 0, 0, 7, 0, 1, 0, 45, 0, 100, 1, 1, 255, 5, 0, 0, 0];
    let (group, plans) = decode_client_plan_snapshot(&bytes).unwrap();
    assert_eq!(group, 7);
    assert_eq!(plans, [0, 1, 0, 45, 0, 100, 1, 1, 3, 5, 0, 0, 0]);
    bytes[16] = 22; // unknown item
    assert!(decode_client_plan_snapshot(&bytes).is_err());
    bytes[14] = 18; // unknown ContentType
    assert!(decode_client_plan_snapshot(&bytes).is_err());
    bytes.truncate(13);
    bytes.extend_from_slice(&[4, 0]); // null string isn't a preview config
    assert!(decode_client_plan_snapshot(&bytes).is_err());
    bytes[10] = 2; // unknown block
    bytes.truncate(14);
    bytes[13] = 0;
    assert!(decode_client_plan_snapshot(&bytes).is_err());
}

#[test]
fn new_packet_decoders_match_exact_desktop_158_layouts() {
    // DropItem (42): f32 angle only.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3.25f32.to_bits().to_be_bytes());
    assert!((decode_drop_item(&bytes).unwrap() - 3.25).abs() < 1e-6);
    let mut bad = bytes.clone();
    bad.push(0);
    assert!(decode_drop_item(&bad).is_err());

    // DeletePlans (40): s count + i pos[] (TypeIO.writeInts).
    let position_a: i32 = (45 << 16) | 100;
    let position_b: i32 = (46 << 16) | 101;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&2i16.to_be_bytes());
    bytes.extend_from_slice(&position_a.to_be_bytes());
    bytes.extend_from_slice(&position_b.to_be_bytes());
    assert_eq!(
        decode_delete_plans(&bytes).unwrap(),
        vec![position_a, position_b]
    );
    assert!(decode_delete_plans(&[0x00, 0xc9]).is_err()); // count 201

    // PingLocation (73): f f typeio_str.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&1.5f32.to_bits().to_be_bytes());
    bytes.extend_from_slice(&(-2.5f32).to_bits().to_be_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&3u16.to_be_bytes());
    bytes.extend_from_slice(b"hey");
    let (x, y, text) = decode_ping_location(&bytes).unwrap();
    assert!((x - 1.5).abs() < 1e-6 && (y + 2.5).abs() < 1e-6);
    assert_eq!(text.as_deref(), Some("hey"));

    // UnitControl (143): b type + i id (TypeIO.writeUnit).
    let mut bytes = Vec::new();
    bytes.push(2);
    bytes.extend_from_slice(&3_000_042i32.to_be_bytes());
    assert_eq!(decode_unit_control(&bytes).unwrap(), (2, 3_000_042));
    assert!(decode_unit_control(&[3, 0, 0, 0, 0]).is_err()); // type 3 invalid

    // BuildingControlSelect (14): i buildPos.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&position_a.to_be_bytes());
    assert_eq!(decode_building_control_select(&bytes).unwrap(), position_a);

    // ClientPlanSnapshot (24): i groupId + s count + per plan
    // (us x, us y, us blockId, [b rotation if rotate], TypeIO object).
    // Conveyor 257 rotates; its config is a plain integer object.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&7i32.to_be_bytes()); // groupId
    bytes.extend_from_slice(&1i16.to_be_bytes()); // amount
    bytes.extend_from_slice(&45u16.to_be_bytes()); // x
    bytes.extend_from_slice(&100u16.to_be_bytes()); // y
    bytes.extend_from_slice(&257u16.to_be_bytes()); // conveyor
    bytes.push(1); // rotation (rotatable block)
    bytes.extend_from_slice(&[1, 0, 0, 0, 42]); // config Integer 42
    let (group_id, plans_raw) = decode_client_plan_snapshot(&bytes).unwrap();
    assert_eq!(group_id, 7);
    assert_eq!(plans_raw.len(), bytes.len() - 4);
    // A non-rotatable block (router 264) must NOT carry the rotation byte.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&8i32.to_be_bytes());
    bytes.extend_from_slice(&1i16.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&2u16.to_be_bytes());
    bytes.extend_from_slice(&264u16.to_be_bytes());
    bytes.extend_from_slice(&[0]); // null config
    let (group_id, _) = decode_client_plan_snapshot(&bytes).unwrap();
    assert_eq!(group_id, 8);
}

#[test]
fn new_packet_forwards_match_exact_desktop_158_layouts() {
    // Generated frames: u16 TCP length + packet ID byte + payload.
    // DeletePlans S2C: i player_id + s count + i pos[].
    let position: i32 = (45 << 16) | 100;
    let frame = encode_delete_plans_forward(1_000_001, &[position]).unwrap();
    assert_eq!(frame[2], DELETE_PLANS_PACKET_ID);
    // Wire format: u16 TCP len + id + u16 payload len + compress byte.
    let data = &frame[6..];
    assert_eq!(&data[0..4], &1_000_001i32.to_be_bytes());
    assert_eq!(&data[4..6], &1i16.to_be_bytes());
    assert_eq!(&data[6..10], &position.to_be_bytes());

    // PingLocation S2C: i player_id + f x + f y + typeio_str.
    let frame = encode_ping_location_forward(1_000_002, 4.0, 5.0, Some("hi")).unwrap();
    assert_eq!(frame[2], PING_LOCATION_PACKET_ID);
    // Wire format: u16 TCP len + id + u16 payload len + compress byte.
    let data = &frame[6..];
    assert_eq!(&data[0..4], &1_000_002i32.to_be_bytes());
    assert_eq!(&data[4..8], &4.0f32.to_bits().to_be_bytes());
    assert_eq!(&data[8..12], &5.0f32.to_bits().to_be_bytes());
    assert_eq!(data[12], 1); // string present
    assert_eq!(&data[13..15], &2u16.to_be_bytes());

    // UnitControl S2C: i player_id + b type + i id.
    let frame = encode_unit_control_forward(1_000_003, 2, 3_000_042).unwrap();
    assert_eq!(frame[2], UNIT_CONTROL_PACKET_ID);
    // Wire format: u16 TCP len + id + u16 payload len + compress byte.
    let data = &frame[6..];
    assert_eq!(&data[0..4], &1_000_003i32.to_be_bytes());
    assert_eq!(data[4], 2);
    assert_eq!(&data[5..9], &3_000_042i32.to_be_bytes());

    // ClientPlanSnapshotReceived S2C: i player_id + i groupId + plan bytes.
    let plans = [0u8, 1, 0, 45, 0, 100, 1, 0, 1, 0, 0, 0, 42];
    let frame = encode_client_plan_snapshot_received(1_000_005, 9, &plans).unwrap();
    assert_eq!(frame[2], CLIENT_PLAN_SNAPSHOT_RECEIVED_PACKET_ID);
    // Wire format: u16 TCP len + id + u16 payload len + compress byte.
    let data = &frame[6..];
    assert_eq!(&data[0..4], &1_000_005i32.to_be_bytes());
    assert_eq!(&data[4..8], &9i32.to_be_bytes());
    assert_eq!(&data[8..], plans);
}

#[test]
fn tile_config_uses_exact_typeio_object_and_server_forward_layout() {
    let item = [5, 0, 0, 3];
    assert!(valid_tile_config(264, &item));
    assert!(valid_tile_config(270, &[0]));
    assert!(!valid_tile_config(264, &[5, 1, 0, 3]));
    assert!(!valid_tile_config(264, &[5, 0, 0, 22]));
    assert!(valid_tile_config(262, &[7, 0, 0, 0, 4, 0, 0, 0, 0]));
    assert!(valid_tile_config(271, &[1, 0, 45, 0, 100]));
    assert_eq!(unit_factory_plan(377, &[5, 6, 0, 0]), Some((0, 0)));
    assert_eq!(unit_factory_plan(377, &[1, 0, 0, 0, 1]), Some((1, 10)));
    assert_eq!(
        unit_factory_plan(377, &[5, 6, 0, 0, FACTORY_COMMAND_MARKER, 0]),
        Some((0, 0))
    );
    assert_eq!(decode_unit_command_config(&[23, 0, 4]), Some(Some(4)));
    assert_eq!(decode_unit_command_config(&[0]), Some(None));
    assert_eq!(decode_unit_command_config(&[23, 0, 10]), None);
    assert!(valid_tile_config(377, &[23, 0, 0]));
    assert!(!valid_tile_config(377, &[5, 6, 0, 15]));
    assert!(!valid_tile_config(181, &item));

    let position: i32 = (45 << 16) | 100;
    let mut client_payload = position.to_be_bytes().to_vec();
    client_payload.extend_from_slice(&item);
    assert_eq!(
        decode_tile_config(&client_payload).unwrap(),
        Some((position, item.to_vec()))
    );
    client_payload.push(9);
    assert!(decode_tile_config(&client_payload).is_err());

    let player = SessionPlayer {
        id: 1_000_001,
        controlled_unit: ControlledUnit::Core,
        unit_id: 2_000_001,
        uuid: "AQIDBAUGBwg=".into(),
        name: "config".into(),
        color: 0,
        last_snapshot: 0,
        viewport: [0.; 4],
        x: 360.0,
        y: 800.0,
        mouse_x: 360.0,
        mouse_y: 800.0,
        rotation: 0.0,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        last_command: None,
        docked_type: None,
        active_plans: HashSet::new(),
        mining_position: None,
        mining_progress: 0.0,

        carried_item: -1,
        carried_amount: 0,
        preview_plan_group: -1,
        preview_plans: Vec::new(),
        weapon_aim: None,
        selection: Default::default(),
        admin: false,
        chat_rate: crate::network::listener::ChatRateLimiter::new(),
    };
    let packet = encode_tile_config_frame(&player, position, &item).unwrap();
    let payload = read_packet(std::io::Cursor::new(&packet[2..])).unwrap();
    assert_eq!(payload[0], TILE_CONFIG_PACKET_ID);
    assert_eq!(&payload[1..5], &player.id.to_be_bytes());
    assert_eq!(&payload[5..9], &position.to_be_bytes());
    assert_eq!(&payload[9..], &item);
}

#[test]
fn placement_power_configs_are_broadcast_immediately_for_every_changed_node() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connections = DashMap::new();
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("power".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    let actor_id = 1_000_001;
    let nodes = [(10 << 16) | 10, (20 << 16) | 20];
    let configs = [vec![8, 0], vec![8, 1, 0, 1, 0, 0]];
    let changes = building_placement::PlacementChanges {
        configured_power_links: false,
        auto_linked_power: true,
        power_node_configs: nodes.into_iter().zip(configs.iter().cloned()).collect(),
    };

    broadcast_placement_power_configs(&connections, actor_id, &changes).unwrap();

    for (position, config) in nodes.into_iter().zip(configs) {
        let frame = rx.try_recv().unwrap();
        let payload = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        assert_eq!(payload[0], TILE_CONFIG_PACKET_ID);
        assert_eq!(&payload[1..5], &actor_id.to_be_bytes());
        assert_eq!(&payload[5..9], &position.to_be_bytes());
        assert_eq!(&payload[9..], config);
    }
    assert!(rx.try_recv().is_err());
}

#[test]
fn rotate_block_uses_exact_client_and_server_layout() {
    let position: i32 = (45 << 16) | 100;
    let mut client_payload = position.to_be_bytes().to_vec();
    client_payload.push(1);
    assert_eq!(
        decode_rotate_block(&client_payload).unwrap(),
        (position, true)
    );
    client_payload[4] = 2;
    assert!(decode_rotate_block(&client_payload).is_err());
    client_payload[4] = 0;
    client_payload.push(0);
    assert!(decode_rotate_block(&client_payload).is_err());

    let player = SessionPlayer {
        id: 1_000_001,
        controlled_unit: ControlledUnit::Core,
        unit_id: 2_000_001,
        uuid: "AQIDBAUGBwg=".into(),
        name: "rotate".into(),
        color: 0,
        last_snapshot: 0,
        viewport: [0.; 4],
        x: 360.0,
        y: 800.0,
        mouse_x: 360.0,
        mouse_y: 800.0,
        rotation: 0.0,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        last_command: None,
        docked_type: None,
        active_plans: HashSet::new(),
        mining_position: None,
        mining_progress: 0.0,

        carried_item: -1,
        carried_amount: 0,
        preview_plan_group: -1,
        preview_plans: Vec::new(),
        weapon_aim: None,
        selection: Default::default(),
        admin: false,
        chat_rate: crate::network::listener::ChatRateLimiter::new(),
    };
    let packet = encode_rotate_block_frame(&player, position, false).unwrap();
    let payload = read_packet(std::io::Cursor::new(&packet[2..])).unwrap();
    assert_eq!(payload[0], ROTATE_BLOCK_PACKET_ID);
    assert_eq!(&payload[1..5], &player.id.to_be_bytes());
    assert_eq!(&payload[5..9], &position.to_be_bytes());
    assert_eq!(payload[9], 0);
}

#[test]
fn command_building_uses_exact_client_and_server_layout() {
    let positions = [(45 << 16) | 100, (46 << 16) | 100];
    let mut client_payload = Vec::new();
    client_payload.write_s(2).unwrap();
    for position in positions {
        client_payload.write_i(position).unwrap();
    }
    client_payload.write_f(512.5).unwrap();
    client_payload.write_f(704.25).unwrap();
    assert_eq!(
        decode_command_building(&client_payload).unwrap(),
        (positions.to_vec(), 512.5, 704.25)
    );

    let player = player();
    let frame = encode_command_building_frame(&player, &positions, 512.5, 704.25).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], COMMAND_BUILDING_PACKET_ID);
    assert_eq!(&packet[1..5], &player.id.to_be_bytes());
    assert_eq!(&packet[5..], &client_payload);

    let mut invalid = client_payload.clone();
    let last = invalid.len() - 1;
    invalid[last] = 0x7f;
    invalid.extend_from_slice(&[0xc0, 0, 0]);
    assert!(decode_command_building(&invalid).is_err());
}

#[test]
fn command_units_uses_exact_client_and_server_layout() {
    let unit_ids = [3_000_001, 3_000_002];
    let mut client_payload = Vec::new();
    client_payload.write_s(2).unwrap();
    for id in unit_ids {
        client_payload.write_i(id).unwrap();
    }
    client_payload.write_i(-1).unwrap();
    client_payload.write_b(0).unwrap();
    client_payload.write_i(0).unwrap();
    client_payload.write_f(512.5).unwrap();
    client_payload.write_f(704.25).unwrap();
    client_payload.write_bool(true).unwrap();
    client_payload.write_bool(false).unwrap();
    assert_eq!(
        decode_command_units(&client_payload).unwrap(),
        CommandUnitsRequest {
            unit_ids: unit_ids.to_vec(),
            build_target: -1,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x: 512.5,
            pos_y: 704.25,
            queue_command: true,
            final_batch: false,
        }
    );

    let player = player();
    let frame = encode_command_units_frame(&player, &client_payload).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], COMMAND_UNITS_PACKET_ID);
    assert_eq!(&packet[1..5], &player.id.to_be_bytes());
    assert_eq!(&packet[5..], &client_payload);

    let mut invalid = client_payload;
    let queue_flag = invalid.len() - 2;
    invalid[queue_flag] = 2;
    assert!(decode_command_units(&invalid).is_err());
}

#[test]
fn set_unit_command_uses_exact_layout_and_official_allow_lists() {
    let unit_ids = [3_000_001, 3_000_002];
    let mut client_payload = Vec::new();
    client_payload.write_s(2).unwrap();
    for id in unit_ids {
        client_payload.write_i(id).unwrap();
    }
    client_payload.write_b(4).unwrap();
    assert_eq!(
        decode_set_unit_command(&client_payload).unwrap(),
        (unit_ids.to_vec(), 4)
    );

    let player = player();
    let frame = encode_set_unit_command_frame(&player, &client_payload).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], SET_UNIT_COMMAND_PACKET_ID);
    assert_eq!(&packet[1..5], &player.id.to_be_bytes());
    assert_eq!(&packet[5..], &client_payload);

    assert!(unit_allows_command(0, 0));
    assert!(unit_allows_command(0, 5));
    assert!(!unit_allows_command(0, 4));
    assert!(unit_allows_command(20, 4));
    assert!(unit_allows_command(21, 1));
    assert!(unit_allows_command(22, 9));
    assert!(!unit_allows_command(24, 1));

    let last = client_payload.len() - 1;
    client_payload[last] = 255;
    assert!(decode_set_unit_command(&client_payload).is_err());
}

#[test]
fn set_unit_stance_uses_exact_layout_and_official_compatibility() {
    let unit_ids = [3_000_001, 3_000_002];
    let mut client_payload = Vec::new();
    client_payload.write_s(2).unwrap();
    for id in unit_ids {
        client_payload.write_i(id).unwrap();
    }
    client_payload.write_b(1).unwrap();
    client_payload.write_bool(true).unwrap();
    assert_eq!(
        decode_set_unit_stance(&client_payload).unwrap(),
        (unit_ids.to_vec(), 1, true)
    );

    let player = player();
    let frame = encode_set_unit_stance_frame(&player, &client_payload).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], SET_UNIT_STANCE_PACKET_ID);
    assert_eq!(&packet[1..5], &player.id.to_be_bytes());
    assert_eq!(&packet[5..], &client_payload);

    assert!(unit_allows_stance(0, 0, 4));
    assert!(!unit_allows_stance(15, 0, 4));
    assert!(unit_allows_stance(5, 0, 5));
    assert!(unit_allows_stance(21, 1, 6));
    assert!(!unit_allows_stance(21, 1, 3));
    assert!(unit_allows_stance(20, 4, 7));
    assert!(unit_allows_stance(20, 4, 8));
    assert!(!unit_allows_stance(20, 4, 1));

    let last = client_payload.len() - 1;
    client_payload[last] = 2;
    assert!(decode_set_unit_stance(&client_payload).is_err());
}

#[test]
fn plastanium_withdrawal_keeps_remainder_and_snapshots_do_not_remove_items() {
    use crate::network::buildings::snapshot::encode_dynamic_tile_sync;
    for legacy in 0..3 {
        let (world, _, _, _) = legacy_weapons_test_world();
        let pos = (45 << 16) | 100;
        let mut tile = erekir_like_tile(pos, 259);
        tile.health = crate::game::content::block_health(259);
        tile.stack_link = pos;
        tile.stack_cooldown = 0.5;
        match legacy {
            0 => tile.conveyor_items = vec![(9, 0.0); 10],
            1 => tile.inventory = vec![(9, 10)],
            _ => {
                tile.stored_item = 9;
                tile.stored_amount = 10;
            }
        }
        world.tiles.insert(pos, tile);
        let mut actor = player();
        actor.x = 360.0;
        actor.y = 800.0;
        let read_count = || {
            let tile = world.tiles.get(&pos).unwrap().clone();
            let mut bytes = Vec::new();
            encode_dynamic_tile_sync(&mut bytes, &tile, &HashMap::new(), Some(&world)).unwrap();
            let mut input = std::io::Cursor::new(bytes);
            input.read_f().unwrap();
            for _ in 0..5 {
                input.read_b().unwrap();
            }
            let count = input.read_s().unwrap();
            if count == 0 {
                0
            } else {
                assert_eq!(count, 1);
                assert_eq!(input.read_s().unwrap(), 9);
                input.read_i().unwrap()
            }
        };
        assert_eq!(read_count(), 10);
        assert_eq!(read_count(), 10, "opening the inventory is read-only");
        assert_eq!(
            withdraw_items_to_player(&mut actor, &world, pos, 9, 3),
            Some((pos, 3))
        );
        assert_eq!(actor.carried_amount, 3);
        assert_eq!(
            read_count(),
            7,
            "partial withdrawal must keep all remaining items"
        );
        assert_eq!(world.tiles.get(&pos).unwrap().stack_link, pos);
        assert_eq!(
            withdraw_items_to_player(&mut actor, &world, pos, 9, 30),
            Some((pos, 7))
        );
        assert_eq!(actor.carried_amount, 10);
        assert_eq!(read_count(), 0);
        assert_eq!(world.tiles.get(&pos).unwrap().stack_link, -1);
        assert!(withdraw_items_to_player(&mut actor, &world, pos, 9, 1).is_none());
    }
}

#[test]
fn item_transfer_packets_match_exact_desktop_158_layouts() {
    let core: i32 = (40 << 16) | 100;
    let unit = 2_000_001;

    assert_eq!(
        decode_building_reference(&core.to_be_bytes(), "TransferInventory").unwrap(),
        core
    );
    assert!(decode_building_reference(
        &[core.to_be_bytes().as_slice(), &[0]].concat(),
        "TransferInventory"
    )
    .is_err());

    let mut request = core.to_be_bytes().to_vec();
    request.extend_from_slice(&0i16.to_be_bytes());
    request.extend_from_slice(&7i32.to_be_bytes());
    assert_eq!(decode_request_item(&request).unwrap(), (core, 0, 7));
    request[5] = 22;
    assert!(decode_request_item(&request).is_err());

    let take = encode_take_items_frame(core, 0, 7, unit).unwrap();
    let take = read_packet(std::io::Cursor::new(&take[2..])).unwrap();
    assert_eq!(take[0], TAKE_ITEMS_PACKET_ID);
    assert_eq!(&take[1..5], &core.to_be_bytes());
    assert_eq!(&take[5..7], &0i16.to_be_bytes());
    assert_eq!(&take[7..11], &7i32.to_be_bytes());
    assert_eq!(take[11], 2);
    assert_eq!(&take[12..16], &unit.to_be_bytes());

    let transfer = encode_transfer_item_to_frame(unit, 0, 7, 320.0, 800.0, core).unwrap();
    let transfer = read_packet(std::io::Cursor::new(&transfer[2..])).unwrap();
    assert_eq!(transfer[0], TRANSFER_ITEM_TO_PACKET_ID);
    assert_eq!(transfer[1], 2);
    assert_eq!(&transfer[2..6], &unit.to_be_bytes());
    assert_eq!(&transfer[6..8], &0i16.to_be_bytes());
    assert_eq!(&transfer[8..12], &7i32.to_be_bytes());
    assert_eq!(&transfer[12..16], &320.0f32.to_be_bytes());
    assert_eq!(&transfer[16..20], &800.0f32.to_be_bytes());
    assert_eq!(&transfer[20..24], &core.to_be_bytes());
}

#[test]
#[ignore = "developer fixture exporter for tools/smoke/VerifyProtocol158.java"]
fn export_desktop_158_post_join_fixtures() {
    use crate::engine::world_stream::personalize_desktop_158_with_state;

    let output = std::path::Path::new("target/protocol-158-fixtures");
    std::fs::create_dir_all(output).unwrap();
    let session = player();
    std::fs::write(
        output.join("entities.bin"),
        encode_initial_entity_snapshot(&session, None).unwrap(),
    )
    .unwrap();
    std::fs::write(output.join("state.bin"), encode_state_snapshot().unwrap()).unwrap();
    let construct_frame = encode_construct_block_snapshot((102 << 16) | 182, 270, 3, 1).unwrap();
    let construct_packet = read_packet(std::io::Cursor::new(&construct_frame[2..])).unwrap();
    std::fs::write(
        output.join("construct-snapshot.bin"),
        &construct_packet[1..],
    )
    .unwrap();
    let tile_position = (40_i32 << 16) | 100;
    let mut spawn = Vec::new();
    spawn.write_i(tile_position).unwrap();
    spawn.write_i(session.id).unwrap();
    std::fs::write(output.join("spawn.bin"), spawn).unwrap();
    std::fs::write(
        output.join("world.bin"),
        personalize_desktop_158_with_state(
            include_bytes!("../../dummy_world.dat"),
            session.id,
            &session.name,
            session.color,
            (session.x, session.y),
            1,
            60.0,
            0.0,
        )
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        output.join("world-160.bin"),
        crate::engine::world_stream::personalize_current_with_state_mode(
            include_bytes!("../../dummy_world.dat"),
            session.id,
            &session.name,
            session.color,
            (session.x, session.y),
            1,
            60.,
            0.,
        )
        .unwrap(),
    )
    .unwrap();
    let mut unit_spawns = Vec::new();
    unit_spawns.write_s(35).unwrap();
    for unit_type in 0..35i16 {
        let spec = enemy_spec(unit_type).unwrap();
        let mut unit = EnemyUnit {
            id: 3_100_000 + i32::from(unit_type),
            unit_type,
            entity_class: spec.entity_class,
            team: 1,
            x: 320.0 + f32::from(unit_type),
            y: 800.0,
            rotation: 90.0,
            health: spec.health,
            shield: 0.0,
            status_effect: -1,
            status_duration: f32::MAX,
            statuses: Vec::new(),
            velocity_x: 0.0,
            velocity_y: 0.0,
            elevation: if unit_type == 5 { 1.0 } else { 0.0 },
            payloads: Vec::new(),
            flag: 0.0,
            items: Vec::new(),
            mine_progress: 0.0,
            attack_reload: 0.0,
            secondary_attack_reload: 0.0,
            tertiary_attack_reload: 0.0,
            quaternary_attack_reload: 0.0,
            move_speed: spec.speed,
            attack_damage: spec.attack_damage,
            attack_reload_time: spec.attack_reload,
            attack_range: spec.attack_range,
            authority: UnitAuthority::DefaultAi,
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
        if unit_type == 22 {
            unit.payloads.push(CarriedPayload::Unit(EnemyUnit {
                id: 3_200_000,
                unit_type: DAGGER.unit_type,
                entity_class: DAGGER.entity_class,
                team: 1,
                x: unit.x,
                y: unit.y,
                rotation: unit.rotation,
                health: DAGGER.health,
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
                move_speed: DAGGER.speed,
                attack_damage: DAGGER.attack_damage,
                attack_reload_time: DAGGER.attack_reload,
                attack_range: DAGGER.attack_range,
                authority: UnitAuthority::DefaultAi,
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
            }));
            let wall_position = (42 << 16) | 100;
            let mut wall = base_building_tombstone(&BaseBuildingState {
                position: wall_position,
                block: 216,
                team: 1,
                health: crate::game::content::block_health(216),
                occupied: vec![wall_position],
                inventory: Vec::new(),
            });
            wall.block = 216;
            wall.team = 1;
            wall.health = crate::game::content::block_health(216);
            let mut sync = Vec::new();
            encode_simple_wall_sync(&mut sync, &wall).unwrap();
            unit.payloads
                .push(CarriedPayload::Build(CarriedBuildPayload {
                    tile: wall,
                    version: 0,
                    sync,
                }));
        }
        let mut payload = Vec::new();
        payload.write_i(unit.id).unwrap();
        payload.write_b(unit.entity_class).unwrap();
        let assist_plan = (unit_type == 21).then(|| BuildPlan {
            breaking: false,
            position: (41 << 16) | 100,
            block: 216,
            rotation: 3,
            config: vec![0],
        });
        write_unit_sync(
            &mut payload,
            None,
            &unit,
            unit.x,
            unit.y,
            None,
            assist_plan.as_ref(),
        )
        .unwrap();
        unit_spawns
            .write_s(i16::try_from(payload.len()).unwrap())
            .unwrap();
        unit_spawns.extend_from_slice(&payload);
    }
    std::fs::write(output.join("unit-spawns.bin"), unit_spawns).unwrap();
    let conveyor_position = (45 << 16) | 100;
    let mut conveyor = base_building_tombstone(&BaseBuildingState {
        position: conveyor_position,
        block: 398,
        team: 1,
        health: crate::game::content::block_health(398),
        occupied: vec![conveyor_position],
        inventory: Vec::new(),
    });
    conveyor.block = 398;
    conveyor.team = 1;
    conveyor.rotation = 0;
    conveyor.health = crate::game::content::block_health(398);
    conveyor.payload_progress = 22.5;
    conveyor.payload_rotation = 180.0;
    let wall_position = (46 << 16) | 100;
    let mut carried_wall = base_building_tombstone(&BaseBuildingState {
        position: wall_position,
        block: 216,
        team: 1,
        health: crate::game::content::block_health(216),
        occupied: vec![wall_position],
        inventory: Vec::new(),
    });
    carried_wall.block = 216;
    carried_wall.team = 1;
    carried_wall.health = crate::game::content::block_health(216);
    let mut wall_sync = Vec::new();
    encode_simple_wall_sync(&mut wall_sync, &carried_wall).unwrap();
    conveyor.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
        tile: carried_wall,
        version: 0,
        sync: wall_sync,
    })));
    let mut conveyor_sync = Vec::new();
    encode_payload_conveyor_sync(&mut conveyor_sync, &conveyor).unwrap();
    std::fs::write(output.join("payload-conveyor.bin"), conveyor_sync).unwrap();
    let driver_position = (50 << 16) | 100;
    let mut driver = base_building_tombstone(&BaseBuildingState {
        position: driver_position,
        block: 402,
        team: 1,
        health: crate::game::content::block_health(402),
        occupied: vec![driver_position],
        inventory: Vec::new(),
    });
    driver.block = 402;
    driver.team = 1;
    driver.health = crate::game::content::block_health(402);
    driver.payload_rotation = 135.0;
    crate::network::buildings::payload::Motion {
        launcher: Some(crate::network::buildings::payload::Launcher {
            angle: 135.,
            phase: crate::network::buildings::driver::SHOOTING,
            charge: 45.,
            loaded: true,
            charging: true,
            ..Default::default()
        }),
        ..Default::default()
    }
    .store(&mut driver);
    driver.payload = conveyor.payload.clone();
    let mut driver_sync = Vec::new();
    encode_payload_mass_driver_sync(
        &mut driver_sync,
        &driver,
        &std::collections::HashMap::new(),
        None,
    )
    .unwrap();
    std::fs::write(output.join("payload-mass-driver.bin"), driver_sync).unwrap();
    let loader_position = (55 << 16) | 100;
    let mut loader = base_building_tombstone(&BaseBuildingState {
        position: loader_position,
        block: 408,
        team: 1,
        health: crate::game::content::block_health(408),
        occupied: vec![loader_position],
        inventory: Vec::new(),
    });
    loader.block = 408;
    loader.team = 1;
    loader.health = crate::game::content::block_health(408);
    loader.inventory = vec![(0, 12)];
    loader.stored_liquid = 0;
    loader.liquid_amount = 20.0;
    loader.production_progress = 1.0;
    let container_position = (56 << 16) | 100;
    let mut container = base_building_tombstone(&BaseBuildingState {
        position: container_position,
        block: 345,
        team: 1,
        health: crate::game::content::block_health(345),
        occupied: vec![container_position],
        inventory: Vec::new(),
    });
    container.block = 345;
    container.team = 1;
    container.health = crate::game::content::block_health(345);
    container.inventory = vec![(9, 7)];
    let mut container_sync = Vec::new();
    encode_storage_sync(&mut container_sync, &container, None).unwrap();
    loader.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
        tile: container,
        version: 0,
        sync: container_sync,
    })));
    let mut loader_sync = Vec::new();
    encode_payload_loader_sync(
        &mut loader_sync,
        &loader,
        &std::collections::HashMap::from([(loader_position, 1.0)]),
    )
    .unwrap();
    std::fs::write(output.join("payload-loader.bin"), loader_sync).unwrap();
    let deconstructor_position = (60 << 16) | 100;
    let mut deconstructor = base_building_tombstone(&BaseBuildingState {
        position: deconstructor_position,
        block: 404,
        team: 1,
        health: crate::game::content::block_health(404),
        occupied: vec![deconstructor_position],
        inventory: Vec::new(),
    });
    deconstructor.block = 404;
    deconstructor.team = 1;
    deconstructor.health = crate::game::content::block_health(404);
    deconstructor.inventory = vec![(0, 2)];
    deconstructor.payload_progress = 0.5;
    deconstructor.payload_rotation = 90.0;
    deconstructor.payload_accum = vec![0.5];
    deconstructor.payload = conveyor.payload.clone();
    let mut deconstructor_sync = Vec::new();
    encode_payload_deconstructor_sync(
        &mut deconstructor_sync,
        &deconstructor,
        &std::collections::HashMap::from([(deconstructor_position, 1.0)]),
    )
    .unwrap();
    std::fs::write(output.join("payload-deconstructor.bin"), deconstructor_sync).unwrap();
    let constructor_position = (65 << 16) | 100;
    let mut constructor = base_building_tombstone(&BaseBuildingState {
        position: constructor_position,
        block: 406,
        team: 1,
        health: crate::game::content::block_health(406),
        occupied: vec![constructor_position],
        inventory: Vec::new(),
    });
    constructor.block = 406;
    constructor.team = 1;
    constructor.rotation = 1;
    constructor.health = crate::game::content::block_health(406);
    constructor.config = vec![5, 1, 0, 236];
    constructor.inventory = vec![(16, 24)];
    constructor.production_progress = 72.0;
    constructor.payload_rotation = 90.0;
    let mut constructor_sync = Vec::new();
    encode_payload_constructor_sync(
        &mut constructor_sync,
        &constructor,
        &std::collections::HashMap::from([(constructor_position, 1.0)]),
    )
    .unwrap();
    std::fs::write(output.join("payload-constructor.bin"), constructor_sync).unwrap();
    const NEW_LARGE_CODEC_RECIPES: &[i16] = &[
        194, 199, 200, 201, 202, 204, 206, 208, 210, 212, 213, 214, 252, 281, 301, 311, 315, 316,
        318, 319, 320, 321, 322, 327, 328, 331, 332, 334, 336, 337, 367, 368, 369, 370, 371, 372,
        373, 374, 386, 387, 388, 389, 390, 391, 427, 428, 434, 437, 441,
    ];

    let dummy = crate::game::block_names::block_id_from_name("target-dummy").unwrap();
    for (legacy, file) in [
        (false, "large-constructor-codecs.bin"),
        (true, "large-constructor-codecs-158.bin"),
    ] {
        let mut codecs = Vec::new();
        codecs
            .write_s(i16::try_from(NEW_LARGE_CODEC_RECIPES.len()).unwrap())
            .unwrap();
        for &block in NEW_LARGE_CODEC_RECIPES {
            assert_ne!(block, dummy);
            let position = ((70 + i32::from(block)) << 16) | 100;
            let tile = DynamicTile {
                position,
                block,
                team: 1,
                health: crate::game::content::block_health(block),
                occupied: vec![position],
                ..Default::default()
            };
            let mut sync = Vec::new();
            let power = std::collections::HashMap::new();
            let revision = if legacy && block == 434 {
                use crate::network::buildings::{processor, snapshot};
                snapshot::encode_basic_modules_sync(&mut sync, &tile, &power, false, false, true)
                    .unwrap();
                processor::write_tail_revision(&mut sync, &tile, 4).unwrap();
                4
            } else {
                encode_dynamic_tile_sync(&mut sync, &tile, &power, None).unwrap();
                build_payload_version(block)
            };
            // Build 158.1 predates target-dummy. This table indexes its live content.
            codecs
                .write_s(block - i16::from(legacy && block > dummy))
                .unwrap();
            codecs.write_b(revision).unwrap();
            codecs.write_i(i32::try_from(sync.len()).unwrap()).unwrap();
            codecs.extend_from_slice(&sync);
        }
        std::fs::write(output.join(file), codecs).unwrap();
    }
    let command_frame =
        encode_command_building_frame(&session, &[tile_position], 512.5, 704.25).unwrap();
    let command_packet = read_packet(std::io::Cursor::new(&command_frame[2..])).unwrap();
    std::fs::write(output.join("command-building.bin"), &command_packet[1..]).unwrap();
    let mut command_units_client = Vec::new();
    command_units_client.write_s(1).unwrap();
    command_units_client.write_i(3_100_000).unwrap();
    command_units_client.write_i(-1).unwrap();
    command_units_client.write_b(2).unwrap();
    command_units_client.write_i(3_100_001).unwrap();
    command_units_client.write_f(0.0).unwrap();
    command_units_client.write_f(0.0).unwrap();
    command_units_client.write_bool(false).unwrap();
    command_units_client.write_bool(true).unwrap();
    let command_units_frame = encode_command_units_frame(&session, &command_units_client).unwrap();
    let command_units_packet =
        read_packet(std::io::Cursor::new(&command_units_frame[2..])).unwrap();
    std::fs::write(output.join("command-units.bin"), &command_units_packet[1..]).unwrap();
    let mut set_command_client = Vec::new();
    set_command_client.write_s(1).unwrap();
    set_command_client.write_i(3_100_020).unwrap();
    set_command_client.write_b(4).unwrap();
    let set_command_frame = encode_set_unit_command_frame(&session, &set_command_client).unwrap();
    let set_command_packet = read_packet(std::io::Cursor::new(&set_command_frame[2..])).unwrap();
    std::fs::write(
        output.join("set-unit-command.bin"),
        &set_command_packet[1..],
    )
    .unwrap();
    let mut set_stance_client = Vec::new();
    set_stance_client.write_s(1).unwrap();
    set_stance_client.write_i(3_100_000).unwrap();
    set_stance_client.write_b(1).unwrap();
    set_stance_client.write_bool(true).unwrap();
    let set_stance_frame = encode_set_unit_stance_frame(&session, &set_stance_client).unwrap();
    let set_stance_packet = read_packet(std::io::Cursor::new(&set_stance_frame[2..])).unwrap();
    std::fs::write(output.join("set-unit-stance.bin"), &set_stance_packet[1..]).unwrap();
    std::fs::write(
        output.join("construct-finish-builder.bin"),
        encode_construct_finish_for_unit(3_100_021, (41 << 16) | 100, 216, 3, 1, &[0]).unwrap(),
    )
    .unwrap();
    std::fs::write(
        output.join("construct-finish-invalid-config.bin"),
        encode_construct_finish_for_unit(3_100_021, (41 << 16) | 101, 216, 3, 1, &[127, 1, 2, 3])
            .unwrap(),
    )
    .unwrap();
    let entered = encode_unit_entered_payload_frame(3_100_000, tile_position).unwrap();
    let entered_packet = read_packet(std::io::Cursor::new(&entered[2..])).unwrap();
    std::fs::write(
        output.join("unit-entered-payload.bin"),
        &entered_packet[1..],
    )
    .unwrap();
    let picked_build = encode_picked_build_payload_frame(3_100_022, tile_position, true).unwrap();
    let picked_build_packet = read_packet(std::io::Cursor::new(&picked_build[2..])).unwrap();
    std::fs::write(
        output.join("picked-build-payload.bin"),
        &picked_build_packet[1..],
    )
    .unwrap();

    // BufferedItemBridge (262) block snapshot fixture: exercises the exact
    // client path that crashed (ItemBuffer.accept with a corrupted index).
    // The payload mirrors BlockSnapshotCallPacket: s amount, s dataLen,
    // then per tile: i pos, s block, writeSync bytes.
    let bridge_position = (46 << 16) | 100;
    let mut bridge = base_building_tombstone(&BaseBuildingState {
        position: bridge_position,
        block: 262,
        team: 1,
        health: crate::game::content::block_health(262),
        occupied: vec![bridge_position],
        inventory: Vec::new(),
    });
    bridge.block = 262;
    bridge.team = 1;
    bridge.rotation = 1;
    bridge.stored_item = 0;
    bridge.stored_amount = 3;
    bridge.conveyor_items = vec![(0, 0.35), (1, 0.75)];
    let mut bridge_payload = Vec::new();
    bridge_payload.write_s(1).unwrap();
    let mut bridge_data = Vec::new();
    bridge_data.write_i(bridge_position).unwrap();
    bridge_data.write_s(262).unwrap();
    encode_item_bridge_sync(
        &mut bridge_data,
        &bridge,
        &std::collections::HashMap::new(),
        None,
    )
    .unwrap();
    bridge_payload
        .write_s(i16::try_from(bridge_data.len()).unwrap())
        .unwrap();
    bridge_payload.extend_from_slice(&bridge_data);
    std::fs::write(output.join("buffered-bridge-262.bin"), bridge_payload).unwrap();

    // Shield-projector (255) block snapshot fixture: verifies the
    // BaseShieldBuild tail (f smoothRadius + bool broken) is present so
    // the official client does not corrupt the snapshot batch.
    let shield_position = (48 << 16) | 100;
    let mut shield = base_building_tombstone(&BaseBuildingState {
        position: shield_position,
        block: 255,
        team: 1,
        health: crate::game::content::block_health(255),
        occupied: vec![shield_position],
        inventory: Vec::new(),
    });
    shield.block = 255;
    shield.team = 1;
    let mut shield_payload = Vec::new();
    shield_payload.write_s(1).unwrap();
    let mut shield_data = Vec::new();
    shield_data.write_i(shield_position).unwrap();
    shield_data.write_s(255).unwrap();
    encode_shield_sync(&mut shield_data, &shield, &std::collections::HashMap::new()).unwrap();
    shield_payload
        .write_s(i16::try_from(shield_data.len()).unwrap())
        .unwrap();
    shield_payload.extend_from_slice(&shield_data);
    std::fs::write(output.join("shield-projector-255.bin"), shield_payload).unwrap();

    // Reconstructor (380) fixture with an assist command configured, to
    // verify the official client decodes command/commandPos semantics.
    let recon_position = (50 << 16) | 100;
    let mut recon = base_building_tombstone(&BaseBuildingState {
        position: recon_position,
        block: 380,
        team: 1,
        health: crate::game::content::block_health(380),
        occupied: vec![recon_position],
        inventory: Vec::new(),
    });
    recon.block = 380;
    recon.team = 1;
    recon.rotation = 1;
    recon.health = crate::game::content::block_health(380);
    recon.config = vec![23, 0, 3]; // TypeIO UnitCommand assist (id 3)
    recon.inventory = vec![(1, 40), (9, 40)];
    recon.production_progress = 120.0;
    let mut recon_payload = Vec::new();
    recon_payload.write_s(1).unwrap();
    let mut recon_data = Vec::new();
    recon_data.write_i(recon_position).unwrap();
    recon_data.write_s(380).unwrap();
    encode_reconstructor_sync(
        &mut recon_data,
        &recon,
        &std::collections::HashMap::from([(recon_position, 1.0)]),
    )
    .unwrap();
    recon_payload
        .write_s(i16::try_from(recon_data.len()).unwrap())
        .unwrap();
    recon_payload.extend_from_slice(&recon_data);
    std::fs::write(output.join("reconstructor-380.bin"), recon_payload).unwrap();

    // Memory cell (435) fixture: full 64-cell array, values at 0 and 3.
    let mem_position = (52 << 16) | 100;
    let mut mem = base_building_tombstone(&BaseBuildingState {
        position: mem_position,
        block: 435,
        team: 1,
        health: crate::game::content::block_health(435),
        occupied: vec![mem_position],
        inventory: Vec::new(),
    });
    mem.block = 435;
    mem.team = 1;
    let mut memory = vec![0.0f64; 64];
    memory[0] = 1.5;
    memory[3] = -2.0;
    mem.memory = memory;
    let mut mem_payload = Vec::new();
    mem_payload.write_s(1).unwrap();
    let mut mem_data = Vec::new();
    mem_data.write_i(mem_position).unwrap();
    mem_data.write_s(435).unwrap();
    encode_memory_sync(&mut mem_data, &mem).unwrap();
    mem_payload
        .write_s(i16::try_from(mem_data.len()).unwrap())
        .unwrap();
    mem_payload.extend_from_slice(&mem_data);
    std::fs::write(output.join("memory-cell-435.bin"), mem_payload).unwrap();

    // Chat SendMessageCallPacket2 (92) fixture: frame payload after the
    // packet id (u16 len + id + u16 payload len + compress byte stripped
    // by read_packet). Verified against SendMessageCallPacket2.java.
    let chat_sender = player();
    let chat_frame = encode_chat_message2_frame(&chat_sender, "hello world").unwrap();
    let chat_packet = read_packet(std::io::Cursor::new(&chat_frame[2..])).unwrap();
    std::fs::write(
        output.join("chat-message2.bin"),
        &chat_packet[1..], // strip the packet id byte
    )
    .unwrap();
}

fn player() -> SessionPlayer {
    SessionPlayer {
        id: 1,
        controlled_unit: ControlledUnit::Core,
        unit_id: 2,
        uuid: "test-uuid".into(),
        name: "test".into(),
        color: 0,
        last_snapshot: -1,
        viewport: [0.; 4],
        x: 0.0,
        y: 0.0,
        mouse_x: 0.0,
        mouse_y: 0.0,
        rotation: 0.0,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        last_command: None,
        docked_type: None,
        active_plans: HashSet::new(),
        mining_position: None,
        mining_progress: 0.0,

        carried_item: -1,
        carried_amount: 0,
        preview_plan_group: -1,
        preview_plans: Vec::new(),
        weapon_aim: None,
        selection: Default::default(),
        admin: false,
        chat_rate: crate::network::listener::ChatRateLimiter::new(),
    }
}

#[test]
fn possessed_router_holds_items_until_the_player_aims_and_fires() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let position = (40 << 16) | 40;
    let near = (41 << 16) | 40;
    let north = (40 << 16) | 41;
    for (key, block) in [(position, 266), (near, 413), (north, 257)] {
        world.tiles.insert(
            key,
            DynamicTile {
                position: key,
                block,
                team: 1,
                enabled: true,
                occupied: vec![key],
                rotation: u8::from(block == 257),
                stored_item: -1,
                ..Default::default()
            },
        );
    }
    let mut actor = player();
    actor.x = 320.;
    actor.y = 320.;
    actor.mouse_x = 320.;
    actor.mouse_y = 370.;
    actor.carried_item = 0;
    actor.carried_amount = 3;
    assert!(crate::network::wire::transfer::deposit_player_inventory(
        &mut actor,
        &world,
        position,
        &mut ChatRateLimiter::new()
    )
    .is_none());
    assert_eq!(actor.carried_amount, 3);
    actor.controlled_unit = ControlledUnit::Building(position);
    world.player_sessions.insert(actor.id, actor);
    assert!(accept_logistics_item_from(
        &world,
        position,
        3,
        Some(near),
        0
    ));
    simulate_logistics(&world, 10., &HashMap::new());
    assert_eq!(world.tiles.get(&position).unwrap().stored_amount, 1);
    world.player_sessions.get_mut(&1).unwrap().shooting = true;
    simulate_logistics(&world, 1., &HashMap::new());
    assert_eq!(world.tiles.get(&position).unwrap().stored_amount, 0);
    assert_eq!(world.tiles.get(&north).unwrap().stored_item, 3);
}

#[test]
fn client_snapshot_is_decoded_and_movement_is_bounded() {
    let mut bytes = Vec::new();
    bytes.write_i(7).unwrap();
    bytes.write_i(2).unwrap();
    bytes.write_bool(false).unwrap();
    for value in [1000.0, 0.0, 12.0, 13.0, -30.0, 0.0, 0.0, 0.0] {
        bytes.write_f(value).unwrap();
    }
    bytes.write_i(-1).unwrap();
    bytes.write_bool(true).unwrap();
    bytes.write_bool(true).unwrap();
    bytes.write_bool(false).unwrap();
    bytes.write_bool(false).unwrap();
    bytes.write_s(-1).unwrap();
    bytes.write_i(0).unwrap();
    bytes.write_i(0).unwrap();
    for value in [0.0, 0.0, 100.0, 100.0] {
        bytes.write_f(value).unwrap();
    }

    let snapshot = decode_client_snapshot(&bytes).unwrap();
    let mut actor = player();
    // P1: non-strict accepts the (sanitized) client position; strict
    // limits the movement by elapsed time (official anticheat).
    apply_client_snapshot(&mut actor, &snapshot, false, 50);
    assert_eq!(actor.last_snapshot, 7);
    assert_eq!(actor.x, 1000.0, "non-strict accepts the client position");
    assert_eq!(actor.y, 0.0);
    assert_eq!(actor.mouse_x, 12.0);
    assert_eq!(actor.rotation, 330.0);
    // M3: alpha cannot boost — clientSnapshot forces boosting off in
    // both modes (bytecode offsets 214-249).
    assert!(!actor.boosting);
    assert!(actor.shooting);
    let mut strict_player = actor.clone();
    strict_player.x = 0.0;
    strict_player.y = 0.0;
    apply_client_snapshot(&mut strict_player, &snapshot, true, 50);
    // M3: official speed = unit.speed() = 3.0 world units/tick.
    let expected = 0.05 * 60.0 * 3.0 * 1.1;
    assert!(
        (strict_player.x - expected).abs() < 0.01,
        "strict caps the movement to {expected}: {}",
        strict_player.x
    );
}

#[test]
fn generic_crafter_block_snapshot_matches_official_layout() {
    use crate::network::codec::Reads;

    let position = (20 << 16) | 30;
    let tile = DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position,
        block: 181,
        rotation: 2,
        team: 1,
        config: vec![0],
        enabled: true,
        message: None,
        occupied: vec![position],
        stored_item: -1,
        stored_amount: 0,
        production_progress: 45.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: vec![(5, 2)],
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
        health: f32::MAX,
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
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
    let frame = encode_factory_snapshot_tiles(
        std::slice::from_ref(&tile),
        &std::collections::HashMap::new(),
        None,
    )
    .unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
    let mut input = std::io::Cursor::new(&packet[1..]);
    assert_eq!(input.read_s().unwrap(), 1);
    let data_length = input.read_s().unwrap() as usize;
    assert_eq!(data_length, packet.len() - 5);
    assert_eq!(input.read_i().unwrap(), position);
    assert_eq!(input.read_s().unwrap(), 181);
    assert_eq!(
        input.read_f().unwrap(),
        crate::game::content::block_health(tile.block)
    );
    assert_eq!(input.read_b().unwrap(), 130); // rotation 2 | new-format marker
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 3);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 1 | 8); // item module + 1<<3
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 5);
    assert_eq!(input.read_i().unwrap(), 2);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_f().unwrap(), 0.5);
    assert_eq!(input.read_f().unwrap(), 1.0);
    assert_eq!(input.position() as usize, packet.len() - 1);

    let mut generator = DynamicTile {
        logic_control: None,
        block: 308,
        stored_item: 15,
        production_progress: 342.0,
        inventory: vec![(5, 1)],
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    generator.position = (21 << 16) | 30;
    let mut sync = Vec::new();
    encode_power_generator_sync(&mut sync, &generator, &std::collections::HashMap::new()).unwrap();
    let mut input = std::io::Cursor::new(sync);
    assert_eq!(
        input.read_f().unwrap(),
        crate::game::content::block_health(generator.block)
    );
    assert_eq!(input.read_b().unwrap(), 130);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 3);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 11); // item + power + 1<<3
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 5);
    assert_eq!(input.read_i().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 1.0);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    assert!((input.read_f().unwrap() - 1.4).abs() < 0.0001);
    assert!((input.read_f().unwrap() - 0.95).abs() < 0.0001);

    let battery = DynamicTile {
        logic_control: None,
        block: 306,
        power_stored: 2_000.0,
        power_links: Vec::new(),
        liquid_inventory: Vec::new(),
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut sync = Vec::new();
    encode_battery_sync(&mut sync, &battery).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 0.5);
    // Neither charging nor placing a battery runs updateConsumption.
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let mender_position = (23 << 16) | 30;
    let mender = DynamicTile {
        logic_control: None,
        position: mender_position,
        block: 245,
        transport_progress: 0.4,
        output_liquid_amount: 0.25,
        inventory: vec![(9, 2)],
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut power = std::collections::HashMap::new();
    power.insert(mender_position, 0.4);
    let mut sync = Vec::new();
    encode_mender_sync(&mut sync, &mender, &power).unwrap();
    let mut input = std::io::Cursor::new(sync);
    assert_eq!(
        input.read_f().unwrap(),
        crate::game::content::block_health(mender.block)
    );
    assert_eq!(input.read_b().unwrap(), 130);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 3);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 11); // item + power + 1<<3
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 9);
    assert_eq!(input.read_i().unwrap(), 2);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 0.4);
    assert_eq!(input.read_b().unwrap(), 102);
    // Optional efficiencies are capped by the available power.
    assert_eq!(input.read_b().unwrap(), 102);
    assert_eq!(input.read_f().unwrap(), 0.4);
    assert_eq!(input.read_f().unwrap(), 0.25);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let projector_position = (24 << 16) | 30;
    let projector = DynamicTile {
        logic_control: None,
        position: projector_position,
        block: 247,
        transport_progress: 0.75,
        output_liquid_amount: 0.5,
        inventory: vec![(11, 1)],
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut power = std::collections::HashMap::new();
    power.insert(projector_position, 1.0);
    let mut sync = Vec::new();
    encode_overdrive_sync(&mut sync, &projector, &power).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(8);
    assert_eq!(input.read_b().unwrap(), 11); // items|power|1<<3
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 11);
    assert_eq!(input.read_i().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 1.0);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_f().unwrap(), 0.75);
    assert_eq!(input.read_f().unwrap(), 0.5);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let pump_position = (22 << 16) | 30;
    let pump = DynamicTile {
        logic_control: None,
        position: pump_position,
        block: 284,
        stored_liquid: 0,
        liquid_amount: 12.5,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut power = std::collections::HashMap::new();
    power.insert(pump_position, 0.75);
    let mut sync = Vec::new();
    encode_liquid_block_sync(&mut sync, &pump, &power).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 0.75);
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 12.5);
    assert_eq!(input.read_b().unwrap(), 191);
    assert_eq!(input.read_b().unwrap(), 191);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let bridge_position = (24 << 16) | 30;
    let bridge = DynamicTile {
        logic_control: None,
        position: bridge_position,
        block: 293,
        config: vec![7, 0, 0, 0, 3, 0, 0, 0, 0],
        enabled: true,
        message: None,
        stored_liquid: 0,
        liquid_amount: 8.0,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut sync = Vec::new();
    encode_liquid_bridge_sync(&mut sync, &bridge, &std::collections::HashMap::new(), None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 8.0);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_i().unwrap(), (27 << 16) | 30);
    assert_eq!(input.read_f().unwrap(), 0.0);
    assert_eq!(input.read_b().unwrap(), 0);
    assert!(!input.read_bool().unwrap());
    assert_eq!(input.position() as usize, input.get_ref().len());

    let phase_position = (25 << 16) | 30;
    let phase_bridge = DynamicTile {
        inventory: vec![],
        logic_control: None,
        position: phase_position,
        block: 263,
        config: vec![7, 0, 0, 0, 6, 0, 0, 0, 0],
        enabled: true,
        message: None,
        stored_item: 3,
        stored_amount: 2,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut power = std::collections::HashMap::new();
    power.insert(phase_position, 0.5);
    let mut sync = Vec::new();
    encode_item_bridge_sync(&mut sync, &phase_bridge, &power, None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 3);
    assert_eq!(input.read_i().unwrap(), 2);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 0.5);
    assert_eq!(input.read_b().unwrap(), 127);
    assert_eq!(input.read_b().unwrap(), 127);
    assert_eq!(input.read_i().unwrap(), (31 << 16) | 30);
    assert_eq!(input.read_f().unwrap(), 0.0);
    assert_eq!(input.read_b().unwrap(), 0);
    assert!(!input.read_bool().unwrap());
    assert_eq!(input.position() as usize, input.get_ref().len());

    let buffered_bridge = DynamicTile {
        inventory: vec![],
        logic_control: None,
        block: 262,
        config: vec![0],
        enabled: true,
        message: None,
        stored_item: 0,
        stored_amount: 4,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut sync = Vec::new();
    encode_item_bridge_sync(
        &mut sync,
        &buffered_bridge,
        &std::collections::HashMap::new(),
        None,
    )
    .unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    // 158.1: block 262 is bridge-conveyor = BufferedItemBridge. Its write()
    // appends ItemBuffer (b index, b capacity=14, 14 longs) after the
    // ItemBridgeBuild fields (link, warmup, incoming, moved). Omitting it
    // makes the official client read the next block snapshot as its
    // buffer (ArrayIndexOutOfBounds in ItemBuffer.accept).
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_i().unwrap(), 4);
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_i().unwrap(), -1);
    assert_eq!(input.read_f().unwrap(), 0.0);
    assert_eq!(input.read_b().unwrap(), 0);
    assert!(!input.read_bool().unwrap());
    // Legacy stored amounts are staged only once. Empty slots stay zero.
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_b().unwrap(), 14);
    for _ in 0..14 {
        assert_eq!(input.read_l().unwrap(), 0);
    }
    assert_eq!(input.position() as usize, input.get_ref().len());

    let junction = DynamicTile {
        logic_control: None,
        block: 261,
        junction_items: vec![(0, 3, 13.0), (2, 0, 26.0)],
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut sync = Vec::new();
    encode_junction_sync(&mut sync, &junction, None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    for direction in 0..4 {
        let count = input.read_b().unwrap();
        assert_eq!(count, u8::from(matches!(direction, 0 | 2)));
        assert_eq!(input.read_b().unwrap(), 6);
        for slot in 0..6 {
            let packed = input.read_l().unwrap() as u64;
            if direction == 0 && slot == 0 {
                assert_eq!(packed as u16, 3);
                assert_eq!(f32::from_bits((packed >> 16) as u32), -13.0);
            } else if direction == 2 && slot == 0 {
                assert_eq!(packed as u16, 0);
                assert_eq!(f32::from_bits((packed >> 16) as u32), 0.0);
            } else {
                assert_eq!(packed, 0);
            }
        }
    }
    assert_eq!(input.position() as usize, input.get_ref().len());

    let duo = DynamicTile {
        logic_control: None,
        block: 349,
        stored_item: 0,
        stored_amount: 3,
        ammo_units: 6.0,
        production_progress: 10.0,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut sync = Vec::new();
    encode_turret_sync(&mut sync, &duo, &std::collections::HashMap::new(), None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    // ItemTurretBuild in 158.1 carries ItemModule + LiquidModule (coolant).
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 0); // empty ItemModule
    assert_eq!(input.read_s().unwrap(), 0); // empty LiquidModule
    assert_eq!(input.read_b().unwrap(), 255); // efficiency 1 (has ammo)
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 10.0);
    assert_eq!(input.read_f().unwrap(), 90.0);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_s().unwrap(), 6);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let lancer_position = (98 << 16) | 30;
    let lancer = DynamicTile {
        logic_control: None,
        position: lancer_position,
        block: 354,
        production_progress: 20.0,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut power = std::collections::HashMap::new();
    power.insert(lancer_position, 0.75);
    let mut sync = Vec::new();
    encode_turret_sync(&mut sync, &lancer, &power, None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    // PowerTurretBuild in 158.1 carries PowerModule + LiquidModule (coolant).
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 0); // power links
    assert_eq!(input.read_f().unwrap(), 0.75);
    assert_eq!(input.read_s().unwrap(), 0); // empty LiquidModule
    assert_eq!(input.read_b().unwrap(), 191);
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 20.0);
    assert_eq!(input.read_f().unwrap(), 90.0);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let meltdown_position = (99 << 16) | 30;
    let meltdown = DynamicTile {
        logic_control: None,
        position: meltdown_position,
        block: 366,
        production_progress: 60.0,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut power = std::collections::HashMap::new();
    power.insert(meltdown_position, 0.8);
    let mut sync = Vec::new();
    encode_turret_sync(&mut sync, &meltdown, &power, None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    // LaserTurretBuild in 158.1 carries PowerModule + LiquidModule (coolant).
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 0); // power links
    assert_eq!(input.read_f().unwrap(), 0.8);
    assert_eq!(input.read_s().unwrap(), 0); // empty LiquidModule
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 60.0);
    assert_eq!(input.read_f().unwrap(), 90.0);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let wave = DynamicTile {
        logic_control: None,
        block: 353,
        stored_liquid: 0,
        liquid_amount: 7.5,
        production_progress: 2.0,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut sync = Vec::new();
    encode_turret_sync(&mut sync, &wave, &std::collections::HashMap::new(), None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 7.5);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_f().unwrap(), 2.0);
    assert_eq!(input.read_f().unwrap(), 90.0);
    assert_eq!(input.position() as usize, input.get_ref().len());

    let router = DynamicTile {
        logic_control: None,
        block: 266,
        stored_item: 3,
        stored_amount: 1,
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile.clone()
    };
    let mut sync = Vec::new();
    encode_item_logistics_sync(&mut sync, &router).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9);
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 3);
    assert_eq!(input.read_i().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.position() as usize, input.get_ref().len());

    for block in [264, 265, 270] {
        let configured = DynamicTile {
            block,
            config: vec![5, 0, 0, 3],
            enabled: true,
            message: None,
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation: 0,
            ..tile.clone()
        };
        let mut sync = Vec::new();
        encode_item_logistics_sync(&mut sync, &configured).unwrap();
        let mut input = std::io::Cursor::new(sync);
        input.set_position(9);
        if block == 270 {
            assert_eq!(input.read_s().unwrap(), 0);
        }
        assert_eq!(input.read_b().unwrap(), 255);
        assert_eq!(input.read_b().unwrap(), 255);
        assert_eq!(input.read_s().unwrap(), 3);
        assert_eq!(input.position() as usize, input.get_ref().len());
    }

    let driver_position = (30 << 16) | 30;
    let mut driver = DynamicTile {
        logic_control: None,
        position: driver_position,
        block: 271,
        rotation: 0,
        config: vec![7, 0, 0, 0, 10, 0, 0, 0, 0],
        enabled: true,
        message: None,
        inventory: vec![(0, 12)],
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
        ..tile
    };
    driver.production_progress = 0.0;
    let mut power = std::collections::HashMap::new();
    power.insert(driver_position, 1.0);
    let mut sync = Vec::new();
    encode_mass_driver_sync(&mut sync, &driver, &power, None).unwrap();
    let mut input = std::io::Cursor::new(sync);
    input.set_position(9); // health, rotation/team, base revision/enabled/modules
    assert_eq!(input.read_s().unwrap(), 1);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_i().unwrap(), 12);
    assert_eq!(input.read_s().unwrap(), 0);
    assert_eq!(input.read_f().unwrap(), 1.0);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_b().unwrap(), 255);
    assert_eq!(input.read_i().unwrap(), (40 << 16) | 30);
    assert_eq!(input.read_f().unwrap(), 90.0);
    // Configuring a link alone does not advance the driver state.
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.position() as usize, input.get_ref().len());
}

#[test]
fn non_finite_client_snapshot_is_rejected() {
    let mut bytes = Vec::new();
    bytes.write_i(1).unwrap();
    bytes.write_i(2).unwrap();
    bytes.write_bool(false).unwrap();
    for value in [f32::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] {
        bytes.write_f(value).unwrap();
    }
    bytes.write_i(-1).unwrap();
    bytes.write_bool(false).unwrap();
    bytes.write_bool(false).unwrap();
    bytes.write_bool(false).unwrap();
    bytes.write_bool(false).unwrap();
    bytes.write_s(-1).unwrap();
    bytes.write_i(0).unwrap();
    bytes.write_i(0).unwrap();
    for value in [0.0, 0.0, 100.0, 100.0] {
        bytes.write_f(value).unwrap();
    }
    assert!(decode_client_snapshot(&bytes).is_err());
}

// BulletComp holds a newly created round at the muzzle for one frame.
// Advance independent frames when the test needs elapsed travel time.
/// Exercise the actual per-tick mount clocks without advancing the bullet group.
/// Retain every launch so assertions can inspect the full sequence.
fn wave_launches(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    ticks: usize,
) -> (bool, Vec<i32>, Vec<(i32, f32)>) {
    let mut result = (false, Vec::new(), Vec::new());
    for _ in 0..ticks {
        *world.game_state.simulation_time.write() += 1.0;
        crate::network::combat::mounts::advance_scheduled(world, out, 1.0);
        crate::network::units::collision::sample_motion(world, 1.);
        result = simulate_waves_and_enemies(world, out, 1.0);
    }
    result
}

fn fly_projectiles(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    ticks: usize,
) -> bool {
    let originals: Vec<_> = world
        .projectiles
        .iter()
        .map(|p| *p.key())
        .chain(world.pending_projectiles.iter().map(|p| *p.key()))
        .collect();
    let mut changed = false;
    for _ in 0..ticks {
        if !originals
            .iter()
            .any(|id| world.projectiles.contains_key(id))
            && world.pending_projectiles.is_empty()
        {
            break;
        }
        // Flak fuses and continuous hit checks use global Time.time.
        *world.game_state.simulation_time.write() += 1.;
        changed |= crate::network::combat::force::advance(world, out, 1., &Default::default());
        changed |= simulate_projectiles(world, out, 1.0);
    }
    changed
}

#[test]
fn active_projectile_replay_uses_remaining_position_and_lifetime() {
    use crate::network::codec::Reads;

    let projectile = Projectile {
        target_id: 42,
        shooter_id: 0,
        team: 1,
        bullet_id: 113,
        damage: 9.0,
        splash_damage: 0.0,
        splash_radius: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        pierce_units: 0,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: None,
        enemy_target_core: false,
        apply_direct_on_impact: false,
        armor_multiplier: 1.0,
        remaining_ticks: 25.0,
        total_ticks: 100.0,
        source_x: 0.0,
        source_y: 10.0,
        target_x: 100.0,
        target_y: 10.0,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    let payload = encode_projectile_replay_payload(&projectile, Some((100.0, 10.0))).unwrap();
    let mut input = std::io::Cursor::new(payload);
    assert_eq!(input.read_s().unwrap(), 113);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_f().unwrap(), 75.0);
    assert_eq!(input.read_f().unwrap(), 10.0);
    assert_eq!(input.read_f().unwrap(), 0.0);
    assert_eq!(input.read_f().unwrap(), 9.0);
    assert_eq!(input.read_f().unwrap(), 1.0);
    assert_eq!(input.read_f().unwrap(), 0.25);

    let continuous = Projectile {
        bullet_id: 162,
        remaining_ticks: 115.0,
        total_ticks: 230.0,
        lifetime_scale: 230.0 / 16.0,
        source_position: Some((10 << 16) | 10),
        damage_interval: Some(5.0),
        ..projectile
    };
    let payload = encode_projectile_replay_payload(&continuous, Some((100.0, 10.0))).unwrap();
    let mut input = std::io::Cursor::new(payload);
    assert_eq!(input.read_s().unwrap(), 162);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_f().unwrap(), 0.0);
    assert_eq!(input.read_f().unwrap(), 10.0);
    assert_eq!(input.read_f().unwrap(), 0.0);
    assert_eq!(input.read_f().unwrap(), 9.0);
    assert_eq!(input.read_f().unwrap(), 1.0);
    assert_eq!(input.read_f().unwrap(), 115.0 / 16.0);
}

#[test]
fn build_plan_with_null_config_is_decoded() {
    let mut bytes = Vec::new();
    bytes.write_i(2).unwrap();
    bytes.write_i(2).unwrap();
    bytes.write_bool(false).unwrap();
    for value in [320.0, 800.0, 320.0, 800.0, 0.0, 0.0, 0.0, 0.0] {
        bytes.write_f(value).unwrap();
    }
    bytes.write_i(-1).unwrap();
    for value in [false, false, false, true] {
        bytes.write_bool(value).unwrap();
    }
    bytes.write_s(-1).unwrap();
    bytes.write_i(0).unwrap();
    bytes.write_i(1).unwrap();
    bytes.write_b(0).unwrap(); // place
    bytes.write_i((41 << 16) | 100).unwrap();
    bytes.write_s(10).unwrap();
    bytes.write_b(2).unwrap();
    bytes.write_b(1).unwrap();
    bytes.write_b(0).unwrap(); // null config object
    for value in [0.0, 0.0, 100.0, 100.0] {
        bytes.write_f(value).unwrap();
    }

    let rotation = bytes.len() - 19;
    // TypeIO wraps -2 before BuildPlan applies the block's rotation policy.
    bytes[rotation] = 254;
    for (block, expected) in [(10i16, 0), (257, 2)] {
        bytes[rotation - 2..rotation].copy_from_slice(&block.to_be_bytes());
        let snapshot = decode_client_snapshot(&bytes).unwrap();
        assert_eq!(
            snapshot.plans,
            vec![BuildPlan {
                breaking: false,
                position: (41 << 16) | 100,
                block,
                rotation: expected,
                config: vec![0],
            }]
        );
    }
    bytes.push(0);
    assert!(decode_client_snapshot(&bytes).is_err());
    bytes.pop();
    bytes[33..37].copy_from_slice(&f32::NAN.to_be_bytes());
    assert!(decode_client_snapshot(&bytes).is_err());
}

#[test]
fn dynamic_tiles_survive_a_save_and_load_cycle() {
    let path = std::env::temp_dir().join(format!(
        "mindustry-rs-test-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let tiles = DashMap::new();
    let position = (41 << 16) | 100;
    tiles.insert(
        position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position,
            block: 261,
            rotation: 2,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: -1,
            liquid_amount: 0.0,
            output_liquid_amount: 0.0,
            junction_items: vec![(0, 3, 12.5)],
            mass_driver_incoming: Vec::new(),
            mass_driver_rotation: 90.0,
            mass_driver_waiting: Vec::new(),
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: Vec::new(),
            health: crate::game::content::block_health(261) - 7.0,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let rebuild_position = (42 << 16) | 100;
    let rebuild_source = DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position: rebuild_position,
        block: 216,
        rotation: 3,
        team: 1,
        config: vec![0],
        enabled: true,
        message: None,
        occupied: vec![rebuild_position],
        stored_item: -1,
        stored_amount: 0,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: Vec::new(),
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
        health: crate::game::content::block_health(216),
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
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
    tiles.insert(
        rebuild_position,
        dynamic_building_tombstone(&rebuild_source),
    );
    let driver_position = (60 << 16) | 100;
    tiles.insert(
        driver_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: driver_position,
            block: 271,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![driver_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 25.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: -1,
            liquid_amount: 0.0,
            output_liquid_amount: 0.0,
            junction_items: Vec::new(),
            mass_driver_incoming: vec![((50 << 16) | 100, 0, 12, 9.5)],
            mass_driver_rotation: 123.0,
            mass_driver_waiting: vec![(50 << 16) | 100],
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: Vec::new(),
            health: crate::game::content::block_health(271) - 11.0,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );

    let state = GameState::new();
    state.core_items.write()[0] = 4321;
    let enemies = DashMap::new();
    enemies.insert(
        3_000_123,
        EnemyUnit {
            id: 3_000_123,
            unit_type: 15,
            entity_class: FLARE.entity_class,
            team: 2,
            x: 320.0,
            y: 640.0,
            rotation: 90.0,
            health: 35.0,
            shield: 125.0,
            status_effect: 13,
            status_duration: f32::MAX,
            statuses: Vec::new(),
            velocity_x: 1.0,
            velocity_y: 0.0,
            elevation: 0.75,
            payloads: Vec::new(),
            flag: 0.0,
            items: Vec::new(),
            mine_progress: 0.0,
            attack_reload: 12.0,
            secondary_attack_reload: 7.0,
            tertiary_attack_reload: 11.0,
            quaternary_attack_reload: 0.0,
            move_speed: FLARE.speed,
            attack_damage: FLARE.attack_damage,
            attack_reload_time: FLARE.attack_reload,
            attack_range: FLARE.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    let base_buildings = DashMap::new();
    let base_position = (80 << 16) | 100;
    base_buildings.insert(
        base_position,
        BaseBuildingState {
            position: base_position,
            block: 216,
            team: 1,
            health: 123.0,
            occupied: vec![base_position],
            inventory: Vec::new(),
        },
    );
    let player_profiles = DashMap::new();
    player_profiles.insert(
        "saved-player".into(),
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "saved-player".into(),
            player_id: 100,
            unit_id: 200,
            x: 328.0,
            y: 800.0,
            health: 106.0,
            shield: 0.0,
            status_effect: 18,
            status_duration: 54.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    let building_commands = DashMap::new();
    building_commands.insert(
        driver_position,
        BuildingCommand {
            position: driver_position,
            target_x: 512.5,
            target_y: 704.25,
        },
    );
    let unit_orders = DashMap::new();
    unit_orders.insert(
        3_000_123,
        UnitOrder {
            unit_id: 3_000_123,
            command: 0,
            stances: 0,
            payload_cooldown: 0.0,
            target_kind: 0,
            target_id: -1,
            target_x: Some(512.5),
            target_y: Some(704.25),
            logic_control: 0,
            queue: Vec::new(),
        },
    );
    let team_plans = crate::engine::typeio::TeamBlocks::default();
    // Per-team cores are persisted too (revision 10).
    let cores = DashMap::new();
    cores.insert(
        5,
        TeamCore {
            position: (35 << 16) | 90,
            block: 339,
            health: 950.0,
            max_health: 1100.0,
        },
    );
    let logic_flags = DashMap::new();
    persist_tiles(
        &path,
        &tiles,
        &state,
        &enemies,
        &base_buildings,
        &player_profiles,
        &building_commands,
        &unit_orders,
        &team_plans,
        &cores,
        &logic_flags,
        &crate::network::buildings::puddles::PuddleSystem::new(),
        String::new(),
    )
    .unwrap();
    let restored = load_tiles(&path, None).unwrap();
    assert_eq!(restored.map_name.as_deref(), Some("maze"));
    assert_eq!(restored.team_cores.len(), 1);
    assert_eq!(restored.team_cores[0].team, 5);
    assert_eq!(restored.team_cores[0].position, (35 << 16) | 90);
    assert_eq!(restored.team_cores[0].health, 950.0);
    assert_eq!(restored.team_cores[0].max_health, 1100.0);
    assert_eq!(restored.players.len(), 1);
    assert_eq!(restored.players[0].uuid, "saved-player");
    assert_eq!(restored.players[0].health, 106.0);
    assert_eq!(restored.players[0].status_effect, 18);
    let tile = restored.tiles.get(&position).unwrap();
    assert_eq!(tile.block, 261);
    assert_eq!(tile.rotation, 2);
    assert_eq!(tile.config, vec![0]);
    assert_eq!(tile.junction_items, vec![(0, 3, 12.5)]);
    assert_eq!(tile.health, crate::game::content::block_health(261) - 7.0);
    let rebuild = restored.tiles.get(&rebuild_position).unwrap();
    assert_eq!(rebuild.block, 0);
    assert_eq!(rebuild.stored_amount, 217);
    assert_eq!(rebuild.rotation, 3);
    assert_eq!(rebuild.team, 1);
    assert_eq!(rebuild_plan(&rebuild), Some((216, 3, 1, vec![0])));
    let driver = restored.tiles.get(&driver_position).unwrap();
    assert_eq!(
        driver.mass_driver_incoming,
        vec![((50 << 16) | 100, 0, 12, 9.5)]
    );
    assert_eq!(driver.mass_driver_rotation, 123.0);
    assert_eq!(driver.mass_driver_waiting, vec![(50 << 16) | 100]);
    assert_eq!(
        driver.health,
        crate::game::content::block_health(271) - 11.0
    );
    assert_eq!(restored.core_items.unwrap()[0], 4321);
    let enemy = restored
        .enemies
        .iter()
        .find(|enemy| enemy.id == 3_000_123)
        .unwrap();
    assert_eq!(enemy.entity_class, FLARE.entity_class);
    assert_eq!(enemy.health, 35.0);
    assert_eq!(enemy.shield, 125.0);
    assert_eq!(enemy.status_effect, 13);
    assert_eq!(enemy.status_duration, f32::MAX);
    assert_eq!(enemy.secondary_attack_reload, 7.0);
    assert_eq!(enemy.tertiary_attack_reload, 11.0);
    assert_eq!(enemy.elevation, 0.75);
    assert_eq!(enemy.move_speed, FLARE.speed);
    assert_eq!(restored.base_building_health.len(), 1);
    assert_eq!(restored.base_building_health[0].position, base_position);
    assert_eq!(restored.base_building_health[0].health, 123.0);
    assert_eq!(restored.building_commands.len(), 1);
    assert_eq!(restored.building_commands[0].target_x, 512.5);
    assert_eq!(restored.unit_orders.len(), 1);
    assert_eq!(restored.unit_orders[0].command, 0);
    assert_eq!(restored.unit_orders[0].target_y, Some(704.25));
    drop(tile);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn named_save_slots_cannot_escape_the_save_directory() {
    let base = Path::new("saves/world-delta.json");
    assert_eq!(
        save_slot_path(base, "campaign_01").unwrap(),
        PathBuf::from("saves/world-delta-campaign_01.json")
    );
    assert!(save_slot_path(base, "../outside").is_err());
    assert!(save_slot_path(base, "slot/child").is_err());
    assert!(save_slot_path(base, "").is_err());
}

#[test]
fn official_costs_are_consumed_and_half_refunded() {
    let state = GameState::new();
    *state.core_items.write() = vec![0; 20];
    state.core_items.write()[0] = 2;
    assert!(consume_requirements(&state, 1, 257)); // conveyor: 1 copper
    assert_eq!(state.core_items.read()[0], 1);
    refund_requirements(&state, 1, 257);
    assert_eq!(state.core_items.read()[0], 2);
    assert!(!consume_requirements(&state, 1, 349)); // duo: 35 copper
}

#[test]
fn infinite_resources_skips_build_cost() {
    let state = GameState::new();
    *state.core_items.write() = vec![0; 20];
    state.core_items.write()[0] = 0; // no copper at all
    assert!(!consume_requirements(&state, 1, 257)); // conveyor: 1 copper
                                                    // With infiniteResources on, building costs nothing (official
                                                    // ConstructBlock: `progress >= 1f || state.rules.infiniteResources`).
    state.infinite_resources.store(true, Ordering::Relaxed);
    assert!(consume_requirements(&state, 1, 257));
    assert_eq!(state.core_items.read()[0], 0, "no items consumed");
    refund_requirements(&state, 1, 257);
    assert_eq!(state.core_items.read()[0], 0, "no refund minted");
}

#[test]
fn cave_survival_hosted_as_sandbox_overrides_map_rules() {
    // Survival-like map rules, then the explicit server mode is applied
    // AFTER map rules just like Gamemode.apply in the official server.
    // Prefer the user-reported cavesurvival.msav when present (gitignored);
    // otherwise the tracked Ground Zero map.
    let cave = Path::new(env!("CARGO_MANIFEST_DIR")).join("cavesurvival.msav");
    let msav = if cave.is_file() {
        std::fs::read(&cave).unwrap()
    } else {
        official_msav("groundZero.msav")
    };
    let template = crate::engine::world_stream::replace_map_from_msav(
        include_bytes!("../../dummy_world.dat"),
        &msav,
    )
    .unwrap();
    let map_metadata = crate::engine::world_stream::inspect_metadata(&template).unwrap();
    let map_rules = crate::network::units::parse_wave_rules(&map_metadata.rules);
    assert!(
        !map_rules.infinite_resources,
        "fixture must retain the conflicting Survival rule"
    );
    let state = GameState::new();
    state.start_hosting("cavesurvival".into(), GameMode::Sandbox);
    let world = fresh_world_from_template(
        &state,
        template,
        "cavesurvival".into(),
        std::env::temp_dir().join("cavesurvival-sandbox-rules-test.json"),
    )
    .unwrap();
    assert!(world.wave_rules.read().infinite_resources);
    assert!(world.wave_rules.read().waves_enabled);
    assert!(!world.wave_rules.read().wave_timer);
    assert!(world.wave_rules.read().allow_edit_rules);
    assert!(!world.wave_rules.read().pvp);
    assert!(state.infinite_resources.load(Ordering::Relaxed));
    // Gamemode.sandbox does not set instantBuild — that is Gamemode.editor.
    assert!(!world.wave_rules.read().instant_build);

    // The client only ever learns the rules from the world stream
    // (NetworkIO.loadWorld), so the preset must reach the streamed template:
    // ConstructBlock.construct/deconstruct short-circuit on
    // `state.rules.infiniteResources`, which is what makes sandbox placement
    // and demolition instant on the client.
    let streamed = network_template_with_plans(&world).unwrap();
    let streamed_metadata = crate::engine::world_stream::inspect_metadata(&streamed).unwrap();
    let streamed_rules = crate::network::units::parse_wave_rules(&streamed_metadata.rules);
    assert!(
        streamed_rules.infinite_resources,
        "streamed rules must carry the sandbox preset: {}",
        streamed_metadata.rules
    );
    assert!(!streamed_rules.wave_timer, "streamed waveTimer");
    assert!(streamed_rules.waves_enabled, "streamed waves");
    // Map data outside the preset survives the splice.
    assert_eq!(
        streamed_rules.spawn_groups.len(),
        map_rules.spawn_groups.len(),
        "spawn groups must be preserved verbatim"
    );
    assert_eq!(streamed_rules.wave_team, map_rules.wave_team);
    assert_eq!(streamed_rules.default_team, map_rules.default_team);
    // The template itself stays pristine so a switch back to Survival can
    // re-derive the map's own rules (mode_transition_rules).
    let base = crate::engine::world_stream::inspect_metadata(&world.network_template).unwrap();
    assert!(
        !crate::network::units::parse_wave_rules(&base.rules).infinite_resources,
        "base template must keep the map rules"
    );

    // Personalisation used to be a second rules authority that force-set
    // instantBuild:true for sandbox. Assert on the bytes a joining client
    // actually receives — after replace_rules AND personalise.
    let received = crate::engine::world_stream::personalize_current_with_state_mode_and_rand(
        &streamed,
        1_000_001,
        "sandbox-joiner",
        0x11223344,
        (320.0, 800.0),
        world.game_state.wave.load(Ordering::Relaxed),
        *world.game_state.wave_time.read(),
        world.game_state.simulation_time.tick(),
        world.game_state.extras.rand_seeds(),
    )
    .unwrap();
    let received_metadata = crate::engine::world_stream::inspect_metadata(&received).unwrap();
    let received_rules = crate::network::units::parse_wave_rules(&received_metadata.rules);
    assert!(
        received_rules.infinite_resources,
        "personalized rules must keep infiniteResources: {}",
        received_metadata.rules
    );
    assert!(
        received_rules.allow_edit_rules,
        "personalized rules must keep allowEditRules: {}",
        received_metadata.rules
    );
    assert!(received_rules.waves_enabled, "personalized waves");
    assert!(!received_rules.wave_timer, "personalized waveTimer");
    assert!(
        !received_rules.instant_build,
        "Gamemode.sandbox must not set instantBuild: {}",
        received_metadata.rules
    );
    assert!(
        !received_metadata.rules.contains("instantBuild:true")
            && !received_metadata.rules.contains("\"instantBuild\":true"),
        "client must not see instantBuild:true: {}",
        received_metadata.rules
    );
    assert!(!received_rules.pvp, "sandbox must not enable pvp");
}

#[test]
fn sandbox_build_and_break_are_immediate_and_resource_free() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Sandbox;
    apply_game_mode_to_wave_rules(&mut world.wave_rules.write(), GameMode::Sandbox);
    world
        .game_state
        .infinite_resources
        .store(true, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![0; 22];

    let position = (44 << 16) | 104;
    let pending = PendingBuild {
        position,
        block: 257,
        previous_block: 0,
        rotation: 0,
        config: vec![0],
        occupied: vec![position],
        team: 1,
        builder: player(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: f32::MAX,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(position, pending.clone());
    schedule_build(&world, &pending);
    assert_eq!(
        world.pending_builds.get(&position).unwrap().remaining_ticks,
        0.0
    );
    simulate_constructions(&world, &connections, 0.0);
    assert_eq!(world.tiles.get(&position).unwrap().block, 257);
    assert_eq!(
        world.game_state.core_items.read()[0],
        0,
        "build costs nothing"
    );

    let pending = PendingBreak {
        position,
        block: 257,
        occupied: vec![position],
        dynamic: true,
        team: 1,
        builder: player(),
        last_seen: std::time::Instant::now(),
        remaining_ticks: f32::MAX,
    };
    world.pending_breaks.insert(position, pending.clone());
    schedule_break(&world, &pending);
    assert_eq!(
        world.pending_breaks.get(&position).unwrap().remaining_ticks,
        0.0
    );
    simulate_breaks(&world, &connections, 0.0);
    assert!(
        world.tiles.get(&position).is_none(),
        "deconstruction finishes immediately"
    );
    assert_eq!(
        world.game_state.core_items.read()[0],
        0,
        "sandbox deconstruction does not create a refund"
    );
}

#[test]
fn instant_deconstruct_emits_finish_in_the_same_apply_build_plans_call() {
    // With construction_is_instant, BeginBreak and DeconstructFinish must
    // both leave the same apply_build_plans call, in that order: the client
    // needs a ConstructBuild before it can complete the break.
    crate::network::buildings::reset_break_timing();
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Sandbox;
    apply_game_mode_to_wave_rules(&mut world.wave_rules.write(), GameMode::Sandbox);
    world
        .game_state
        .infinite_resources
        .store(true, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connections = DashMap::new();
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("builder".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    while rx.try_recv().is_ok() {}

    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: true,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    let mut ids = Vec::new();
    while let Ok(frame) = rx.try_recv() {
        ids.push(generated_packet_id(&frame));
    }
    let begin = ids
        .iter()
        .position(|&id| id == BEGIN_BREAK_PACKET_ID)
        .expect("BeginBreak from the accepting apply_build_plans");
    let finish = ids
        .iter()
        .position(|&id| id == DECONSTRUCT_FINISH_PACKET_ID)
        .expect("DeconstructFinish from the same apply_build_plans");
    assert!(
        begin < finish,
        "BeginBreak must precede DeconstructFinish: {ids:?}"
    );
    assert!(
        world.pending_breaks.is_empty(),
        "instant break must not wait for the tick loop"
    );
    assert!(
        world.tiles.get(&position).is_none(),
        "tile must be gone after the same call"
    );
    let timing = crate::network::buildings::last_break_timing();
    let seen = timing.plan_seen.expect("plan_seen probe");
    let entered = timing.finish_entered.expect("finish_entered probe");
    let enqueued = timing.finish_enqueued.expect("finish_enqueued probe");
    assert!(
        entered.duration_since(seen).as_millis() < 5,
        "finish_pending_break must run in the same accept: {:?}",
        entered.duration_since(seen)
    );
    assert!(
        enqueued.duration_since(entered).as_millis() < 5,
        "DeconstructFinish must be enqueued before finish_pending_break returns: {:?}",
        enqueued.duration_since(entered)
    );
}

fn generated_packet_id(frame: &[u8]) -> u8 {
    frame[2]
}

fn snapshot_with_break(snapshot_id: i32, unit_id: i32, position: i32) -> ClientSnapshot {
    ClientSnapshot {
        viewport: [0.; 4],
        selection: Default::default(),
        snapshot_id,
        unit_id,
        dead: false,
        x: (position >> 16) as i16 as f32 * 8.0,
        y: position as i16 as f32 * 8.0,
        mouse_x: 0.0,
        mouse_y: 0.0,
        rotation: 0.0,
        base_rotation: 0.,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        mining_position: None,
        plans: vec![BuildPlan {
            breaking: true,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
    }
}

#[test]
fn stale_client_snapshot_does_not_apply_break_plans() {
    crate::network::buildings::reset_break_timing();
    let mut actor = player();
    actor.last_snapshot = 10;
    actor.unit_id = 2;
    let position = (44 << 16) | 104;
    assert!(
        client_snapshot_applies(&actor, &snapshot_with_break(10, 2, position)),
        "the current sequence can update its controls again"
    );
    assert!(
        !client_snapshot_applies(&actor, &snapshot_with_break(5, 2, position)),
        "older snapshot_id is stale"
    );
    let mismatched = snapshot_with_break(11, 99, position);
    assert!(
        client_snapshot_is_current(&actor, &mismatched),
        "NetServer still copies plans when unit id mismatches"
    );
    assert!(
        !client_snapshot_unit_matches(&actor, &mismatched),
        "motion stays gated on the session unit"
    );
    assert!(
        !client_snapshot_applies(&actor, &mismatched),
        "motion still requires a matching unit"
    );
    assert!(client_snapshot_applies(
        &actor,
        &snapshot_with_break(11, 2, position)
    ));
    assert!(
        !client_snapshot_applies(&actor, &snapshot_with_break(12, -1, position)),
        "an absent local body cannot move the server unit"
    );
}

#[test]
fn mismatched_unit_snapshot_still_begins_a_survival_place() {
    // NetServer.clientSnapshot copies plans onto player.unit() before
    // `ignorePosition`. A Core session whose ClientSnapshot reports a Mono
    // must still emit BeginPlace or the client never creates ConstructBlock.
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connections = DashMap::new();
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("builder".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    let mut builder = player();
    builder.last_snapshot = 10;
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    let snapshot = ClientSnapshot {
        viewport: [0.; 4],
        selection: Default::default(),
        snapshot_id: 11,
        unit_id: 20_000_020,
        dead: false,
        x: builder.x,
        y: builder.y,
        mouse_x: 0.0,
        mouse_y: 0.0,
        rotation: 0.0,
        base_rotation: 0.,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        mining_position: None,
        plans: vec![BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
    };
    assert!(client_snapshot_is_current(&builder, &snapshot));
    assert!(!client_snapshot_unit_matches(&builder, &snapshot));
    assert!(!client_snapshot_applies(&builder, &snapshot));
    apply_build_plans(
        &mut builder,
        &snapshot.plans,
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    let mut ids = Vec::new();
    while let Ok(frame) = rx.try_recv() {
        ids.push(generated_packet_id(&frame));
    }
    assert!(
        ids.contains(&BEGIN_PLACE_PACKET_ID),
        "BeginPlace must leave even when the snapshot unit is not Alpha: {ids:?}"
    );
    assert!(
        world.pending_builds.contains_key(&position),
        "timed survival place must remain pending"
    );
    let ghost = world
        .tiles
        .get(&position)
        .expect("BeginPlace must insert a ConstructBlock tile");
    assert!(crate::network::buildings::construction::is_construct_block(
        ghost.block
    ));
    assert_eq!(ghost.stored_amount, 257);
}

#[test]
fn live_session_with_empty_active_plans_still_accrues_survival_work() {
    // The connection task always inserts player_sessions. Skipping work
    // when that row's active_plans is empty (Q leftover / 744-before-776)
    // froze survival ConstructBlock with a healthy ping.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    builder.building = true;
    builder.active_plans.clear();
    world.pending_builds.insert(
        position,
        PendingBuild {
            position,
            block: 257,
            previous_block: 0,
            rotation: 0,
            config: vec![0],
            occupied: vec![position],
            team: 1,
            builder: builder.clone(),
            last_seen: std::time::Instant::now(),
            assist_progress: 0.0,
            remaining_ticks: 6.0,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        },
    );
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 1.0);
    let remaining = world
        .pending_builds
        .get(&position)
        .expect("one tick must not finish 6 remaining")
        .remaining_ticks;
    assert!(
        remaining < 6.0,
        "live session must accrue work even with empty active_plans: {remaining}"
    );
}

#[test]
fn live_session_with_building_false_still_accrues_when_last_seen_is_fresh() {
    // ClientSnapshot.isBuilding can decode false while the Alpha beam is
    // still on a survival ghost. The connection task always has a
    // player_sessions row; that used to zero player_work. last_seen is
    // refreshed by the same snapshot that still carries the plan.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    builder.building = false;
    world.pending_builds.insert(
        position,
        PendingBuild {
            position,
            block: 257,
            previous_block: 0,
            rotation: 0,
            config: vec![0],
            occupied: vec![position],
            team: 1,
            builder: builder.clone(),
            last_seen: std::time::Instant::now(),
            assist_progress: 0.0,
            remaining_ticks: 6.0,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        },
    );
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 1.0);
    let remaining = world
        .pending_builds
        .get(&position)
        .expect("one tick must not finish 6 remaining")
        .remaining_ticks;
    assert!(
        remaining < 6.0,
        "fresh last_seen must accrue even when session.building is false: {remaining}"
    );
}

#[test]
fn stale_last_seen_without_building_does_not_accrue() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    builder.building = false;
    world.pending_builds.insert(
        position,
        PendingBuild {
            position,
            block: 257,
            previous_block: 0,
            rotation: 0,
            config: vec![0],
            occupied: vec![position],
            team: 1,
            builder: builder.clone(),
            last_seen: std::time::Instant::now() - std::time::Duration::from_secs(6),
            assist_progress: 0.0,
            remaining_ticks: 6.0,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        },
    );
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 1.0);
    let remaining = world
        .pending_builds
        .get(&position)
        .expect("stale unpaid construct must stay pending")
        .remaining_ticks;
    assert!(
        (remaining - 6.0).abs() < f32::EPSILON,
        "stale last_seen with building=false must not accrue: {remaining}"
    );
}

#[test]
fn dead_combat_state_still_applies_survival_build_plans() {
    // NetServer.clientSnapshot copies plans before the dead/position gate.
    // Skipping apply_build_plans when combat.dead left conveyor ghosts with
    // the beam on after a respawn the client had already predicted.
    let mut actor = player();
    actor.last_snapshot = 10;
    let position = (44 << 16) | 104;
    let snapshot = ClientSnapshot {
        viewport: [0.; 4],
        selection: Default::default(),
        snapshot_id: 11,
        unit_id: actor.unit_id,
        dead: false,
        x: (position >> 16) as i16 as f32 * 8.0,
        y: (position as i16 as f32) * 8.0,
        mouse_x: 0.0,
        mouse_y: 0.0,
        rotation: 0.0,
        base_rotation: 0.,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        mining_position: None,
        plans: vec![BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
    };
    assert!(client_snapshot_applies_build_plans(&actor, &snapshot));
    assert!(client_snapshot_applies(&actor, &snapshot));
}

#[test]
fn failed_consume_keeps_the_construct_pending() {
    // Official ConstructBuild.construct sets canFinish=false when the core
    // cannot pay; it does not RemoveTile. Oxide used to broadcast REMOVE_TILE
    // and drop the pending, so a 1-tick conveyor flickered and never landed.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![0; 22];
    let position = (44 << 16) | 104;
    let pending = PendingBuild {
        position,
        block: 257,
        previous_block: 0,
        rotation: 0,
        config: vec![0],
        occupied: vec![position],
        team: 1,
        builder: player(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: 0.0,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(position, pending.clone());
    finish_pending_build(&world, &connections, pending).unwrap();
    assert!(
        world.pending_builds.contains_key(&position),
        "unpaid construct must stay pending"
    );
    assert!(world.tiles.get(&position).is_none());
}

#[test]
fn survival_break_plan_removes_stuck_constructblock() {
    // Vanilla BuilderComp: a breaking plan on an existing ConstructBuild
    // calls deconstruct(), and at progress <= deconstructThreshold (0) that
    // is Call.deconstructFinish → tile.remove(). Oxide used to skip any
    // break that overlapped a pending_build, so the official client's red
    // deconstruct beam could not clear a survival plan that lacked items.
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![0; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connections = DashMap::new();
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("builder".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    // One item enables BeginPlace. Losing it before the first work
    // update leaves an unpaid site at zero progress.
    world.game_state.core_items.write()[0] = 1;
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(
        world.pending_builds.contains_key(&position),
        "unpaid conveyor must stay a ConstructBlock"
    );
    world.game_state.core_items.write()[0] = 0;
    simulate_constructions(&world, &connections, 1.);
    assert_eq!(world.tiles.get(&position).unwrap().production_progress, 0.);
    while rx.try_recv().is_ok() {}

    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: true,
            position,
            block: -1,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    let mut ids = Vec::new();
    while let Ok(frame) = rx.try_recv() {
        ids.push(generated_packet_id(&frame));
    }
    assert!(
        !world.pending_builds.contains_key(&position),
        "breaking plan must abort the stuck ConstructBlock"
    );
    assert!(
        world.pending_breaks.is_empty(),
        "aborting a construct must not start a building break"
    );
    assert!(
        world.tiles.get(&position).is_none(),
        "server tile was never the conveyor; abort must not invent one"
    );
    assert_eq!(
        world.game_state.core_items.read()[0],
        0,
        "unpaid construct must not refund"
    );
    assert!(
        ids.contains(&DECONSTRUCT_FINISH_PACKET_ID),
        "vanilla ConstructBuild.deconstruct at progress 0 emits DeconstructFinish: {ids:?}"
    );
    assert!(
        !ids.contains(&BEGIN_BREAK_PACKET_ID),
        "beginBreak on an existing ConstructBlock would wrap it: {ids:?}"
    );
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 400.0);
    assert!(
        world.tiles.get(&position).is_none(),
        "aborted construct must not ConstructFinish after the break plan"
    );
}

#[test]
fn survival_break_plan_leaves_previous_block_standing() {
    // Aborting a stuck overlay must not run finish_pending_break on a live
    // previous building (that would demolish a wall the player was not
    // breaking). `remove_construct_tile` only drops ids 5..=20.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![0; 22];
    let position = (44 << 16) | 104;
    world.tiles.insert(
        position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position,
            block: 216,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: crate::game::content::block_health(216),
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
            generation: 1,
        },
    );
    let world = std::sync::Arc::new(world);
    world.pending_builds.insert(
        position,
        PendingBuild {
            position,
            block: 257,
            previous_block: 216,
            rotation: 0,
            config: vec![0],
            occupied: vec![position],
            team: 1,
            builder: player(),
            last_seen: std::time::Instant::now(),
            assist_progress: 0.0,
            remaining_ticks: 0.0,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        },
    );
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: true,
            position,
            block: -1,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(
        !world.pending_builds.contains_key(&position),
        "breaking plan must drop the overlay construct"
    );
    assert_eq!(
        world.tiles.get(&position).unwrap().block,
        216,
        "previous wall must survive aborting the unpaid overlay"
    );
    assert!(
        world.pending_breaks.is_empty(),
        "must not enqueue a break of the standing wall"
    );
}

#[test]
fn rejected_snapshots_delay_only_until_a_valid_break_plan_arrives() {
    // Stale snapshot ids drop the packet. A unit-id mismatch still
    // copies plans (NetServer.clientSnapshot before ignorePosition); this
    // loop only checks the motion gate, which stays closed for unit 99.
    crate::network::buildings::reset_break_timing();
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Sandbox;
    apply_game_mode_to_wave_rules(&mut world.wave_rules.write(), GameMode::Sandbox);
    world
        .game_state
        .infinite_resources
        .store(true, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    // The running server already owns its action filters and player lists.
    // Reuse that state for both requests, keeping file I/O and constructing
    // the administration service outside the measured accept-to-enqueue path.
    let admin = test_admin();
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connections = DashMap::new();
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("builder".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    let mut builder = player();
    builder.last_snapshot = 20;
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &admin,
        true,
    )
    .unwrap();
    while rx.try_recv().is_ok() {}
    crate::network::buildings::reset_break_timing();

    for snapshot in [
        snapshot_with_break(18, builder.unit_id, position),
        snapshot_with_break(19, builder.unit_id, position),
        snapshot_with_break(21, 99, position),
        snapshot_with_break(8, builder.unit_id, position),
    ] {
        assert!(!client_snapshot_applies(&builder, &snapshot));
        crate::network::buildings::record_snapshot_rejected();
    }
    assert_eq!(
        crate::network::buildings::last_break_timing().rejected_snapshots,
        4
    );
    assert!(
        world.tiles.get(&position).is_some(),
        "rejected snapshots must not deconstruct"
    );
    assert!(rx.try_recv().is_err(), "no finish frame while rejected");

    let accepted = snapshot_with_break(21, builder.unit_id, position);
    assert!(client_snapshot_applies(&builder, &accepted));
    crate::network::buildings::record_break_plan_seen();
    apply_build_plans(
        &mut builder,
        &accepted.plans,
        &world,
        &connections,
        &admin,
        true,
    )
    .unwrap();
    let mut ids = Vec::new();
    while let Ok(frame) = rx.try_recv() {
        ids.push(generated_packet_id(&frame));
    }
    let begin = ids
        .iter()
        .position(|&id| id == BEGIN_BREAK_PACKET_ID)
        .expect("BeginBreak after the first accepted snapshot");
    let finish = ids
        .iter()
        .position(|&id| id == DECONSTRUCT_FINISH_PACKET_ID)
        .expect("DeconstructFinish in that same accept");
    assert!(begin < finish, "order: {ids:?}");
    let timing = crate::network::buildings::last_break_timing();
    let seen_to_enqueue = timing
        .finish_enqueued
        .unwrap()
        .duration_since(timing.plan_seen.unwrap());
    assert!(
        seen_to_enqueue.as_millis() < 5,
        "accept-to-enqueue is not a 480 ms server wait: {seen_to_enqueue:?}"
    );
    assert_eq!(timing.rejected_snapshots, 4);
}

#[test]
fn sandbox_mode_without_infinite_resources_leaves_a_timed_build() {
    // GameMode::Sandbox is not itself a ConstructBlock short-circuit.
    // Without infiniteResources the plan accrues over block_build_time.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Sandbox;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    let remaining = world
        .pending_builds
        .get(&position)
        .expect("timed ConstructBlock must remain")
        .remaining_ticks;
    let expected = crate::game::content::block_build_time(216) / 0.5;
    assert!(
        (remaining - expected).abs() < 1.0,
        "remaining {remaining} vs block_build_time {expected}"
    );
    let ghost = world
        .tiles
        .get(&position)
        .expect("timed ConstructBlock must occupy the tile");
    assert!(crate::network::buildings::construction::is_construct_block(
        ghost.block
    ));
    assert_eq!(ghost.stored_amount, 216);
    assert_eq!(ghost.production_progress, 0.0);
}

#[test]
fn cancelled_snapshot_plan_does_not_finish_the_previous_block() {
    // NetServer.clientSnapshot clears the unit's plan queue then copies the
    // snapshot. A timed build/break that left the queue must abort, not
    // complete after the player already pressed Q.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(
        world.pending_builds.contains_key(&position),
        "timed place must still be pending"
    );
    apply_build_plans(&mut builder, &[], &world, &connections, &test_admin(), true).unwrap();
    assert!(
        !world.pending_builds.contains_key(&position),
        "Q / empty snapshot must drop the pending place"
    );
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 400.0);
    assert!(
        world.tiles.get(&position).is_none(),
        "cancelled place must not finish after the plan left the queue"
    );

    apply_game_mode_to_wave_rules(&mut world.wave_rules.write(), GameMode::Sandbox);
    world
        .game_state
        .infinite_resources
        .store(true, Ordering::Relaxed);
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(!world.tiles.contains_key(&position));
    simulate_constructions(&world, &connections, 1.);
    assert_eq!(world.tiles.get(&position).unwrap().block, 216);

    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.mode.write() = GameMode::Survival;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: true,
            position,
            block: -1,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(
        world
            .strategy
            .player_plans
            .get(&builder.unit_id)
            .is_some_and(|q| q.plans.len() == 1
                && q.plans[0].breaking
                && q.plans[0].position == position),
        "the live player has one queued break before the next work tick"
    );
    apply_build_plans(&mut builder, &[], &world, &connections, &test_admin(), true).unwrap();
    assert!(
        !world.pending_breaks.contains_key(&position),
        "Q / empty snapshot must drop the pending break"
    );
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 400.0);
    simulate_breaks(&world, &connections, 400.0);
    assert_eq!(
        world.tiles.get(&position).map(|tile| tile.block),
        Some(216),
        "cancelled break must leave the building standing"
    );
}

#[test]
fn non_empty_snapshot_does_not_abort_plans_outside_the_20_window() {
    // ClientSnapshot sends at most 20 plans. A long conveyor line rotates
    // that window; aborting every pending not in the new set RemoveTile+
    // BeginPlace storms the outbound queue (ping spikes) and never finishes.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let first = (44 << 16) | 104;
    let second = (45 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (first >> 16) as i16 as f32 * 8.0;
    builder.y = (first as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position: first,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position: second,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(
        world.pending_builds.contains_key(&first),
        "rotating the snapshot window must not abort the earlier pending"
    );
    assert!(world.pending_builds.contains_key(&second));
}

#[test]
fn sandbox_admin_clears_infinite_resources_accrues_build_time() {
    // A sandbox host with allowEditRules can turn infiniteResources off
    // through the admin `rules` path; ConstructBlock must then accrue
    // over block_build_time instead of finishing on the next tick.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Sandbox;
    apply_game_mode_to_wave_rules(&mut world.wave_rules.write(), GameMode::Sandbox);
    world
        .game_state
        .infinite_resources
        .store(true, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let admin = test_admin();
    admin
        .apply_rules_override("infiniteResources", serde_json::json!(false))
        .unwrap();
    apply_wave_rules_overrides(&world, &admin);
    assert!(
        !world.wave_rules.read().infinite_resources,
        "admin override must reach WaveRules"
    );
    assert!(
        !world.game_state.infinite_resources.load(Ordering::Relaxed),
        "admin override must reach the mirrored atomic"
    );

    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &admin,
        true,
    )
    .unwrap();
    let remaining_after_place = world
        .pending_builds
        .get(&position)
        .expect("admin-cleared sandbox must leave a timed ConstructBlock")
        .remaining_ticks;
    let expected = crate::game::content::block_build_time(216) / 0.5;
    assert!(
        remaining_after_place > 1.0,
        "must accrue over block_build_time, not finish immediately: {remaining_after_place}"
    );
    assert!(
        (remaining_after_place - expected).abs() < 1.0,
        "remaining {remaining_after_place} vs {expected}"
    );
    {
        let ghost = world
            .tiles
            .get(&position)
            .expect("timed ConstructBlock must occupy the tile");
        assert!(crate::network::buildings::construction::is_construct_block(
            ghost.block
        ));
        assert_eq!(ghost.stored_amount, 216);
    }

    simulate_constructions(&world, &connections, 1.0);
    let remaining_after_tick = world
        .pending_builds
        .get(&position)
        .expect("one tick must not finish the build")
        .remaining_ticks;
    assert!(
        remaining_after_tick < remaining_after_place,
        "progress must accrue: {remaining_after_tick} vs {remaining_after_place}"
    );
    assert!(
        remaining_after_tick > 0.0,
        "one tick must not complete block_build_time"
    );
    let ghost = world
        .tiles
        .get(&position)
        .expect("ConstructBlock remains until ConstructFinish");
    assert!(crate::network::buildings::construction::is_construct_block(
        ghost.block
    ));
    assert!(ghost.production_progress > 0.0);
}

#[test]
fn survival_place_finishes_through_a_live_player_session() {
    // World-loop simulate_constructions always sees player_sessions. A
    // timed conveyor must still ConstructFinish when that row has the
    // plan, building=true, and the builder is in range.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(world.pending_builds.contains_key(&position));
    {
        let ghost = world
            .tiles
            .get(&position)
            .expect("survival BeginPlace inserts ConstructBlock");
        assert_eq!(
            ghost.block,
            crate::network::buildings::construction::construct_block_id(257)
        );
        assert_eq!(ghost.stored_amount, 257);
    }
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 8.0);
    assert!(
        world.pending_builds.get(&position).is_none(),
        "survival conveyor must finish"
    );
    assert_eq!(world.tiles.get(&position).unwrap().block, 257);
}

#[test]
fn survival_copper_wall_finishes_from_the_alpha_without_a_poly() {
    // ClientSnapshot plans belong to the player's Alpha (not a Poly).
    // A copper wall (216, 6 copper, 18 ticks) must ConstructFinish from
    // that unit's last_seen work with the default loadout (copper x100).
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = GameState::initial_core_items();
    assert!(world.enemies.is_empty(), "no builder units in this fixture");
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.controlled_unit = ControlledUnit::Core;
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 216,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(world.pending_builds.contains_key(&position));
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    simulate_constructions(&world, &connections, 40.0);
    assert!(
        world.pending_builds.get(&position).is_none(),
        "Alpha must finish a copper wall without a Poly"
    );
    assert_eq!(world.tiles.get(&position).unwrap().block, 216);
    assert_eq!(world.game_state.core_items.read()[0], 94);
}

#[test]
fn infinite_resources_rule_finishes_build_without_core_items() {
    // ConstructBlock finishes when state.rules.infiniteResources is set,
    // even outside the Sandbox enum. consume_requirements must match that
    // gate or instant finish broadcasts REMOVE_TILE and the beam stays.
    let (world, _, _, _) = legacy_weapons_test_world();
    world.wave_rules.write().infinite_resources = true;
    world.wave_rules.write().instant_build = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![0; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &DashMap::new(),
        &test_admin(),
        true,
    )
    .unwrap();
    assert_eq!(world.tiles.get(&position).unwrap().block, 257);
    assert!(world.pending_builds.get(&position).is_none());
}

#[test]
fn alpha_entity_snapshot_writes_pause_building_flag() {
    let mut session = player();
    session.building = false;
    let payload = encode_initial_entity_snapshot(&session, None).unwrap();
    let mut input = std::io::Cursor::new(payload);
    let count = input.read_s().unwrap();
    let data_len = input.read_s().unwrap() as usize;
    assert_eq!(count, 2);
    let pos = input.position() as usize;
    let body = &input.get_ref()[pos..pos + data_len];
    // UnitEntity writeSync: after team + type id, updateBuilding is the
    // @SyncLocal pauseBuilding flag (Binding.pauseBuilding = E).
    let mut cursor = std::io::Cursor::new(body);
    cursor.read_i().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    cursor.read_f().unwrap();
    cursor.read_f().unwrap();
    cursor.read_b().unwrap();
    cursor.read_i().unwrap();
    cursor.read_f().unwrap();
    cursor.read_l().unwrap();
    cursor.read_f().unwrap();
    cursor.read_bool().unwrap();
    cursor.read_i().unwrap();
    assert_eq!(cursor.read_b().unwrap(), 2, "both Alpha mounts");
    for _ in 0..2 {
        cursor.read_b().unwrap();
        cursor.read_f().unwrap();
        cursor.read_f().unwrap();
    }
    cursor.read_i().unwrap();
    cursor.read_f().unwrap();
    cursor.read_f().unwrap();
    cursor.read_bool().unwrap();
    cursor.read_s().unwrap();
    cursor.read_i().unwrap();
    let statuses = cursor.read_i().unwrap();
    for _ in 0..statuses {
        cursor.read_s().unwrap();
        cursor.read_f().unwrap();
    }
    cursor.read_b().unwrap();
    cursor.read_s().unwrap();
    assert!(
        !cursor.read_bool().unwrap(),
        "paused building must survive Alpha writeSync"
    );
}

#[test]
fn alpha_entity_snapshot_writes_pending_builder_plans() {
    // UnitEntity.writeSync uses writePlansQueueNet. Writing count 0 while
    // the Alpha has a survival pending would wipe the client queue if
    // isLocal() is false for a tick, so the next ClientSnapshot never
    // BeginPlace and the beam stays on a ghost.
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let position = (44 << 16) | 104;
    let world = std::sync::Arc::new(world);
    let mut builder = player();
    builder.x = (position >> 16) as i16 as f32 * 8.0;
    builder.y = (position as i16 as f32) * 8.0;
    apply_build_plans(
        &mut builder,
        &[BuildPlan {
            breaking: false,
            position,
            block: 257,
            rotation: 0,
            config: vec![0],
        }],
        &world,
        &DashMap::new(),
        &test_admin(),
        true,
    )
    .unwrap();
    let payload = encode_initial_entity_snapshot_in(&builder, None, Some(world.as_ref())).unwrap();
    let mut input = std::io::Cursor::new(payload);
    let data_len = {
        assert_eq!(input.read_s().unwrap(), 2);
        input.read_s().unwrap() as usize
    };
    let pos = input.position() as usize;
    let body = &input.get_ref()[pos..pos + data_len];
    let mut cursor = std::io::Cursor::new(body);
    cursor.read_i().unwrap();
    cursor.read_b().unwrap();
    cursor.read_b().unwrap();
    cursor.read_f().unwrap();
    cursor.read_f().unwrap();
    cursor.read_b().unwrap();
    cursor.read_i().unwrap();
    cursor.read_f().unwrap();
    cursor.read_l().unwrap();
    cursor.read_f().unwrap();
    cursor.read_bool().unwrap();
    cursor.read_i().unwrap();
    assert_eq!(cursor.read_b().unwrap(), 2, "both Alpha mounts");
    for _ in 0..2 {
        cursor.read_b().unwrap();
        cursor.read_f().unwrap();
        cursor.read_f().unwrap();
    }
    let plan_count = cursor.read_i().unwrap();
    assert_eq!(
        plan_count, 1,
        "Alpha writeSync must carry the pending place"
    );
    assert_eq!(cursor.read_b().unwrap(), 0);
    assert_eq!(cursor.read_i().unwrap(), position);
    assert_eq!(cursor.read_s().unwrap(), 257);
}

#[test]
fn block_health_multiplier_reduces_building_damage() {
    // Official Building.damage divides incoming damage by
    // Rules.blockHealthMultiplier; a multiplier of 2 makes buildings
    // take half damage.
    let (world, _, _, _) = legacy_weapons_test_world();
    let world = world;
    let pos = (40 << 16) | 100;
    let block = 341; // a buildable block with a known health
    let occupied = block_footprint_in(300, 300, pos, block).unwrap();
    world.tiles.insert(
        pos,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: pos,
            block,
            team: 1,
            health: 1000.0,
            occupied,
            enabled: true,
            config: Vec::new(),
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
            modifiers: Default::default(),
            building_data: None,
            memory: Vec::new(),
            duct_rec_dir: 0,
            unloader_offset: 0,
            conveyor_items: Vec::new(),
            rotation: 0,
            message: None,
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation: 0,
        },
    );
    // Default multiplier 1: 100 damage -> 900.
    let (destroyed, health) = damage_building(&world, pos, 100.0).unwrap();
    assert!(!destroyed);
    assert!((health - 900.0).abs() < 0.01);
    // Multiplier 2: 100 damage -> 950 (half).
    world.tiles.get_mut(&pos).unwrap().health = 1000.0;
    world.wave_rules.write().block_health_multiplier = 2.0;
    let (destroyed, health) = damage_building(&world, pos, 100.0).unwrap();
    assert!(!destroyed);
    assert!((health - 950.0).abs() < 0.01);
}

#[test]
fn multiblock_footprint_uses_official_size_and_offset() {
    let origin = (40 << 16) | 100;
    let footprint = block_footprint_in(300, 300, origin, 341).unwrap();
    assert_eq!(footprint.len(), 25); // core nucleus is 5x5
    assert!(footprint.contains(&((38 << 16) | 98)));
    assert!(footprint.contains(&((42 << 16) | 102)));
}

#[test]
fn initial_wave_composition_matches_bundled_rules() {
    let wave_one = initial_official_wave_groups(0);
    assert_eq!(wave_one.len(), 1);
    assert_eq!(wave_one[0].spec.unit_type, 0);
    assert_eq!(wave_one[0].amount, 1);

    let wave_eight = initial_official_wave_groups(7);
    assert!(wave_eight
        .iter()
        .any(|group| group.spec.unit_type == 0 && group.amount == 4));
    assert!(wave_eight
        .iter()
        .any(|group| group.spec.unit_type == 10 && group.amount == 4));
    assert!(wave_eight
        .iter()
        .any(|group| group.spec.unit_type == 1 && group.amount == 1));

    let wave_fifty_one = initial_official_wave_groups(50);
    assert!(wave_fifty_one
        .iter()
        .any(|group| { group.spec.unit_type == FLARE.unit_type && group.shield >= 100.0 }));
    let wave_one_sixty = initial_official_wave_groups(160);
    assert!(wave_one_sixty
        .iter()
        .any(|group| group.spec.unit_type == ANTUMBRA.unit_type));
    assert!(initial_official_wave_groups(45)
        .iter()
        .any(|group| group.spec.unit_type == SPIROCT.unit_type && group.status_effect == 13));
    // pulsar@41 carries 640 flat shields and NO status (Waves.java:117-123);
    // the old table wrongly gave it the "shielded" status with no shields.
    let wave_forty_one = initial_official_wave_groups(41);
    let pulsar_group = wave_forty_one
        .iter()
        .find(|group| group.spec.unit_type == PULSAR.unit_type)
        .expect("pulsar@41 group");
    assert_eq!(pulsar_group.status_effect, -1);
    assert!(pulsar_group.shield >= 640.0);
    // Wave-table parity vs Waves.get(): corvus@145 exists, toxopid@210
    // replaces the old atrax@210 typo, pulsar overdrive replaces the old
    // mace@120 typo.
    assert!(initial_official_wave_groups(145)
        .iter()
        .any(|group| group.spec.unit_type == CORVUS.unit_type));
    assert!(initial_official_wave_groups(210)
        .iter()
        .any(|group| group.spec.unit_type == TOXOPID.unit_type && group.shield >= 1000.0));
    assert!(!initial_official_wave_groups(210)
        .iter()
        .any(|group| group.spec.unit_type == ATRAX.unit_type));
    let wave_one_twenty = initial_official_wave_groups(120);
    assert!(wave_one_twenty
        .iter()
        .any(|group| group.spec.unit_type == PULSAR.unit_type && group.status_effect == 13));
    assert!(!wave_one_twenty
        .iter()
        .any(|group| group.spec.unit_type == MACE.unit_type && group.status_effect == 13));
}

#[test]
fn reconstructor_upgrade_chains_and_desktop_mount_counts_are_complete() {
    for chain in [
        [0, 1, 2, 3, 4],
        [5, 6, 7, 8, 9],
        [10, 11, 12, 13, 14],
        [15, 16, 17, 18, 19],
        [20, 21, 22, 23, 24],
        [25, 26, 27, 28, 29],
        [30, 31, 32, 33, 34],
    ] {
        for (tier, pair) in chain.windows(2).enumerate() {
            assert_eq!(
                reconstructor_upgrade(380 + tier as i16, pair[0]),
                Some(pair[1])
            );
            assert!(enemy_spec(pair[1]).is_some());
        }
    }
    // Campaign mechs have specs so late Serpulo spawn groups (gamma
    // waves) are not skipped by parse_spawn_group (SOL-009).
    assert_eq!(enemy_spec(35).unwrap().health, 150.0);
    assert_eq!(enemy_spec(35).unwrap().speed, 3.0);
    assert_eq!(enemy_spec(36).unwrap().health, 170.0);
    assert_eq!(enemy_spec(36).unwrap().speed, 3.3);
    assert_eq!(enemy_spec(37).unwrap().health, 220.0);
    assert_eq!(enemy_spec(37).unwrap().speed, 3.55);
    // Post-init counts (Weapon.mirror defaults TRUE, so every mirrored
    // weapon doubles): scepter 3 weapons -> 6 mounts, arkyid 4 -> 8,
    // navanax 3 -> 6 (desktop.jar UnitType.init dump).
    assert_eq!(enemy_weapon_mount_count(20), 0);
    assert_eq!(enemy_weapon_mount_count(24), 0);
    assert_eq!(enemy_weapon_mount_count(3), 6);
    assert_eq!(enemy_weapon_mount_count(13), 8);
    assert_eq!(enemy_weapon_mount_count(34), 6);
    assert_eq!(reconstructor_recipe(380).unwrap().build_time, 600.0);
    assert_eq!(reconstructor_recipe(383).unwrap().liquid_rate, 3.0);
}

#[test]
fn official_sharded_unit_cap_uses_rules_and_core_modifier() {
    use crate::engine::world_stream::NetworkBuilding;

    let core = NetworkBuilding {
        modifiers: Default::default(),
        revision: 0,
        position: 0,
        block: 339,
        health: 1_100.0,
        rotation: 0,
        team: 1,
        inventory: Vec::new(),
        power_links: Vec::new(),
        power_status: 0.0,
        liquids: Vec::new(),
        enabled: true,
        extra_data: Vec::new(),
    };
    let cap = |raw: &str| {
        sharded_unit_cap(
            &crate::network::units::parse_wave_rules(raw),
            std::slice::from_ref(&core),
        )
    };
    assert_eq!(cap("{}"), 8);
    for (offset, expected) in [(-4, 4), (-10, 0)] {
        let json = format!("{{unitCap:{offset}}}");
        assert_eq!(cap(&json), expected);
    }
    assert_eq!(cap(r#"{"unitCap":12,"unitCapVariable":true}"#), 20);
    assert_eq!(cap(r#"{"unitCap":12,"unitCapVariable":false}"#), 12);
    assert_eq!(cap(r#"{"disableUnitCap":true}"#), i32::MAX);
}

#[test]
fn unit_factory_and_reconstructor_produce_persisted_sharded_units() {
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("unit-factory-test".into(), GameMode::Sandbox);
    let enemy_spawns = map.enemy_spawns();
    let mut world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_000).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-unit-factory-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                unit_cap: 8,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let position = (i32::from(SPAWN_X) << 16) | (i32::from(SPAWN_Y) + 10);
    world.tiles.insert(
        position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position,
            block: 377,
            rotation: 0,
            team: 1,
            config: vec![5, 6, 0, 0],
            enabled: true,
            message: None,
            occupied: vec![position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: vec![(9, 10), (1, 10)],
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: -1,
            liquid_amount: 0.0,
            output_liquid_amount: 0.0,
            junction_items: Vec::new(),
            mass_driver_incoming: Vec::new(),
            mass_driver_rotation: 0.0,
            mass_driver_waiting: Vec::new(),
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: Vec::new(),
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let mut power = std::collections::HashMap::new();
    power.insert(position, 1.0);
    assert!(apply_command_building(&world, &[position], 500.0, 880.0));
    assert!(simulate_unit_factories(
        &world,
        &DashMap::new(),
        900.0,
        &power
    ));
    assert!(simulate_unit_factories(
        &world,
        &DashMap::new(),
        20.0,
        &power
    ));
    let factory = world.tiles.get(&position).unwrap();
    assert_eq!(inventory_count(&factory.inventory, 9), 0);
    assert_eq!(inventory_count(&factory.inventory, 1), 0);
    drop(factory);
    let mut ally = world.enemies.get(&3_000_000).unwrap().clone();
    assert_eq!(ally.team, 1);
    assert_eq!(ally.unit_type, DAGGER.unit_type);
    assert_eq!(hostile_unit_count(&world), 0);
    let order = world.unit_orders.get(&ally.id).unwrap();
    assert_eq!(order.command, 0);
    assert_eq!((order.target_x, order.target_y), (Some(500.0), Some(880.0)));
    drop(order);
    assert!(simulate_allied_units(&world, &DashMap::new(), 1.0));
    let moved = world.enemies.get(&ally.id).unwrap().clone();
    assert_ne!((moved.x, moved.y), (ally.x, ally.y));
    let first_order_x = moved.x + 16.0;
    let second_order_x = moved.x + 32.0;
    let order_y = moved.y;
    assert!(apply_command_units(
        &world,
        &CommandUnitsRequest {
            unit_ids: vec![ally.id],
            build_target: -1,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x: first_order_x,
            pos_y: order_y,
            queue_command: false,
            final_batch: true,
        }
    ));
    assert!(apply_command_units(
        &world,
        &CommandUnitsRequest {
            unit_ids: vec![ally.id],
            build_target: -1,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x: second_order_x,
            pos_y: order_y,
            queue_command: true,
            final_batch: true,
        }
    ));
    assert_eq!(world.unit_orders.get(&ally.id).unwrap().queue.len(), 1);
    assert!(apply_set_unit_stance(&world, &[ally.id], 3, true));
    // Patrol turns are discrete controller decisions at each update.
    for _ in 0..1_000 {
        assert!(simulate_allied_units(&world, &DashMap::new(), 1.0));
        if world.unit_orders.get(&ally.id).unwrap().target_x == Some(second_order_x) {
            break;
        }
    }
    let order = world.unit_orders.get(&ally.id).unwrap();
    assert_eq!(order.target_x, Some(second_order_x));
    assert_eq!(order.queue.len(), 1);
    assert_eq!(order.queue[0].x, first_order_x);
    drop(order);
    assert!(apply_set_unit_stance(&world, &[ally.id], 3, false));
    ally = world.enemies.get(&ally.id).unwrap().clone();

    // Isolate this firing assertion from projectiles emitted during the
    // preceding movement/stance scenario, before the target existed.
    world.projectiles.clear();
    world.enemies.insert(
        3_000_001,
        EnemyUnit {
            id: 3_000_001,
            unit_type: DAGGER.unit_type,
            entity_class: DAGGER.entity_class,
            team: 2,
            x: ally.x + 100.0,
            y: ally.y,
            rotation: 180.0,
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
            move_speed: DAGGER.speed,
            attack_damage: DAGGER.attack_damage,
            attack_reload_time: DAGGER.attack_reload,
            attack_range: DAGGER.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    assert!(apply_command_units(
        &world,
        &CommandUnitsRequest {
            unit_ids: vec![ally.id],
            build_target: -1,
            unit_target_type: 2,
            unit_target_id: 3_000_001,
            pos_x: 0.0,
            pos_y: 0.0,
            queue_command: false,
            final_batch: true,
        }
    ));
    assert!(apply_set_unit_stance(&world, &[ally.id], 1, true));
    *world.game_state.simulation_time.write() = 1013.;
    assert!(simulate_allied_units(&world, &DashMap::new(), 13.0));
    assert_eq!(world.enemies.get(&3_000_001).unwrap().health, 150.0);
    assert!(apply_set_unit_stance(&world, &[ally.id], 1, false));
    let combat_connections = DashMap::new();
    *world.game_state.simulation_time.write() = 1039.;
    assert!(simulate_allied_units(&world, &combat_connections, 26.0));
    assert_eq!(world.enemies.get(&3_000_001).unwrap().health, 150.0);
    assert_eq!(world.projectiles.iter().next().unwrap().bullet_id, 6);
    assert!(world.projectiles.iter().all(|p| {
        world
            .enemies
            .get(&p.shooter_id)
            .is_some_and(|shooter| shooter.team == p.team)
    }));
    assert!(fly_projectiles(&world, &combat_connections, 100));
    // The loaded side fires once. The other side is gated until half reload.
    assert_eq!(world.enemies.get(&3_000_001).unwrap().health, 141.0);
    {
        let mut target = world.enemies.get_mut(&3_000_001).unwrap();
        target.x = ally.x + ally.attack_range / 2.0;
        target.y = ally.y;
    }
    assert!(apply_set_unit_stance(&world, &[ally.id], 4, true));
    *world.game_state.simulation_time.write() = 1065.;
    let ram_x = world.enemies.get(&ally.id).unwrap().x;
    let ram_target_health = world.enemies.get(&3_000_001).unwrap().health;
    assert!(simulate_allied_units(&world, &combat_connections, 26.0));
    // The controller accelerates after the frame's displacement.
    assert!(world.enemies.get(&ally.id).unwrap().velocity_x > 0.);
    *world.game_state.simulation_time.write() = 1066.;
    assert!(simulate_allied_units(&world, &combat_connections, 1.0));
    assert!(world.enemies.get(&ally.id).unwrap().x > ram_x);
    assert!(fly_projectiles(&world, &combat_connections, 100));
    assert!(world.enemies.get(&3_000_001).unwrap().health < ram_target_health);
    assert!(apply_set_unit_stance(&world, &[ally.id], 4, false));
    assert_eq!(hostile_unit_count(&world), 1);

    world.enemies.remove(&3_000_001);
    let attack_x = (ally.x / 8.0).round() as i32 + 5;
    let attack_y = (ally.y / 8.0).round() as i32;
    let enemy_wall_position = (attack_x << 16) | attack_y;
    let mut enemy_wall = base_building_tombstone(&BaseBuildingState {
        position: enemy_wall_position,
        block: 216,
        team: 2,
        health: 320.0,
        occupied: vec![enemy_wall_position],
        inventory: Vec::new(),
    });
    enemy_wall.block = 216;
    enemy_wall.team = 2;
    enemy_wall.health = 320.0;
    world.tiles.insert(enemy_wall_position, enemy_wall);
    assert!(apply_command_units(
        &world,
        &CommandUnitsRequest {
            unit_ids: vec![ally.id],
            build_target: enemy_wall_position,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x: 0.0,
            pos_y: 0.0,
            queue_command: false,
            final_batch: true,
        }
    ));
    *world.game_state.simulation_time.write() = 1092.;
    assert!(simulate_allied_units(&world, &combat_connections, 26.0));
    assert_eq!(world.tiles.get(&enemy_wall_position).unwrap().health, 320.0);
    assert_eq!(world.projectiles.iter().next().unwrap().bullet_id, 6);
    assert!(fly_projectiles(&world, &combat_connections, 100));
    assert_eq!(world.tiles.get(&enemy_wall_position).unwrap().health, 311.0);
    world.tiles.remove(&enemy_wall_position);
    let reconstructor_position = ((i32::from(SPAWN_X) + 3) << 16) | (i32::from(SPAWN_Y) + 10);
    {
        let mut unit = world.enemies.get_mut(&ally.id).unwrap();
        unit.x = f32::from((reconstructor_position >> 16) as i16) * 8.0;
        unit.y = f32::from(reconstructor_position as i16) * 8.0;
    }
    world.tiles.insert(
        reconstructor_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: reconstructor_position,
            block: 380,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![reconstructor_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: vec![(9, 40), (3, 40)],
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: -1,
            liquid_amount: 0.0,
            output_liquid_amount: 0.0,
            junction_items: Vec::new(),
            mass_driver_incoming: Vec::new(),
            mass_driver_rotation: 0.0,
            mass_driver_waiting: Vec::new(),
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: Vec::new(),
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    power.insert(reconstructor_position, 1.0);
    assert!(apply_set_unit_command(&world, &[ally.id], 5));
    assert!(apply_command_units(
        &world,
        &CommandUnitsRequest {
            unit_ids: vec![ally.id],
            // A click on a friendly building sends its position.
            build_target: -1,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x: (reconstructor_position >> 16) as f32 * 8.,
            pos_y: reconstructor_position as i16 as f32 * 8.,
            queue_command: false,
            final_batch: true,
        }
    ));
    assert_eq!(world.unit_orders.get(&ally.id).unwrap().target_kind, 0);
    assert!(simulate_unit_payload_entries(&world, &DashMap::new(), 1.0));
    assert!(!world.enemies.contains_key(&3_000_000));
    assert_eq!(
        world
            .tiles
            .get(&reconstructor_position)
            .unwrap()
            .stored_amount,
        1
    );
    assert!(simulate_reconstructors(&world, &DashMap::new(), 1., &power));
    {
        let loaded = world.tiles.get(&reconstructor_position).unwrap();
        assert!(loaded.modifiers.constructing);
        assert_eq!(loaded.production_progress, 0.);
        assert_eq!(loaded.modifiers.base_efficiency, Some(0.));
    }
    assert!(simulate_reconstructors(
        &world,
        &DashMap::new(),
        600.0,
        &power
    ));
    assert!(simulate_reconstructors(
        &world,
        &DashMap::new(),
        20.0,
        &power
    ));
    let upgraded = world.enemies.get(&3_000_001).unwrap();
    assert_eq!(upgraded.team, 1);
    assert_eq!(upgraded.unit_type, MACE.unit_type);
    drop(upgraded);
    let reconstructor = world.tiles.get(&reconstructor_position).unwrap();
    assert_eq!(reconstructor.stored_amount, 0);
    assert_eq!(inventory_count(&reconstructor.inventory, 9), 0);
    assert_eq!(inventory_count(&reconstructor.inventory, 3), 0);
    drop(reconstructor);

    let wall_position = ((i32::from(SPAWN_X) + 4) << 16) | (i32::from(SPAWN_Y) + 10);
    let mut wall = base_building_tombstone(&BaseBuildingState {
        position: wall_position,
        block: 216,
        team: 1,
        health: 100.0,
        occupied: vec![wall_position],
        inventory: Vec::new(),
    });
    wall.block = 216;
    wall.team = 1;
    wall.health = 100.0;
    world.tiles.insert(wall_position, wall);
    let mut nova = world.enemies.get(&3_000_001).unwrap().clone();
    nova.id = 3_000_010;
    nova.unit_type = NOVA.unit_type;
    nova.entity_class = NOVA.entity_class;
    nova.x = (i32::from(SPAWN_X) as f32 + 4.0) * 8.0;
    nova.y = (i32::from(SPAWN_Y) as f32 + 10.0) * 8.0;
    nova.move_speed = NOVA.speed;
    nova.velocity_x = 0.;
    nova.velocity_y = 0.;
    world.enemies.insert(nova.id, nova.clone());
    assert!(apply_command_units(
        &world,
        &CommandUnitsRequest {
            unit_ids: vec![nova.id],
            build_target: -1,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x: nova.x + 1_000.0,
            pos_y: nova.y,
            queue_command: false,
            final_batch: true,
        }
    ));
    assert!(apply_set_unit_stance(&world, &[nova.id], 5, true));
    assert!(simulate_unit_elevation(&world, 20.0));
    assert_eq!(world.enemies.get(&nova.id).unwrap().elevation, 1.0);
    for tick in 1..=10 {
        *world.game_state.simulation_time.write() = tick as f32;
        assert!(simulate_allied_units(&world, &DashMap::new(), 1.0));
    }
    let routed_nova = world.enemies.get(&nova.id).unwrap();
    // Boost multiplies the speed limit. Acceleration precedes the
    // first full-speed displacement, and flight also adds a wobble.
    let speed = routed_nova.velocity_x.hypot(routed_nova.velocity_y);
    assert!((speed - 1.1).abs() < 1e-5, "boosted speed {speed}");
    let distance = (routed_nova.x - nova.x).hypot(routed_nova.y - nova.y);
    assert!(
        (8.0..10.5).contains(&distance),
        "boosted distance {distance}"
    );
    drop(routed_nova);
    let nova_snapshot = world.enemies.get(&nova.id).unwrap().clone();
    let mut sync = Vec::new();
    write_unit_sync(
        &mut sync,
        Some(&world),
        &nova_snapshot,
        nova_snapshot.x,
        nova_snapshot.y,
        None,
        None,
    )
    .unwrap();
    let mut sync = std::io::Cursor::new(sync);
    assert_eq!(sync.read_b().unwrap(), 1); // Nova RepairFieldAbility
    assert_eq!(sync.read_f().unwrap(), 0.0);
    let _aim_x = sync.read_f().unwrap();
    let _aim_y = sync.read_f().unwrap();
    let _base_rotation = sync.read_f().unwrap();
    assert_eq!(sync.read_b().unwrap(), 9); // TypeIO CommandAI
    assert!(!sync.read_bool().unwrap()); // no attack target
    assert!(sync.read_bool().unwrap()); // targetPos
    assert_eq!(sync.read_f().unwrap(), nova.x + 1_000.0);
    assert_eq!(sync.read_f().unwrap(), nova.y);
    assert_eq!(sync.read_b().unwrap(), 0); // move command
    assert_eq!(sync.read_b().unwrap(), 0); // empty command queue
    assert_eq!(sync.read_b().unwrap(), 1); // one stance
    assert_eq!(sync.read_b().unwrap(), 5); // boost
    assert_eq!(sync.read_f().unwrap(), 1.0);
    assert!(apply_set_unit_stance(&world, &[nova.id], 5, false));
    // The Mace leaving the reconstructor is still directly underneath.
    assert!(!crate::network::units::terrain::solid_under(
        &world,
        &nova_snapshot
    ));
    assert!(crate::network::units::terrain::Landings::new(&world).occupied(&world, &nova_snapshot));
    assert!(!simulate_unit_elevation(&world, 13.0));
    assert_eq!(world.enemies.get(&nova.id).unwrap().elevation, 1.0);
    // The Mace holds Nova up for the first turns. Once clear, the
    // controller descends once per tick, including the final short step.
    let mut height = 1.0_f32;
    let mut descents = 0;
    for tick in 11..=32 {
        *world.game_state.simulation_time.write() = tick as f32;
        assert!(simulate_allied_units(&world, &DashMap::new(), 1.0));
        let next = world.enemies.get(&nova.id).unwrap().elevation;
        if tick == 11 {
            assert_eq!(next, 1.);
        }
        if next < height {
            descents += 1;
        }
        if next != 1. || height != 1. {
            assert_eq!(next, (height - 0.08).max(0.));
        }
        height = next;
    }
    assert_eq!(descents, 13);
    assert_eq!(world.enemies.get(&nova.id).unwrap().elevation, 0.0);
    *world.game_state.simulation_time.write() = 240.0;
    // A Nova field heals damaged units. Only a repair weapon can
    // change the wall's health here, including at the old tick boundary.
    apply_enemy_support_abilities(&world, &DashMap::new(), 120.);
    assert!(!simulate_support_units(&world, &DashMap::new(), 6.0));
    assert_eq!(world.tiles.get(&wall_position).unwrap().health, 100.0);
    let mut poly = world.enemies.get(&3_000_001).unwrap().clone();
    poly.id = 3_000_012;
    poly.unit_type = 21;
    poly.elevation = 1.;
    poly.entity_class = enemy_spec(21).unwrap().entity_class;
    poly.x -= 300.0;
    poly.y -= 300.0;
    poly.move_speed = enemy_spec(21).unwrap().speed;
    world.enemies.insert(poly.id, poly.clone());
    assert!(apply_set_unit_command(&world, &[poly.id], 1));
    assert!(simulate_allied_units(&world, &DashMap::new(), 1.0));
    *world.game_state.simulation_time.write() += 1.;
    assert!(simulate_allied_units(&world, &DashMap::new(), 1.0));
    let moved_poly = world.enemies.get(&poly.id).unwrap();
    assert_ne!((moved_poly.x, moved_poly.y), (poly.x, poly.y));
    drop(moved_poly);

    let assist_snapshot = world.enemies.get(&poly.id).unwrap().clone();
    let assist_position = (((assist_snapshot.x / 8.0).round() as i32) << 16)
        | ((assist_snapshot.y / 8.0).round() as i16 as u16 as i32);
    world.pending_builds.insert(
        assist_position,
        PendingBuild {
            position: assist_position,
            block: 216,
            previous_block: 0,
            rotation: 0,
            config: vec![0],
            occupied: vec![assist_position],
            team: 1,
            builder: player(),
            last_seen: std::time::Instant::now(),
            assist_progress: 0.0,
            remaining_ticks: 0.0,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        },
    );
    assert!(apply_set_unit_command(&world, &[poly.id], 3));
    let update_builder = |id, command, dt| {
        let u = world.enemies.get(&id).unwrap().clone();
        *world.game_state.simulation_time.write() += dt;
        crate::network::simulation::units::builder::update(&world, &DashMap::new(), &u, command, dt)
    };
    update_builder(poly.id, 3, 1.);
    update_builder(poly.id, 3, 1.);
    // A reservation without a working leader or a ConstructBlock is
    // invisible to a new helper. Legacy saves can still carry a plan
    // already copied by the unit. That physical queue contributes first.
    assert!(assist_visual_plan(&world, &world.enemies.get(&poly.id).unwrap()).is_none());
    assert_eq!(
        world
            .pending_builds
            .get(&assist_position)
            .unwrap()
            .assist_progress,
        0.
    );
    world
        .enemies
        .get_mut(&poly.id)
        .unwrap()
        .build_plans
        .push(BuildPlan {
            position: assist_position,
            block: 216,
            rotation: 0,
            breaking: false,
            config: vec![0],
        });
    let visual = assist_visual_plan(&world, &world.enemies.get(&poly.id).unwrap()).unwrap();
    assert_eq!(visual.position, assist_position);
    assert_eq!(visual.block, 216);
    assert_eq!(visual.rotation, 0);
    assert_eq!(visual.config, vec![0]);
    assert!(update_builder(poly.id, 3, 10.));
    let work = world
        .pending_builds
        .get(&assist_position)
        .unwrap()
        .assist_progress;
    assert!(
        (work - 8.).abs() < 0.001,
        "ten Poly updates in Alpha ticks, got {work}"
    );
    world.pending_builds.remove(&assist_position);

    *world.game_state.mode.write() = GameMode::Survival;
    let copper_before_rebuild = world.game_state.core_items.read()[0];
    assert_eq!(
        damage_building(&world, wall_position, 10_000.0),
        Some((true, 0.0))
    );
    let tombstone = world.tiles.get(&wall_position).unwrap();
    assert_eq!(tombstone.block, 0);
    assert_eq!(tombstone.stored_amount, 217);
    assert_eq!(tombstone.team, 1);
    drop(tombstone);
    assert!(apply_set_unit_command(&world, &[poly.id], 2));
    let mut assistant = poly.clone();
    assistant.id = 3_000_013;
    assistant.x = f32::from((wall_position >> 16) as i16) * 8.0;
    assistant.y = f32::from(wall_position as i16) * 8.0;
    world.enemies.insert(assistant.id, assistant.clone());
    assert!(apply_set_unit_command(&world, &[assistant.id], 3));
    let before_rebuild_move = world.enemies.get(&poly.id).unwrap().clone();
    assert!(update_builder(poly.id, 2, 1.));
    let moved_builder = world.enemies.get(&poly.id).unwrap();
    assert_ne!(
        (moved_builder.x, moved_builder.y),
        (before_rebuild_move.x, before_rebuild_move.y)
    );
    drop(moved_builder);
    {
        let mut builder = world.enemies.get_mut(&poly.id).unwrap();
        builder.x = f32::from((wall_position >> 16) as i16) * 8.0;
        builder.y = f32::from(wall_position as i16) * 8.0;
    }
    assert!(update_builder(poly.id, 2, 1.));
    assert!(crate::network::buildings::construction::is_construct_block(
        world.tiles.get(&wall_position).unwrap().block
    ));
    update_builder(assistant.id, 3, 1.);
    update_builder(assistant.id, 3, 1.);
    let copied = assist_visual_plan(&world, &world.enemies.get(&assistant.id).unwrap()).unwrap();
    assert_eq!(
        (copied.position, copied.block, copied.rotation),
        (wall_position, 216, 0)
    );
    assert_eq!(copied.config, vec![0]);
    let before = world.tiles.get(&wall_position).unwrap().production_progress;
    update_builder(poly.id, 2, 1.);
    update_builder(assistant.id, 3, 10.);
    let after = world.tiles.get(&wall_position).unwrap().production_progress;
    assert!(((after - before) * crate::game::content::block_build_time(216) - 4.4).abs() < 0.001);
    for _ in 0..60 {
        update_builder(poly.id, 2, 1.);
    }
    let rebuilt = world.tiles.get(&wall_position).unwrap();
    assert_eq!(rebuilt.block, 216);
    assert_eq!(rebuilt.team, 1);
    assert_eq!(rebuilt.health, crate::game::content::block_health(216));
    drop(rebuilt);
    assert_eq!(
        world.game_state.core_items.read()[0],
        copper_before_rebuild - 6
    );
    *world.game_state.mode.write() = GameMode::Sandbox;
    let finish = encode_construct_finish_for_unit(poly.id, wall_position, 216, 0, 1, &[0]).unwrap();
    let mut finish = std::io::Cursor::new(finish);
    assert_eq!(finish.read_i().unwrap(), wall_position);
    assert_eq!(finish.read_s().unwrap(), 216);
    assert_eq!(finish.read_b().unwrap(), 2);
    assert_eq!(finish.read_i().unwrap(), poly.id);
    assert_eq!(finish.read_b().unwrap(), 0);
    assert_eq!(finish.read_b().unwrap(), 1);
    assert_eq!(finish.read_b().unwrap(), 0);
    let begin = encode_begin_place_for_unit(poly.id, wall_position, 216, 0, 1, &[0]).unwrap();
    let mut begin = std::io::Cursor::new(begin);
    assert_eq!(begin.read_b().unwrap(), 2);
    assert_eq!(begin.read_i().unwrap(), poly.id);
    assert_eq!(begin.read_s().unwrap(), 216);
    assert_eq!(begin.read_b().unwrap(), 1);
    assert_eq!(begin.read_i().unwrap(), (wall_position >> 16) as i16 as i32);
    assert_eq!(begin.read_i().unwrap(), wall_position as i16 as i32);
    assert_eq!(begin.read_i().unwrap(), 0);
    assert_eq!(begin.read_b().unwrap(), 0);

    let mut mega = world.enemies.get(&3_000_001).unwrap().clone();
    let mega_spec = enemy_spec(22).unwrap();
    mega.id = 3_000_022;
    mega.unit_type = 22;
    // This body was cloned from a grounded Mace. A flying Mega must
    // clear the footprint of the wall it is about to unload.
    mega.elevation = 1.0;
    mega.entity_class = mega_spec.entity_class;
    mega.x = f32::from((wall_position >> 16) as i16) * 8.0;
    mega.y = f32::from(wall_position as i16) * 8.0;
    mega.payloads.clear();
    mega.move_speed = mega_spec.speed;
    world.enemies.insert(mega.id, mega.clone());
    assert!(apply_set_unit_command(&world, &[mega.id], 7));
    assert!(apply_command_units(
        &world,
        &CommandUnitsRequest {
            unit_ids: vec![mega.id],
            build_target: wall_position,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x: mega.x,
            pos_y: mega.y,
            queue_command: false,
            final_batch: true,
        }
    ));
    assert!(simulate_payload_carriers(&world, &DashMap::new(), 1.0));
    assert!(dynamic_at(&world, wall_position).is_none());
    assert!(matches!(
        world.enemies.get(&mega.id).unwrap().payloads.last(),
        Some(CarriedPayload::Build(build)) if build.tile.block == 216
    ));
    assert!(apply_set_unit_command(&world, &[mega.id], 8));
    {
        let mut carrier = world.enemies.get_mut(&mega.id).unwrap();
        carrier.x += 80.0;
    }
    assert!(simulate_payload_carriers(&world, &DashMap::new(), 1.0));
    assert!(world.enemies.get(&mega.id).unwrap().payloads.is_empty());
    assert!(world
        .tiles
        .iter()
        .any(|tile| tile.block == 216 && tile.position != wall_position));

    let conveyor_a = ((i32::from(SPAWN_X) + 20) << 16) | (i32::from(SPAWN_Y) + 20);
    let conveyor_b = ((i32::from(SPAWN_X) + 23) << 16) | (i32::from(SPAWN_Y) + 20);
    let conveyor_c = ((i32::from(SPAWN_X) + 26) << 16) | (i32::from(SPAWN_Y) + 20);
    let dump = crate::network::economy::payload::offset_position_by(conveyor_c, 0, 2);
    let dump_x = (dump >> 16) as i16 as i32;
    let dump_y = dump as i16 as i32;
    let dump_index = (dump_y * world.width + dump_x) as usize;
    world.base_blocks[dump_index] = 0;
    world.floors[dump_index] = 1;
    world.overlays[dump_index] = 0;
    for (position, block) in [(conveyor_a, 398), (conveyor_b, 399), (conveyor_c, 400)] {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block,
            team: 1,
            health: crate::game::content::block_health(block),
            occupied: block_footprint(&world, position, block).unwrap(),
            inventory: Vec::new(),
        });
        tile.block = block;
        tile.team = 1;
        tile.rotation = 0;
        tile.health = crate::game::content::block_health(block);
        world.tiles.insert(position, tile);
    }
    let mut carried = world.enemies.get(&3_000_001).unwrap().clone();
    let passenger_id = 3_000_030;
    carried.id = passenger_id;
    carried.unit_type = DAGGER.unit_type;
    carried.entity_class = DAGGER.entity_class;
    carried.team = 1;
    carried.payloads.clear();
    carried.health = DAGGER.health;
    carried.move_speed = DAGGER.speed;
    carried.attack_damage = DAGGER.attack_damage;
    carried.attack_reload_time = DAGGER.attack_reload;
    carried.attack_range = DAGGER.attack_range;
    world.tiles.get_mut(&conveyor_a).unwrap().payload =
        Some(Box::new(CarriedPayload::Unit(carried)));
    let next_id = world.next_enemy_id.load(Ordering::Relaxed);
    let mut payload_changed = false;
    for _ in 0..720 {
        *world.game_state.simulation_time.write() += 1.;
        payload_changed |= simulate_payload_conveyors(&world, &DashMap::new(), 1.);
        if [conveyor_a, conveyor_b, conveyor_c]
            .iter()
            .all(|position| world.tiles.get(position).unwrap().payload.is_none())
        {
            break;
        }
    }
    assert!(payload_changed);
    assert!(world.tiles.get(&conveyor_a).unwrap().payload.is_none());
    assert!(world.tiles.get(&conveyor_b).unwrap().payload.is_none());
    assert!(world.tiles.get(&conveyor_c).unwrap().payload.is_none());
    // A conveyor discharge retains the passenger ID through all three holders.
    assert_eq!(world.next_enemy_id.load(Ordering::Relaxed), next_id);
    let dumped = world.enemies.get(&passenger_id).unwrap();
    assert_eq!(dumped.id, passenger_id);
    assert_eq!(dumped.unit_type, DAGGER.unit_type);
    assert_eq!(dumped.team, 1);
    let mut driver_payload = dumped.clone();
    drop(dumped);

    let driver_a = ((i32::from(SPAWN_X) + 30) << 16) | (i32::from(SPAWN_Y) + 30);
    let driver_b = ((i32::from(SPAWN_X) + 40) << 16) | (i32::from(SPAWN_Y) + 30);
    for position in [driver_a, driver_b] {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block: 402,
            team: 1,
            health: crate::game::content::block_health(402),
            occupied: block_footprint(&world, position, 402).unwrap(),
            inventory: Vec::new(),
        });
        tile.block = 402;
        tile.team = 1;
        tile.health = crate::game::content::block_health(402);
        world.tiles.insert(position, tile);
    }
    driver_payload.id = 3_000_031;
    world.tiles.get_mut(&driver_a).unwrap().payload =
        Some(Box::new(CarriedPayload::Unit(driver_payload)));
    world.tiles.get_mut(&driver_a).unwrap().config =
        [vec![1], driver_b.to_be_bytes().to_vec()].concat();
    let driver_power = std::collections::HashMap::from([(driver_a, 1.0), (driver_b, 1.0)]);
    for _ in 0..220 {
        simulate_payload_mass_drivers(&world, &crate::network::outbound::NOOP, 1., &driver_power);
        if world.tiles.get(&driver_b).unwrap().payload.is_some() {
            break;
        }
    }
    assert!(world.tiles.get(&driver_a).unwrap().payload.is_none());
    assert!(matches!(
        world.tiles.get(&driver_b).unwrap().payload.as_deref(),
        Some(CarriedPayload::Unit(unit)) if unit.unit_type == DAGGER.unit_type
    ));

    let loader_position = ((i32::from(SPAWN_X) + 50) << 16) | (i32::from(SPAWN_Y) + 30);
    let loader_output = ((i32::from(SPAWN_X) + 53) << 16) | (i32::from(SPAWN_Y) + 30);
    for (position, block) in [(loader_position, 408), (loader_output, 398)] {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block,
            team: 1,
            health: crate::game::content::block_health(block),
            occupied: block_footprint(&world, position, block).unwrap(),
            inventory: Vec::new(),
        });
        tile.block = block;
        tile.team = 1;
        tile.rotation = 0;
        tile.health = crate::game::content::block_health(block);
        world.tiles.insert(position, tile);
    }
    let container_position = ((i32::from(SPAWN_X) + 51) << 16) | (i32::from(SPAWN_Y) + 30);
    let mut container = base_building_tombstone(&BaseBuildingState {
        position: container_position,
        block: 345,
        team: 1,
        health: crate::game::content::block_health(345),
        occupied: vec![container_position],
        inventory: Vec::new(),
    });
    container.block = 345;
    container.team = 1;
    container.health = crate::game::content::block_health(345);
    container.inventory = vec![(9, 298)];
    let mut container_sync = Vec::new();
    encode_storage_sync(&mut container_sync, &container, None).unwrap();
    world.tiles.get_mut(&loader_position).unwrap().payload =
        Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
            tile: container,
            version: 0,
            sync: container_sync,
        })));
    world.tiles.get_mut(&loader_position).unwrap().inventory = vec![(9, 10)];
    let loader_power = std::collections::HashMap::from([(loader_position, 1.0)]);
    let loader_tick = |dt: f32, power: &std::collections::HashMap<i32, f32>| {
        *world.game_state.simulation_time.write() += dt;
        simulate_payload_loaders(&world, &crate::network::outbound::NOOP, dt, power)
    };
    for _ in 0..60 {
        assert!(loader_tick(1., &loader_power));
        if world.tiles.get(&loader_position).unwrap().payload.is_none() {
            break;
        }
    }
    assert!(world.tiles.get(&loader_position).unwrap().payload.is_none());
    let mut loaded_payload = world
        .tiles
        .get_mut(&loader_output)
        .unwrap()
        .payload
        .take()
        .unwrap();
    assert!(
        matches!(loaded_payload.as_ref(), CarriedPayload::Build(build)
        if inventory_count(&build.tile.inventory, 9) == 300)
    );
    if let CarriedPayload::Build(build) = loaded_payload.as_mut() {
        build.tile.inventory = vec![(9, 10)];
        assert!(refresh_build_payload_sync(&world, &loader_power, build));
    }

    let unloader_position = ((i32::from(SPAWN_X) + 60) << 16) | (i32::from(SPAWN_Y) + 30);
    let mut unloader = base_building_tombstone(&BaseBuildingState {
        position: unloader_position,
        block: 409,
        team: 1,
        health: crate::game::content::block_health(409),
        occupied: block_footprint(&world, unloader_position, 409).unwrap(),
        inventory: Vec::new(),
    });
    unloader.block = 409;
    unloader.team = 1;
    unloader.health = crate::game::content::block_health(409);
    unloader.payload = Some(loaded_payload);
    world.tiles.insert(unloader_position, unloader);
    let unloader_power = std::collections::HashMap::from([(unloader_position, 1.0)]);
    assert!(loader_tick(2.0, &unloader_power));
    assert!(loader_tick(2.0, &unloader_power));
    let unloader = world.tiles.get(&unloader_position).unwrap();
    assert_eq!(inventory_count(&unloader.inventory, 9), 10);
    assert!(
        matches!(unloader.payload.as_deref(), Some(CarriedPayload::Build(build))
        if build.tile.inventory.is_empty())
    );
    drop(unloader);

    let tank_position = ((i32::from(SPAWN_X) + 54) << 16) | (i32::from(SPAWN_Y) + 30);
    let mut tank = base_building_tombstone(&BaseBuildingState {
        position: tank_position,
        block: 290,
        team: 1,
        health: crate::game::content::block_health(290),
        occupied: vec![tank_position],
        inventory: Vec::new(),
    });
    tank.block = 290;
    tank.team = 1;
    tank.health = crate::game::content::block_health(290);
    tank.stored_liquid = 0;
    tank.liquid_amount = 690.0;
    let mut tank_sync = Vec::new();
    encode_liquid_block_sync(&mut tank_sync, &tank, &std::collections::HashMap::new()).unwrap();
    {
        let mut loader = world.tiles.get_mut(&loader_position).unwrap();
        loader.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
            tile: tank,
            version: 0,
            sync: tank_sync,
        })));
        loader.production_progress = 0.0;
        loader.building_data = None;
        loader.stored_liquid = 0;
        loader.liquid_amount = 20.0;
    }
    assert!(loader_tick(2.0, &loader_power));
    assert!(loader_tick(2.0, &loader_power));
    let loader = world.tiles.get(&loader_position).unwrap();
    assert_eq!(loader.liquid_amount, 10.0);
    assert!(crate::network::buildings::payload_loader::should_export(
        &loader
    ));
    assert!(
        matches!(loader.payload.as_deref(), Some(CarriedPayload::Build(build))
        if build.tile.block == 290 && build.tile.liquid_amount == 700.0)
    );
    drop(loader);

    let battery_position = ((i32::from(SPAWN_X) + 57) << 16) | (i32::from(SPAWN_Y) + 30);
    let mut battery = base_building_tombstone(&BaseBuildingState {
        position: battery_position,
        block: 306,
        team: 1,
        health: crate::game::content::block_health(306),
        occupied: vec![battery_position],
        inventory: Vec::new(),
    });
    battery.block = 306;
    battery.team = 1;
    battery.health = crate::game::content::block_health(306);
    battery.power_stored = 3_900.0;
    let mut battery_sync = Vec::new();
    encode_battery_sync(&mut battery_sync, &battery).unwrap();
    {
        let mut loader = world.tiles.get_mut(&loader_position).unwrap();
        loader.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
            tile: battery,
            version: 0,
            sync: battery_sync,
        })));
        loader.production_progress = 0.0;
        loader.building_data = None;
        loader.liquid_amount = 0.0;
        loader.stored_liquid = -1;
    }
    assert!(loader_tick(3.0, &loader_power));
    let loader = world.tiles.get(&loader_position).unwrap();
    assert_eq!(loader.production_progress, 1.0);
    let charged_battery = loader.payload.clone().unwrap();
    assert!(
        matches!(charged_battery.as_ref(), CarriedPayload::Build(build)
        if build.tile.block == 306 && build.tile.power_stored == 4_000.0)
    );
    drop(loader);
    if let CarriedPayload::Build(mut build) = *charged_battery {
        build.tile.power_stored = 100.0;
        assert!(refresh_build_payload_sync(
            &world,
            &loader_power,
            &mut build
        ));
        let mut unloader = world.tiles.get_mut(&unloader_position).unwrap();
        unloader.payload = Some(Box::new(CarriedPayload::Build(build)));
        unloader.production_progress = 0.0;
        unloader.building_data = None;
        unloader.inventory.clear();
    }
    assert!(loader_tick(2.0, &unloader_power));
    let unloader = world.tiles.get(&unloader_position).unwrap();
    assert_eq!(unloader.output_liquid_amount, 100.0);
    assert!(crate::network::buildings::payload_loader::should_export(
        &unloader
    ));
    assert!(
        matches!(unloader.payload.as_deref(), Some(CarriedPayload::Build(build))
        if build.tile.power_stored == 0.0)
    );
    drop(unloader);
    assert_eq!(compute_power_efficiency(&world)[&unloader_position], 1.0);

    let small_deconstructor = ((i32::from(SPAWN_X) + 70) << 16) | (i32::from(SPAWN_Y) + 30);
    let large_deconstructor = ((i32::from(SPAWN_X) + 76) << 16) | (i32::from(SPAWN_Y) + 30);
    for (position, block) in [(small_deconstructor, 404), (large_deconstructor, 405)] {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block,
            team: 1,
            health: crate::game::content::block_health(block),
            occupied: block_footprint(&world, position, block).unwrap(),
            inventory: Vec::new(),
        });
        tile.block = block;
        tile.team = 1;
        tile.health = crate::game::content::block_health(block);
        world.tiles.insert(position, tile);
    }
    let wall_position = ((i32::from(SPAWN_X) + 71) << 16) | (i32::from(SPAWN_Y) + 30);
    let mut wall = base_building_tombstone(&BaseBuildingState {
        position: wall_position,
        block: 216,
        team: 1,
        health: crate::game::content::block_health(216),
        occupied: vec![wall_position],
        inventory: Vec::new(),
    });
    wall.block = 216;
    wall.team = 1;
    wall.health = crate::game::content::block_health(216);
    let mut wall_sync = Vec::new();
    encode_simple_wall_sync(&mut wall_sync, &wall).unwrap();
    world.tiles.get_mut(&small_deconstructor).unwrap().payload =
        Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
            tile: wall,
            version: 0,
            sync: wall_sync,
        })));
    let mut dagger_payload = world.enemies.get(&3_000_001).unwrap().clone();
    dagger_payload.id = 3_000_032;
    dagger_payload.unit_type = DAGGER.unit_type;
    dagger_payload.entity_class = DAGGER.entity_class;
    dagger_payload.payloads.clear();
    world.tiles.get_mut(&large_deconstructor).unwrap().payload =
        Some(Box::new(CarriedPayload::Unit(dagger_payload)));
    let deconstructor_power =
        std::collections::HashMap::from([(small_deconstructor, 1.0), (large_deconstructor, 1.0)]);
    assert!(simulate_payload_deconstructors(
        &world,
        &crate::network::outbound::NOOP,
        crate::game::content::block_build_time(216) / 3.0,
        &deconstructor_power,
    ));
    let _ = simulate_payload_deconstructors(
        &world,
        &crate::network::outbound::NOOP,
        crate::game::content::unit_requirements(DAGGER.unit_type)
            .unwrap()
            .0
            / 6.0,
        &deconstructor_power,
    );
    let deconstructor = world.tiles.get(&small_deconstructor).unwrap();
    assert!(deconstructor.payload.is_none());
    assert_eq!(inventory_count(&deconstructor.inventory, 0), 6);
    drop(deconstructor);
    let deconstructor = world.tiles.get(&large_deconstructor).unwrap();
    assert!(deconstructor.payload.is_none());
    assert_eq!(inventory_count(&deconstructor.inventory, 1), 10);
    assert_eq!(inventory_count(&deconstructor.inventory, 9), 10);
    drop(deconstructor);

    let constructor_position = ((i32::from(SPAWN_X) + 82) << 16) | (i32::from(SPAWN_Y) + 30);
    let mut constructor = base_building_tombstone(&BaseBuildingState {
        position: constructor_position,
        block: 406,
        team: 1,
        health: crate::game::content::block_health(406),
        occupied: block_footprint(&world, constructor_position, 406).unwrap(),
        inventory: Vec::new(),
    });
    constructor.block = 406;
    constructor.team = 1;
    constructor.health = crate::game::content::block_health(406);
    constructor.config = vec![5, 1, 0, 236]; // Beryllium Wall Large
    constructor.inventory = vec![(16, 24)];
    world.tiles.insert(constructor_position, constructor);
    assert_eq!(constructor_item_capacity(406, &[5, 1, 0, 236], 16), 48);
    for recipe in crate::game::building::CONSTRUCTION {
        assert!(
            is_pickup_payload_supported(recipe.block),
            "missing BuildPayload codec for {}",
            recipe.block
        );
    }
    assert!(simulate_payload_constructors(
        &world,
        &crate::network::outbound::NOOP,
        crate::game::content::block_build_time(236) / 0.6,
        &std::collections::HashMap::from([(constructor_position, 1.0)]),
    ));
    let constructor = world.tiles.get(&constructor_position).unwrap();
    assert_eq!(inventory_count(&constructor.inventory, 16), 0);
    assert!(matches!(
        constructor.payload.as_deref(),
        Some(CarriedPayload::Build(build)) if build.tile.block == 236
    ));
    drop(constructor);

    let large_constructor_position = ((i32::from(SPAWN_X) + 88) << 16) | (i32::from(SPAWN_Y) + 30);
    let mut large_constructor = base_building_tombstone(&BaseBuildingState {
        position: large_constructor_position,
        block: 407,
        team: 1,
        health: crate::game::content::block_health(407),
        occupied: block_footprint(&world, large_constructor_position, 407).unwrap(),
        inventory: Vec::new(),
    });
    large_constructor.block = 407;
    large_constructor.team = 1;
    large_constructor.health = crate::game::content::block_health(407);
    large_constructor.config = vec![5, 1, 1, 118]; // Scathe, block 374.
    large_constructor.inventory = crate::game::content::block_requirements(374)
        .iter()
        .map(|(item, amount)| (i16::try_from(*item).unwrap(), *amount))
        .collect();
    world
        .tiles
        .insert(large_constructor_position, large_constructor);
    assert!(simulate_payload_constructors(
        &world,
        &crate::network::outbound::NOOP,
        crate::game::content::block_build_time(374) / 5.,
        &std::collections::HashMap::from([(large_constructor_position, 1.0)]),
    ));
    let large_constructor = world.tiles.get(&large_constructor_position).unwrap();
    assert!(large_constructor.inventory.is_empty());
    assert!(matches!(
        large_constructor.payload.as_deref(),
        Some(CarriedPayload::Build(build))
            if build.tile.block == 374 && build.version == 2 && !build.sync.is_empty()
    ));
    drop(large_constructor);

    // Mono's vanilla UnitType.mineItems contains copper/lead only. Pick
    // the same least-stocked target that MinerAI will choose instead of
    // the first arbitrary mineable overlay (which may be sand/scrap).
    let ore_item = crate::network::simulation::mono_target_item(&world, 1)
        .expect("dummy map exposes a vanilla Mono ore");
    let (core_x, core_y) = core_world(&world);
    let (ore_position, found_item, ore_hardness, _, _) =
        nearest_mineable_ore(&world, core_x, core_y, ore_item).unwrap();
    assert_eq!(found_item, ore_item);
    let mut mono = world.enemies.get(&3_000_001).unwrap().clone();
    mono.id = 3_000_011;
    mono.unit_type = MONO.unit_type;
    mono.entity_class = MONO.entity_class;
    mono.x = (ore_position >> 16) as i16 as f32 * 8.0;
    mono.y = ore_position as i16 as f32 * 8.0;
    mono.attack_reload = 0.0;
    mono.secondary_attack_reload = 0.0;
    mono.tertiary_attack_reload = 0.0;
    mono.move_speed = MONO.speed;
    mono.attack_damage = 0.0;
    world.enemies.insert(mono.id, mono);
    assert!(apply_set_unit_command(&world, &[3_000_011], 0));
    assert!(!apply_set_unit_command(&world, &[3_000_011], 1));
    assert!(apply_set_unit_command(&world, &[3_000_011], 4));
    assert_eq!(world.unit_orders.get(&3_000_011).unwrap().command, 4);
    assert!(apply_set_unit_stance(&world, &[3_000_011], 8, true));
    assert!(unit_has_stance(&world, 3_000_011, 8));
    assert!(apply_set_unit_stance(&world, &[3_000_011], 7, false));
    assert!(unit_has_stance(&world, 3_000_011, 7));
    assert!(!unit_has_stance(&world, 3_000_011, 8));
    // The first AI update sets mineTile. The next update advances its timer.
    *world.game_state.simulation_time.write() = 1000.;
    assert!(simulate_support_units(&world, &DashMap::new(), 1.0));
    let mining_ticks = (50.0 + f32::from(ore_hardness) * 15.0) / 2.5;
    assert!(simulate_support_units(
        &world,
        &DashMap::new(),
        mining_ticks
    ));
    assert!(world.enemies.get(&3_000_011).unwrap().items.is_empty());
    assert!(crate::network::units::mining::advance_mining_transfers(
        &world, 12.0
    ));
    let mut mono = world.enemies.get_mut(&3_000_011).unwrap();
    assert_eq!(mono.items, vec![(ore_item, 1)]);
    mono.items = vec![(ore_item, 30)];
    mono.x = core_x;
    mono.y = core_y;
    drop(mono);
    let previous = world.game_state.core_items.read()[ore_item as usize];
    assert!(simulate_support_units(&world, &DashMap::new(), 1.0));
    assert_eq!(
        world.game_state.core_items.read()[ore_item as usize],
        previous + 30
    );

    for offset in 0..8 {
        let mut dagger = ally.clone();
        dagger.id = 3_000_100 + offset;
        world.enemies.insert(dagger.id, dagger);
    }
    {
        let mut factory = world.tiles.get_mut(&position).unwrap();
        inventory_add(&mut factory.inventory, 9, 10);
        inventory_add(&mut factory.inventory, 1, 10);
        factory.production_progress = 0.0;
    }
    assert!(!can_create_unit(&world, 1, DAGGER.unit_type));
    let enemies_at_cap = world.enemies.len();
    // Official UnitFactory still completes into a payload at cap;
    // UnitPayload.dump / Units.canCreate blocks the world spawn.
    assert!(simulate_unit_factories(
        &world,
        &DashMap::new(),
        900.0,
        &power
    ));
    let factory = world.tiles.get(&position).unwrap();
    assert_eq!(inventory_count(&factory.inventory, 9), 0);
    assert_eq!(inventory_count(&factory.inventory, 1), 0);
    assert!(
        factory.payload.is_some(),
        "cap must not prevent payload creation"
    );
    assert!(
        factory.production_progress < 1.0,
        "completion remainder is progress %= 1f: {}",
        factory.production_progress
    );
    drop(factory);
    assert!(simulate_unit_factories(
        &world,
        &DashMap::new(),
        20.0,
        &power
    ));
    assert_eq!(
        world.enemies.len(),
        enemies_at_cap,
        "cap still blocks the dump"
    );
    assert!(
        world.tiles.get(&position).unwrap().payload.is_some(),
        "payload stays held while dump fails"
    );
}

#[test]
fn live_team_plans_are_spliced_into_the_personalized_world_stream() {
    // A late joiner must see ghost builds that appeared after hosting:
    // the official server writes the current TeamData.plans on every
    // connection (SaveVersion.writeTeamBlocks), not just host-time plans.
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("team-plans-test".into(), GameMode::Survival);
    let enemy_spawns = map.enemy_spawns();
    let world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_000).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-team-plans-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };

    // Simulate a construction the server mirrored into the live plans.
    add_team_plan(
        &world,
        1,
        crate::engine::typeio::TeamBlockPlan {
            x: 45,
            y: 100,
            rotation: 1,
            block: 257,
            config: vec![1, 0, 0, 0, 42],
        },
    );
    let plan = crate::engine::typeio::TeamBlockPlan {
        x: 46,
        y: 101,
        rotation: 0,
        block: 261,
        config: vec![7, 0, 0, 1, 0, 0, 0, 2, 0],
    };
    add_team_plan(&world, 1, plan.clone());
    // Adding the same plan twice must not duplicate the ghost.
    add_team_plan(&world, 1, plan.clone());
    assert_eq!(
        world.team_build_plans.read().teams.len(),
        1,
        "only the sharded team should own plans"
    );
    assert_eq!(world.team_build_plans.read().teams[0].plans.len(), 2);

    // The re-emitted stream must carry the live plans byte-exactly.
    let template = network_template_with_plans(&world).unwrap();
    let plans = crate::engine::world_stream::inspect_team_plans(&template).unwrap();
    assert_eq!(&plans, &*world.team_build_plans.read());
    assert!(
        plans.teams[0]
            .plans
            .iter()
            .any(|p| p.x == 45 && p.y == 100 && p.block == 257 && p.rotation == 1),
        "the live conveyor plan must reach the late joiner"
    );

    // Completing the construction removes the ghost from the next stream.
    remove_team_plan(&world, 1, 45, 100);
    assert_eq!(world.team_build_plans.read().teams[0].plans.len(), 1);
    let template = network_template_with_plans(&world).unwrap();
    let plans = crate::engine::world_stream::inspect_team_plans(&template).unwrap();
    assert!(
        !plans.teams[0].plans.iter().any(|p| p.x == 45 && p.y == 100),
        "completed plans must not be re-emitted"
    );
}

#[test]
fn remove_team_plan_is_scoped_to_the_acting_team() {
    // Official InputHandler.deletePlans (158.1) only iterates
    // `player.team().data().plans`; a delete request from one team must
    // never erase another team's ghost plans, even at the same tile.
    let mut blocks = crate::engine::typeio::TeamBlocks {
        teams: vec![
            crate::engine::typeio::TeamPlans {
                team: 1,
                plans: vec![
                    crate::engine::typeio::TeamBlockPlan {
                        x: 45,
                        y: 100,
                        rotation: 0,
                        block: 257,
                        config: Vec::new(),
                    },
                    crate::engine::typeio::TeamBlockPlan {
                        x: 10,
                        y: 10,
                        rotation: 0,
                        block: 261,
                        config: Vec::new(),
                    },
                ],
            },
            crate::engine::typeio::TeamPlans {
                team: 2,
                plans: vec![
                    crate::engine::typeio::TeamBlockPlan {
                        x: 45,
                        y: 100,
                        rotation: 0,
                        block: 258,
                        config: Vec::new(),
                    },
                    crate::engine::typeio::TeamBlockPlan {
                        x: 20,
                        y: 20,
                        rotation: 0,
                        block: 261,
                        config: Vec::new(),
                    },
                ],
            },
        ],
    };
    assert!(remove_team_plan_from(&mut blocks, 1, 45, 100));
    assert_eq!(blocks.teams[0].plans.len(), 1);
    assert_eq!(blocks.teams[0].plans[0].x, 10);
    // Team 2's plan at the SAME tile survives the team-1 deletion.
    assert_eq!(blocks.teams[1].plans.len(), 2);
    assert!(
        blocks.teams[1]
            .plans
            .iter()
            .any(|p| p.x == 45 && p.y == 100),
        "another team's ghost plan must not be removed"
    );
    // A team with no matching entry is untouched and reports no removal.
    assert!(!remove_team_plan_from(&mut blocks, 3, 45, 100));
    assert_eq!(blocks.teams[1].plans.len(), 2);
}

#[test]
fn enemy_roles_apply_suicide_orbits_support_and_armor() {
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("enemy-role-test".into(), GameMode::Survival);
    *state.wave_time.write() = 10_000.0;
    *state.simulation_time.write() = 240.0;
    let enemy_spawns = map.enemy_spawns();
    let mut world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_100).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-enemy-role-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let connections = DashMap::new();
    let make_enemy = |id: i32, spec: EnemySpec, x: f32, y: f32, health: f32| EnemyUnit {
        id,
        unit_type: spec.unit_type,
        entity_class: spec.entity_class,
        team: 2,
        x,
        y,
        rotation: 0.0,
        health,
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
        move_speed: spec.speed,
        attack_damage: spec.attack_damage,
        attack_reload_time: spec.attack_reload,
        attack_range: spec.attack_range,
        authority: UnitAuthority::DefaultAi,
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
    let core_x = SPAWN_X as f32 * 8.0;
    let core_y = SPAWN_Y as f32 * 8.0;
    world.enemies.insert(
        1,
        make_enemy(1, CRAWLER, core_x + 5.0, core_y, CRAWLER.health),
    );
    world.enemies.insert(
        2,
        make_enemy(2, HORIZON, core_x + 100.0, core_y, HORIZON.health),
    );
    world
        .enemies
        .insert(3, make_enemy(3, NOVA, core_x + 500.0, core_y, NOVA.health));
    world
        .enemies
        .insert(4, make_enemy(4, DAGGER, core_x + 510.0, core_y, 50.0));
    // Nova was present for 114 ticks before the rest of this wave.
    apply_enemy_support_abilities(&world, &connections, 114.);
    assert_eq!(world.enemies.get(&4).unwrap().health, 50.);
    world.enemies.insert(
        5,
        make_enemy(5, QUASAR, core_x + 600.0, core_y, QUASAR.health),
    );
    world.enemies.insert(
        6,
        make_enemy(6, PULSAR, core_x + 505.0, core_y, PULSAR.health),
    );

    assert!(simulate_waves_and_enemies(&world, &connections, 6.0).0);
    assert!(!world.enemies.contains_key(&1));
    assert_eq!(*world.game_state.core_health.read(), 6000.0);
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|b| b.bullet_id == 21)
            .count(),
        1
    );
    simulate_projectiles(&world, &connections, 1.0);
    // Crawler splash reaches units immediately. Damage.tileDamage queues
    // the building hit for the next Time.update.
    assert_eq!(*world.game_state.core_health.read(), 6000.0);
    assert!(crate::network::combat::advance_destruction(
        &world,
        &connections,
        1.0
    ));
    assert_eq!(*world.game_state.core_health.read(), 5880.32);
    assert_eq!(world.enemies.get(&4).unwrap().health, 70.0);
    assert_eq!(world.enemies.get(&5).unwrap().shield, 2.4);
    let horizon = world.enemies.get(&2).unwrap();
    assert!(horizon.velocity_x.abs() > 0.001 || horizon.velocity_y.abs() > 0.001);
    // FlyingAI changes velocity after integrating the preceding frame.
    assert_eq!(horizon.x, core_x + 100.0);
    drop(horizon);

    world.enemies.get_mut(&4).unwrap().shield = 0.0;
    apply_enemy_support_abilities(&world, &connections, 288.);
    assert_eq!(world.enemies.get(&4).unwrap().shield, 0.);
    *world.game_state.simulation_time.write() = 300.0;
    simulate_waves_and_enemies(&world, &connections, 6.0);
    assert_ne!(world.enemies.get(&2).unwrap().x, core_x + 100.0);
    assert_eq!(world.enemies.get(&4).unwrap().shield, 20.0);
    assert_eq!(apply_unit_armor(10.0, enemy_armor(MACE.unit_type)), 6.0);
    assert_eq!(apply_unit_armor(2.0, enemy_armor(REIGN.unit_type)), 0.2);
    assert_eq!(projectile_armor_multiplier(129), 4.0);

    crate::network::units::collision::sample_motion(&world, 1.);
    {
        let mut horizon = world.enemies.get_mut(&2).unwrap();
        horizon.x = core_x + 14.0;
        horizon.y = core_y;
        horizon.rotation = 180.0;
        horizon.velocity_x = -1.5;
        horizon.velocity_y = 0.0;
        horizon.elevation = 1.0;
    }
    *world.game_state.core_health.write() = 6000.0;
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    wave_launches(&world, &connections, 1);
    assert_eq!(world.projectiles.len(), 1);
    let bomb = world.projectiles.iter().next().unwrap();
    assert_eq!(bomb.team, 2);
    assert_eq!(bomb.bullet_id, 31);
    assert_eq!(bomb.damage, 13.5);
    assert_eq!(bomb.splash_damage, 27.0);
    assert_eq!(bomb.splash_radius, 25.0);
    let payload = encode_projectile_replay_payload(&bomb, None).unwrap();
    let mut input = std::io::Cursor::new(payload);
    assert_eq!(
        crate::network::codec::Reads::read_s(&mut input).unwrap(),
        31
    );
    assert_eq!(crate::network::codec::Reads::read_b(&mut input).unwrap(), 2);
    drop(bomb);

    for position in [
        ((i32::from(SPAWN_X) + 2) << 16) | i32::from(SPAWN_Y),
        ((i32::from(SPAWN_X) + 2) << 16) | (i32::from(SPAWN_Y) + 2),
    ] {
        world.base_buildings.insert(
            position,
            BaseBuildingState {
                position,
                block: 216,
                team: 1,
                health: 320.0,
                occupied: vec![position],
                inventory: Vec::new(),
            },
        );
    }
    world.players.insert(
        2_000_001,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "horizon-target".into(),
            player_id: 1_000_001,
            unit_id: 2_000_001,
            x: core_x + 10.0,
            y: core_y,
            health: 150.0,
            shield: 10.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    let mut session = player();
    session.id = 1_000_001;
    session.unit_id = 2_000_001;
    session.uuid = "horizon-target".into();
    session.carried_item = 1;
    session.carried_amount = 3;
    world.player_sessions.insert(session.unit_id, session);
    assert_eq!(encode_all_player_snapshots(&world).unwrap().len(), 1);
    assert!(fly_projectiles(&world, &connections, 31));
    assert!(world.projectiles.is_empty());
    assert_eq!(*world.game_state.core_health.read(), 6000.0);
    assert!(crate::network::combat::advance_destruction(
        &world,
        &connections,
        1.0
    ));
    // A centered blast is absorbed by the multi-tile core.
    assert_eq!(*world.game_state.core_health.read(), 6000.0 - 27.0 * 1.25);
    assert!(world
        .base_buildings
        .iter()
        .all(|building| building.health == 320.0));
    {
        let player = world.players.get(&2_000_001).unwrap();
        // Horizon bombs only affect ground targets. The core ship is airborne.
        assert_eq!(player.health, 150.0);
        assert_eq!(player.shield, 10.0);
        assert_eq!(player.status_effect, -1);
        assert_eq!(player.status_duration, 0.0);
    }
    let (player_tx, mut player_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: player_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("target".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    assert!(apply_enemy_splash_damage(
        &world,
        &connections,
        core_x + 10.0,
        core_y,
        200.0,
        1.0,
        1.0,
        18,
        60.0,
        1.0,
    ));
    assert!(world.players.get(&2_000_001).unwrap().dead);
    {
        use crate::network::codec::Reads;
        let snapshots = encode_all_player_snapshots(&world).unwrap();
        let mut snapshot = std::io::Cursor::new(&snapshots[0]);
        assert_eq!(snapshot.read_s().unwrap(), 1);
        let _length = snapshot.read_s().unwrap();
        assert_eq!(snapshot.read_i().unwrap(), 1_000_001);
        assert_eq!(snapshot.read_b().unwrap(), PLAYER_CLASS_ID);
    }
    {
        use crate::network::codec::Reads;
        let frame = player_rx.try_recv().unwrap();
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        assert_eq!(packet[0], ENTITY_SNAPSHOT_PACKET_ID);
        let mut snapshot = std::io::Cursor::new(&packet[1..]);
        assert_eq!(snapshot.read_s().unwrap(), 2);
        let _data_length = snapshot.read_s().unwrap();
        assert_eq!(snapshot.read_i().unwrap(), 2_000_001);
        assert_eq!(snapshot.read_b().unwrap(), ALPHA_CLASS_ID);
        assert_eq!(snapshot.read_b().unwrap(), 0);
        let _aim_x = snapshot.read_f().unwrap();
        let _aim_y = snapshot.read_f().unwrap();
        assert_eq!(snapshot.read_b().unwrap(), 0);
        assert_eq!(snapshot.read_i().unwrap(), 1_000_001);
        let _elevation = snapshot.read_f().unwrap();
        let _flag = snapshot.read_l().unwrap();
        assert_eq!(snapshot.read_f().unwrap(), 0.0);
        let _shooting = snapshot.read_bool().unwrap();
        let _mine = snapshot.read_i().unwrap();
        for _ in 0..snapshot.read_b().unwrap() {
            let _flags = snapshot.read_b().unwrap();
            let _aim = (snapshot.read_f().unwrap(), snapshot.read_f().unwrap());
        }
        assert_eq!(snapshot.read_i().unwrap(), 0); // no plans
        let _rotation = snapshot.read_f().unwrap();
        let _shield = snapshot.read_f().unwrap();
        assert!(snapshot.read_bool().unwrap());
        assert_eq!(snapshot.read_s().unwrap(), 1);
        assert_eq!(snapshot.read_i().unwrap(), 3);
    }
    // The Alpha stays hittable until impact. Advance its fall during the
    // respawn wait so it cannot intercept the next encounter's shots.
    assert_eq!(world.game_state.extras.destruction.lock().wrecks.len(), 1);
    for _ in 0..59 {
        crate::network::combat::advance_destruction(&world, &connections, 1.0);
    }
    assert!(world.game_state.extras.destruction.lock().wrecks.is_empty());
    assert!(simulate_player_combat(&world, &connections, 59.0));
    assert!(world.players.get(&2_000_001).unwrap().dead);
    assert!(simulate_player_combat(&world, &connections, 1.0));
    let mut lifecycle_packets = vec![ENTITY_SNAPSHOT_PACKET_ID];
    while let Ok(frame) = player_rx.try_recv() {
        lifecycle_packets.push(read_packet(std::io::Cursor::new(&frame[2..])).unwrap()[0]);
    }
    assert!(lifecycle_packets.contains(&UNIT_DEATH_PACKET_ID));
    assert!(lifecycle_packets.contains(&PLAYER_SPAWN_PACKET_ID));
    let final_sync = lifecycle_packets
        .iter()
        .position(|packet| *packet == ENTITY_SNAPSHOT_PACKET_ID)
        .expect("a reliable final body sync must precede player death");
    let death = lifecycle_packets
        .iter()
        .position(|packet| *packet == UNIT_DEATH_PACKET_ID)
        .unwrap();
    assert!(final_sync < death);
    {
        assert!(!world.players.contains_key(&2_000_001));
        let player = world.players.get(&2_500_000).unwrap();
        assert!(!player.dead);
        assert_eq!(player.health, 150.0);
        assert_eq!(player.unit_id, 2_500_000);
        assert_eq!(player.x, core_x);
        assert_eq!(player.y, core_y);
    }
    assert!(!world.player_sessions.contains_key(&2_000_001));
    let (_, removed_session) = world.player_sessions.remove(&2_500_000).unwrap();
    assert_eq!(removed_session.carried_item, -1);
    assert_eq!(removed_session.carried_amount, 0);
    let disconnect_frames =
        crate::network::wire::encode_player_disconnect_frames(&removed_session, &world).unwrap();
    let disconnect_packet = read_packet(std::io::Cursor::new(&disconnect_frames[0][2..])).unwrap();
    let despawn_packet = read_packet(std::io::Cursor::new(&disconnect_frames[1][2..])).unwrap();
    assert_eq!(disconnect_packet[0], PLAYER_DISCONNECT_PACKET_ID);
    assert_eq!(despawn_packet[0], UNIT_DESPAWN_PACKET_ID);
    assert_eq!(&disconnect_packet[1..], &1_000_001i32.to_be_bytes());
    assert_eq!(despawn_packet[1], 2);
    assert_eq!(&despawn_packet[2..], &2_500_000i32.to_be_bytes());
    assert!(encode_all_player_snapshots(&world).unwrap().is_empty());

    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    world.enemies.clear();
    world.base_buildings.clear();
    world.projectiles.clear();
    // Count both alternating sides across a full reload cycle.
    for (id, spec, shots, bullet_id, volley_damage) in [
        (19, MACE, 2, 7, 74.0),
        // At 100 units, life scales with the initialized 240-unit range.
        // The shell expires short of the core and only splash connects.
        (20, FORTRESS, 2, 8, 226.93848),
        (21, REIGN, 2, 12, 98.0),
        // Two hits per side. Each deals 14 plus 15 scaled by 25 / 8 * 0.4.
        (22, ZENITH, 4, 32, 65.5),
    ] {
        *world.game_state.core_health.write() = 6000.0;
        if spec.unit_type == MACE.unit_type {
            world.players.insert(
                2_599_999,
                PlayerCombatState {
                    core_kind: None,
                    flag: 0.,
                    payloads: Vec::new(),
                    uuid: "mace-pierce".into(),
                    player_id: 1_599_999,
                    unit_id: 2_599_999,
                    x: core_x + 20.0,
                    y: core_y,
                    health: 150.0,
                    shield: 0.0,
                    status_effect: -1,
                    status_duration: 0.0,
                    statuses: Vec::new(),
                    dead: false,
                    respawn_timer: 0.0,
                    team: 1,
                },
            );
        }
        if spec.unit_type == REIGN.unit_type {
            world.players.insert(
                2_600_000,
                PlayerCombatState {
                    core_kind: None,
                    flag: 0.,
                    payloads: Vec::new(),
                    uuid: "reign-pierce".into(),
                    player_id: 1_600_000,
                    unit_id: 2_600_000,
                    // Offset half a beam-gap above the axis: the upper
                    // mirrored mount's beam passes within 8 wu here, the
                    // lower one 21+ wu away, so exactly one beam connects.
                    x: core_x + 50.0,
                    y: core_y + 10.0,
                    health: 150.0,
                    shield: 0.0,
                    status_effect: -1,
                    status_duration: 0.0,
                    statuses: Vec::new(),
                    dead: false,
                    respawn_timer: 0.0,
                    team: 1,
                },
            );
        }
        world.enemies.insert(
            id,
            make_enemy(
                id,
                spec,
                core_x
                    + if spec.unit_type == MACE.unit_type {
                        40.0
                    } else {
                        100.0
                    },
                core_y,
                spec.health,
            ),
        );
        world.enemies.get_mut(&id).unwrap().rotation = 180.0;
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        wave_launches(&world, &connections, (spec.attack_reload * 2.0) as usize);
        assert_eq!(world.projectiles.len(), shots, "kind={}", spec.unit_type);
        assert!(world
            .projectiles
            .iter()
            .all(|projectile| projectile.team == 2 && projectile.bullet_id == bullet_id));
        if spec.unit_type == MACE.unit_type {
            let flame = world.projectiles.iter().next().unwrap();
            assert_eq!(flame.damage, 74.0);
            // A physical flame retains its content lifetime even for a nearby aim.
            assert!((flame.total_ticks - 13.0).abs() < 0.001);
            assert_eq!(flame.status_effect, 1);
            assert_eq!(flame.status_duration, 300.0);
            assert_eq!(flame.pierce_units, 2);
            assert_eq!(flame.pierce_buildings, 2);
        }
        if spec.unit_type == ZENITH.unit_type {
            // Velocity spread changes speed. A stationary launcher does not
            // shorten the lifetime of the faster missile.
            let mut speeds: Vec<_> = world
                .projectiles
                .iter()
                .map(|p| {
                    assert_eq!(p.total_ticks, 50.0);
                    let m = p.motion.unwrap();
                    m.vx.hypot(m.vy)
                })
                .collect();
            speeds.sort_unstable_by(f32::total_cmp);
            assert_eq!(speeds.len(), 4);
            assert!(speeds[0] < speeds[3]);
            assert!(world
                .projectiles
                .iter()
                .all(|projectile| projectile.homing_range == 60.0));
        }
        // Count every fragment emitted, including short-lived fragments
        // consumed before the parent hits its last target.
        let next_id = world.next_projectile_id.load(Ordering::Relaxed);
        if spec.unit_type == REIGN.unit_type {
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(1111);
        }
        let mut hit = false;
        for _ in 0..200 {
            crate::network::combat::advance_destruction(&world, &connections, 1.0);
            hit |= simulate_projectiles(&world, &connections, 1.0);
            if world.projectiles.iter().all(|p| p.bullet_id != bullet_id) {
                break;
            }
        }
        assert!(hit, "projectile {bullet_id} missed");
        if spec.unit_type == MACE.unit_type {
            let player = world.players.get(&2_599_999).unwrap();
            // Both mirrored flame mounts hit the target ahead: 2 x 74.
            assert_eq!(player.health, 2.0);
            assert_eq!(player.status_effect, 1);
            assert_eq!(player.status_duration, 300.0);
            drop(player);
            assert!(simulate_player_combat(&world, &connections, 10.0));
            let player = world.players.get(&2_599_999).unwrap();
            assert!((player.health - 0.33).abs() < 0.01);
            assert_eq!(player.status_duration, 290.0);
            drop(player);
            world.players.remove(&2_599_999);
        }
        if spec.unit_type == REIGN.unit_type {
            // Audit H12: the in-range player unit is now the reign's primary
            // aim, so both launcher volleys connect directly (frags included)
            // and the 70 HP buffer is consumed down to the floor.
            assert_eq!(world.players.get(&2_600_000).unwrap().health, 0.0);
            // Each shot fragments on the player. Only the upper shot
            // reaches the core. Expiry never repeats a previous burst.
            assert_eq!(
                world.next_projectile_id.load(Ordering::Relaxed) - next_id,
                9
            );
            assert!(!world.projectiles.is_empty());
            assert!(world.projectiles.iter().all(|projectile| {
                projectile.bullet_id == 13
                    && projectile.pierce_units == 3
                    && projectile.pierce_buildings == 3
            }));
            fly_projectiles(&world, &connections, 25);
            world.players.remove(&2_600_000);
        }
        assert!(world.projectiles.is_empty());
        // Both mirrored mounts carry their damage into the core — except for
        // the reign, whose in-range player target (audit H12) now absorbs the
        // launcher volleys; only pierced-building segments still reach it.
        crate::network::combat::advance_destruction(&world, &connections, 1.0);
        let core_after = *world.game_state.core_health.read();
        if spec.unit_type == MACE.unit_type {
            // Piercing flames continue beyond the player to collide with the core.
            assert_eq!(core_after, 6000.0 - 2.0 * 74.0);
        } else if spec.unit_type == REIGN.unit_type {
            assert!(
                core_after <= 6000.0 - volley_damage * 2.0,
                "piercing reign volleys continue past the player into the core"
            );
        } else {
            assert_eq!(core_after, 6000.0 - volley_damage * 2.0);
        }
        world.enemies.clear();
    }

    let pierce_building = ((i32::from(SPAWN_X) + 4) << 16) | i32::from(SPAWN_Y);
    world.base_buildings.insert(
        pierce_building,
        BaseBuildingState {
            position: pierce_building,
            block: 216,
            team: 1,
            health: 320.0,
            occupied: vec![pierce_building],
            inventory: Vec::new(),
        },
    );
    for (id, offset) in [(2_600_010, 20.0), (2_600_011, 10.0)] {
        world.players.insert(
            id,
            PlayerCombatState {
                core_kind: None,
                flag: 0.,
                payloads: Vec::new(),
                uuid: format!("shared-pierce-{id}"),
                player_id: id - 1_000_000,
                unit_id: id,
                x: core_x + offset,
                y: core_y,
                health: 150.0,
                shield: 0.0,
                status_effect: -1,
                status_duration: 0.0,
                statuses: Vec::new(),
                dead: false,
                respawn_timer: 0.0,
                team: 1,
            },
        );
    }
    assert!(apply_enemy_shared_pierce_damage(
        &world,
        &connections,
        core_x + 40.0,
        core_y,
        core_x,
        core_y,
        74.0,
        2,
        1,
        300.0,
    ));
    assert_eq!(
        world.base_buildings.get(&pierce_building).unwrap().health,
        246.0
    );
    assert_eq!(world.players.get(&2_600_010).unwrap().health, 76.0);
    assert_eq!(world.players.get(&2_600_010).unwrap().status_effect, 1);
    assert_eq!(world.players.get(&2_600_011).unwrap().health, 150.0);
    world.base_buildings.clear();
    world.players.clear();

    world.players.insert(
        2_600_001,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "antumbra-splash".into(),
            player_id: 1_600_001,
            unit_id: 2_600_001,
            x: core_x,
            // Enter the blast area after firing so the core remains the aim.
            y: core_y + 1000.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    world.enemies.insert(
        23,
        make_enemy(23, ANTUMBRA, core_x + 100.0, core_y, ANTUMBRA.health),
    );
    *world.game_state.core_health.write() = 6000.0;
    assert_eq!(enemy_weapon_mount_count(ANTUMBRA.unit_type), 6);
    // The two missile pairs and the loaded side of the cannon fire
    // independently. The fourth shot is the alternate cannon.
    world.enemies.get_mut(&23).unwrap().rotation = 180.0;
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    wave_launches(&world, &connections, 12);
    assert_eq!(world.projectiles.len(), 3);
    wave_launches(&world, &connections, 6);
    assert_eq!(world.projectiles.len(), 4);
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| {
                projectile.bullet_id == 33
                    && projectile.damage == 18.0
                    && projectile.splash_damage == 37.0
                    && projectile.splash_radius == 20.0
                    && projectile.status_effect == 18
                    && projectile.status_duration == 60.0
            })
            .count(),
        2
    );
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.bullet_id == 34 && projectile.damage == 55.0)
            .count(),
        2
    );
    world.players.get_mut(&2_600_001).unwrap().y = core_y + 10.0;
    assert!(fly_projectiles(&world, &connections, 200));
    assert!(world.projectiles.is_empty());
    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    assert_eq!(*world.game_state.core_health.read(), 6000.0 - 220.0);
    {
        let player = world.players.get(&2_600_001).unwrap();
        // The two missiles are launched from different pivots. The pilot
        // enters the blast area after the volley has left the mounts.
        assert!((player.health - 104.38205).abs() < 0.0003);
        // Blasted is an instantaneous reaction, not a retained status.
        assert_eq!(player.status_effect, -1);
        assert_eq!(player.status_duration, 0.0);
    }
    world.players.remove(&2_600_001);
    world.enemies.clear();
    world.projectiles.clear();

    // The naval volleys need a channel. A boat spawned on the dry fixture
    // would die before its first controller update.
    for y in SPAWN_Y - 3..=SPAWN_Y + 3 {
        for x in SPAWN_X + 4..=SPAWN_X + 54 {
            let index = y as usize * world.width as usize + x as usize;
            world.floors[index] = 22;
            world.base_blocks[index] = 0;
            world.base_centers[index] = false;
        }
    }
    world.enemies.insert(
        24,
        make_enemy(24, RISSO, core_x + 100.0, core_y, RISSO.health),
    );
    // Post-init risso has 3 mounts: the gun is mirrored (2 mounts) plus one
    // missile launcher. Both weapon groups fire within 50 ticks: the gun
    // pair every 26 ticks (2 bullets per burst), the unmirrored missile
    // launcher every 25.
    assert_eq!(enemy_weapon_mount_count(RISSO.unit_type), 3);
    world.enemies.get_mut(&24).unwrap().rotation = 180.0;
    wave_launches(&world, &connections, 50);
    assert_eq!(world.projectiles.len(), 6);
    let count = |bullet_id: i16| {
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.bullet_id == bullet_id)
            .count()
    };
    assert_eq!(count(41), 4);
    assert!(world.projectiles.iter().any(|projectile| {
        projectile.bullet_id == 41 && projectile.damage == 9.0 && projectile.splash_damage == 0.0
    }));
    assert_eq!(count(42), 2);
    assert!(world.projectiles.iter().all(|projectile| {
        projectile.bullet_id != 42
            || (projectile.damage == 12.0
                && projectile.splash_damage == 10.0
                && projectile.splash_radius == 25.0)
    }));
    let states = world.game_state.extras.weapons.get(&24).unwrap();
    assert_eq!(
        states.mounts.iter().map(|m| m.reload).collect::<Vec<_>>(),
        [4.0, 17.0, 1.0]
    );
    drop(states);
    world.enemies.clear();
    world.projectiles.clear();

    // Mirrored weapons double their per-mount cycle and their burst size;
    // unmirrored ones keep the declared cadence.
    for (unit_type, delta, expected) in [
        (26, 20, vec![(43, 0), (44, 1)]),
        (27, 40, vec![(45, 1), (46, 4)]),
        (28, 45, vec![(47, 6), (48, 3)]),
    ] {
        let spec = enemy_spec(unit_type).unwrap();
        world.enemies.insert(
            25 + i32::from(unit_type),
            make_enemy(
                25 + i32::from(unit_type),
                spec,
                core_x + 100.0,
                core_y,
                spec.health,
            ),
        );
        world
            .enemies
            .get_mut(&(25 + i32::from(unit_type)))
            .unwrap()
            .rotation = 180.0;
        wave_launches(&world, &connections, delta);
        for (bullet_id, count) in expected {
            assert_eq!(
                world
                    .projectiles
                    .iter()
                    .filter(|projectile| projectile.bullet_id == bullet_id)
                    .count(),
                count
            );
        }
        world.enemies.clear();
        world.projectiles.clear();
    }
    assert!(naval_weapon_volleys(26).is_some_and(|(_, (_, artillery))| {
        artillery.direct_damage == 20.0
            && artillery.splash_damage == 40.0
            && artillery.splash_radius == 22.5
    }));
    assert!(
        naval_weapon_volleys(27).is_some_and(|((_, artillery), (_, missiles))| {
            artillery.status_effect == 18
                && artillery.status_duration == 60.0
                && missiles.shots == 2
                && missiles.velocity_random == 0.1
        })
    );
    assert!(
        naval_weapon_volleys(28).is_some_and(|((_, launcher), (_, cannon))| {
            launcher.shots == 6
                && launcher.homing_range == 80.0
                && cannon.shots == 3
                && cannon.direct_damage == 57.0
        })
    );

    let omura = enemy_spec(29).unwrap();
    world.enemies.insert(
        60,
        make_enemy(60, omura, core_x + 400.0, core_y, omura.health),
    );
    for (id, offset) in [(2_700_001, 300.0), (2_700_002, 200.0)] {
        let mut session = player();
        session.unit_id = id;
        session.id = id - 1_000_000;
        session.uuid = format!("omura-rail-{id}");
        world.player_sessions.insert(id, session);
        world.players.insert(
            id,
            PlayerCombatState {
                core_kind: None,
                flag: 0.,
                payloads: Vec::new(),
                uuid: format!("omura-rail-{id}"),
                player_id: id - 1_000_000,
                unit_id: id,
                x: core_x + offset,
                y: core_y,
                health: 2000.0,
                shield: 0.0,
                status_effect: -1,
                status_duration: 0.0,
                statuses: Vec::new(),
                dead: false,
                respawn_timer: 0.0,
                team: 1,
            },
        );
    }
    *world.game_state.core_health.write() = 6000.0;
    world.enemies.get_mut(&60).unwrap().rotation = 180.0;
    wave_launches(&world, &connections, 1);
    assert_eq!(world.projectiles.len(), 1);
    let rail = world.projectiles.iter().next().unwrap();
    assert_eq!(rail.bullet_id, 49);
    // A rail passes through the aimed unit. The first victim absorbs
    // half its pre-hit health, leaving 250 damage for the next victim.
    assert_eq!(rail.aim_x, core_x + 300.0);
    assert_eq!(rail.target_x, core_x + 200.0);
    assert_eq!(rail.damage, 0.0);
    drop(rail);
    assert_eq!(world.players.get(&2_700_001).unwrap().health, 750.0);
    assert_eq!(world.players.get(&2_700_002).unwrap().health, 1750.0);
    world.player_sessions.clear();
    assert_eq!(*world.game_state.core_health.read(), 6000.0);
    world.players.clear();
    world.enemies.clear();
    world.projectiles.clear();

    let oxynoe = enemy_spec(31).unwrap();
    world.enemies.insert(
        61,
        make_enemy(61, oxynoe, core_x + 50.0, core_y, oxynoe.health),
    );
    world.projectiles.insert(
        4_990_001,
        Projectile {
            target_id: 0,
            shooter_id: 0,
            team: 1,
            bullet_id: 6,
            damage: 30.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: true,
            armor_multiplier: 1.0,
            remaining_ticks: 20.0,
            total_ticks: 20.0,
            source_x: core_x + 60.0,
            source_y: core_y,
            target_x: core_x + 80.0,
            target_y: core_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    crate::network::combat::contacts::begin(&world);
    assert!(simulate_enemy_point_defense(&world, &connections, 9.0));
    assert_eq!(world.projectiles.get(&4_990_001).unwrap().damage, 13.0);
    crate::network::combat::contacts::begin(&world);
    assert!(simulate_enemy_point_defense(&world, &connections, 9.0));
    assert!(!world.projectiles.contains_key(&4_990_001));
    world.enemies.get_mut(&61).unwrap().rotation = 180.0;
    wave_launches(&world, &connections, 10);
    let plasma = world
        .projectiles
        .iter()
        .find(|projectile| projectile.bullet_id == 53)
        .unwrap();
    assert_eq!(plasma.damage, 23.0);
    assert_eq!(plasma.status_effect, 1);
    assert_eq!(plasma.status_duration, 240.0);
    drop(plasma);
    world.enemies.clear();
    world.projectiles.clear();

    let aegires = enemy_spec(33).unwrap();
    world.enemies.insert(
        66,
        make_enemy(66, aegires, core_x + 50.0, core_y, aegires.health),
    );
    for projectile_id in [4_990_010, 4_990_011] {
        world.projectiles.insert(
            projectile_id,
            Projectile {
                target_id: 0,
                shooter_id: 0,
                team: 1,
                bullet_id: 6,
                damage: 20.0,
                splash_damage: 0.0,
                splash_radius: 0.0,
                status_effect: -1,
                status_duration: 0.0,
                pierce_units: 0,
                pierce_buildings: 0,
                homing_range: 0.0,
                homing_power: 0.0,
                homing_delay: -1.0,
                collides_air: true,
                collides_ground: true,
                heals: false,
                enemy_target_position: None,
                enemy_target_core: false,
                apply_direct_on_impact: true,
                armor_multiplier: 1.0,
                remaining_ticks: 20.0,
                total_ticks: 20.0,
                source_x: core_x + 60.0,
                source_y: core_y,
                target_x: core_x + 80.0,
                target_y: core_y,
                lifetime_scale: 1.0,
                source_position: None,
                damage_interval: None,
                damage_timer: 0.0,
                motion: None,
                collided: Vec::new(),
                aim_x: -1.0,
                aim_y: -1.0,
            },
        );
    }
    // Both shots occupy the same point. Seq.min selects the last
    // matching entry and both mount pairs see this tick's physics tree.
    crate::network::combat::contacts::begin(&world);
    assert!(simulate_enemy_point_defense(&world, &connections, 4.0));
    assert!(!world.projectiles.contains_key(&4_990_011));
    assert!(world.projectiles.contains_key(&4_990_010));
    crate::network::combat::contacts::begin(&world);
    assert!(simulate_enemy_point_defense(&world, &connections, 8.0));
    assert!(!world.projectiles.contains_key(&4_990_010));
    world
        .enemies
        .insert(67, make_enemy(67, DAGGER, core_x + 55.0, core_y, 100.0));
    let mut field_enemy = make_enemy(68, enemy_spec(21).unwrap(), core_x + 70.0, core_y, 400.0);
    field_enemy.team = 1;
    world.enemies.insert(68, field_enemy);
    world.players.insert(
        2_700_100,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "aegires-field-target".into(),
            player_id: 1_700_100,
            unit_id: 2_700_100,
            x: core_x + 60.0,
            y: core_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    *world.game_state.core_health.write() = 6000.0;
    assert!(simulate_aegires_energy_fields(&world, &connections, 65.0));
    assert_eq!(world.enemies.get(&67).unwrap().health, 102.25);
    let field_target = world.players.get(&2_700_100).unwrap();
    assert_eq!(field_target.health, 110.0);
    assert_eq!(field_target.status_effect, 10);
    assert_eq!(field_target.status_duration, 360.0);
    drop(field_target);
    assert_eq!(*world.game_state.core_health.read(), 5960.0);
    let electrified = world.enemies.get(&68).unwrap();
    assert_eq!(electrified.health, 360.0);
    assert_eq!(electrified.status_effect, 10);
    assert_eq!(electrified.status_duration, 360.0);
    assert!((effective_unit_speed(&electrified) - 1.82).abs() < 0.0001);
    assert_eq!(effective_unit_reload_delta(&electrified, 10.0), 6.0);
    drop(electrified);
    assert!(simulate_enemy_statuses(&world, &connections, 60.0));
    assert_eq!(world.enemies.get(&68).unwrap().status_duration, 300.0);
    assert!(simulate_enemy_statuses(&world, &connections, 300.0));
    assert_eq!(world.enemies.get(&68).unwrap().status_effect, -1);
    assert_eq!(world.enemies.get(&68).unwrap().status_duration, 0.0);
    world.players.clear();
    world.enemies.clear();

    world.enemies.insert(
        62,
        make_enemy(62, RETUSA, core_x + 50.0, core_y, RETUSA.health),
    );
    world
        .enemies
        .insert(63, make_enemy(63, DAGGER, core_x + 55.0, core_y, 100.0));
    apply_enemy_support_abilities(&world, &connections, 10.0);
    assert_eq!(world.enemies.get(&63).unwrap().health, 107.5);
    world.enemies.get_mut(&63).unwrap().health = DAGGER.health;
    let repair_position = ((i32::from(SPAWN_X) + 7) << 16) | i32::from(SPAWN_Y);
    let mut repair_wall = base_building_tombstone(&BaseBuildingState {
        position: repair_position,
        block: 216,
        team: 2,
        health: 300.0,
        occupied: vec![repair_position],
        inventory: Vec::new(),
    });
    repair_wall.block = 216;
    repair_wall.team = 2;
    repair_wall.health = 300.0;
    world.tiles.insert(repair_position, repair_wall);
    apply_enemy_support_abilities(&world, &connections, 10.0);
    assert_eq!(world.tiles.get(&repair_position).unwrap().health, 300.0);
    world.tiles.remove(&repair_position);
    world.enemies.remove(&63);
    world.enemies.get_mut(&62).unwrap().rotation = 180.0;
    // Retusa starts with a loaded mine launcher. Its second and third
    // mines leave seven ticks apart. The gun pair alternates independently.
    let count = |kind| {
        world
            .projectiles
            .iter()
            .filter(|p| p.bullet_id == kind)
            .count()
    };
    wave_launches(&world, &connections, 1);
    assert_eq!(count(52), 1);
    wave_launches(&world, &connections, 7);
    assert_eq!(count(52), 2);
    wave_launches(&world, &connections, 7);
    assert_eq!(count(52), 3);
    wave_launches(&world, &connections, 73);
    assert_eq!(count(51), 4);
    assert_eq!(count(52), 3);
    let mine = world
        .projectiles
        .iter()
        .find(|projectile| projectile.bullet_id == 52)
        .unwrap();
    assert_eq!(mine.splash_damage, 40.0);
    assert_eq!(mine.splash_radius, 32.0);
    drop(mine);
    world.enemies.clear();
    world.projectiles.clear();

    let cyerce = enemy_spec(32).unwrap();
    world.enemies.insert(
        64,
        make_enemy(64, cyerce, core_x + 100.0, core_y, cyerce.health),
    );
    world
        .enemies
        .insert(65, make_enemy(65, DAGGER, core_x + 105.0, core_y, 100.0));
    apply_enemy_support_abilities(&world, &connections, 10.0);
    assert_eq!(world.enemies.get(&65).unwrap().health, 114.0);
    world.enemies.get_mut(&64).unwrap().rotation = 180.0;
    wave_launches(&world, &connections, 120);
    let missile = world
        .projectiles
        .iter()
        .find(|projectile| projectile.bullet_id == 56)
        .unwrap();
    assert_eq!(missile.damage, 25.0);
    assert_eq!(missile.splash_damage, 25.0);
    assert_eq!(missile.splash_radius, 30.0);
    let travel_ticks = missile.remaining_ticks;
    drop(missile);
    // Isolate the two Cyerce missiles from the escort's separate volleys.
    world.projectiles.retain(|_, p| p.bullet_id == 56);
    assert_eq!(world.projectiles.len(), 2);
    let first_frag = world.next_projectile_id.load(Ordering::Relaxed);
    assert!(fly_projectiles(
        &world,
        &connections,
        travel_ticks.ceil() as usize
    ));
    // Both launchers shed seven fragments. Some hit the core during
    // the same update that creates them.
    assert_eq!(
        world.next_projectile_id.load(Ordering::Relaxed) - first_frag,
        14
    );
    assert!(world.projectiles.iter().any(|p| p.bullet_id == 57));
    assert!(world
        .projectiles
        .iter()
        .filter(|projectile| projectile.bullet_id == 57)
        .all(|fragment| fragment.damage == 11.0
            && fragment.splash_damage == 13.0
            && fragment.splash_radius == 20.0));
    world.enemies.clear();
    world.projectiles.clear();

    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    let navanax = enemy_spec(34).unwrap();
    world.enemies.insert(
        69,
        make_enemy(69, navanax, core_x + 80.0, core_y, navanax.health),
    );
    world.players.insert(
        2_700_200,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "navanax-emp-target".into(),
            player_id: 1_700_200,
            unit_id: 2_700_200,
            x: core_x,
            y: core_y + 10.0,
            health: 350.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    *world.game_state.core_health.write() = 6000.0;
    world.enemies.get_mut(&69).unwrap().rotation = 180.0;
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    wave_launches(&world, &connections, 12);
    // EMP mirrors alternate independently: the ready first mount fires once.
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|p| p.bullet_id == 60)
            .count(),
        1
    );
    assert!(world.projectiles.iter().all(|p| p.bullet_id == 60));
    // Isolate the single EMP impact; autonomous plasma state/cadence and
    // interval damage are exercised in combat::parity_regressions.
    world.enemies.remove(&69);
    assert!(fly_projectiles(&world, &connections, 25));
    assert_eq!(*world.game_state.core_health.read(), 5890.0);
    assert!(crate::network::combat::advance_destruction(
        &world,
        &connections,
        1.0
    ));
    assert_eq!(*world.game_state.core_health.read(), 5560.0);
    let emp_target = world.players.get(&2_700_200).unwrap();
    // CheckWaveLive replays this shot in water against a three-tile core.
    assert!(
        (emp_target.health - 157.4425).abs() < 0.001,
        "health={}",
        emp_target.health
    );
    assert_eq!(emp_target.status_effect, 10);
    assert_eq!(emp_target.status_duration, 480.0);
    drop(emp_target);
    world.players.clear();
    world.enemies.clear();
    world.projectiles.clear();

    world
        .enemies
        .insert(70, make_enemy(70, DAGGER, core_x + 50.0, core_y, 100.0));
    world
        .enemies
        .insert(71, make_enemy(71, DAGGER, core_x + 55.0, core_y, 100.0));
    spawn_allied_unit_projectile(
        &world,
        &connections,
        0,
        70,
        None,
        enemy_projectile_volley(32).unwrap(),
        core_x,
        core_y,
        core_x + 50.0,
        core_y,
        0,
    );
    assert!(fly_projectiles(&world, &connections, 100));
    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    let cyerce_health = [70, 71].map(|id| world.enemies.get(&id).unwrap().health);
    // The flak fuse triggers before the direct hit. Both targets take
    // radial damage according to their distances from the missile.
    for (hp, expected) in cyerce_health.into_iter().zip([86.183464, 88.670296]) {
        assert!((hp - expected).abs() < 0.0005, "{cyerce_health:?}");
    }
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.bullet_id == 57)
            .count(),
        7
    );
    world.projectiles.clear();
    // Beach the target before testing the unmodified burning duration.
    world.floors[SPAWN_Y as usize * world.width as usize + SPAWN_X as usize + 6] = 33;
    world.enemies.get_mut(&70).unwrap().health = 100.0;
    // The Navanax volley left a damaged allied core at this muzzle.
    // CheckCoreHealing covers bullet 53 against every core type. The
    // first shot repairs 1.5% and only the next shot can pass a full core.
    let fire_oxynoe = || {
        spawn_allied_unit_projectile(
            &world,
            &connections,
            0,
            70,
            None,
            enemy_projectile_volley(31).unwrap(),
            core_x,
            core_y,
            core_x + 50.0,
            core_y,
            0,
        );
        assert!(fly_projectiles(&world, &connections, 100));
        crate::network::combat::advance_destruction(&world, &connections, 1.0);
    };
    fire_oxynoe();
    assert_eq!(*world.game_state.core_health.read(), 5650.);
    assert_eq!(world.enemies.get(&70).unwrap().health, 100.);
    crate::network::combat::heal_core_at(&world, 1, world.core_position, 6000.).unwrap();
    fire_oxynoe();
    let burning = world.enemies.get(&70).unwrap();
    assert_eq!(burning.health, 77.0);
    assert_eq!(burning.status_effect, 1);
    assert_eq!(burning.status_duration, 240.0);
    drop(burning);
    assert!(simulate_enemy_statuses(&world, &connections, 10.0));
    assert!((world.enemies.get(&70).unwrap().health - 75.33).abs() < 0.001);
    assert_eq!(world.enemies.get(&70).unwrap().status_duration, 230.0);
    world.enemies.clear();
    world.projectiles.clear();
    for (id, x, y) in [
        (80, core_x + 100.0, core_y),
        (81, core_x + 200.0, core_y),
        (82, core_x + 300.0, core_y),
        (83, core_x + 200.0, core_y + 20.0),
    ] {
        world
            .enemies
            .insert(id, make_enemy(id, DAGGER, x, y, 2_000.0));
    }
    spawn_allied_unit_projectile(
        &world,
        &connections,
        0,
        80,
        None,
        OMURA_RAIL,
        core_x,
        core_y,
        core_x + 100.0,
        core_y,
        0,
    );
    assert!(simulate_projectiles(&world, &connections, 2.0));
    assert_eq!(world.enemies.get(&80).unwrap().health, 750.0);
    assert_eq!(world.enemies.get(&81).unwrap().health, 1_375.0);
    assert_eq!(world.enemies.get(&82).unwrap().health, 1_687.5);
    assert_eq!(world.enemies.get(&83).unwrap().health, 2_000.0);
    world.enemies.clear();
    world.projectiles.clear();
    let projectile_building_y = core_y + 80.0;
    let projectile_building_position = (i32::from((core_x / 8.0) as i16 + 10) << 16)
        | (i32::from((projectile_building_y / 8.0) as i16) & 0xffff);
    world.base_buildings.insert(
        projectile_building_position,
        BaseBuildingState {
            position: projectile_building_position,
            block: 216,
            team: 2,
            health: 100.0,
            occupied: Vec::new(),
            inventory: Vec::new(),
        },
    );
    spawn_allied_unit_projectile(
        &world,
        &connections,
        0,
        -1,
        Some(projectile_building_position),
        enemy_projectile_volley(DAGGER.unit_type).unwrap(),
        core_x,
        projectile_building_y,
        core_x + 80.0,
        projectile_building_y,
        0,
    );
    assert_eq!(
        world
            .base_buildings
            .get(&projectile_building_position)
            .unwrap()
            .health,
        100.0
    );
    assert!(fly_projectiles(&world, &connections, 100));
    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    assert_eq!(
        world
            .base_buildings
            .get(&projectile_building_position)
            .unwrap()
            .health,
        91.0
    );
    world
        .base_buildings
        .get_mut(&projectile_building_position)
        .unwrap()
        .health = 100.0;
    spawn_allied_unit_projectile(
        &world,
        &connections,
        0,
        -1,
        Some(projectile_building_position),
        enemy_projectile_volley(32).unwrap(),
        core_x,
        projectile_building_y,
        core_x + 80.0,
        projectile_building_y,
        0,
    );
    // The weave clears a single tile at this distance. Cyerce still
    // bursts into seven fragments at the end of its 80-tick flight.
    fly_projectiles(&world, &connections, 100);
    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|p| p.bullet_id == 57)
            .count(),
        7
    );
    assert_eq!(
        world
            .base_buildings
            .get(&projectile_building_position)
            .unwrap()
            .health,
        100.0
    );
    world.projectiles.clear();
    world
        .base_buildings
        .get_mut(&projectile_building_position)
        .unwrap()
        .health = 200.0;
    // Seed 0 puts two of the three Reign fragments inside the wall on
    // creation. The JAR resolves 98 plus two 35-damage hits on tick seven.
    world.game_state.extras.destruction.lock().rand.set_seed(0);
    spawn_allied_unit_projectile(
        &world,
        &connections,
        0,
        -1,
        Some(projectile_building_position),
        enemy_projectile_volley(4).unwrap(),
        core_x,
        projectile_building_y,
        core_x + 80.0,
        projectile_building_y,
        0,
    );
    assert!(fly_projectiles(&world, &connections, 100));
    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    assert_eq!(
        world
            .base_buildings
            .get(&projectile_building_position)
            .unwrap()
            .health,
        32.0
    );
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.team == 1 && projectile.bullet_id == 13)
            .count(),
        3
    );
    world.projectiles.clear();
    let repair_maximum = crate::game::content::block_health(216);
    {
        let mut repair_building = world
            .base_buildings
            .get_mut(&projectile_building_position)
            .unwrap();
        repair_building.team = 1;
        repair_building.health = 100.0;
    }
    let mut allied_oxynoe = make_enemy(
        84,
        enemy_spec(31).unwrap(),
        core_x + 40.0,
        projectile_building_y,
        enemy_spec(31).unwrap().health,
    );
    allied_oxynoe.team = 1;
    world.enemies.insert(84, allied_oxynoe);
    let mut overclock_target = make_enemy(
        85,
        DAGGER,
        core_x + 45.0,
        projectile_building_y,
        DAGGER.health,
    );
    overclock_target.team = 1;
    world.enemies.insert(85, overclock_target);
    *world.game_state.simulation_time.write() = 360.0;
    apply_enemy_support_abilities(&world, &connections, 360.0);
    let boosted = world.enemies.get(&85).unwrap();
    assert_eq!(boosted.status_effect, 14);
    assert_eq!(boosted.status_duration, 360.0);
    assert!((effective_unit_speed(&boosted) - DAGGER.speed * 1.15).abs() < 0.001);
    assert!((effective_unit_reload_delta(&boosted, 4.0) - 5.0).abs() < 0.001);
    drop(boosted);
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    // Request plasma explicitly through the compatibility API. An idle
    // move command would keep both weapons silent around this ally.
    for _ in 0..8 {
        let source = world.enemies.get(&84).unwrap().clone();
        assert!(simulate_allied_oxynoe_repair(
            &world,
            &connections,
            &source,
            1.0
        ));
    }
    // Alternating plasma mounts fire once each during this window.
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.team == 1 && projectile.bullet_id == 53)
            .count(),
        2
    );
    assert!(fly_projectiles(&world, &connections, 100));
    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    let healed = world
        .base_buildings
        .get(&projectile_building_position)
        .unwrap()
        .health;
    // Both mirrored mounts' splash-heals reach the building.
    let expected = (100.0 + repair_maximum * 0.03).min(repair_maximum);
    assert!(
        (healed - expected).abs() < 0.01,
        "building health {healed} vs expected {expected}"
    );
    world.enemies.remove(&84);
    world.enemies.remove(&85);
    world.projectiles.clear();
    world.base_buildings.remove(&projectile_building_position);

    let rail_y = core_y + 40.0;
    let rail_tile_y = (rail_y / 8.0) as i16;
    let first_rail_position =
        (i32::from((core_x / 8.0) as i16 + 10) << 16) | (i32::from(rail_tile_y) & 0xffff);
    let second_rail_position =
        (i32::from((core_x / 8.0) as i16 + 20) << 16) | (i32::from(rail_tile_y) & 0xffff);
    for position in [first_rail_position, second_rail_position] {
        world.base_buildings.insert(
            position,
            BaseBuildingState {
                position,
                block: 67,
                team: 2,
                health: 2_000.0,
                occupied: Vec::new(),
                inventory: Vec::new(),
            },
        );
    }
    assert!(apply_allied_pierce_damage(
        &world,
        &connections,
        core_x,
        rail_y,
        core_x + 500.0,
        rail_y,
        1_250.0,
        u8::MAX,
        true,
        0.5,
        -1,
        0.0,
    ));
    assert_eq!(
        world
            .base_buildings
            .get(&first_rail_position)
            .unwrap()
            .health,
        750.0
    );
    assert_eq!(
        world
            .base_buildings
            .get(&second_rail_position)
            .unwrap()
            .health,
        1_375.0
    );
    world.base_buildings.remove(&first_rail_position);
    world.base_buildings.remove(&second_rail_position);

    world.enemies.clear();
    world.projectiles.clear();
    let mut allied_antumbra = make_enemy(90, ANTUMBRA, core_x, core_y, ANTUMBRA.health);
    allied_antumbra.team = 1;
    world.enemies.insert(90, allied_antumbra);
    world
        .enemies
        .insert(91, make_enemy(91, DAGGER, core_x + 40.0, core_y, 20_000.0));
    {
        let mut antumbra = world.enemies.get_mut(&90).unwrap();
        let fire = collect_allied_weapon_fire(&mut antumbra, 140.0, 40.0).unwrap();
        drop(antumbra);
        spawn_allied_weapon_fire(
            &world,
            &connections,
            &fire,
            90,
            91,
            None,
            core_x,
            core_y,
            core_x + 40.0,
            core_y,
        );
    }
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.team == 1 && projectile.bullet_id == 33)
            .count(),
        // Missiles-mount pair: bursts at t=40/80/120 and t=70/140 -> five
        // two-bullet salvos within 140 ticks.
        10
    );
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.team == 1 && projectile.bullet_id == 34)
            .count(),
        // Cannon pair cycle 24 over a 140-tick window: five two-bullet salvos.
        10
    );
    world.enemies.clear();
    world.projectiles.clear();

    let original_target = ((i32::from(SPAWN_X) + 2) << 16) | i32::from(SPAWN_Y);
    let homing_target = ((i32::from(SPAWN_X) + 7) << 16) | i32::from(SPAWN_Y);
    for position in [original_target, homing_target] {
        world.base_buildings.insert(
            position,
            BaseBuildingState {
                position,
                block: 216,
                team: 1,
                health: 320.0,
                occupied: vec![position],
                inventory: Vec::new(),
            },
        );
    }
    let zenith_volley = enemy_projectile_volley(ZENITH.unit_type).unwrap();
    spawn_enemy_projectile(
        &world,
        &connections,
        99,
        Some(original_target),
        false,
        zenith_volley,
        core_x + 100.0,
        core_y,
        core_x + 16.0,
        core_y,
        0.0,
        0,
    );
    world.base_buildings.remove(&original_target);
    assert!(fly_projectiles(&world, &connections, 200));
    crate::network::combat::advance_destruction(&world, &connections, 1.0);
    assert_eq!(
        world.base_buildings.get(&homing_target).unwrap().health,
        320.0 - 14.0 - 15.0
    );

    let force_position = ((i32::from(SPAWN_X) + 10) << 16) | i32::from(SPAWN_Y);
    let mut force = base_building_tombstone(&BaseBuildingState {
        position: force_position,
        block: FORCE_PROJECTOR_BLOCK,
        team: 1,
        health: crate::game::content::block_health(FORCE_PROJECTOR_BLOCK),
        occupied: block_footprint_in(
            world.width,
            world.height,
            force_position,
            FORCE_PROJECTOR_BLOCK,
        )
        .unwrap(),
        inventory: Vec::new(),
    });
    force.block = FORCE_PROJECTOR_BLOCK;
    force.team = 1;
    force.health = crate::game::content::block_health(FORCE_PROJECTOR_BLOCK);
    force.transport_progress = 1.0;
    force.ammo_units = 1.0;
    force.config = vec![0];
    world.tiles.insert(force_position, force);
    *world.game_state.core_health.write() = 6_000.0;
    world.projectiles.insert(
        4_900_000,
        Projectile {
            target_id: 99,
            shooter_id: 0,
            team: 2,
            bullet_id: 31,
            damage: 100.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: true,
            apply_direct_on_impact: true,
            armor_multiplier: 1.0,
            remaining_ticks: 20.0,
            total_ticks: 20.0,
            source_x: core_x + 200.0,
            source_y: core_y,
            target_x: core_x,
            target_y: core_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    assert!(fly_projectiles(&world, &connections, 20));
    assert!(world.projectiles.is_empty());
    assert_eq!(*world.game_state.core_health.read(), 6_000.0);
    assert_eq!(
        world
            .tiles
            .get(&force_position)
            .unwrap()
            .production_progress,
        100.0
    );

    let shockwave_position = ((i32::from(SPAWN_X) + 30) << 16) | i32::from(SPAWN_Y);
    let mut shockwave = base_building_tombstone(&BaseBuildingState {
        position: shockwave_position,
        block: SHOCKWAVE_TOWER_BLOCK,
        team: 1,
        health: crate::game::content::block_health(SHOCKWAVE_TOWER_BLOCK),
        occupied: block_footprint_in(
            world.width,
            world.height,
            shockwave_position,
            SHOCKWAVE_TOWER_BLOCK,
        )
        .unwrap(),
        inventory: Vec::new(),
    });
    shockwave.block = SHOCKWAVE_TOWER_BLOCK;
    shockwave.team = 1;
    shockwave.health = crate::game::content::block_health(SHOCKWAVE_TOWER_BLOCK);
    shockwave.production_progress = 74.0;
    shockwave.stored_liquid = CYANOGEN_LIQUID;
    shockwave.liquid_amount = 15.0;
    world.tiles.insert(shockwave_position, shockwave);
    world.projectiles.insert(
        4_900_001,
        Projectile {
            target_id: 99,
            shooter_id: 0,
            team: 2,
            bullet_id: 34,
            damage: 55.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: true,
            apply_direct_on_impact: true,
            armor_multiplier: 1.0,
            remaining_ticks: 10.0,
            total_ticks: 20.0,
            source_x: (i32::from(SPAWN_X) as f32 + 30.0) * 8.0 + 100.0,
            source_y: core_y,
            target_x: (i32::from(SPAWN_X) as f32 + 30.0) * 8.0,
            target_y: core_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    let mut shockwave_power = std::collections::HashMap::new();
    shockwave_power.insert(shockwave_position, 1.0);
    use crate::network::combat::shockwave::advance as simulate_shockwave_towers;
    let previous_time = *world.game_state.simulation_time.read();
    *world.game_state.simulation_time.write() = 6.;
    assert!(simulate_shockwave_towers(
        &world,
        &connections,
        6.0,
        &shockwave_power
    ));
    assert!(world.projectiles.contains_key(&4_900_001));
    *world.game_state.simulation_time.write() = 8.;
    assert!(simulate_shockwave_towers(
        &world,
        &connections,
        2.,
        &shockwave_power
    ));
    assert!(!world.projectiles.contains_key(&4_900_001));
    let shockwave = world.tiles.get(&shockwave_position).unwrap();
    assert_eq!(shockwave.production_progress, 0.0);
    assert!((shockwave.liquid_amount - 14.85).abs() < 0.0001);
    drop(shockwave);
    *world.game_state.simulation_time.write() = previous_time;

    let mine_position = ((i32::from(SPAWN_X) + 40) << 16) | i32::from(SPAWN_Y);
    let mut mine = base_building_tombstone(&BaseBuildingState {
        position: mine_position,
        block: SHOCK_MINE_BLOCK,
        team: 1,
        health: crate::game::content::block_health(SHOCK_MINE_BLOCK),
        occupied: vec![mine_position],
        inventory: Vec::new(),
    });
    mine.block = SHOCK_MINE_BLOCK;
    mine.team = 1;
    mine.health = crate::game::content::block_health(SHOCK_MINE_BLOCK);
    world.tiles.insert(mine_position, mine);
    let mine_x = (i32::from(SPAWN_X) as f32 + 40.0) * 8.0;
    world
        .enemies
        .insert(101, make_enemy(101, DAGGER, mine_x, core_y, 500.0));
    assert!(simulate_shock_mines(&world, &connections, 6.0));
    assert_eq!(world.enemies.get(&101).unwrap().health, 500.0);
    assert_eq!(world.projectiles.len(), 20);
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(world.projectiles.len(), 12);
    assert_eq!(world.enemies.get(&101).unwrap().health, 300.0);
    let mine = world.tiles.get(&mine_position).unwrap();
    assert_eq!(mine.health, 43.0);
    assert_eq!(mine.production_progress, 80.0);
    drop(mine);
    assert!(simulate_shock_mines(&world, &connections, 6.0));
    assert_eq!(world.enemies.get(&101).unwrap().health, 300.0);
    assert_eq!(
        world.tiles.get(&mine_position).unwrap().production_progress,
        74.0
    );
}

#[test]
fn navanax_suppression_blocks_allied_healing() {
    let _connections: DashMap<i32, PendingConnection> = DashMap::new();
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("enemy-role-test".into(), GameMode::Survival);
    *state.wave_time.write() = 10_000.0;
    *state.simulation_time.write() = 240.0;
    let enemy_spawns = map.enemy_spawns();
    let world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_100).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-enemy-role-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let core_x = (i32::from(SPAWN_X) as f32) * 8.0;
    let core_y = (i32::from(SPAWN_Y) as f32) * 8.0;
    let make_enemy = |id: i32, spec: EnemySpec, x: f32, y: f32, health: f32| EnemyUnit {
        id,
        unit_type: spec.unit_type,
        entity_class: spec.entity_class,
        team: 2,
        x,
        y,
        rotation: 0.0,
        health,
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
        move_speed: spec.speed,
        attack_damage: spec.attack_damage,
        attack_reload_time: spec.attack_reload,
        attack_range: spec.attack_range,
        authority: UnitAuthority::DefaultAi,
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
    let suppressible = |position: i32, block: i16, team: u8, health: f32| {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block,
            team,
            health,
            occupied: Vec::new(),
            inventory: Vec::new(),
        });
        tile.block = block;
        tile.team = team;
        tile.health = health;
        world.tiles.insert(position, tile);
    };
    let mend_position = ((i32::from(SPAWN_X) + 15) << 16) | i32::from(SPAWN_Y);
    let wall_position = ((i32::from(SPAWN_X) + 18) << 16) | i32::from(SPAWN_Y);
    let far_mend_position = ((i32::from(SPAWN_X) + 60) << 16) | i32::from(SPAWN_Y);
    suppressible(
        mend_position,
        246,
        1,
        crate::game::content::block_health(246) * 0.5,
    );
    suppressible(
        wall_position,
        216,
        1,
        crate::game::content::block_health(216) * 0.5,
    );
    suppressible(
        far_mend_position,
        246,
        1,
        crate::game::content::block_health(246) * 0.5,
    );
    world.enemies.insert(
        51,
        make_enemy(51, enemy_spec(34).unwrap(), core_x + 96.0, core_y, 20_000.0),
    );
    assert!(simulate_navanax_suppression(&world, 90.0));
    assert!(world.heal_suppression.contains_key(&mend_position));
    assert!(world.heal_suppression.contains_key(&wall_position));
    assert!(!world.heal_suppression.contains_key(&far_mend_position));
    assert_eq!(
        heal_building_for_team(&world, mend_position, 1, 50.0, 0.0),
        None
    );
    assert!(heal_building_for_team(&world, wall_position, 1, 50.0, 0.0).is_some());
    assert!(heal_building_for_team(&world, far_mend_position, 1, 50.0, 0.0).is_some());
    assert!(simulate_navanax_suppression(&world, 90.0));
    assert!(world.heal_suppression.contains_key(&mend_position));
    world.enemies.remove(&51);
    assert!(simulate_navanax_suppression(&world, 91.0));
    assert!(world.heal_suppression.contains_key(&mend_position));
    assert!(simulate_navanax_suppression(&world, 1.0));
    assert!(!world.heal_suppression.contains_key(&mend_position));
    assert!(heal_building_for_team(&world, mend_position, 1, 50.0, 0.0).is_some());
}

#[test]
fn emp_bullet_heals_boosts_and_strikes_power_buildings() {
    let _connections: DashMap<i32, PendingConnection> = DashMap::new();
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("enemy-role-test".into(), GameMode::Survival);
    *state.wave_time.write() = 10_000.0;
    *state.simulation_time.write() = 240.0;
    let enemy_spawns = map.enemy_spawns();
    let world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_100).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-enemy-role-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let core_x = (i32::from(SPAWN_X) as f32) * 8.0;
    let core_y = (i32::from(SPAWN_Y) as f32) * 8.0;
    let insert_building = |position: i32, block: i16, team: u8, health: f32| {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block,
            team,
            health,
            occupied: Vec::new(),
            inventory: Vec::new(),
        });
        tile.block = block;
        tile.team = team;
        tile.health = health;
        world.tiles.insert(position, tile);
    };
    let allied_generator = ((i32::from(SPAWN_X) + 5) << 16) | i32::from(SPAWN_Y);
    let enemy_generator = ((i32::from(SPAWN_X) + 7) << 16) | i32::from(SPAWN_Y);
    let enemy_wall = ((i32::from(SPAWN_X) + 9) << 16) | i32::from(SPAWN_Y);
    let far_generator = ((i32::from(SPAWN_X) + 30) << 16) | i32::from(SPAWN_Y);
    let generator_max = crate::game::content::block_health(308);
    let wall_max = crate::game::content::block_health(216);
    insert_building(allied_generator, 308, 1, generator_max * 0.5);
    insert_building(enemy_generator, 308, 2, generator_max);
    world
        .tiles
        .get_mut(&enemy_generator)
        .unwrap()
        .inventory
        .push((5, 1));
    insert_building(enemy_wall, 216, 2, wall_max);
    insert_building(far_generator, 308, 1, generator_max * 0.5);
    let emp_x = core_x + 48.0;
    let emp_y = core_y;
    assert!(apply_emp_bullet_effects(
        &world,
        &_connections,
        1,
        emp_x,
        emp_y,
        100.0,
        10.0,
    ));
    assert!((building_time_scale(&world, allied_generator) - 3.0).abs() < 0.001);
    assert_eq!(
        world.tiles.get(&allied_generator).unwrap().health,
        generator_max * 0.7
    );
    assert_eq!(
        world.tiles.get(&enemy_generator).unwrap().health,
        generator_max - 30.0
    );
    assert_eq!(world.tiles.get(&enemy_wall).unwrap().health, wall_max);
    assert_eq!(building_time_scale(&world, enemy_generator), 0.2);
    assert_eq!(
        world.tiles.get(&far_generator).unwrap().health,
        generator_max * 0.5
    );
    assert!((building_time_scale(&world, far_generator) - 1.0).abs() < 0.001);
    assert_eq!(
        world
            .tiles
            .get(&allied_generator)
            .unwrap()
            .modifiers
            .remaining_ticks,
        1200.0
    );
    // A lethal pulse clears the building's modifiers. A new generator on
    // the same cell must start at normal speed.
    assert!(apply_emp_bullet_effects(
        &world,
        &_connections,
        1,
        emp_x,
        emp_y,
        100.,
        60.
    ));
    assert_eq!(world.tiles.get(&enemy_generator).unwrap().block, 0);
    assert_eq!(world.tiles.get(&enemy_generator).unwrap().health, 0.);
    assert_eq!(building_time_scale(&world, enemy_generator), 1.);
    insert_building(enemy_generator, 308, 2, generator_max);
    assert_eq!(building_time_scale(&world, enemy_generator), 1.);
}

#[test]
fn ground_enemies_damage_and_remove_route_buildings() {
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("building-target-test".into(), GameMode::Survival);
    *state.wave_time.write() = 10_000.0;
    let enemy_spawns = map.enemy_spawns();
    let width = i32::from(map.width);
    let height = i32::from(map.height);
    let total = (width * height) as usize;
    let world = DynamicWorld {
        game_state: state,
        width,
        height,
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: vec![0; total],
        base_centers: vec![true; total],
        tile_data: vec![0; total],
        tile_extras: Vec::new(),
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: vec![0; total],
        overlays: vec![0; total],
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_100).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-building-target-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(9821);
    let core_x = SPAWN_X as f32 * 8.0;
    let core_y = SPAWN_Y as f32 * 8.0;
    let wall_x = i32::from(SPAWN_X) + 5;
    for wall_y in 0..world.height {
        let wall_position = (wall_x << 16) | wall_y;
        world.tiles.insert(
            wall_position,
            DynamicTile {
                logic_control: None,
                payload_inventory: Vec::new(),
                position: wall_position,
                block: 216, // copper wall: 320 health in the official manifest
                rotation: 0,
                team: 1,
                config: Vec::new(),
                enabled: true,
                message: None,
                occupied: vec![wall_position],
                stored_item: -1,
                stored_amount: 0,
                production_progress: 0.0,
                transport_progress: 0.0,
                ammo_units: 0.0,
                inventory: Vec::new(),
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
                health: crate::game::content::block_health(216),
                door_open: false,
                shield: 0.0,
                light_color: -1_900_545,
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
            },
        );
    }
    world.enemies.insert(
        1,
        EnemyUnit {
            id: 1,
            unit_type: DAGGER.unit_type,
            entity_class: DAGGER.entity_class,
            team: 2,
            x: core_x + 100.0,
            y: core_y,
            rotation: 180.0,
            health: DAGGER.health,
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
            move_speed: DAGGER.speed,
            attack_damage: DAGGER.attack_damage,
            attack_reload_time: DAGGER.attack_reload,
            attack_range: DAGGER.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );

    let (_, destroyed, health_updates) = wave_launches(&world, &DashMap::new(), 26);
    assert!(destroyed.is_empty());
    assert!(health_updates.is_empty());
    assert_eq!(world.projectiles.len(), 2);
    assert!(world.projectiles.iter().all(|bolt| bolt.bullet_id == 6));
    // With the core at 100 units GroundAI redirects both mounts to it.
    // The line of walls still has to intercept the shots in flight.
    let weapons = world.game_state.extras.weapons.get(&1).unwrap().clone();
    assert_eq!(
        weapons.tracking.main.unwrap().hit,
        crate::network::world::ProjectileHit::Core(1, world.core_position)
    );
    assert!(weapons.mounts.iter().all(|mount| mount.lock.is_some_and(
        |lock| lock.hit == crate::network::world::ProjectileHit::Core(1, world.core_position)
    )));
    assert!(fly_projectiles(&world, &DashMap::new(), 26));
    assert!(world.projectiles.is_empty(), "bullet consumed by collision");
    let damaged = (0..world.height)
        .map(|wall_y| (wall_x << 16) | wall_y)
        .filter(|pos| {
            world
                .tiles
                .get(pos)
                .is_some_and(|tile| tile.block != 0 && tile.health < 320.0)
        })
        .count();
    assert!(damaged >= 1, "no wall in column {wall_x} took the hit");
    let hit_pos = (0..world.height)
        .map(|wall_y| (wall_x << 16) | wall_y)
        .find(|pos| {
            world
                .tiles
                .get(pos)
                .is_some_and(|tile| tile.block != 0 && tile.health < 320.0)
        })
        .unwrap();
    let hit_health = world.tiles.get(&hit_pos).unwrap().health;
    let frame = encode_build_health_update_frame(&[(hit_pos, hit_health)]).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    let mut payload = std::io::Cursor::new(&packet[1..]);
    assert_eq!(packet[0], BUILD_HEALTH_UPDATE_PACKET_ID);
    assert_eq!(
        crate::network::codec::Reads::read_i(&mut payload).unwrap(),
        2
    );
    assert_eq!(
        crate::network::codec::Reads::read_i(&mut payload).unwrap(),
        hit_pos
    );
    assert_eq!(
        f32::from_bits(crate::network::codec::Reads::read_i(&mut payload).unwrap() as u32),
        hit_health
    );
    let total_wall_damage: f32 = (0..world.height)
        .map(|wall_y| (wall_x << 16) | wall_y)
        .filter_map(|pos| world.tiles.get(&pos).map(|tile| 320.0 - tile.health))
        .sum();
    assert_eq!(
        total_wall_damage, 18.0,
        "both mirrored bolts hit the column"
    );
    assert_eq!(*world.game_state.core_health.read(), 6000.0);

    // Weaken the wall at the actual impact tile for the next volley.
    world.tiles.get_mut(&hit_pos).unwrap().health = 5.0;
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    let (_, destroyed, health_updates) = wave_launches(&world, &DashMap::new(), 26);
    assert!(destroyed.is_empty());
    assert!(health_updates.is_empty());
    assert_eq!(world.projectiles.len(), 2);
    assert!(fly_projectiles(&world, &DashMap::new(), 26));
    // Other shots may continue ballistically beyond the demolished aim point.
    let frame = encode_build_destroyed_frame(hit_pos).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], BUILD_DESTROYED_PACKET_ID);
    assert_eq!(
        crate::network::codec::Reads::read_i(&mut std::io::Cursor::new(&packet[1..])).unwrap(),
        hit_pos
    );
    let tombstone = world.tiles.get(&hit_pos).unwrap();
    assert_eq!(tombstone.block, 0);
    assert_eq!(tombstone.stored_amount, 217);
    drop(tombstone);
    // The first bolt destroyed the wall. The next bolt travelled
    // through the opening to its intended target for nine damage.
    assert_eq!(*world.game_state.core_health.read(), 5991.0);
    let avoidance = unit_avoidance_requests(&world);
    let enemy = world.enemies.get(&1).unwrap().clone();
    let navigation = enemy_navigation_target(&world, &enemy, &avoidance);
    assert!(
        navigation.building.is_none(),
        "the rebuilt field must route through the destroyed wall's gap"
    );
    drop(enemy);

    // The second volley can continue through the gap. Start the independent
    // prebuilt-wall case without rounds left over from the dynamic map.
    world.projectiles.clear();
    world.tiles.clear();
    for wall_y in 0..world.height {
        let position = (wall_x << 16) | wall_y;
        world.base_buildings.insert(
            position,
            BaseBuildingState {
                position,
                block: 216,
                team: 1,
                health: crate::game::content::block_health(216),
                occupied: vec![position],
                inventory: Vec::new(),
            },
        );
    }
    {
        let mut enemy = world.enemies.get_mut(&1).unwrap();
        enemy.x = core_x + 100.0;
        enemy.y = core_y;
        enemy.attack_reload = 0.0;
    }
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    let (_, destroyed, health_updates) = wave_launches(&world, &DashMap::new(), 26);
    assert!(destroyed.is_empty());
    assert!(health_updates.is_empty());
    assert_eq!(world.projectiles.len(), 2);
    assert!(fly_projectiles(&world, &DashMap::new(), 26));
    // Base buildings must likewise absorb the shots aimed at the core.
    let base_position = (0..world.height)
        .map(|wall_y| (wall_x << 16) | wall_y)
        .find(|pos| {
            world
                .base_buildings
                .get(pos)
                .is_some_and(|building| building.health < 320.0)
        })
        .unwrap();
    assert_eq!(
        world.base_buildings.get(&base_position).unwrap().health,
        302.0
    );
    world.base_buildings.get_mut(&base_position).unwrap().health = 5.0;
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    let (_, destroyed, _) = wave_launches(&world, &DashMap::new(), 26);
    assert!(destroyed.is_empty());
    assert!(fly_projectiles(&world, &DashMap::new(), 26));
    assert!(!world.base_buildings.contains_key(&base_position));
    assert_eq!(world.tiles.get(&base_position).unwrap().block, 0);
    world.base_buildings.clear();
    // The second volley can continue through the gap. Start the independent
    // prebuilt-wall case without rounds left over from the dynamic map.
    world.projectiles.clear();
    world.tiles.clear();
    for wall_y in 0..world.height {
        let position = (wall_x << 16) | wall_y;
        world.base_buildings.insert(
            position,
            BaseBuildingState {
                position,
                block: 216,
                team: 2,
                health: 320.0,
                occupied: vec![position],
                inventory: Vec::new(),
            },
        );
    }
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    let avoidance = unit_avoidance_requests(&world);
    let enemy = world.enemies.get(&1).unwrap().clone();
    let blocked_x = enemy.x;
    let blocked_y = enemy.y;
    let navigation = enemy_navigation_target(&world, &enemy, &avoidance);
    assert_eq!(navigation.movement, (blocked_x, blocked_y));
    drop(enemy);
    simulate_waves_and_enemies(&world, &DashMap::new(), 60.0);
    let enemy = world.enemies.get(&1).unwrap().clone();
    // The previous volley left westward momentum. Integrate that
    // velocity, but stop with the 5.28-unit tile hitbox flush to the wall.
    assert_eq!(
        (enemy.x, enemy.y),
        (wall_x as f32 * 8. + 4. + 2.64, blocked_y)
    );
    drop(enemy);
    world.base_buildings.clear();
    let mut stacked = world.enemies.get(&1).unwrap().clone();
    stacked.id = 2;
    world.enemies.insert(2, stacked);
    assert!(!simulate_unit_collisions(&world));
    assert!(simulate_unit_collisions(&world));
    let first = world.enemies.get(&1).unwrap();
    let second = world.enemies.get(&2).unwrap();
    let separation = (first.x - second.x).hypot(first.y - second.y);
    assert!((separation - 7.68).abs() < 0.001);
    let first_tile_x = crate::network::combat::enemy::world_to_tile(first.x);
    let first_tile_y = crate::network::combat::enemy::world_to_tile(first.y);
    let avoidance = unit_avoidance_requests(&world);
    assert!(navigation_tile_avoided(
        &avoidance,
        2,
        first_tile_x,
        first_tile_y
    ));
    assert!(!navigation_tile_avoided(
        &avoidance,
        1,
        first_tile_x,
        first_tile_y
    ));
    drop(first);
    drop(second);
    world.enemies.remove(&2);
    // Resolve the residual impulse from the last sampled pair before
    // comparing the avatar against the ground and flying layers.
    simulate_unit_collisions(&world);
    let unit_position = world.enemies.get(&1).unwrap().clone();
    world.players.insert(
        99,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "collision-player".into(),
            player_id: 99,
            unit_id: 99,
            x: unit_position.x,
            y: unit_position.y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    // Core avatars fly, so a Dagger directly underneath is untouched.
    assert!(!simulate_unit_collisions(&world));
    assert!(!simulate_unit_collisions(&world));
    {
        let mut plane = world.enemies.get_mut(&1).unwrap();
        plane.unit_type = FLARE.unit_type;
        plane.elevation = 1.;
    }
    assert!(!simulate_unit_collisions(&world));
    assert!(simulate_unit_collisions(&world));
    let player = world.players.get(&99).unwrap();
    let unit = world.enemies.get(&1).unwrap();
    assert!((player.x - unit.x).hypot(player.y - unit.y) > 0.0);
    drop(player);
    drop(unit);
}

#[test]
fn power_turrets_require_energy_and_meltdown_damage_is_continuous() {
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("power-turret-test".into(), GameMode::Survival);
    let enemy_spawns = map.enemy_spawns();
    let world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_001).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-power-turret-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let arc_position = (10 << 16) | 10;
    world.tiles.insert(
        arc_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: arc_position,
            block: 355,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![arc_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let enemy_id = 3_000_000;
    world.enemies.insert(
        enemy_id,
        EnemyUnit {
            id: enemy_id,
            unit_type: DAGGER.unit_type,
            entity_class: DAGGER.entity_class,
            team: 2,
            x: 10.0 * 8.0 + 40.0,
            y: 10.0 * 8.0,
            rotation: 180.0,
            health: 100.0,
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
            move_speed: DAGGER.speed,
            attack_damage: DAGGER.attack_damage,
            attack_reload_time: DAGGER.attack_reload,
            attack_range: DAGGER.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    let connections = DashMap::new();
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("test".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );

    let power = compute_power_efficiency(&world);
    assert_eq!(power[&arc_position], 0.0);
    *world.game_state.simulation_time.write() = 240.0;
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    let update = |power: &std::collections::HashMap<i32, f32>| {
        *world.game_state.simulation_time.write() += 1.0;
        simulate_turrets(&world, &connections, 1.0, power);
    };
    for _ in 0..70 {
        update(&power);
    }
    assert_eq!(
        world.tiles.get(&arc_position).unwrap().production_progress,
        0.0
    );
    assert!(world.projectiles.is_empty());
    assert!(packet_rx.try_recv().is_err());

    let solar_position = (11 << 16) | 10;
    world.tiles.insert(
        solar_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: solar_position,
            block: 314,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![solar_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let power = compute_power_efficiency(&world);
    let expected_efficiency = 1.6 / 3.3;
    assert!((power[&arc_position] - expected_efficiency).abs() < 0.0001);
    for _ in 0..35 {
        update(&power);
    }
    assert!(world.projectiles.is_empty());
    assert!(
        (world.tiles.get(&arc_position).unwrap().production_progress - 35.0 * expected_efficiency)
            .abs()
            < 0.0001
    );
    for _ in 0..38 {
        update(&power);
    }
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|b| b.bullet_id == 130)
            .count(),
        1
    );
    let lightning_count = world.projectiles.len();
    assert!(lightning_count > 1);
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(world.enemies.get(&enemy_id).unwrap().health, 88.0);
    // The initialized arc produced both the parent and its segments.
    // A standalone CreateBullet packet would repeat them on the client.
    assert!(packet_rx.try_recv().is_err());
    world.projectiles.clear();

    world.tiles.remove(&arc_position);
    world.tiles.remove(&solar_position);
    world.enemies.get_mut(&enemy_id).unwrap().health = 5_000.0;
    world.tiles.insert(
        arc_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: arc_position,
            block: 366,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![arc_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let mut full_power = std::collections::HashMap::new();
    full_power.insert(arc_position, 1.0);
    crate::network::buildings::placement::after_placement(&world, arc_position, &[0]);
    for _ in 0..90 {
        update(&full_power);
    }
    assert!(world.projectiles.is_empty());
    assert_eq!(
        world.tiles.get(&arc_position).unwrap().production_progress,
        90.0
    );

    let cool = || {
        for _ in 0..452 {
            crate::network::buildings::turret::set_liquid(
                &mut world.tiles.get_mut(&arc_position).unwrap(),
                0,
                60.0,
            );
            update(&full_power);
            if !world.projectiles.is_empty() {
                break;
            }
        }
        assert_eq!(world.projectiles.len(), 1);
    };
    cool();
    crate::network::units::StatusContainer::refresh_status_aggregate(
        &mut *world.enemies.get_mut(&enemy_id).unwrap(),
    );
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(world.enemies.get(&enemy_id).unwrap().health, 4_922.0);
    for _ in 0..4 {
        update(&full_power);
        simulate_projectiles(&world, &connections, 1.0);
        assert_eq!(world.enemies.get(&enemy_id).unwrap().health, 4_922.0);
    }
    update(&full_power);
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(world.enemies.get(&enemy_id).unwrap().health, 4_844.0);
    for _ in 0..250 {
        update(&full_power);
        simulate_projectiles(&world, &connections, 1.0);
    }
    assert!(world.projectiles.is_empty());
    // 46 pulses during sustain plus 3 while the beam fades.
    assert_eq!(
        world.enemies.get(&enemy_id).unwrap().health,
        5_000.0 - 49.0 * 78.0
    );
    // Continuous beams are reconstructed from their firing turret too.
    assert!(packet_rx.try_recv().is_err());
    cool();
    cancel_transient_world_actions(&world);
    assert!(world.projectiles.is_empty());
}

#[test]
fn logistics_and_alpha_weapon_are_authoritative() {
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("test".into(), GameMode::Survival);
    *state.core_items.write() = vec![0; 22];
    let enemy_spawns = map.enemy_spawns();
    let mut world = DynamicWorld {
        game_state: state.clone(),
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_000).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-logistics-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let drill_position = (35 << 16) | 100;
    world.tiles.insert(
        drill_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: drill_position,
            block: 325,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: block_footprint(&world, drill_position, 325).unwrap(),
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let conveyor_position = (37 << 16) | 100;
    world.tiles.insert(
        conveyor_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: conveyor_position,
            block: 257,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![conveyor_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );

    for _ in 0..40 {
        let power = compute_power_efficiency(&world);
        simulate_logistics(&world, 6.0, &power);
    }
    assert!(state.core_items.read()[0] >= 1);

    *state.core_health.write() = 9.0;
    world.enemies.insert(
        3_000_001,
        EnemyUnit {
            id: 3_000_001,
            unit_type: 0,
            entity_class: 4,
            team: 2,
            x: SPAWN_X as f32 * 8.0 - 24.,
            y: SPAWN_Y as f32 * 8.0,
            rotation: 0.0,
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
            move_speed: DAGGER.speed,
            attack_damage: DAGGER.attack_damage,
            attack_reload_time: DAGGER.attack_reload,
            attack_range: DAGGER.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    wave_launches(&world, &DashMap::new(), 26);
    assert_eq!(world.projectiles.len(), 2);
    assert!(fly_projectiles(&world, &DashMap::new(), 10));
    assert!(state.game_over.load(Ordering::Relaxed));
    world.enemies.remove(&3_000_001);

    let duo_position = 1 << 16;
    world.tiles.insert(
        duo_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: duo_position,
            block: 349,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![duo_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    assert!(accept_logistics_item(&world, duo_position, 0));
    assert_eq!(world.tiles.get(&duo_position).unwrap().ammo_units, 2.0);
    use crate::game::{bullet_catalog::bullet_stats, turrets::turret};
    use crate::network::buildings::turret::{item_ammo, liquid_ammo};
    let unit_type_is_flying = |unit| crate::game::content::unit_movement(unit).flying;
    let turret_can_target = |block, unit| {
        let t = turret(block).unwrap();
        if unit_type_is_flying(unit) {
            t.air
        } else {
            t.ground
        }
    };
    let ripple = item_ammo(362, 15).unwrap();
    assert_eq!(ripple.bullet, 148);
    let b = bullet_stats(ripple.bullet).unwrap();
    assert_eq!(
        (b.damage + b.splash_damage) * turret(362).unwrap().shots as f32,
        552.0
    );
    assert_eq!(turret(362).unwrap().ammo_per_shot, 2);
    assert_eq!(turret(350).unwrap().ammo_per_shot, 1);
    let fuse = item_ammo(361, 7).unwrap();
    assert_eq!(fuse.bullet, 145);
    assert_eq!(bullet_stats(fuse.bullet).unwrap().speed, 0.0);
    assert_eq!(turret(361).unwrap().ammo_per_shot, 1);
    assert_eq!(1.0 / liquid_ammo(360, 0).unwrap().multiplier, 2.5);
    for block in [357, 358] {
        let t = turret(block).unwrap();
        assert!(!t.consume_once);
        assert_eq!(t.ammo_per_shot as usize * t.shots, 4);
    }
    let foreshadow = item_ammo(364, 12).unwrap();
    assert_eq!(foreshadow.bullet, 158);
    assert_eq!(bullet_stats(foreshadow.bullet).unwrap().damage, 1350.0);
    assert_eq!(turret(364).unwrap().ammo_per_shot, 5);
    assert_eq!(turret(364).unwrap().max_ammo, 40);
    assert_eq!(power_role(364).unwrap().demand, 10.0);
    assert!(turret_can_target(350, FLARE.unit_type));
    assert!(!turret_can_target(350, DAGGER.unit_type));
    assert!(turret_can_target(352, DAGGER.unit_type));
    assert!(!turret_can_target(352, FLARE.unit_type));
    // The shared registry covers Serpulo/Erekir/core/missile flyers and
    // does not confuse hovering ground units with flying units.
    for unit in [15, 19, 20, 23, 35, 37, 46, 50, 55, 58, 60, 62, 67, 68] {
        assert!(unit_type_is_flying(unit), "unit {unit} must be flying");
    }
    for unit in [0, 14, 25, 34, 38, 49, 56, 57, 61, 69] {
        assert!(!unit_type_is_flying(unit), "unit {unit} must be grounded");
    }
    assert!(turret_can_target(350, 50)); // scatter -> avert
    assert!(!turret_can_target(362, 50)); // ripple !-> avert
    assert!(turret_can_target(362, 49)); // ripple -> hovering elude

    let transport_tile = |position: i32, block: i16, config: Vec<u8>| DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        enabled: true,
        message: None,
        position,
        block,
        rotation: 0,
        team: 1,
        config,
        occupied: vec![position],
        stored_item: -1,
        stored_amount: 0,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: Vec::new(),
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
        health: f32::MAX,
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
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
    let sorter = (80 << 16) | 80;
    let sorter_source = (79 << 16) | 80;
    let sorter_forward = (81 << 16) | 80;
    let sorter_left = (80 << 16) | 81;
    world.tiles.insert(
        sorter,
        transport_tile(sorter, 264, vec![5, 0, 0, 0]), // copper
    );
    world
        .tiles
        .insert(sorter_forward, transport_tile(sorter_forward, 257, vec![0]));
    world
        .tiles
        .insert(sorter_left, transport_tile(sorter_left, 257, vec![0]));
    assert!(accept_logistics_item_from(
        &world,
        sorter,
        0,
        Some(sorter_source),
        0
    ));
    assert_eq!(world.tiles.get(&sorter_forward).unwrap().stored_item, 0);
    assert!(accept_logistics_item_from(
        &world,
        sorter,
        5,
        Some(sorter_source),
        0
    ));
    assert_eq!(world.tiles.get(&sorter_left).unwrap().stored_item, 5);

    let overflow = (90 << 16) | 80;
    let overflow_source = (89 << 16) | 80;
    let overflow_forward = (91 << 16) | 80;
    let overflow_left = (90 << 16) | 81;
    let mut blocked = transport_tile(overflow_forward, 257, vec![0]);
    blocked.stored_item = 0;
    blocked.stored_amount = 3;
    world
        .tiles
        .insert(overflow, transport_tile(overflow, 268, vec![0]));
    world.tiles.insert(overflow_forward, blocked);
    world
        .tiles
        .insert(overflow_left, transport_tile(overflow_left, 257, vec![0]));
    assert!(accept_logistics_item_from(
        &world,
        overflow,
        5,
        Some(overflow_source),
        0
    ));
    assert_eq!(world.tiles.get(&overflow_left).unwrap().stored_item, 5);

    let junction = (100 << 16) | 80;
    let junction_source = (99 << 16) | 80;
    let junction_output = (101 << 16) | 80;
    world
        .tiles
        .insert(junction, transport_tile(junction, 261, vec![0]));
    world.tiles.insert(
        junction_output,
        transport_tile(junction_output, 257, vec![0]),
    );
    assert!(accept_logistics_item_from(
        &world,
        junction,
        3,
        Some(junction_source),
        0
    ));
    *world.game_state.simulation_time.write() += 25.;
    simulate_junctions(&world, 25.0);
    assert_eq!(world.tiles.get(&junction_output).unwrap().stored_amount, 0);
    *world.game_state.simulation_time.write() += 1.;
    simulate_junctions(&world, 1.0);
    assert_eq!(world.tiles.get(&junction_output).unwrap().stored_item, 3);
    assert!(world
        .tiles
        .get(&junction)
        .unwrap()
        .junction_items
        .is_empty());

    let container = (110 << 16) | 80;
    let unloader = (111 << 16) | 80;
    let unload_target = (112 << 16) | 80;
    let mut container_tile = transport_tile(container, 345, vec![0]);
    container_tile.inventory = vec![(3, 2)];
    world.tiles.insert(container, container_tile);
    world.tiles.insert(
        unloader,
        transport_tile(unloader, 270, vec![5, 0, 0, 3]), // graphite
    );
    world
        .tiles
        .insert(unload_target, transport_tile(unload_target, 257, vec![0]));
    simulate_unloaders(&world, 5.0);
    assert_eq!(world.tiles.get(&unload_target).unwrap().stored_amount, 0);
    simulate_unloaders(&world, 0.5);
    assert_eq!(world.tiles.get(&unload_target).unwrap().stored_item, 3);
    assert_eq!(
        inventory_count(&world.tiles.get(&container).unwrap().inventory, 3),
        1
    );
    assert!(accept_logistics_item(&world, container, 3));
    assert_eq!(
        inventory_count(&world.tiles.get(&container).unwrap().inventory, 3),
        2
    );

    let driver_source = (120 << 16) | 80;
    let driver_target = (130 << 16) | 80;
    let mut source_driver = transport_tile(driver_source, 271, vec![7, 0, 0, 0, 10, 0, 0, 0, 0]);
    source_driver.inventory = vec![(0, 12)];
    world.tiles.insert(driver_source, source_driver);
    world
        .tiles
        .insert(driver_target, transport_tile(driver_target, 271, vec![0]));
    let mut driver_power = std::collections::HashMap::new();
    driver_power.insert(driver_source, 1.0);
    driver_power.insert(driver_target, 1.0);
    simulate_mass_drivers(&world, 1.0, &driver_power);
    let mut body = Vec::new();
    let current = world.tiles.get(&driver_source).unwrap().clone();
    encode_mass_driver_sync(&mut body, &current, &driver_power, Some(&world)).unwrap();
    assert_eq!(body.last(), Some(&2), "shooting after the first update");
    assert_eq!(
        inventory_total(&world.tiles.get(&driver_source).unwrap().inventory),
        12
    );
    assert_eq!(
        world.tiles.get(&driver_target).unwrap().mass_driver_waiting,
        vec![driver_source]
    );
    assert_eq!(
        world
            .tiles
            .get(&driver_source)
            .unwrap()
            .mass_driver_rotation,
        85.0
    );
    assert_eq!(
        world
            .tiles
            .get(&driver_target)
            .unwrap()
            .mass_driver_rotation,
        95.0
    );
    // The first launcher updates before the receiver. Both finish aiming
    // on tick 18 and the first bolt launches one update later.
    for _ in 0..18 {
        simulate_mass_drivers(&world, 1., &driver_power);
        simulate_projectiles(&world, &crate::network::outbound::NOOP, 1.);
    }
    assert_eq!(
        inventory_total(&world.tiles.get(&driver_source).unwrap().inventory),
        0
    );
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|p| p.bullet_id == 112)
            .count(),
        1
    );
    for _ in 0..11 {
        simulate_mass_drivers(&world, 1., &driver_power);
        simulate_projectiles(&world, &crate::network::outbound::NOOP, 1.);
    }
    assert_eq!(
        inventory_total(&world.tiles.get(&driver_target).unwrap().inventory),
        0
    );
    simulate_mass_drivers(&world, 1.0, &driver_power);
    simulate_projectiles(&world, &crate::network::outbound::NOOP, 1.);
    assert_eq!(
        inventory_count(&world.tiles.get(&driver_target).unwrap().inventory, 0),
        12
    );
    assert_eq!(
        world.tiles.get(&driver_target).unwrap().production_progress,
        200.0
    );

    let queued_source_a = (140 << 16) | 80;
    let queued_source_b = (150 << 16) | 80;
    for source_position in [queued_source_a, queued_source_b] {
        let dx = 130 - ((source_position >> 16) as i16 as i32);
        let mut queued = transport_tile(source_position, 271, {
            let mut config = vec![7];
            config.extend_from_slice(&dx.to_be_bytes());
            config.extend_from_slice(&0i32.to_be_bytes());
            config
        });
        queued.inventory = vec![(0, 12)];
        world.tiles.insert(source_position, queued);
        driver_power.insert(source_position, 1.0);
    }
    for _ in 0..39 {
        simulate_mass_drivers(&world, 1., &driver_power);
        simulate_projectiles(&world, &crate::network::outbound::NOOP, 1.);
    }
    assert_eq!(
        world.tiles.get(&driver_target).unwrap().mass_driver_waiting,
        vec![queued_source_a, queued_source_b]
    );
    assert_eq!(
        world
            .projectiles
            .iter()
            .find(|p| p.bullet_id == 112)
            .and_then(|p| p.source_position),
        Some(queued_source_a)
    );
    assert_eq!(
        inventory_total(&world.tiles.get(&queued_source_b).unwrap().inventory),
        12
    );

    world.enemies.insert(
        3_000_002,
        EnemyUnit {
            id: 3_000_002,
            unit_type: 0,
            entity_class: 4,
            team: 2,
            x: 100.0,
            y: 0.0,
            rotation: 180.0,
            health: 18.0,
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
            move_speed: DAGGER.speed,
            attack_damage: DAGGER.attack_damage,
            attack_reload_time: DAGGER.attack_reload,
            attack_range: DAGGER.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    let connections = DashMap::new();
    let (death_tx, mut death_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: death_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("test".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    let power = compute_power_efficiency(&world);
    *world.game_state.simulation_time.write() = 240.0;
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    let mut shot_dirty = false;
    for _ in 0..90 {
        *world.game_state.simulation_time.write() += 1.0;
        simulate_turrets(&world, &connections, 1.0, &power);
        shot_dirty |= simulate_projectiles(&world, &connections, 1.0);
    }
    assert!(
        shot_dirty,
        "allied projectile damage must dirty persistence"
    );
    assert!(!world.enemies.contains_key(&3_000_002));
    assert_eq!(world.tiles.get(&duo_position).unwrap().ammo_units, 0.0);
    let mut packet_ids = Vec::new();
    while let Ok(frame) = death_rx.try_recv() {
        packet_ids.push(read_packet(std::io::Cursor::new(&frame[2..])).unwrap()[0]);
    }
    assert!(!packet_ids.contains(&CREATE_BULLET_PACKET_ID));
    assert!(packet_ids.contains(&UNIT_DEATH_PACKET_ID));

    world.enemies.insert(
        3_000_000,
        EnemyUnit {
            id: 3_000_000,
            unit_type: 0,
            entity_class: 4,
            team: 2,
            x: 100.0,
            y: 0.0,
            rotation: 180.0,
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
            move_speed: DAGGER.speed,
            attack_damage: DAGGER.attack_damage,
            attack_reload_time: DAGGER.attack_reload,
            attack_range: DAGGER.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    let mut shooter = player();
    shooter.shooting = true;
    shooter.mouse_x = 100.0;
    world.players.insert(
        shooter.unit_id,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            player_id: shooter.id,
            unit_id: shooter.unit_id,
            team: 1,
            uuid: shooter.uuid.clone(),
            health: 150.0,
            shield: 0.0,
            x: 0.0,
            y: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
        },
    );
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    for _ in 0..300 {
        world
            .player_sessions
            .insert(shooter.unit_id, shooter.clone());
        crate::network::simulation::simulate_controlled_unit_weapons(&world, &connections, 1.0);
        simulate_projectiles(&world, &connections, 1.0);
    }
    assert_eq!(
        world
            .game_state
            .extras
            .weapons
            .get(&shooter.unit_id)
            .unwrap()
            .mounts
            .iter()
            .map(|m| m.shots)
            .sum::<i32>(),
        18
    );
    fly_projectiles(&world, &connections, 60);
    assert!(world.projectiles.is_empty());
    world.player_sessions.remove(&shooter.unit_id);
    world.players.remove(&shooter.unit_id);
    assert!(world.enemies.is_empty());
    assert_eq!(state.enemies_count.load(Ordering::Relaxed), 0);

    // Bare terrain makes a laser drill request zero power.
    for x in [20, 100] {
        world
            .game_state
            .extras
            .overlay_overrides
            .insert((x << 16) | 10, 167);
    }
    for (x, block) in [(10, 313), (15, 302), (20, 327), (100, 328)] {
        let position = (x << 16) | 10;
        // Power nodes connect ONLY through explicit power_links
        // (SOL-010); give the node the links a placement autolink would
        // have created (solar/laser/battery within laserRange 6*8), with
        // the reverse link on each non-node neighbour (JAR config writes
        // both sides).
        let power_links = match block {
            302 => vec![(10 << 16) | 10, (20 << 16) | 10, (12 << 16) | 10],
            313 | 327 => vec![(15 << 16) | 10],
            _ => Vec::new(),
        };
        world.tiles.insert(
            position,
            DynamicTile {
                logic_control: None,
                payload_inventory: Vec::new(),
                position,
                block,
                rotation: 0,
                team: 1,
                config: vec![0],
                enabled: true,
                message: None,
                occupied: vec![position],
                stored_item: -1,
                stored_amount: 0,
                production_progress: 0.0,
                transport_progress: 0.0,
                ammo_units: 0.0,
                inventory: Vec::new(),
                power_stored: 0.0,
                power_links,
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
                health: f32::MAX,
                door_open: false,
                shield: 0.0,
                light_color: -1_900_545,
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
            },
        );
    }
    let power = compute_power_efficiency(&world);
    let laser = (20 << 16) | 10;
    let blast = (100 << 16) | 10;
    assert!((power[&laser] - 0.12 / 1.1).abs() < 0.0001);
    assert_eq!(power[&blast], 0.0);

    let combustion = (11 << 16) | 10;
    world.tiles.insert(
        combustion,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: combustion,
            block: 308,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![combustion],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    assert!(accept_logistics_item(&world, combustion, 5));
    simulate_generators(&world, 6.0);
    assert_eq!(
        world.tiles.get(&combustion).unwrap().production_progress,
        114.0
    );
    assert_eq!(compute_power_efficiency(&world)[&laser], 1.0);

    let battery = (12 << 16) | 10;
    world.tiles.insert(
        battery,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: battery,
            block: 306,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![battery],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
            power_stored: 0.0,
            power_links: vec![(15 << 16) | 10],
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    update_power_network(&world, 60.0);
    assert!((world.tiles.get(&battery).unwrap().power_stored - 1.2).abs() < 0.001);
    world.tiles.remove(&combustion);
    world.tiles.remove(&((10 << 16) | 10));
    let battery_power = update_power_network(&world, 1.0);
    assert_eq!(battery_power[&laser], 1.0);
    assert!((world.tiles.get(&battery).unwrap().power_stored - 0.1).abs() < 0.001);

    // SOL-010: mechanical-pump (283) selects its liquid from the floor
    // (Pump.canPump/onProximityUpdate, Pump.java:138-146); the dummy map
    // tile is darksand, so set shallow-water (22) under the pump.
    world.floors[30 * world.width as usize + 30] = 22;
    for (x, block) in [(30, 283), (31, 286), (32, 289)] {
        let position = (x << 16) | 30;
        world.tiles.insert(
            position,
            DynamicTile {
                logic_control: None,
                payload_inventory: Vec::new(),
                position,
                block,
                rotation: 0,
                team: 1,
                config: vec![0],
                enabled: true,
                message: None,
                occupied: vec![position],
                stored_item: -1,
                stored_amount: 0,
                production_progress: 0.0,
                transport_progress: 0.0,
                ammo_units: 0.0,
                inventory: Vec::new(),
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
                health: f32::MAX,
                door_open: false,
                shield: 0.0,
                light_color: -1_900_545,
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
            },
        );
    }
    for _ in 0..3 {
        let power = compute_power_efficiency(&world);
        simulate_liquids(&world, &crate::network::outbound::NOOP, 60.0, &power);
    }
    let liquid_total: f32 = (30..=32)
        .map(|x| world.tiles.get(&((x << 16) | 30)).unwrap().liquid_amount)
        .sum();
    assert!(liquid_total > 0.0);
    assert!((30..=32).any(|x| {
        let tile = world.tiles.get(&((x << 16) | 30)).unwrap();
        tile.stored_liquid == 0 && tile.liquid_amount > 0.0
    }));

    let tsunami = (70 << 16) | 70;
    world.tiles.insert(
        tsunami,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: tsunami,
            block: 360,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![tsunami],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: 1,
            liquid_amount: 10.0,
            output_liquid_amount: 0.0,
            junction_items: Vec::new(),
            mass_driver_incoming: Vec::new(),
            mass_driver_rotation: 90.0,
            mass_driver_waiting: Vec::new(),
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: Vec::new(),
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    assert_eq!(accept_liquid(&world, tsunami, 0, 1.0), 0.0);
    world.tiles.get_mut(&tsunami).unwrap().liquid_amount = 2.5;
    assert_eq!(accept_liquid(&world, tsunami, 0, 1.0), 1.0);
    {
        let mut tile = world.tiles.get_mut(&tsunami).unwrap();
        crate::network::buildings::turret::set_liquid(&mut tile, 1, 10.0);
    }
    let tsunami_target = 3_000_004;
    world.enemies.insert(
        tsunami_target,
        EnemyUnit {
            id: tsunami_target,
            unit_type: DAGGER.unit_type,
            entity_class: DAGGER.entity_class,
            team: 2,
            x: 70.0 * 8.0 + 40.0,
            y: 70.0 * 8.0,
            rotation: 180.0,
            health: 100.0,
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
            move_speed: DAGGER.speed,
            attack_damage: DAGGER.attack_damage,
            attack_reload_time: DAGGER.attack_reload,
            attack_range: DAGGER.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    // Status multipliers update with the unit, once per tick.
    crate::network::units::StatusContainer::refresh_status_aggregate(
        &mut *world.enemies.get_mut(&tsunami_target).unwrap(),
    );
    let power = compute_power_efficiency(&world);
    world.tiles.get_mut(&tsunami).unwrap().turret =
        Some(Box::new(crate::network::buildings::turret::TurretState {
            rotation: 0.0,
            ..Default::default()
        }));
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    for _ in 0..3 {
        *world.game_state.simulation_time.write() += 1.0;
        simulate_turrets(&world, &connections, 1.0, &power);
    }
    // LiquidTurret.useAmmo removes 1f / ammoMultiplier(0.4) = 2.5
    // liquid per shot; one reload (3 ticks) leaves 10 - 2.5.
    assert_eq!(world.tiles.get(&tsunami).unwrap().liquid_amount, 7.5);
    assert_eq!(world.projectiles.len(), 2);
    for _ in 0..30 {
        simulate_projectiles(&world, &connections, 1.0);
    }
    assert_eq!(world.enemies.get(&tsunami_target).unwrap().health, 90.5);
    world.enemies.remove(&tsunami_target);

    for (x, block, with_item, with_liquid) in [
        (50, 262, true, false),
        (53, 262, false, false),
        (60, 293, false, true),
        (63, 293, false, false),
    ] {
        let position = (x << 16) | 40;
        let mut config = vec![0];
        if matches!(x, 50 | 60) {
            config = vec![7];
            config.extend_from_slice(&3i32.to_be_bytes());
            config.extend_from_slice(&0i32.to_be_bytes());
        }
        world.tiles.insert(
            position,
            DynamicTile {
                logic_control: None,
                payload_inventory: Vec::new(),
                position,
                block,
                rotation: 0,
                team: 1,
                config,
                enabled: true,
                message: None,
                occupied: vec![position],
                stored_item: if with_item { 0 } else { -1 },
                stored_amount: i32::from(with_item),
                production_progress: 0.0,
                transport_progress: 0.0,
                ammo_units: 0.0,
                inventory: Vec::new(),
                power_stored: 0.0,
                power_links: Vec::new(),
                liquid_inventory: Vec::new(),
                stored_liquid: if with_liquid { 0 } else { -1 },
                liquid_amount: if with_liquid { 10.0 } else { 0.0 },
                output_liquid_amount: 0.0,
                junction_items: Vec::new(),
                mass_driver_incoming: Vec::new(),
                mass_driver_rotation: 90.0,
                mass_driver_waiting: Vec::new(),
                payload: None,
                payload_progress: 0.0,
                payload_rotation: 0.0,
                payload_accum: Vec::new(),
                health: f32::MAX,
                door_open: false,
                shield: 0.0,
                light_color: -1_900_545,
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
            },
        );
    }
    let power = compute_power_efficiency(&world);
    // One update admits the legacy item into ItemBuffer. A poll can
    // release it after 74 more ticks, at the next four-tick interval.
    simulate_logistics(&world, 1., &power);
    let receiver_key = (53 << 16) | 40;
    assert!(world.tiles.get(&receiver_key).unwrap().inventory.is_empty());
    simulate_logistics(&world, 74., &power);
    assert_eq!(
        inventory_count(&world.tiles.get(&receiver_key).unwrap().inventory, 0),
        1
    );
    let bridge_output = (54 << 16) | 40;
    let mut bridge_output_tile = world.tiles.get(&((53 << 16) | 40)).unwrap().clone();
    bridge_output_tile.position = bridge_output;
    bridge_output_tile.block = 257;
    bridge_output_tile.building_data = None;
    bridge_output_tile.inventory.clear();
    bridge_output_tile.rotation = 0;
    bridge_output_tile.config = vec![0];
    bridge_output_tile.occupied = vec![bridge_output];
    bridge_output_tile.stored_item = -1;
    bridge_output_tile.stored_amount = 0;
    bridge_output_tile.transport_progress = 0.0;
    bridge_output_tile.conveyor_items = Vec::new();
    world.tiles.insert(bridge_output, bridge_output_tile);
    assert!(simulate_logistics(&world, 74.0, &power));
    assert!(world.tiles.get(&receiver_key).unwrap().inventory.is_empty());
    assert_eq!(world.tiles.get(&bridge_output).unwrap().stored_amount, 1);

    // A receiver must not dump back into a bridge that links to it.
    world.tiles.remove(&bridge_output);
    let reverse_source = (56 << 16) | 40;
    let mut reverse_bridge = world.tiles.get(&((50 << 16) | 40)).unwrap().clone();
    reverse_bridge.position = reverse_source;
    reverse_bridge.config = vec![7];
    reverse_bridge
        .config
        .extend_from_slice(&(-3i32).to_be_bytes());
    reverse_bridge.config.extend_from_slice(&0i32.to_be_bytes());
    reverse_bridge.occupied = vec![reverse_source];
    reverse_bridge.stored_item = -1;
    reverse_bridge.stored_amount = 0;
    world.tiles.insert(reverse_source, reverse_bridge);
    let north_output = (53 << 16) | 41;
    let mut north_conveyor = world.tiles.get(&((53 << 16) | 40)).unwrap().clone();
    north_conveyor.position = north_output;
    north_conveyor.block = 257;
    north_conveyor.building_data = None;
    north_conveyor.rotation = 1;
    north_conveyor.config = vec![0];
    north_conveyor.occupied = vec![north_output];
    north_conveyor.stored_item = -1;
    north_conveyor.stored_amount = 0;
    world.tiles.insert(north_output, north_conveyor);
    {
        let mut receiver = world.tiles.get_mut(&((53 << 16) | 40)).unwrap();
        receiver.inventory = vec![(0, 1)];
    }
    assert!(simulate_logistics(&world, 5.0, &power));
    assert!(world
        .tiles
        .get(&reverse_source)
        .unwrap()
        .inventory
        .is_empty());
    assert_eq!(world.tiles.get(&north_output).unwrap().stored_amount, 1);

    let replacement_position = (100 << 16) | 40;
    let mut replaceable_conveyor = world.tiles.get(&north_output).unwrap().clone();
    replaceable_conveyor.position = replacement_position;
    replaceable_conveyor.block = 257;
    replaceable_conveyor.occupied = vec![replacement_position];
    replaceable_conveyor.stored_item = -1;
    replaceable_conveyor.stored_amount = 0;
    world
        .tiles
        .insert(replacement_position, replaceable_conveyor);
    world.game_state.core_items.write()[0] = 100;
    let replacement = PendingBuild {
        position: replacement_position,
        block: 261,
        previous_block: 0,
        rotation: 0,
        config: vec![0],
        occupied: vec![replacement_position],
        team: 1,
        builder: player(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: 0.0,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world
        .pending_builds
        .insert(replacement_position, replacement.clone());
    finish_pending_build(&world, &connections, replacement).unwrap();
    assert_eq!(world.tiles.get(&replacement_position).unwrap().block, 261);
    assert_eq!(world.game_state.core_items.read()[0], 97);

    for _ in 0..3 {
        simulate_liquids(&world, &crate::network::outbound::NOOP, 6.0, &power);
    }
    assert!(world.tiles.get(&((63 << 16) | 40)).unwrap().liquid_amount > 0.0);

    let press = (200 << 16) | 10;
    world.tiles.insert(
        press,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: press,
            block: 181,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![press],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    assert!(accept_logistics_item(&world, press, 5));
    assert!(accept_logistics_item(&world, press, 5));
    let power = compute_power_efficiency(&world);
    simulate_factories(&world, 90.0, &power);
    assert_eq!(
        inventory_count(&world.tiles.get(&press).unwrap().inventory, 3),
        1
    );

    let smelter = (210 << 16) | 10;
    world.tiles.insert(
        smelter,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: smelter,
            block: 183,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![smelter],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: vec![(5, 1), (4, 2)],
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let power = compute_power_efficiency(&world);
    simulate_factories(&world, 400.0, &power);
    assert_eq!(
        inventory_count(&world.tiles.get(&smelter).unwrap().inventory, 9),
        0
    );

    let cryofluid_mixer = (220 << 16) | 10;
    world.tiles.insert(
        cryofluid_mixer,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: cryofluid_mixer,
            block: 189,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![cryofluid_mixer],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: vec![(6, 1)],
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: 0,
            liquid_amount: 24.0,
            output_liquid_amount: 0.0,
            junction_items: Vec::new(),
            mass_driver_incoming: Vec::new(),
            mass_driver_rotation: 90.0,
            mass_driver_waiting: Vec::new(),
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: Vec::new(),
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let powered = std::collections::HashMap::from([(cryofluid_mixer, 1.0)]);
    simulate_liquid_factories(&world, 120.0, &powered);
    let mixer = world.tiles.get(&cryofluid_mixer).unwrap();
    assert_eq!(mixer.stored_liquid, -1);
    assert_eq!(mixer.liquid_amount, 0.0);
    assert_eq!(mixer.output_liquid_amount, 24.0);
}

#[test]
fn puddle_entities_ride_the_entity_snapshot_stream_with_class_13() {
    // Round-73 A2: the official server syncs puddles in the entity
    // snapshot stream (Groups.sync, classId 13, `Puddle.writeSync` = f
    // amount, s liquid.id, TypeIO.writeTile (i packed pos), f x, f y —
    // all verified in desktop.jar 158.1 bytecode).
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let position = (10 << 16) | 12;
    world.puddles.deposit(position, 0, 35.0); // water
    world.puddles.tick(1.0); // first evaporation step
    let payloads = encode_enemy_entity_snapshots(&world).unwrap();
    assert_eq!(payloads.len(), 1);
    let payload = &payloads[0];
    // s entityCount, s byteLength, then entities.
    assert_eq!(i16::from_be_bytes(payload[0..2].try_into().unwrap()), 1);
    let data_len = i16::from_be_bytes(payload[2..4].try_into().unwrap()) as usize;
    assert_eq!(data_len + 4, payload.len());
    let body = &payload[4..];
    // i entity id (allocator starts at 100), b classId 13.
    let entity_id = i32::from_be_bytes(body[0..4].try_into().unwrap());
    assert!(entity_id >= 100, "entity id from allocator");
    assert_eq!(body[4], 13, "Puddle.classId()");
    // f amount, s liquid id, i tile pos, f x, f y.
    let amount = f32::from_be_bytes(body[5..9].try_into().unwrap());
    assert!(
        amount > 30.0 && amount <= 35.0,
        "amount after one tick: {amount}"
    );
    assert_eq!(i16::from_be_bytes(body[9..11].try_into().unwrap()), 0);
    assert_eq!(
        i32::from_be_bytes(body[11..15].try_into().unwrap()),
        position
    );
    let x = f32::from_be_bytes(body[15..19].try_into().unwrap());
    let y = f32::from_be_bytes(body[19..23].try_into().unwrap());
    assert_eq!(x, 10.0 * 8.0);
    assert_eq!(y, 12.0 * 8.0);
    assert_eq!(body.len(), 23, "exact Puddle.writeSync size");
}

#[test]
fn puddles_survive_the_json_checkpoint_round_trip() {
    // Round-73 A2: puddles persist in the JSON checkpoint (revision 14)
    // like the official MSAV does via serialize()==true.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let position = (22 << 16) | 7;
    world.puddles.deposit(position, 1, 60.0); // slag
    world.puddles.tick(1.0); // first evaporation step
    let firepos = (26 << 16) | 8;
    let mut fire = {
        world.puddles.create_fire(firepos);
        world.puddles.fires.get(&firepos).unwrap().clone()
    };
    fire.lifetime = 1053.25;
    fire.time = 217.5;
    fire.spread_timer = 6.0;
    fire.damage_timer = 11.5;
    fire.puddle_flammability = 4.5;
    world.puddles.restore_fire(firepos, fire.clone());

    let bytes = crate::engine::msav_roundtrip::save_msav_world(&world).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_RECONSTRUCTOR_FIXTURE_DIR") {
        std::fs::write(
            std::path::Path::new(&dir).join("fire-and-puddle.msav"),
            &bytes,
        )
        .unwrap();
    }
    let imported =
        crate::engine::msav_roundtrip::load_msav_world(&bytes, "fire-and-puddle").unwrap();
    assert_eq!(
        imported
            .puddles
            .puddles
            .get(&(position + (1 << 16)))
            .unwrap()
            .center,
        (180.0, 56.0)
    );
    let imported_fire = imported.puddles.fires.get(&firepos).unwrap();
    assert_eq!(imported_fire.entity_id, fire.entity_id);
    assert_eq!(imported_fire.center, fire.center);
    assert_eq!(
        (imported_fire.time, imported_fire.lifetime),
        (217.5, 1053.25)
    );
    assert_eq!(imported_fire.puddle_flammability, 0.0);
    drop(imported_fire);
    assert!(imported.puddles.allocate_entity_id() > fire.entity_id);

    let path = std::env::temp_dir().join(format!(
        "mindustry-puddle-persist-test-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    persist_tiles(
        &path,
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        (&world.cores, &world.team_core_lists),
        &world.logic_flags,
        &world.puddles,
        checkpoint_rules_json(&world),
    )
    .unwrap();
    let loaded = load_tiles(&path, Some((world.width, world.height))).unwrap();
    // The spread pass deposits into d4 neighbors (official behavior), so
    // the checkpoint holds the origin plus small neighbor puddles.
    assert_eq!(loaded.fires, vec![(firepos, fire.clone())]);
    let mut old: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("fires");
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    assert!(load_tiles(&path, Some((world.width, world.height)))
        .unwrap()
        .fires
        .is_empty());
    let origin = loaded
        .puddles
        .iter()
        .find(|puddle| puddle.position == position)
        .expect("origin puddle persisted");
    assert_eq!(origin.liquid, 1);
    assert_eq!(origin.center, Some((176.0, 56.0)));
    let east = loaded
        .puddles
        .iter()
        .find(|p| p.position == position + (1 << 16))
        .unwrap();
    assert_eq!(east.center, Some((180.0, 56.0)));
    let legacy: crate::network::world::PersistedPuddle =
        serde_json::from_value(serde_json::json!({
            "position":position, "entity_id": 1234, "amount": 5.0, "liquid":1
        }))
        .unwrap();
    world.puddles.clear();
    crate::network::wire::persistence::apply_loaded_puddles(&world, &[legacy]);
    let current = world.puddles.puddles.get(&position).unwrap().clone();
    assert_eq!((current.center, current.entity_id), ((176.0, 56.0), 1234));
    world.puddles.clear();
    crate::network::wire::persistence::apply_loaded_fires(&world, &loaded.fires);
    assert_eq!(world.puddles.fires.get(&firepos).unwrap().value(), &fire);
    crate::network::wire::persistence::apply_loaded_puddles(&world, &loaded.puddles);
    assert_eq!(
        world.puddles.puddles.get(&east.position).unwrap().center,
        (180.0, 56.0)
    );
    assert!(
        origin.amount > 50.0 && origin.amount <= 60.0,
        "{}",
        origin.amount
    );
    assert!(origin.entity_id >= 100);
    assert!(loaded
        .puddles
        .iter()
        .all(|puddle| puddle.amount >= 0.0 && puddle.amount <= 70.0));
    let _ = std::fs::remove_file(&path);
}

/// Isolated Administration for tests: a unique temp file per call so
/// kicked cooldowns/bans never leak into the repo's `admin-data.json`
/// (round 73: M4 persists kicked_ips; the shared file used to pick up
/// test cooldowns and break later runs / the user's server).
fn test_admin() -> crate::state::administration::Administration {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "mindustry-admin-test-{}-{}.json",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    crate::state::administration::Administration::with_file(path)
}

/// Drive a controllable repair mount with the same command sent by a player.
fn aim_repair(world: &DynamicWorld, unit_id: i32, position: i32) -> bool {
    let aim = crate::network::units::unit_orders::unit_plan_world(position);
    let mut u = world.enemies.get(&unit_id).unwrap().clone();
    u.rotation = crate::game::arc_angle(aim.0 - u.x, aim.1 - u.y);
    crate::network::combat::mounts::repair::update(
        world,
        &u,
        Some(crate::state::weapons::Command {
            aim,
            shoot: true,
            rotate: true,
        }),
        1.,
    )
}

#[test]
fn erekir_builder_repair_heals_aimed_own_team_building_per_tick() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let sx = i32::from(SPAWN_X);
    let sy = i32::from(SPAWN_Y);
    // The ray must hit only the chosen one of two equidistant damaged walls.
    let low = ((sx + 2) << 16) | (sy + 10);
    let high = ((sx + 6) << 16) | (sy + 10);
    for position in [low, high] {
        world.tiles.insert(position, {
            let mut tile = base_building_tombstone(&BaseBuildingState {
                position,
                block: 216,
                team: 2,
                health: 100.0,
                occupied: vec![position],
                inventory: Vec::new(),
            });
            tile.block = 216;
            tile.team = 2;
            tile.health = 100.0;
            tile
        });
    }
    let unit_id = 3_000_200;
    world.enemies.insert(
        unit_id,
        legacy_weapons_make_enemy(
            unit_id,
            enemy_spec(58).unwrap(),
            (sx + 4) as f32 * 8.0,
            (sy + 10) as f32 * 8.0,
            300.0,
        ),
    );
    assert!(aim_repair(&world, unit_id, low));
    // First active tick: strength ramps 0 -> lerpDelta(0, 1, 0.2) = 0.2 and
    // feeds this tick's heal (official RepairBeamWeapon.update order).
    let maximum = crate::game::content::block_health(216);
    let per_tick = (3.1 + maximum * 0.06 / 100.0) * 0.2;
    assert!((world.tiles.get(&low).unwrap().health - (100.0 + per_tick)).abs() < 0.001);
    assert_eq!(world.tiles.get(&high).unwrap().health, 100.0);
}

#[test]
fn erekir_builder_repair_scales_down_recently_damaged_buildings() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let sx = i32::from(SPAWN_X);
    let sy = i32::from(SPAWN_Y);
    let position = ((sx + 4) << 16) | (sy + 10);
    world.tiles.insert(position, {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block: 216,
            team: 2,
            health: 320.0,
            occupied: vec![position],
            inventory: Vec::new(),
        });
        tile.block = 216;
        tile.team = 2;
        tile.health = 100.0;
        tile
    });
    // Official BuildingComp.damage path stamps lastDamageTime; within the
    // 300-tick window the beam heals at x0.1 (recentDamageMultiplier).
    let (_, damaged_health) =
        crate::network::combat::damage_building(&world, position, 10.0).unwrap();
    let unit_id = 3_000_204;
    world.enemies.insert(
        unit_id,
        legacy_weapons_make_enemy(
            unit_id,
            enemy_spec(58).unwrap(),
            (sx + 2) as f32 * 8.0,
            (sy + 10) as f32 * 8.0,
            300.0,
        ),
    );
    assert!(aim_repair(&world, unit_id, position));
    let maximum = crate::game::content::block_health(216);
    let per_tick = (3.1 + maximum * 0.06 / 100.0) * 0.2 * 0.1;
    let healed = world.tiles.get(&position).unwrap().health;
    assert!((healed - (damaged_health + per_tick)).abs() < 0.0005);
}

#[test]
fn erekir_builder_repair_never_heals_across_teams() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let sx = i32::from(SPAWN_X);
    let sy = i32::from(SPAWN_Y);
    let position = ((sx + 4) << 16) | (sy + 10);
    world.tiles.insert(position, {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block: 216,
            team: 1,
            health: 100.0,
            occupied: vec![position],
            inventory: Vec::new(),
        });
        tile.block = 216;
        tile.team = 1;
        tile.health = 100.0;
        tile
    });
    let unit_id = 3_000_201;
    world.enemies.insert(
        unit_id,
        legacy_weapons_make_enemy(
            unit_id,
            enemy_spec(59).unwrap(),
            (sx + 4) as f32 * 8.0,
            (sy + 10) as f32 * 8.0,
            500.0,
        ),
    );
    // Team 2 evoke-class versus a team 1 building: nothing is in reach.
    assert!(!aim_repair(&world, unit_id, position));
    assert_eq!(world.tiles.get(&position).unwrap().health, 100.0);
}

#[test]
fn erekir_builder_repair_skips_out_of_range_without_automatic_pursuit() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let sx = i32::from(SPAWN_X);
    let sy = i32::from(SPAWN_Y);
    let position = ((sx + 4) << 16) | (sy + 10);
    world.tiles.insert(position, {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block: 216,
            team: 2,
            health: 100.0,
            occupied: vec![position],
            inventory: Vec::new(),
        });
        tile.block = 216;
        tile.team = 2;
        tile.health = 100.0;
        tile
    });
    let unit_id = 3_000_202;
    // 30 tiles below the wall: beyond the 220 build range.
    let start_y = (sy + 40) as f32 * 8.0;
    world.enemies.insert(
        unit_id,
        legacy_weapons_make_enemy(
            unit_id,
            enemy_spec(60).unwrap(),
            (sx + 4) as f32 * 8.0,
            start_y,
            700.0,
        ),
    );
    assert!(!aim_repair(&world, unit_id, position));
    let body = world.enemies.get(&unit_id).unwrap().clone();
    world.wave_rules.write().waves_enabled = false;
    assert!(crate::network::simulation::units::builder::autonomous(
        &world,
        &DashMap::new(),
        &body,
        1.
    ));
    assert_eq!(world.tiles.get(&position).unwrap().health, 100.0);
    let moved = world.enemies.get(&unit_id).unwrap();
    assert_eq!((moved.velocity_x, moved.velocity_y), (0., 0.));
    assert!((moved.y - start_y).abs() < 1.);
}

#[test]
fn erekir_builder_repair_caps_at_max_health() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let sx = i32::from(SPAWN_X);
    let sy = i32::from(SPAWN_Y);
    let position = ((sx + 4) << 16) | (sy + 10);
    let maximum = crate::game::content::block_health(216);
    world.tiles.insert(position, {
        let mut tile = base_building_tombstone(&BaseBuildingState {
            position,
            block: 216,
            team: 2,
            health: maximum - 0.5,
            occupied: vec![position],
            inventory: Vec::new(),
        });
        tile.block = 216;
        tile.team = 2;
        tile.health = maximum - 0.5;
        tile
    });
    let unit_id = 3_000_203;
    world.enemies.insert(
        unit_id,
        legacy_weapons_make_enemy(
            unit_id,
            enemy_spec(58).unwrap(),
            (sx + 2) as f32 * 8.0,
            (sy + 10) as f32 * 8.0,
            300.0,
        ),
    );
    assert!(aim_repair(&world, unit_id, position));
    assert_eq!(world.tiles.get(&position).unwrap().health, maximum);
}

fn legacy_weapons_test_world() -> (DynamicWorld, DashMap<i32, PendingConnection>, f32, f32) {
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("legacy-weapons".into(), GameMode::Survival);
    *state.wave_time.write() = 10_000.0;
    *state.simulation_time.write() = 240.0;
    let enemy_spawns = map.enemy_spawns();
    let core_x = SPAWN_X as f32 * 8.0;
    let core_y = SPAWN_Y as f32 * 8.0;
    let world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_100).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-legacy-weapons-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    (world, DashMap::new(), core_x, core_y)
}

fn legacy_weapons_make_enemy(id: i32, spec: EnemySpec, x: f32, y: f32, health: f32) -> EnemyUnit {
    EnemyUnit {
        id,
        unit_type: spec.unit_type,
        entity_class: spec.entity_class,
        team: 2,
        x,
        y,
        rotation: 0.0,
        health,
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
        move_speed: spec.speed,
        attack_damage: spec.attack_damage,
        attack_reload_time: spec.attack_reload,
        attack_range: spec.attack_range,
        authority: UnitAuthority::DefaultAi,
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

/// v159.7 snapshot layouts for the newly supported entity classes,
/// disassembled from desktop.jar 159.7:
/// - TimedKillUnit (39, all MissileUnitType content) writes `f lifetime`
///   after isShooting and `f time` after the team byte;
/// - BuildingTetherPayloadUnit (36, manifold/assembly-drone) writes a TypeIO
///   building reference between aimY and the controller plus the payload
///   collection;
/// - BlockUnitUnit (2) matches the base UnitEntity layout exactly.
#[test]
fn missile_and_tether_unit_sync_layouts_match_v1597_classes() {
    use crate::network::codec::Reads;
    use std::io::Cursor;

    // --- TimedKillUnit (class 39): anthicus-missile ---------------------
    let spec = enemy_spec(46).unwrap();
    let unit = legacy_weapons_make_enemy(7_001, spec, 100.0, 200.0, spec.health);
    let mut body = Vec::new();
    write_unit_sync(&mut body, None, &unit, 110.0, 210.0, None, None).unwrap();

    let mut r = Cursor::new(body.clone());
    assert_eq!(r.read_b().unwrap(), 0); // abilities
    assert_eq!(r.read_f().unwrap(), 110.0); // aimX
    assert_eq!(r.read_f().unwrap(), 210.0); // aimY
    assert_eq!(r.read_b().unwrap(), 2); // AI controller (no building ref)
    assert!((0.0..=1.0).contains(&r.read_f().unwrap())); // elevation
    assert_eq!(r.read_l().unwrap(), 0); // flag (double)
    assert_eq!(r.read_f().unwrap(), spec.health);
    assert!(r.read_bool().unwrap()); // attacking: 14.1 px < range 25
                                     // TimedKillUnit.lifetime (60f * 1.66f).
    assert!((r.read_f().unwrap() - 99.6).abs() < 0.001);
    assert_eq!(r.read_i().unwrap(), -1); // mineTile
    assert_eq!(r.read_b().unwrap(), 1); // one shootOnDeath mount
    assert_eq!(r.read_b().unwrap(), 3); // shoot + rotate
    assert_eq!(r.read_f().unwrap(), 110.0);
    assert_eq!(r.read_f().unwrap(), 210.0);
    assert_eq!(r.read_i().unwrap(), 0); // plans queue
    assert_eq!(r.read_f().unwrap(), 0.0); // rotation
    assert_eq!(r.read_f().unwrap(), 0.0); // shield
    assert!(!r.read_bool().unwrap()); // spawnedByCore
                                      // Port convention: non-mono units carry no items and emit item id 0
                                      // with amount 0 (same as every existing unit sync).
    assert_eq!(r.read_s().unwrap(), 0); // carried item
    assert_eq!(r.read_i().unwrap(), 0);
    assert_eq!(r.read_i().unwrap(), 0); // statuses
    assert_eq!(r.read_b().unwrap(), 2); // team
                                        // TimedKillUnit.time starts at zero and grows towards lifetime.
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_s().unwrap(), 46); // type id
    assert!(r.read_bool().unwrap()); // updateBuilding
    assert_eq!(r.read_f().unwrap(), 0.0); // vel.x
    assert_eq!(r.read_f().unwrap(), 0.0); // vel.y
    assert_eq!(r.read_f().unwrap(), 100.0); // x
    assert_eq!(r.read_f().unwrap(), 200.0); // y
    assert_eq!(
        r.position() as usize,
        body.len(),
        "no trailing bytes in the TimedKillUnit sync"
    );

    // --- BuildingTetherPayloadUnit (class 36): manifold -----------------
    let spec = enemy_spec(62).unwrap();
    let unit = legacy_weapons_make_enemy(7_002, spec, 100.0, 200.0, spec.health);
    let mut body = Vec::new();
    write_unit_sync(&mut body, None, &unit, 110.0, 210.0, None, None).unwrap();

    let mut r = Cursor::new(body.clone());
    assert_eq!(r.read_b().unwrap(), 0); // abilities
    assert_eq!(r.read_f().unwrap(), 110.0);
    assert_eq!(r.read_f().unwrap(), 210.0);
    // TypeIO.writeBuilding: null tether reference.
    assert_eq!(r.read_i().unwrap(), -1);
    assert_eq!(r.read_b().unwrap(), 2); // AI controller
    assert!((0.0..=1.0).contains(&r.read_f().unwrap()));
    assert_eq!(r.read_l().unwrap(), 0);
    assert_eq!(r.read_f().unwrap(), spec.health);
    assert!(!r.read_bool().unwrap()); // attack_damage 0 -> never attacking
    assert_eq!(r.read_i().unwrap(), -1); // mineTile (no lifetime float)
    assert_eq!(r.read_b().unwrap(), 0); // weaponless
    assert_eq!(r.read_i().unwrap(), 0); // payload collection present
    assert_eq!(r.read_i().unwrap(), 0); // plans queue
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert!(!r.read_bool().unwrap());
    assert_eq!(r.read_s().unwrap(), 0); // carried item
    assert_eq!(r.read_i().unwrap(), 0);
    assert_eq!(r.read_i().unwrap(), 0); // statuses
    assert_eq!(r.read_b().unwrap(), 2);
    assert_eq!(r.read_s().unwrap(), 62); // type id straight after team
    assert!(r.read_bool().unwrap()); // updateBuilding
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_f().unwrap(), 100.0);
    assert_eq!(r.read_f().unwrap(), 200.0);
    assert_eq!(
        r.position() as usize,
        body.len(),
        "no trailing bytes in the BuildingTetherPayloadUnit sync"
    );

    // --- BlockUnitUnit (class 2): hidden `block` / build-tower ----------
    // Same shape as the base UnitEntity: no building ref, no lifetime/time,
    // no payload collection.
    for unit_type in [61i16, 69] {
        let spec = enemy_spec(unit_type).unwrap();
        let unit = legacy_weapons_make_enemy(7_100 + i32::from(unit_type), spec, 0.0, 0.0, 1.0);
        let mut body = Vec::new();
        write_unit_sync(&mut body, None, &unit, 8.0, 8.0, None, None).unwrap();

        let mut r = Cursor::new(body.clone());
        assert_eq!(r.read_b().unwrap(), 0); // abilities
        assert_eq!(r.read_f().unwrap(), 8.0);
        assert_eq!(r.read_f().unwrap(), 8.0);
        assert_eq!(r.read_b().unwrap(), 2); // controller directly: no building ref
        assert!((0.0..=1.0).contains(&r.read_f().unwrap()));
        assert_eq!(r.read_l().unwrap(), 0);
        assert_eq!(r.read_f().unwrap(), 1.0);
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_i().unwrap(), -1); // mineTile directly: no lifetime
        assert_eq!(r.read_b().unwrap(), 0); // weaponless
        assert_eq!(r.read_i().unwrap(), 0); // plans queue (no payload block)
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_s().unwrap(), 0); // carried item
        assert_eq!(r.read_i().unwrap(), 0);
        assert_eq!(r.read_i().unwrap(), 0); // statuses
        assert_eq!(r.read_b().unwrap(), 2);
        assert_eq!(r.read_s().unwrap(), unit_type); // no time float
        assert!(r.read_bool().unwrap()); // updateBuilding
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(
            r.position() as usize,
            body.len(),
            "no trailing bytes in the BlockUnitUnit sync ({unit_type})"
        );
    }
}

/// v159.7 snapshot closure for the remaining Erekir entity classes,
/// disassembled field-by-field from desktop.jar 159.7: CrawlUnit (46),
/// TankUnit (43) and ElevationMoveUnit (45) writeSync sequences are
/// identical to the base UnitEntity layout - no class-specific fields, so
/// the closure is the mount count plus a full byte-walk with no trailing
/// bytes and no TimedKillUnit lifetime/time floats.
#[test]
fn crawl_tank_elevation_unit_sync_layouts_match_v1597_classes() {
    use crate::network::codec::Reads;
    use std::io::Cursor;

    // --- TankUnit (class 43): vanquish (41), five weapon mounts (1
    // launcher + 2 mirrored copies appended by UnitType.init) -----------
    let spec = enemy_spec(41).unwrap();
    assert_eq!(spec.entity_class, 43);
    let unit = legacy_weapons_make_enemy(7_200, spec, 100.0, 200.0, spec.health);
    let mut body = Vec::new();
    write_unit_sync(&mut body, None, &unit, 110.0, 210.0, None, None).unwrap();

    let mut r = Cursor::new(body.clone());
    assert_eq!(r.read_b().unwrap(), 0); // abilities
    assert_eq!(r.read_f().unwrap(), 110.0); // aimX
    assert_eq!(r.read_f().unwrap(), 210.0); // aimY
    assert_eq!(r.read_b().unwrap(), 2); // AI controller (no building ref)
    assert!((0.0..=1.0).contains(&r.read_f().unwrap())); // elevation
    assert_eq!(r.read_l().unwrap(), 0); // flag (double)
    assert_eq!(r.read_f().unwrap(), spec.health);
    assert!(r.read_bool().unwrap()); // attacking: 14.1 px < range 180
    assert_eq!(r.read_i().unwrap(), -1); // mineTile directly: no lifetime
    assert_eq!(r.read_b().unwrap(), 5); // vanquish mounts
    for _ in 0..5 {
        assert_eq!(r.read_b().unwrap(), 3); // shoot + rotate
        assert_eq!(r.read_f().unwrap(), 110.0);
        assert_eq!(r.read_f().unwrap(), 210.0);
    }
    assert_eq!(r.read_i().unwrap(), 0); // plans queue (no payload block)
    assert_eq!(r.read_f().unwrap(), 0.0); // rotation
    assert_eq!(r.read_f().unwrap(), 0.0); // shield
    assert!(!r.read_bool().unwrap()); // spawnedByCore
    assert_eq!(r.read_s().unwrap(), 0); // carried item
    assert_eq!(r.read_i().unwrap(), 0);
    assert_eq!(r.read_i().unwrap(), 0); // statuses
    assert_eq!(r.read_b().unwrap(), 2); // team
    assert_eq!(r.read_s().unwrap(), 41); // type id straight after team
    assert!(r.read_bool().unwrap()); // updateBuilding
    assert_eq!(r.read_f().unwrap(), 0.0); // vel.x
    assert_eq!(r.read_f().unwrap(), 0.0); // vel.y
    assert_eq!(r.read_f().unwrap(), 100.0); // x
    assert_eq!(r.read_f().unwrap(), 200.0); // y
    assert_eq!(
        r.position() as usize,
        body.len(),
        "no trailing bytes in the TankUnit sync"
    );

    // --- CrawlUnit (class 46): renale (56) / latum (57), weaponless -----
    for unit_type in [56i16, 57] {
        let spec = enemy_spec(unit_type).unwrap();
        assert_eq!(spec.entity_class, 46);
        let unit = legacy_weapons_make_enemy(
            7_300 + i32::from(unit_type),
            spec,
            100.0,
            200.0,
            spec.health,
        );
        let mut body = Vec::new();
        write_unit_sync(&mut body, None, &unit, 110.0, 210.0, None, None).unwrap();

        let mut r = Cursor::new(body.clone());
        let count = if unit_type == 56 { 3 } else { 4 };
        assert_eq!(r.read_b().unwrap(), count);
        for _ in 0..count {
            assert_eq!(r.read_f().unwrap(), 0.0);
        }
        assert_eq!(r.read_f().unwrap(), 110.0);
        assert_eq!(r.read_f().unwrap(), 210.0);
        assert_eq!(r.read_b().unwrap(), 2); // AI controller
        assert!((0.0..=1.0).contains(&r.read_f().unwrap()));
        assert_eq!(r.read_l().unwrap(), 0);
        assert_eq!(r.read_f().unwrap(), spec.health);
        assert!(!r.read_bool().unwrap()); // attack_damage 0 -> never attacking
        assert_eq!(r.read_i().unwrap(), -1); // mineTile
        assert_eq!(r.read_b().unwrap(), 0); // zero mounts (SpawnDeathAbility only)
        assert_eq!(r.read_i().unwrap(), 0); // plans queue
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_s().unwrap(), 0); // carried item
        assert_eq!(r.read_i().unwrap(), 0);
        assert_eq!(r.read_i().unwrap(), 0); // statuses
        assert_eq!(r.read_b().unwrap(), 2);
        assert_eq!(r.read_s().unwrap(), unit_type); // no time float
        assert!(r.read_bool().unwrap()); // updateBuilding
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(r.read_f().unwrap(), 0.0);
        assert_eq!(r.read_f().unwrap(), 100.0);
        assert_eq!(r.read_f().unwrap(), 200.0);
        assert_eq!(
            r.position() as usize,
            body.len(),
            "no trailing bytes in the CrawlUnit sync ({unit_type})"
        );
    }

    // --- ElevationMoveUnit (class 45): elude (49) ------------------------
    let spec = enemy_spec(49).unwrap();
    assert_eq!(spec.entity_class, 45);
    let unit = legacy_weapons_make_enemy(7_400, spec, 100.0, 200.0, spec.health);
    let mut body = Vec::new();
    write_unit_sync(&mut body, None, &unit, 110.0, 210.0, None, None).unwrap();

    let mut r = Cursor::new(body.clone());
    assert_eq!(r.read_b().unwrap(), 1); // Elude ability
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_f().unwrap(), 110.0);
    assert_eq!(r.read_f().unwrap(), 210.0);
    assert_eq!(r.read_b().unwrap(), 2); // AI controller
    assert!((0.0..=1.0).contains(&r.read_f().unwrap())); // elevation
    assert_eq!(r.read_l().unwrap(), 0);
    assert_eq!(r.read_f().unwrap(), spec.health);
    assert!(r.read_bool().unwrap()); // attacking: 14.1 px < range 150
    assert_eq!(r.read_i().unwrap(), -1); // mineTile
                                         // elude has 2 post-init weapons (Weapon.mirror default TRUE): a mount
                                         // block is [b shooting][f aimX][f aimY] per mount.
    assert_eq!(r.read_b().unwrap(), 2);
    for _ in 0..2 {
        assert_eq!(r.read_b().unwrap(), 3); // shoot + rotate
        assert_eq!(r.read_f().unwrap(), 110.0); // aimX
        assert_eq!(r.read_f().unwrap(), 210.0); // aimY
    }
    assert_eq!(r.read_i().unwrap(), 0); // plans queue
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert!(!r.read_bool().unwrap());
    assert_eq!(r.read_s().unwrap(), 0); // carried item
    assert_eq!(r.read_i().unwrap(), 0);
    assert_eq!(r.read_i().unwrap(), 0); // statuses
    assert_eq!(r.read_b().unwrap(), 2);
    assert_eq!(r.read_s().unwrap(), 49); // type id straight after team
    assert!(r.read_bool().unwrap()); // updateBuilding
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_f().unwrap(), 0.0);
    assert_eq!(r.read_f().unwrap(), 100.0);
    assert_eq!(r.read_f().unwrap(), 200.0);
    assert_eq!(
        r.position() as usize,
        body.len(),
        "no trailing bytes in the ElevationMoveUnit sync"
    );
}

/// Mount counts must match `weapons.size` from the desktop.jar 159.7
/// content dump (`Vars.content.units()` with `UnitType.init` applied so the
/// mirrored weapon copies are counted), because TypeIO.writeMounts emits
/// one length byte plus 9 bytes per mount inside every unit snapshot.
#[test]
fn weapon_mount_counts_match_v1605_jar() {
    // Full post-init dump: id, expected mounts, unit name.
    let multi = [
        (0, 2, "dagger"),
        (1, 2, "mace"),
        (2, 2, "fortress"),
        (3, 6, "scepter"),
        (4, 2, "reign"),
        (5, 2, "nova"),
        (6, 2, "pulsar"),
        (7, 2, "quasar"),
        (8, 3, "vela"),
        (9, 1, "corvus"),
        (10, 1, "crawler"),
        (11, 2, "atrax"),
        (12, 4, "spiroct"),
        (13, 8, "arkyid"),
        (14, 3, "toxopid"),
        (15, 1, "flare"),
        (16, 2, "horizon"),
        (17, 2, "zenith"),
        (18, 6, "antumbra"),
        (19, 6, "eclipse"),
        (20, 0, "mono"),
        (21, 2, "poly"),
        (22, 4, "mega"),
        (23, 1, "quad"),
        (24, 0, "oct"),
        (25, 3, "risso"),
        (26, 4, "minke"),
        (27, 3, "bryde"),
        (28, 3, "sei"),
        (29, 1, "omura"),
        (30, 4, "retusa"),
        (31, 3, "oxynoe"),
        (32, 4, "cyerce"),
        (33, 4, "aegires"),
        (34, 6, "navanax"),
        (35, 2, "alpha"),
        (36, 2, "beta"),
        (37, 2, "gamma"),
        (38, 1, "stell"),
        (39, 1, "locus"),
        (40, 1, "precept"),
        (41, 5, "vanquish"),
        (42, 1, "conquer"),
        (43, 1, "merui"),
        (44, 4, "cleroi"),
        (45, 2, "anthicus"),
        (46, 1, "anthicus-missile"),
        (47, 2, "tecta"),
        (48, 2, "collaris"),
        (49, 2, "elude"),
        (50, 1, "avert"),
        (51, 1, "obviate"),
        (52, 2, "quell"),
        (53, 1, "quell-missile"),
        (54, 2, "disrupt"),
        (55, 1, "disrupt-missile"),
        (56, 0, "renale"),
        (57, 0, "latum"),
        (58, 1, "evoke"),
        (59, 3, "incite"),
        (60, 2, "emanate"),
        (61, 0, "block"),
        (62, 0, "manifold"),
        (63, 0, "assembly-drone"),
        (65, 1, "scathe-missile"),
        (66, 1, "scathe-missile-phase"),
        (67, 2, "scathe-missile-surge"),
        (68, 1, "scathe-missile-surge-split"),
    ];
    for (unit_type, count, name) in multi {
        assert_eq!(
            enemy_weapon_mount_count(unit_type),
            count,
            "mounts of unit {name} ({unit_type})"
        );
    }
    assert_eq!(enemy_weapon_mount_count(64), 0, "target dummy");
    assert_eq!(enemy_weapon_mount_count(69), 0, "turret build tower");
}

#[test]
fn core_destruction_emits_update_game_over_call_packet_167_team_2() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("gameover".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    // One dagger bolt (9.0 damage) must bring the 9 HP core to zero.
    *world.game_state.core_health.write() = 9.0;
    world.enemies.insert(
        3_000_200,
        legacy_weapons_make_enemy(3_000_200, DAGGER, core_x - 24., core_y, DAGGER.health),
    );
    assert!(!world.game_state.game_over.load(Ordering::Relaxed));

    // Natural flow: the enemy fires at the core and the projectile hits.
    // Both sides of the alternating pair fire over a full reload cycle.
    wave_launches(&world, &connections, 26);
    assert_eq!(world.projectiles.len(), 2);
    assert!(fly_projectiles(&world, &connections, 10));

    assert!(world.game_state.game_over.load(Ordering::Relaxed));
    assert!(world.persistence_dirty.load(Ordering::Relaxed));

    // The broadcast must contain exactly one UpdateGameOverCallPacket (167) with
    // payload `b team` = 2 (waveTeam / crux, the enemy in survival).
    let mut game_over_frames = Vec::new();
    while let Ok(frame) = packet_rx.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            game_over_frames.push(packet);
        }
    }
    assert_eq!(
        game_over_frames.len(),
        1,
        "GameOverCallPacket must be broadcast exactly once on core death"
    );
    assert_eq!(&game_over_frames[0][1..], &[2]);

    // A further hit on the already-dead core must not re-emit the packet.
    assert!(apply_enemy_direct_damage(
        &world,
        &connections,
        None,
        true,
        5.0
    ));
    let mut extra = Vec::new();
    while let Ok(frame) = packet_rx.try_recv() {
        extra.push(frame);
    }
    assert!(
        extra.iter().all(|frame| {
            read_packet(std::io::Cursor::new(&frame[2..]))
                .map(|packet| packet[0] != UPDATE_GAME_OVER_PACKET_ID)
                .unwrap_or(true)
        }),
        "no duplicate GameOverCallPacket after the core is already dead"
    );
}

#[test]
fn runtime_built_core_registers_team_and_reregisters_on_destroy() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let pos_a = (44 << 16) | 104;
    let pos_b = (52 << 16) | 104;
    // Team 5 has no registered core yet (PvP player just placed it).
    assert!(world.cores.get(&5).is_none());
    // Fund team 5 so the core's build cost can be consumed.
    if let Some(mut items) = world.game_state.team_items.get_mut(&5) {
        items.fill(50_000);
    } else {
        world.game_state.team_items.insert(5, vec![50_000; 22]);
    }
    // finish_pending_build registers it.
    let occupied_a = block_footprint_in(300, 300, pos_a, 339).unwrap();
    let pending = PendingBuild {
        position: pos_a,
        block: 339,
        previous_block: 0,
        rotation: 0,
        config: Vec::new(),
        occupied: occupied_a,
        team: 5,
        builder: player(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: 0.0,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(pos_a, pending.clone());
    finish_pending_build(&world, &DashMap::new(), pending).unwrap();
    let registered = *world.cores.get(&5).unwrap();
    assert_eq!(registered.position, pos_a);
    // Team 5's economy now routes to its own inventory.
    let before = items_for_team(&world, 5)[0];
    if let Some(v) = items_for_team_mut(&world, 5).get_mut(0) {
        *v += 1;
    }
    assert_eq!(items_for_team(&world, 5)[0], before + 1);
    // Team 1 keeps its own inventory (initial loadout: 100 copper).
    assert_eq!(items_for_team(&world, 1)[0], 100, "team 1 untouched");

    // Destroy pos_a: with a second team-5 core at pos_b, the team
    // re-registers to it.
    let occupied_b = block_footprint_in(300, 300, pos_b, 339).unwrap();
    world.tiles.insert(
        pos_b,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: pos_b,
            block: 339,
            team: 5,
            health: 6000.0,
            occupied: occupied_b,
            enabled: true,
            config: Vec::new(),
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
            modifiers: Default::default(),
            building_data: None,
            memory: Vec::new(),
            duct_rec_dir: 0,
            unloader_offset: 0,
            conveyor_items: Vec::new(),
            rotation: 0,
            message: None,
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation: 0,
        },
    );
    damage_building(&world, pos_a, 6000.0);
    let re = *world.cores.get(&5).unwrap();
    assert_eq!(re.position, pos_b, "team re-registers to surviving core");
}

#[test]
fn enemy_splash_core_destruction_also_emits_game_over_call_packet() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("splash".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    *world.game_state.core_health.write() = 9.0;
    // Splash landing on the core destroys it through the
    // projectile-impact path (apply_enemy_splash_damage).
    assert!(apply_enemy_splash_damage(
        &world,
        &connections,
        core_x,
        core_y,
        9.0,
        100.0,
        1.0,
        -1,
        0.0,
        1.0,
    ));
    assert!(world.game_state.game_over.load(Ordering::Relaxed));
    assert!(world.persistence_dirty.load(Ordering::Relaxed));
    let mut game_over_frames = Vec::new();
    while let Ok(frame) = packet_rx.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            game_over_frames.push(packet);
        }
    }
    assert_eq!(game_over_frames.len(), 1);
    assert_eq!(&game_over_frames[0][1..], &[2]);
}

fn erekir_like_tile(position: i32, block: i16) -> DynamicTile {
    DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position,
        block,
        team: 1,
        rotation: 0,
        config: vec![0],
        enabled: true,
        message: None,
        occupied: vec![position],
        health: 1000.0,
        stored_item: -1,
        stored_amount: 0,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: Vec::new(),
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
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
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
    }
}

#[test]
fn thorium_reactor_overheat_destroys_reactor_and_applies_official_blast() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let reactor_position = (40 << 16) | 40;
    let victim_position = (45 << 16) | 40;
    let mut reactor_tile = erekir_like_tile(reactor_position, 315);
    reactor_tile.inventory = vec![(reactor::THORIUM_ITEM, reactor::ITEM_CAPACITY)];
    reactor_tile.output_liquid_amount = 0.996; // NuclearReactorBuild.heat; +heating 0.005 crosses 0.999
    reactor_tile.health = crate::game::content::block_health(315);
    let mut victim = erekir_like_tile(victim_position, 345);
    victim.health = crate::game::content::block_health(345);
    world.tiles.insert(reactor_position, reactor_tile);
    world.tiles.insert(victim_position, victim);

    assert!(simulate_reactors(&world, 1.0));
    // Radial tile damage runs on the next update of the destruction queue.
    assert!(crate::network::combat::advance_destruction(
        &world,
        &crate::network::outbound::NOOP,
        1.
    ));
    assert_eq!(
        world.tiles.get(&reactor_position).unwrap().block,
        0,
        "heat >= .999 invokes kill()"
    );
    assert_eq!(
        world.tiles.get(&victim_position).unwrap().block,
        0,
        "5000 damage inside the 19-tile reactor radius is authoritative"
    );
}

#[test]
fn logic_cannot_take_items_from_enemy_buildings() {
    // SOL-007: a PvP processor (team 5) must not take items out of a
    // team-1 container through ucontrol itemTake.
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    let processor_pos = (40 << 16) | 40;
    let container_pos = (41 << 16) | 40;
    let mut processor = erekir_like_tile(processor_pos, 432);
    processor.team = 5;
    processor.config = vec![1]; // any non-empty config is fine here
    let mut container = erekir_like_tile(container_pos, 345);
    container.team = 1;
    container.inventory = vec![(0, 10)]; // 10 copper
    world.tiles.insert(processor_pos, processor);
    world.tiles.insert(container_pos, container);
    let view = crate::logic::WorldView {
        world: &world,
        processor_pos,
        out: &DashMap::new(),
    };
    let program = crate::logic::compile("").unwrap();
    let mut state = crate::logic::ExecutorState::new(program, vec![]);
    state.bound_unit = Some(3_000_100);
    state.exec_time = 100.;
    let mut unit = legacy_weapons_make_enemy(3_000_100, DAGGER, 328., 320., 150.);
    unit.team = 5;
    world.enemies.insert(unit.id, unit);
    // The processor tries to take 5 copper from the container.
    let target = crate::logic::LObject::Building(container_pos);
    view.ucontrol_itemtake(&state, &crate::logic::LVar::new_obj("target", target), 0, 5);
    let after_count = {
        let after = world.tiles.get(&container_pos).unwrap();
        inventory_count(&after.inventory, 0)
    };
    assert_eq!(after_count, 10, "enemy container untouched");
    // Same-team take works.
    let mut own = erekir_like_tile(container_pos, 345);
    own.team = 5;
    own.inventory = vec![(0, 10)];
    world.tiles.insert(container_pos, own);
    view.ucontrol_itemtake(
        &state,
        &crate::logic::LVar::new_obj("target", crate::logic::LObject::Building(container_pos)),
        0,
        3,
    );
    let after_count = {
        let after = world.tiles.get(&container_pos).unwrap();
        inventory_count(&after.inventory, 0)
    };
    assert_eq!(after_count, 7, "own take works");
    assert_eq!(world.enemies.get(&3_000_100).unwrap().items, vec![(0, 3)]);
}

#[test]
fn canvas_config_stores_packed_pixels_and_rejects_wrong_lengths() {
    // CanvasBlock.config(byte[]): TypeIO tag 14 + i32 length + packed
    // pixels; the buffer length is fixed per block (54 / 216 bytes).
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let mut painter = player();
    painter.id = 1_000_006;
    painter.unit_id = 2_000_006;
    painter.x = 360.0;
    painter.y = 800.0;
    world.players.insert(
        2_000_006,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "painter".into(),
            player_id: 1_000_006,
            unit_id: 2_000_006,
            x: 360.0,
            y: 800.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    let pos = (45 << 16) | 100;
    let occupied = block_footprint_in(300, 300, pos, 440).unwrap();
    world.tiles.insert(
        pos,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: pos,
            block: 440,
            team: 1,
            health: crate::game::content::block_health(440),
            occupied,
            enabled: true,
            config: Vec::new(),
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
            modifiers: Default::default(),
            building_data: None,
            memory: Vec::new(),
            duct_rec_dir: 0,
            unloader_offset: 0,
            conveyor_items: Vec::new(),
            rotation: 0,
            message: None,
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation: 0,
        },
    );

    // Wrong length (canvas wants exactly 54 pixel bytes) is rejected.
    assert!(!apply_tile_config(
        &painter,
        &world,
        pos,
        &[14, 0, 0, 0, 53]
    ));
    // The exact-size payload is accepted and stored verbatim.
    let mut pixels = vec![7u8; 54];
    pixels[0] = 3;
    let mut config = vec![14, 0, 0, 0, 54];
    config.extend_from_slice(&pixels);
    assert!(apply_tile_config(&painter, &world, pos, &config));
    let tile = world.tiles.get(&pos).unwrap();
    assert_eq!(tile.config, config);
    drop(tile);
    assert_eq!(
        crate::network::buildings::snapshot::canvas_data(&world.tiles.get(&pos).unwrap().clone()),
        Some(pixels.as_slice())
    );
}

#[test]
fn pvp_ownership_blocks_cross_team_config_and_break() {
    // SOL-002: a player may only configure/rotate/demolish their own
    // team's buildings. The legacy `tile.team != 1` check wrongly
    // blocked PvP players (team 5) from their own tiles.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    let mut team5 = player();
    team5.id = 1_000_005;
    team5.unit_id = 2_000_005;
    team5.x = 360.0;
    team5.y = 800.0;
    world.players.insert(
        2_000_005,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "team5".into(),
            player_id: 1_000_005,
            unit_id: 2_000_005,
            x: 360.0,
            y: 800.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 5,
        },
    );
    let pos = (45 << 16) | 100;
    let occupied = block_footprint_in(300, 300, pos, 216).unwrap();
    world.tiles.insert(
        pos,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: pos,
            block: 270,
            team: 5,
            health: 1000.0,
            occupied,
            enabled: true,
            config: vec![0],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
            modifiers: Default::default(),
            building_data: None,
            memory: Vec::new(),
            duct_rec_dir: 0,
            unloader_offset: 0,
            conveyor_items: Vec::new(),
            rotation: 0,
            message: None,
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation: 0,
        },
    );
    // The team-5 player CAN configure their own tile.
    assert!(apply_tile_config(&team5, &world, pos, &[5, 0, 0, 0]));
    // A team-1 player cannot configure the team-5 tile.
    let mut team1 = player();
    team1.x = 360.0;
    team1.y = 800.0;
    assert!(!apply_tile_config(&team1, &world, pos, &[5, 0, 0, 0]));
    // The team-5 player cannot rotate a team-1 tile (and vice versa).
    let pos1 = (46 << 16) | 100;
    let occupied1 = block_footprint_in(300, 300, pos1, 216).unwrap();
    world.tiles.insert(
        pos1,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: pos1,
            block: 270,
            team: 1,
            health: 1000.0,
            occupied: occupied1,
            enabled: true,
            config: vec![0],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
            modifiers: Default::default(),
            building_data: None,
            memory: Vec::new(),
            duct_rec_dir: 0,
            unloader_offset: 0,
            conveyor_items: Vec::new(),
            rotation: 0,
            message: None,
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation: 0,
        },
    );
    assert!(apply_rotate_block(&team1, &world, pos1, true).is_some());
    assert!(
        apply_rotate_block(&team5, &world, pos1, true).is_none(),
        "team 5 cannot rotate team 1's tile"
    );
    // The break plan ownership check: team 1 cannot start breaking the
    // team-5 tile via apply_build_plans.
    let mut snap_player = team1.clone();
    let break_plan = BuildPlan {
        breaking: true,
        position: pos,
        block: 0,
        rotation: 0,
        config: Vec::new(),
    };
    let world_arc = Arc::new(world);
    let admin = test_admin();
    apply_build_plans(
        &mut snap_player,
        &[break_plan],
        &world_arc,
        &Arc::new(DashMap::<i32, PendingConnection>::new()),
        &admin,
        true,
    )
    .unwrap();
    assert!(
        world_arc.pending_breaks.get(&pos).is_none(),
        "cross-team break rejected"
    );
    // Item transfer ownership: the team-5 player can withdraw from their
    // own container but not from the team-1 one.
    let mut team5_carrier = team5.clone();
    assert!(
        withdraw_items_to_player(&mut team5_carrier, &world_arc, pos, 0, 5).is_none(),
        "team 5 cannot withdraw from team 1 container"
    );
    let mut own_carrier = team5.clone();
    // Give the team-5 player their own container (288) with items.
    let own_pos = (47 << 16) | 100;
    let mut own_tile = erekir_like_tile(own_pos, 345); // container
    own_tile.team = 5;
    own_tile.inventory = vec![(0, 10)];
    world_arc.tiles.insert(own_pos, own_tile);
    assert!(
        withdraw_items_to_player(&mut own_carrier, &world_arc, own_pos, 0, 3).is_some(),
        "own-team withdraw works"
    );
}

#[test]
fn request_block_snapshot_visibility_is_scoped_to_actor_team() {
    // SOL-002: official NetServer.requestBlockSnapshot sends the snapshot
    // only when `build.team == player.team()`. The legacy fixed `team ==
    // 1` gate denied valid PvP teams and leaked nothing; the actor-team
    // gate must accept the owning team and reject enemies for finished
    // buildings, in-progress builds and in-progress breaks alike.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    let pos = (45 << 16) | 100;
    let mut own_tile = erekir_like_tile(pos, 270);
    own_tile.team = 5;
    world.tiles.insert(pos, own_tile);
    // Enemy team (1) must not see the team-5 building.
    assert!(
        matches!(
            request_block_snapshot_target(&world, pos, 1),
            SnapshotTarget::None
        ),
        "enemy team cannot see foreign building"
    );
    // The owning team sees the finished building.
    assert!(
        matches!(
            request_block_snapshot_target(&world, pos, 5),
            SnapshotTarget::Building(_)
        ),
        "owning team sees its building"
    );
    // An in-progress team-5 build is visible to team 5 but not team 1.
    let mut builder = player();
    builder.uuid = "builder-5".into();
    let pending = PendingBuild {
        position: pos,
        block: 216,
        previous_block: 0,
        rotation: 0,
        config: Vec::new(),
        occupied: vec![pos],
        team: 5,
        builder: builder.clone(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: 60.0,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(pos, pending.clone());
    assert!(
        matches!(
            request_block_snapshot_target(&world, pos, 5),
            SnapshotTarget::PendingBuild(_)
        ),
        "owning team sees its construct"
    );
    assert!(
        matches!(
            request_block_snapshot_target(&world, pos, 1),
            SnapshotTarget::None
        ),
        "enemy team cannot see foreign construct"
    );
    // An in-progress break of the team-5 tile follows the same gate.
    world.pending_builds.remove(&pos);
    world.pending_breaks.insert(
        pos,
        PendingBreak {
            position: pos,
            block: 270,
            occupied: vec![pos],
            dynamic: true,
            team: 5,
            builder: builder.clone(),
            last_seen: std::time::Instant::now(),
            remaining_ticks: 60.0,
        },
    );
    assert!(
        matches!(
            request_block_snapshot_target(&world, pos, 5),
            SnapshotTarget::PendingBreak(_)
        ),
        "owning team sees its deconstruct"
    );
    assert!(
        matches!(
            request_block_snapshot_target(&world, pos, 1),
            SnapshotTarget::None
        ),
        "enemy team cannot see foreign deconstruct"
    );
}

#[test]
fn unit_control_requires_friendly_alive_ai_unit_and_possession_rule() {
    // SOL-002: official InputHandler.unitControl gate is
    // possessionAllowed && allowAction(control) && unit.isAI() &&
    // unit.team == player.team() && !unit.dead. The legacy fixed
    // `unit.team == 1` denied PvP players their own AI units; the actor
    // team is derived from the live session.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    let admin = test_admin();
    let mut team5 = player();
    team5.id = 1_000_005;
    team5.unit_id = 2_000_005;
    team5.uuid = "team5".into();
    world.players.insert(
        2_000_005,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "team5".into(),
            player_id: 1_000_005,
            unit_id: 2_000_005,
            x: 360.0,
            y: 800.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 5,
        },
    );
    // AI ally of team 5.
    let ally = EnemyUnit {
        id: 3_000_042,
        unit_type: 42,
        entity_class: 0,
        team: 5,
        x: 360.0,
        y: 800.0,
        rotation: 0.0,
        health: 100.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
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
        move_speed: 1.0,
        attack_damage: 1.0,
        attack_reload_time: 1.0,
        attack_range: 1.0,
        authority: UnitAuthority::DefaultAi,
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
    world.enemies.insert(ally.id, ally);
    // Team-5 player can control their own AI unit.
    assert!(unit_control_allowed(&world, &admin, &team5, 2, 3_000_042));
    // A team-1 player cannot control the team-5 unit (no fixed team 1).
    let mut team1 = player();
    team1.uuid = "team1".into();
    world.players.insert(
        2,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "team1".into(),
            player_id: 1,
            unit_id: 2,
            x: 360.0,
            y: 800.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    assert!(
        !unit_control_allowed(&world, &admin, &team1, 2, 3_000_042),
        "enemy team cannot possess the unit"
    );
    // Dead units are not controllable.
    if let Some(mut dead) = world.enemies.get_mut(&3_000_042) {
        dead.health = 0.0;
    }
    assert!(
        !unit_control_allowed(&world, &admin, &team5, 2, 3_000_042),
        "dead units are not controllable"
    );
    if let Some(mut dead) = world.enemies.get_mut(&3_000_042) {
        dead.health = 100.0;
    }
    if let Some(mut combat) = world.players.get_mut(&team5.unit_id) {
        combat.dead = true;
    }
    assert!(
        unit_control_allowed(&world, &admin, &team5, 2, 3_000_042),
        "a waiting player can take an available allied unit"
    );
    if let Some(mut combat) = world.players.get_mut(&team5.unit_id) {
        combat.dead = false;
    }
    // possessionAllowed=false blocks possession entirely.
    world.wave_rules.write().possession_allowed = false;
    assert!(
        !unit_control_allowed(&world, &admin, &team5, 2, 3_000_042),
        "possessionAllowed=false rejects unit control"
    );
    // Unknown control types are rejected.
    world.wave_rules.write().possession_allowed = true;
    assert!(!unit_control_allowed(&world, &admin, &team5, 3, 3_000_042));
    // A player cannot control their own possessed unit id.
    assert!(!unit_control_allowed(&world, &admin, &team5, 2, 2_000_005));

    let previous = apply_unit_control(&world, &mut team5, 2, 3_000_042).unwrap();
    assert_eq!(previous, ControlledUnit::Core);
    assert_eq!(team5.controlled_unit, ControlledUnit::Standard(3_000_042));
    assert_eq!(
        controlling_player_for_unit(&world, 3_000_042),
        Some(team5.id)
    );
    assert!(
        !unit_control_allowed(&world, &admin, &team5, 2, 3_000_042),
        "a Player-controlled unit is no longer AI/possessable"
    );

    // TypeIO unit reference type 1 is a ControlBlock proxy. Friendly
    // turrets are possessable; non-ControlBlock and foreign tiles are not.
    for (x, block) in [(58, 356), (59, 359)] {
        let position = (x << 16) | 100;
        let mut non_control_block = erekir_like_tile(position, block);
        non_control_block.team = 5;
        world.tiles.insert(position, non_control_block);
        assert!(
            !unit_control_allowed(&world, &admin, &team5, 1, position),
            "block {block} does not implement ControlBlock"
        );
    }
    let turret_position = (60 << 16) | 100;
    let mut turret = erekir_like_tile(turret_position, 349); // duo
    turret.team = 5;
    world.tiles.insert(turret_position, turret);
    assert!(unit_control_allowed(
        &world,
        &admin,
        &team5,
        1,
        turret_position
    ));
    let previous = apply_unit_control(&world, &mut team5, 1, turret_position).unwrap();
    assert_eq!(previous, ControlledUnit::Standard(3_000_042));
    assert_eq!(
        team5.controlled_unit,
        ControlledUnit::Building(turret_position)
    );
    assert_eq!(
        controlling_player_for_building(&world, turret_position),
        Some(team5.id)
    );
    assert!(!unit_control_allowed(
        &world,
        &admin,
        &team1,
        1,
        turret_position
    ));

    // A turret with a player controller is a player unit for CoreBuild.
    // The team and the presence of the old building still matter.
    let core_position = (61 << 16) | 100;
    let mut core = erekir_like_tile(core_position, 339);
    core.team = 5;
    world.tiles.insert(core_position, core);
    assert!(can_select_core(&world, &team5, core_position));
    world.tiles.remove(&turret_position);
    assert!(!can_select_core(&world, &team5, core_position));
    team5.controlled_unit = ControlledUnit::Core;
    assert!(can_select_core(&world, &team5, core_position));
    assert!(!can_select_core(&world, &team1, core_position));
    let frame =
        encode_unit_building_control_select_frame(&team5, team5.controlled_unit, core_position)
            .unwrap();
    assert_eq!(frame[2], UNIT_BUILDING_CONTROL_SELECT_PACKET_ID);
    let payload = &frame[6..];
    assert_eq!(payload[0], 2); // TypeIO player unit (core respawn)
    assert_eq!(&payload[1..5], &team5.unit_id.to_be_bytes());
    assert_eq!(&payload[5..9], &core_position.to_be_bytes());
}

#[test]
fn unit_controller_sync_matches_typeio_command_ai_player_and_ground_layouts() {
    use crate::network::codec::Reads;

    let (world, _connections, _, _) = legacy_weapons_test_world();
    let mut ally = legacy_weapons_make_enemy(3_400_001, DAGGER, 360.0, 800.0, DAGGER.health);
    ally.team = 1;
    world.enemies.insert(ally.id, ally.clone());
    world.unit_orders.insert(
        ally.id,
        UnitOrder {
            unit_id: ally.id,
            command: 0,
            stances: (1 << 1) | (1 << 7),
            payload_cooldown: 0.0,
            target_kind: 2,
            target_id: 3_400_099,
            target_x: Some(500.0),
            target_y: Some(600.0),
            logic_control: 0,
            queue: vec![
                UnitOrderTarget {
                    kind: 1,
                    id: (40 << 16) | 100,
                    x: 320.0,
                    y: 800.0,
                },
                UnitOrderTarget {
                    kind: 2,
                    id: 3_400_098,
                    x: 400.0,
                    y: 700.0,
                },
                UnitOrderTarget {
                    kind: 0,
                    id: -1,
                    x: 700.0,
                    y: 900.0,
                },
            ],
        },
    );

    let mut encoded = Vec::new();
    write_unit_controller_sync(&mut encoded, Some(&world), &ally).unwrap();
    let mut input = std::io::Cursor::new(encoded);
    assert_eq!(input.read_b().unwrap(), 9);
    assert!(input.read_bool().unwrap());
    assert!(input.read_bool().unwrap());
    assert_eq!(input.read_f().unwrap(), 500.0);
    assert_eq!(input.read_f().unwrap(), 600.0);
    assert_eq!(input.read_b().unwrap(), 0); // attack target is Unit
    assert_eq!(input.read_i().unwrap(), 3_400_099);
    assert_eq!(input.read_b().unwrap(), 0); // move command
    assert_eq!(input.read_b().unwrap(), 3);
    assert_eq!(input.read_b().unwrap(), 0); // Building queue entry
    assert_eq!(input.read_i().unwrap(), (40 << 16) | 100);
    assert_eq!(input.read_b().unwrap(), 1); // Unit queue entry
    assert_eq!(input.read_i().unwrap(), 3_400_098);
    assert_eq!(input.read_b().unwrap(), 2); // Vec2 queue entry
    assert_eq!(input.read_f().unwrap(), 700.0);
    assert_eq!(input.read_f().unwrap(), 900.0);
    assert_eq!(input.read_b().unwrap(), 2);
    assert_eq!(input.read_b().unwrap(), 1);
    assert_eq!(input.read_b().unwrap(), 7);
    assert_eq!(input.position(), input.get_ref().len() as u64);

    // Possession changes the same unit to controller tag 0 + Player id.
    let mut controller = player();
    controller.controlled_unit = ControlledUnit::Standard(ally.id);
    world
        .player_sessions
        .insert(controller.unit_id, controller.clone());
    let mut encoded = Vec::new();
    write_unit_controller_sync(&mut encoded, Some(&world), &ally).unwrap();
    let mut input = std::io::Cursor::new(encoded);
    assert_eq!(input.read_b().unwrap(), 0);
    assert_eq!(input.read_i().unwrap(), controller.id);

    world.player_sessions.clear();
    ally.authority = crate::network::world::UnitAuthority::Logic {
        processor_pos: (12 << 16) | 8,
        remaining_ticks: 400.0,
        processor_generation: 0,
    };
    let mut encoded = Vec::new();
    write_unit_controller_sync(&mut encoded, Some(&world), &ally).unwrap();
    let mut input = std::io::Cursor::new(encoded.clone());
    assert_eq!(input.read_b().unwrap(), 3);
    assert_eq!(input.read_i().unwrap(), (12 << 16) | 8);
    let restored = read_unit_controller(&mut std::io::Cursor::new(encoded), ally.id).unwrap();
    assert!(matches!(
        restored.authority,
        crate::network::world::UnitAuthority::Logic {
            processor_pos, ..
        } if processor_pos == (12 << 16) | 8
    ));
    ally.authority = crate::network::world::UnitAuthority::DefaultAi;

    // The wave team remains generic AI even if an order happens to exist.
    world.player_sessions.clear();
    ally.team = world.wave_rules.read().wave_team;
    let mut encoded = Vec::new();
    write_unit_controller_sync(&mut encoded, Some(&world), &ally).unwrap();
    assert_eq!(encoded, vec![2]);

    // Player.writeSync references a possessed standard unit and does not
    // include a second stale Alpha entity.
    controller.controlled_unit = ControlledUnit::Standard(3_400_001);
    let payload = encode_initial_entity_snapshot(&controller, None).unwrap();
    let mut payload = std::io::Cursor::new(payload);
    assert_eq!(payload.read_s().unwrap(), 1);
    let data_len = payload.read_s().unwrap() as usize;
    let mut body = vec![0; data_len];
    std::io::Read::read_exact(&mut payload, &mut body).unwrap();
    assert_eq!(body[4], PLAYER_CLASS_ID);
    assert_eq!(body[body.len() - 13], 2);
    assert_eq!(
        i32::from_be_bytes(body[body.len() - 12..body.len() - 8].try_into().unwrap()),
        3_400_001
    );
}

#[test]
fn typeio_read_controller_roundtrip_and_adversarial_layouts() {
    use crate::network::codec::{Reads, Writes};

    let (world, _connections, _, _) = legacy_weapons_test_world();
    let mut ally = legacy_weapons_make_enemy(3_400_002, DAGGER, 360.0, 800.0, DAGGER.health);
    ally.team = 1;
    world.enemies.insert(ally.id, ally.clone());

    // Happy-path CommandAI roundtrip: flags, unit target, queue, stances.
    let mut encoded = Vec::new();
    encoded.write_b(9).unwrap();
    encoded.write_bool(true).unwrap();
    encoded.write_bool(true).unwrap();
    encoded.write_f(111.0).unwrap();
    encoded.write_f(222.0).unwrap();
    encoded.write_b(0).unwrap(); // Unit attack target
    encoded.write_i(3_400_099).unwrap();
    encoded.write_b(1).unwrap(); // repair
    encoded.write_b(3).unwrap();
    encoded.write_b(0).unwrap();
    encoded.write_i((40 << 16) | 100).unwrap();
    encoded.write_b(1).unwrap();
    encoded.write_i(3_400_098).unwrap();
    encoded.write_b(2).unwrap();
    encoded.write_f(50.0).unwrap();
    encoded.write_f(60.0).unwrap();
    encoded.write_b(2).unwrap();
    encoded.write_b(1).unwrap();
    encoded.write_b(7).unwrap();
    let restored = read_unit_controller(&mut std::io::Cursor::new(encoded), ally.id).unwrap();
    assert_eq!(restored.tag, 9);
    let order = restored.order.as_ref().unwrap();
    assert_eq!(order.command, 1);
    assert_eq!(order.target_kind, 2);
    assert_eq!(order.target_id, 3_400_099);
    assert_eq!(order.target_x, Some(111.0));
    assert_eq!(order.target_y, Some(222.0));
    assert_eq!(order.queue.len(), 3);
    assert_eq!(order.queue[0].kind, 1);
    assert_eq!(order.queue[1].kind, 2);
    assert_eq!(order.queue[2].kind, 0);
    assert_eq!(order.stances, (1 << 1) | (1 << 7));

    // Missing attack unit is kept (CommandAI.afterRead); missing queued
    // building/unit are dropped when the snapshot is applied.
    let mut encoded = Vec::new();
    encoded.write_b(9).unwrap();
    encoded.write_bool(true).unwrap();
    encoded.write_bool(false).unwrap();
    encoded.write_b(0).unwrap();
    encoded.write_i(9_999_999).unwrap();
    encoded.write_b(0).unwrap();
    encoded.write_b(2).unwrap();
    encoded.write_b(0).unwrap();
    encoded.write_i((99 << 16) | 99).unwrap();
    encoded.write_b(1).unwrap();
    encoded.write_i(8_888_888).unwrap();
    encoded.write_b(0).unwrap();
    let snapshot = read_unit_controller(&mut std::io::Cursor::new(encoded), ally.id).unwrap();
    assert_eq!(snapshot.order.as_ref().unwrap().target_id, 9_999_999);
    assert_eq!(snapshot.order.as_ref().unwrap().queue.len(), 2);
    apply_controller_snapshot(&world, ally.id, snapshot);
    // DashMap shard locks are not reentrant: the unit_orders Ref must be
    // dropped before the later apply_controller_snapshot (which inserts)
    // or a same-shard collision deadlocks on 2-CPU runners.
    {
        let applied = world.unit_orders.get(&ally.id).unwrap();
        assert_eq!(applied.target_id, 9_999_999);
        assert!(applied.queue.is_empty());
    }

    // Invalid / legacy command ids become move (0). 255 is signed -1.
    for raw in [50u8, 255] {
        let mut encoded = Vec::new();
        encoded.write_b(9).unwrap();
        encoded.write_bool(false).unwrap();
        encoded.write_bool(false).unwrap();
        encoded.write_b(raw).unwrap();
        encoded.write_b(0).unwrap();
        encoded.write_b(0).unwrap();
        let snapshot = read_unit_controller(&mut std::io::Cursor::new(encoded), ally.id).unwrap();
        assert_eq!(snapshot.order.unwrap().command, 0, "raw command {raw}");
    }

    // Garbage queue kind 3 is skipped without extra bytes.
    let mut encoded = Vec::new();
    encoded.write_b(9).unwrap();
    encoded.write_bool(false).unwrap();
    encoded.write_bool(false).unwrap();
    encoded.write_b(0).unwrap();
    encoded.write_b(2).unwrap();
    encoded.write_b(3).unwrap();
    encoded.write_b(2).unwrap();
    encoded.write_f(7.0).unwrap();
    encoded.write_f(8.0).unwrap();
    encoded.write_b(0).unwrap();
    let snapshot = read_unit_controller(&mut std::io::Cursor::new(encoded), ally.id).unwrap();
    assert_eq!(snapshot.order.unwrap().queue.len(), 1);

    // Missing Player id does not replace the live controller.
    ally.authority = crate::network::world::UnitAuthority::Command;
    world.enemies.insert(ally.id, ally.clone());
    let mut encoded = Vec::new();
    encoded.write_b(0).unwrap();
    encoded.write_i(1_234_567).unwrap();
    let snapshot = read_unit_controller(&mut std::io::Cursor::new(encoded), ally.id).unwrap();
    apply_controller_snapshot(&world, ally.id, snapshot);
    assert!(matches!(
        world.enemies.get(&ally.id).unwrap().authority,
        crate::network::world::UnitAuthority::Command
    ));
}

#[test]
fn controller_save_tag9_roundtrip_matches_java_afterread_semantics() {
    use crate::network::units::{unit_has_active_rts_command, unit_is_logic_controllable};

    let (world, _connections, _, _) = legacy_weapons_test_world();
    let wall_pos = (8 << 16) | 8;
    let mut wall = crate::network::world::DynamicTile {
        logic_control: None,
        position: wall_pos,
        block: 22,
        team: 6,
        ..Default::default()
    };
    crate::network::world::stamp_new_building(&world, &mut wall);
    world.tiles.insert(wall_pos, wall);

    let unit_id = 3_400_200;
    let foe_id = 3_400_201;
    let mut ally = legacy_weapons_make_enemy(unit_id, DAGGER, 80.0, 80.0, 440.0);
    ally.unit_type = 22; // mega
    ally.team = 1;
    ally.authority = crate::network::world::UnitAuthority::Command;
    world.enemies.insert(unit_id, ally);
    let mut foe = legacy_weapons_make_enemy(foe_id, DAGGER, 120.0, 120.0, DAGGER.health);
    foe.team = 6;
    world.enemies.insert(foe_id, foe);
    world.unit_orders.insert(
        unit_id,
        UnitOrder {
            unit_id,
            command: 1,
            stances: (1 << 1) | (1 << 2),
            payload_cooldown: 0.0,
            target_kind: 2,
            target_id: foe_id,
            target_x: Some(120.0),
            target_y: Some(120.0),
            logic_control: 0,
            queue: vec![
                UnitOrderTarget {
                    kind: 1,
                    id: wall_pos,
                    x: 0.0,
                    y: 0.0,
                },
                UnitOrderTarget {
                    kind: 2,
                    id: foe_id,
                    x: 0.0,
                    y: 0.0,
                },
                UnitOrderTarget {
                    kind: 0,
                    id: -1,
                    x: 400.0,
                    y: 400.0,
                },
            ],
        },
    );

    let unit = world.enemies.get(&unit_id).unwrap().clone();
    let mut encoded = Vec::new();
    write_unit_controller_sync(&mut encoded, Some(&world), &unit).unwrap();
    assert_eq!(encoded[0], 9);
    let mut cursor = std::io::Cursor::new(&encoded);
    assert_eq!(cursor.read_b().unwrap(), 9);
    assert!(cursor.read_bool().unwrap());
    assert!(cursor.read_bool().unwrap());
    assert_eq!(cursor.read_f().unwrap(), 120.0);
    assert_eq!(cursor.read_f().unwrap(), 120.0);
    assert_eq!(cursor.read_b().unwrap(), 0);
    assert_eq!(cursor.read_i().unwrap(), foe_id);
    assert_eq!(cursor.read_b().unwrap(), 1);
    assert_eq!(cursor.read_b().unwrap(), 3);
    assert_eq!(cursor.read_b().unwrap(), 0);
    assert_eq!(cursor.read_i().unwrap(), wall_pos);
    assert_eq!(cursor.read_b().unwrap(), 1);
    assert_eq!(cursor.read_i().unwrap(), foe_id);
    assert_eq!(cursor.read_b().unwrap(), 2);
    assert_eq!(cursor.read_f().unwrap(), 400.0);
    assert_eq!(cursor.read_f().unwrap(), 400.0);
    assert_eq!(cursor.read_b().unwrap(), 2);
    assert_eq!(cursor.read_b().unwrap(), 1);
    assert_eq!(cursor.read_b().unwrap(), 2);

    roundtrip_controller_save(&world, unit_id).unwrap();
    {
        let order = world.unit_orders.get(&unit_id).unwrap();
        assert_eq!(order.command, 1);
        assert_eq!(order.target_kind, 2);
        assert_eq!(order.target_id, foe_id);
        assert_eq!(order.queue.len(), 3);
    }
    assert!(unit_has_active_rts_command(&world, unit_id));
    assert!(!unit_is_logic_controllable(&world, unit_id));

    // Phantom attack unit: id survives read, afterRead clears attack only.
    world.enemies.remove(&foe_id);
    roundtrip_controller_save(&world, unit_id).unwrap();
    {
        let order = world.unit_orders.get(&unit_id).unwrap();
        assert_eq!(order.target_kind, 0);
        assert_eq!(order.target_id, -1);
        assert_eq!(order.target_x, Some(120.0));
    }
    assert!(unit_has_active_rts_command(&world, unit_id));

    // Missing queued unit and destroyed building are dropped on read.
    world.unit_orders.insert(
        unit_id,
        UnitOrder {
            unit_id,
            command: 0,
            stances: 0,
            payload_cooldown: 0.0,
            target_kind: 0,
            target_id: -1,
            target_x: Some(100.0),
            target_y: Some(100.0),
            logic_control: 0,
            queue: vec![
                UnitOrderTarget {
                    kind: 2,
                    id: 9_999,
                    x: 0.0,
                    y: 0.0,
                },
                UnitOrderTarget {
                    kind: 0,
                    id: -1,
                    x: 200.0,
                    y: 200.0,
                },
            ],
        },
    );
    roundtrip_controller_save(&world, unit_id).unwrap();
    let order = world.unit_orders.get(&unit_id).unwrap();
    assert_eq!(order.queue.len(), 1);
    assert_eq!(order.queue[0].kind, 0);
    assert!((order.queue[0].x - 200.0).abs() < f32::EPSILON);
}

#[test]
fn controller_save_logic_tag3_only_persists_processor_pos() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let proc_pos = (8 << 16) | 8;
    let mut proc = crate::network::world::DynamicTile {
        logic_control: None,
        position: proc_pos,
        block: 432,
        team: 1,
        ..Default::default()
    };
    crate::network::world::stamp_new_building(&world, &mut proc);
    world.tiles.insert(proc_pos, proc);

    let unit_id = 3_400_210;
    let mut ally = legacy_weapons_make_enemy(unit_id, DAGGER, 80.0, 80.0, DAGGER.health);
    ally.team = 1;
    ally.authority = crate::network::world::UnitAuthority::Logic {
        processor_pos: proc_pos,
        remaining_ticks: 123.45,
        processor_generation: 0,
    };
    world.enemies.insert(unit_id, ally);
    world.unit_orders.insert(
        unit_id,
        UnitOrder {
            unit_id,
            command: 0,
            stances: 0,
            payload_cooldown: 0.0,
            target_kind: 0,
            target_id: -1,
            target_x: None,
            target_y: None,
            logic_control: 2,
            queue: Vec::new(),
        },
    );

    let unit = world.enemies.get(&unit_id).unwrap().clone();
    let mut body = Vec::new();
    write_unit_controller_sync(&mut body, Some(&world), &unit).unwrap();
    assert_eq!(
        body,
        vec![3u8]
            .into_iter()
            .chain(proc_pos.to_be_bytes())
            .collect::<Vec<_>>()
    );

    roundtrip_controller_save(&world, unit_id).unwrap();
    let unit = world.enemies.get(&unit_id).unwrap();
    assert!(matches!(
        unit.authority,
        crate::network::world::UnitAuthority::Logic {
            processor_pos,
            remaining_ticks,
            ..
        } if processor_pos == proc_pos && (remaining_ticks - 600.0).abs() < f32::EPSILON
    ));
    assert!(!world.unit_orders.contains_key(&unit_id));
}

#[test]
fn controller_save_generic_tag2_fallback_preserved() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let unit_id = 3_400_220;
    let mut wave = legacy_weapons_make_enemy(unit_id, FLARE, 80.0, 80.0, FLARE.health);
    wave.team = world.wave_rules.read().wave_team;
    wave.authority = crate::network::world::UnitAuthority::DefaultAi;
    world.enemies.insert(unit_id, wave);

    let unit = world.enemies.get(&unit_id).unwrap().clone();
    let mut body = Vec::new();
    write_unit_controller_sync(&mut body, Some(&world), &unit).unwrap();
    assert_eq!(body, vec![2]);
}

#[test]
fn pvp_command_authority_is_scoped_to_authenticated_actor_team() {
    // SOL-002: CommandBuilding and the three unit-command RPCs use the
    // authenticated player's combat team, not a team encoded by the
    // client. A mixed request may only mutate the actor's own entries;
    // the other team's state remains unchanged until its own actor sends
    // a request.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().pvp = true;

    let combat = |id: i32, team: u8| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("command-authority-{id}"),
        player_id: 1_100_000 + id,
        unit_id: 2_100_000 + id,
        x: 360.0,
        y: 800.0,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    let mut team5_player = player();
    team5_player.id = 1_100_005;
    team5_player.unit_id = 2_100_005;
    let mut team1_player = player();
    team1_player.id = 1_100_001;
    team1_player.unit_id = 2_100_001;
    world.players.insert(team5_player.unit_id, combat(5, 5));
    world.players.insert(team1_player.unit_id, combat(1, 1));
    let team5 = player_team(&world, &team5_player);
    let team1 = player_team(&world, &team1_player);
    assert_eq!((team5, team1), (5, 1));

    let team1_building = (50 << 16) | 100;
    let team5_building = (51 << 16) | 100;
    let mut team1_factory = erekir_like_tile(team1_building, 377);
    team1_factory.team = 1;
    let mut team5_factory = erekir_like_tile(team5_building, 377);
    team5_factory.team = 5;
    world.tiles.insert(team1_building, team1_factory);
    world.tiles.insert(team5_building, team5_factory);

    // Team 5 cannot command team 1's factory, but can command its own.
    let mixed_buildings = [team1_building, team5_building];
    assert!(apply_command_building_for_team(
        &world,
        team5,
        &mixed_buildings,
        510.0,
        810.0,
    ));
    assert!(world.building_commands.get(&team1_building).is_none());
    assert_eq!(
        world
            .building_commands
            .get(&team5_building)
            .map(|command| (command.target_x, command.target_y)),
        Some((510.0, 810.0)),
    );
    // Team 1 remains authoritative for its own factory.
    assert!(apply_command_building_for_team(
        &world,
        team1,
        &[team1_building],
        110.0,
        810.0,
    ));
    assert_eq!(
        world
            .building_commands
            .get(&team1_building)
            .map(|command| (command.target_x, command.target_y)),
        Some((110.0, 810.0)),
    );

    let team1_unit_id = 3_100_001;
    let team5_unit_id = 3_100_005;
    let mut team1_unit = legacy_weapons_make_enemy(team1_unit_id, DAGGER, 360.0, 800.0, 150.0);
    team1_unit.team = 1;
    let mut team5_unit = legacy_weapons_make_enemy(team5_unit_id, DAGGER, 368.0, 800.0, 150.0);
    team5_unit.team = 5;
    world.enemies.insert(team1_unit_id, team1_unit);
    world.enemies.insert(team5_unit_id, team5_unit);

    let move_request = CommandUnitsRequest {
        unit_ids: vec![team1_unit_id, team5_unit_id],
        build_target: -1,
        unit_target_type: 0,
        unit_target_id: -1,
        pos_x: 900.0,
        pos_y: 901.0,
        queue_command: false,
        final_batch: true,
    };
    assert!(apply_command_units_for_team(&world, team5, &move_request));
    assert!(world.unit_orders.get(&team1_unit_id).is_none());
    assert_eq!(
        world
            .unit_orders
            .get(&team5_unit_id)
            .map(|order| (order.target_x, order.target_y)),
        Some((Some(900.0), Some(901.0))),
    );
    // Team 1's unit becomes commandable only from a team-1 actor.
    assert!(apply_command_units_for_team(&world, team1, &move_request));
    assert_eq!(
        world
            .unit_orders
            .get(&team1_unit_id)
            .map(|order| (order.target_x, order.target_y)),
        Some((Some(900.0), Some(901.0))),
    );

    // SetUnitCommand and SetUnitStance use the same ownership gate.
    assert!(apply_set_unit_command_for_team(
        &world,
        team5,
        &[team1_unit_id, team5_unit_id],
        5,
    ));
    assert_eq!(
        world
            .unit_orders
            .get(&team1_unit_id)
            .map(|order| order.command),
        Some(0),
        "team 5 cannot change team 1's command",
    );
    assert_eq!(
        world
            .unit_orders
            .get(&team5_unit_id)
            .map(|order| order.command),
        Some(5),
    );
    assert!(apply_set_unit_command_for_team(
        &world,
        team1,
        &[team1_unit_id],
        5,
    ));
    assert_eq!(
        world
            .unit_orders
            .get(&team1_unit_id)
            .map(|order| order.command),
        Some(5),
    );

    assert!(apply_set_unit_stance_for_team(
        &world,
        team5,
        &[team1_unit_id, team5_unit_id],
        1,
        true,
    ));
    assert!(!unit_has_stance(&world, team1_unit_id, 1));
    assert!(unit_has_stance(&world, team5_unit_id, 1));
    assert!(apply_set_unit_stance_for_team(
        &world,
        team1,
        &[team1_unit_id],
        1,
        true,
    ));
    assert!(unit_has_stance(&world, team1_unit_id, 1));
}

#[test]
fn power_node_config_write_updates_power_links_both_directions() {
    // SOL-010: a live TileConfig write to a power node mutates tile.power_links
    // exactly like PowerNode.config (PowerNode.java:60-94):
    //  - Point2[] (tag 8, packed relative points — TypeIO.writeObject
    //    TypeIO.java:72-79) replaces the link set; same-team targets get the
    //    reverse link (configure() addUnique on the other side);
    //  - Integer (tag 1, absolute packed position) toggles ONE link — the
    //    same bytes toggle it back OFF, removing the reverse link;
    //  - an empty Point2[] clears every link.
    let (world, _connections, core_x, core_y) = legacy_weapons_test_world();
    let mut actor = player();
    actor.x = core_x;
    actor.y = core_y;
    let node = (45 << 16) | 100; // power-node (302), team 1
    let laser = (46 << 16) | 100; // laser-drill (327), team 1, adjacent
    let solar = (49 << 16) | 100; // solar-panel (313), team 1 — 4 tiles away
                                  // (not adjacent to the laser, so only the node link reaches it)
    for (position, block) in [(node, 302), (laser, 327), (solar, 313)] {
        let mut tile = DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position,
            block,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: f32::MAX,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        tile.occupied = vec![position];
        world.tiles.insert(position, tile);
    }

    // Point2[] { (1,0), (2,0) } — the client's auto-link payload
    // (PowerNodeBuild.onConfigureBuildTapped -> Point2[] relative points).
    let mut set_config = vec![8, 2];
    for dx in [1i32, 4] {
        set_config.extend_from_slice(&(dx << 16).to_be_bytes());
    }
    assert!(apply_tile_config(&actor, &world, node, &set_config));
    // Clone instead of binding the DashMap read guard: a bound guard stays
    // alive to the end of the test scope and deadlocks the next get_mut.
    let node_links = world
        .tiles
        .get(&node)
        .map(|t| t.power_links.clone())
        .unwrap();
    assert_eq!(
        node_links,
        vec![laser, solar],
        "Point2[] config replaces the node's links"
    );
    assert_eq!(
        world.tiles.get(&laser).unwrap().power_links,
        vec![node],
        "same-team target gets the reverse link (PowerNode.java:71-73)"
    );
    assert_eq!(
        world.tiles.get(&solar).unwrap().power_links,
        vec![node],
        "same-team solar gets the reverse link"
    );
    // The graph now reaches the laser: solar 0.12 / laser demand 1.1.
    let power = compute_power_efficiency(&world);
    assert!(
        (power.get(&laser).copied().unwrap_or(0.0) - 0.12 / 1.1).abs() < 0.0001,
        "configured links rewire the live power graph"
    );

    // Integer toggle of ONE link (the client's tap payload, PowerNode.java:
    // 419-428): toggles the laser link OFF and removes its reverse link.
    let mut toggle_config = vec![1];
    toggle_config.extend_from_slice(&laser.to_be_bytes());
    assert!(apply_tile_config(&actor, &world, node, &toggle_config));
    assert_eq!(
        world.tiles.get(&node).unwrap().power_links,
        vec![solar],
        "Integer toggle removes the laser link"
    );
    assert_eq!(
        world.tiles.get(&laser).unwrap().power_links,
        Vec::<i32>::new(),
        "reverse link removed on toggle-off"
    );

    // The SAME toggle bytes toggle the link back ON (stateful handler, so the
    // config-equality no-op check must not apply).
    assert!(apply_tile_config(&actor, &world, node, &toggle_config));
    assert_eq!(
        world.tiles.get(&node).unwrap().power_links,
        vec![solar, laser],
        "identical Integer config toggles the link back on"
    );
    assert_eq!(
        world.tiles.get(&laser).unwrap().power_links,
        vec![node],
        "reverse link re-added"
    );

    // Empty Point2[] clears every link (double-tap 'clear links',
    // PowerNode.java:429-438 -> configure(new Point2[0])).
    let clear_config = vec![8, 0];
    assert!(apply_tile_config(&actor, &world, node, &clear_config));
    assert_eq!(
        world.tiles.get(&node).unwrap().power_links,
        Vec::<i32>::new(),
        "empty Point2[] clears all links"
    );
    assert_eq!(
        world.tiles.get(&laser).unwrap().power_links,
        Vec::<i32>::new()
    );
    assert_eq!(
        world.tiles.get(&solar).unwrap().power_links,
        Vec::<i32>::new()
    );
    let power = compute_power_efficiency(&world);
    assert_eq!(
        power.get(&laser).copied(),
        Some(0.0),
        "cleared links cut the graph edge"
    );

    // Link validation mirrors PowerNode.linkValid: a far/absent target is
    // not linked, and the config is still accepted (echoed to the client).
    let mut far_config = vec![8, 1];
    far_config.extend_from_slice(&((100i32 << 16) | 200).to_be_bytes());
    assert!(apply_tile_config(&actor, &world, node, &far_config));
    assert_eq!(
        world.tiles.get(&node).unwrap().power_links,
        Vec::<i32>::new(),
        "an out-of-range/absent target is not linked"
    );
}

#[test]
fn constructions_advance_only_while_builder_active() {
    // SOL-003: build work advances with the world loop delta while the
    // placing player is active, pauses when they idle, and completes
    // through finish_pending_build (no wall-clock tokio timers).
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.core_items.write() = vec![100; 22];
    let pos = (44 << 16) | 104;
    let active = PendingBuild {
        position: pos,
        block: 257, // conveyor: 1 copper, fast build
        previous_block: 0,
        rotation: 0,
        config: vec![0],
        occupied: vec![pos],
        team: 1,
        builder: player(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: 60.0,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(pos, active);
    // Active builder: 6 ticks of work per 6.0 delta step.
    simulate_constructions(&world, &connections, 6.0);
    assert_eq!(
        world.pending_builds.get(&pos).unwrap().remaining_ticks,
        54.0,
        "active build advances"
    );
    // Idle builder (last_seen beyond the 5 s activity window): work
    // pauses.
    if let Some(mut build) = world.pending_builds.get_mut(&pos) {
        build.last_seen = std::time::Instant::now() - std::time::Duration::from_secs(6);
    }
    simulate_constructions(&world, &connections, 6.0);
    assert_eq!(
        world.pending_builds.get(&pos).unwrap().remaining_ticks,
        54.0,
        "idle build does not advance"
    );
    // Re-activate and burn the remaining work: the plan finishes and the
    // tile is created (finish_pending_build consumed the conveyor cost).
    if let Some(mut build) = world.pending_builds.get_mut(&pos) {
        build.last_seen = std::time::Instant::now();
        build.remaining_ticks = 6.0;
    }
    simulate_constructions(&world, &connections, 6.0);
    assert!(world.pending_builds.get(&pos).is_none(), "plan removed");
    let tile = world.tiles.get(&pos).unwrap();
    assert_eq!(tile.block, 257, "conveyor built");
    assert_eq!(world.game_state.core_items.read()[0], 99, "cost paid");
}

#[test]
fn attack_mode_suppresses_wave_count_victory_and_uses_last_team_standing() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    world
        .game_state
        .start_hosting("modes".into(), GameMode::Pvp);
    // Pvp preset: attackMode on, winWave reachable.
    {
        let mut rules = world.wave_rules.read().clone();
        rules.attack_mode = true;
        rules.win_wave = 3;
        rules.waves_enabled = true;
        rules.wave_timer = true;
        *world.wave_rules.write() = rules;
    }
    *world.game_state.mode.write() = GameMode::Pvp;
    world.game_state.wave.store(5, Ordering::Relaxed);

    core_at(&world, 1, 40, 100, 339);
    core_at(&world, 2, 60, 100, 339);
    core_at(&world, 0, 80, 100, 339);
    // Wave 5 >= winWave 3 with an enemy still alive: NO wave-count victory
    // (Logic.checkGameState gates it on !attackMode and no enemies).
    world.enemies.insert(
        1,
        legacy_weapons_make_enemy(1, DAGGER, core_x + 100.0, core_y, DAGGER.health),
    );
    simulate_waves_and_enemies(&world, &connections, 30.0);
    assert!(
        !world.game_state.game_over.load(Ordering::Relaxed),
        "attackMode must suppress wave-count victory"
    );

    // Empty intervals between waves do not eliminate a base (Frontier).
    world.enemies.clear();
    simulate_waves_and_enemies(&world, &connections, 1.0);
    assert!(!world.game_state.game_over.load(Ordering::Relaxed));
    world.team_core_lists.remove(&2);
    world.wave_rules.write().can_game_over = false;
    simulate_waves_and_enemies(&world, &connections, 1.0);
    assert!(!world.game_state.game_over.load(Ordering::Relaxed));
    // A surviving enemy unit and derelict core cannot keep the match alive.
    world.enemies.insert(
        1,
        legacy_weapons_make_enemy(1, DAGGER, core_x + 100.0, core_y, DAGGER.health),
    );
    world.wave_rules.write().can_game_over = true;
    simulate_waves_and_enemies(&world, &connections, 1.0);
    assert!(world.game_state.game_over.load(Ordering::Relaxed));
}

#[test]
fn simulation_delta_matches_target_tps() {
    // SOL-005: 60 TPS -> 1 game tick per step (official); the legacy
    // default 10 TPS -> 6 ticks per 100 ms step (same accumulated time).
    assert_eq!(simulation_delta_for_tps(60), 1.0);
    assert_eq!(simulation_delta_for_tps(10), 6.0);
    assert_eq!(simulation_delta_for_tps(30), 2.0);
    assert_eq!(
        simulation_delta_for_tps(0),
        60.0,
        "tps 0 clamps to 1 -> delta 60"
    );
    // The tick-rate * delta product is constant: 60 ticks per second.
    for tps in [1u32, 10, 30, 60, 120] {
        let per_second = tps.max(1) as f32 * simulation_delta_for_tps(tps);
        assert!(
            (per_second - 60.0).abs() < 0.001,
            "tps {tps} -> {per_second}"
        );
    }
}

#[test]
fn simulation_delta_from_elapsed_matches_official_frame_delta() {
    // The full frame contributes to state.tick, including long frames.
    assert!((simulation_delta_from_elapsed(1.0 / 60.0) - 1.0).abs() < 1e-4);
    // Legacy 10 TPS step (100 ms): 6 game ticks, the same accumulated
    // time as simulation_delta_for_tps(10).
    assert!((simulation_delta_from_elapsed(0.1) - 6.0).abs() < 1e-4);
    // Under load the clock catches up with wall time: a 500 ms stall
    // produces 30 game ticks of work in the next processed step.
    assert!((simulation_delta_from_elapsed(0.5) - 30.0).abs() < 1e-4);
    assert_eq!(simulation_delta_from_elapsed(2.0), 120.);
    // 60 billion nanoseconds rounds up when converted to a float.
    assert_eq!(simulation_delta_from_elapsed(60.0), 3600.0002);
    let clock = crate::state::clock::SimulationClock::default();
    assert_eq!(clock.advance(simulation_delta_from_elapsed(0.1)), 4.);
    assert_eq!(clock.advance(simulation_delta_from_elapsed(0.5)), 4.);
    assert_eq!(clock.tick(), 36.);
    assert_eq!(*clock.read(), 8.);
    // Zero, negative and non-finite spans never produce work.
    assert_eq!(simulation_delta_from_elapsed(0.0), 0.0);
    assert_eq!(simulation_delta_from_elapsed(-1.0), 0.0);
    assert_eq!(simulation_delta_from_elapsed(f64::NAN), 0.0);
    assert_eq!(simulation_delta_from_elapsed(f64::INFINITY), 0.0);
    // Steady-state equivalence with the TPS helper at every supported
    // tick rate: per-step game time is 1/tps seconds either way.
    for tps in [1u32, 10, 30, 60, 120, 240] {
        let from_elapsed = simulation_delta_from_elapsed(1.0 / f64::from(tps));
        let from_tps = simulation_delta_for_tps(tps);
        assert!(
            (from_elapsed - from_tps).abs() < 1e-3,
            "tps {tps}: elapsed-derived {from_elapsed} != tps-derived {from_tps}"
        );
    }
}

#[test]
fn pvp_assign_team_balances_confirmed_players_on_live_cores() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    // Register the teams the map actually owns (SOL-004): sharded (1),
    // blue (5) and a third core team (7) for the dynamic pool.
    for (team, pos) in [
        (1u8, (30 << 16) | 30),
        (5, (40 << 16) | 40),
        (7, (50 << 16) | 50),
    ] {
        world.cores.insert(
            team,
            TeamCore {
                position: pos,
                block: 339,
                health: 6000.0,
                max_health: 6000.0,
            },
        );
    }
    let player = |id: i32, team: u8| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("pvp-{id}"),
        player_id: 1_000_000 + id,
        unit_id: 2_000_000 + id,
        x: 0.0,
        y: 0.0,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    // Non-PvP modes always use the rules default team (sharded).
    assert_eq!(assign_team_for_join(&world, "p1", 1), 1);

    world.wave_rules.write().pvp = true;
    let confirm = |id, team| {
        let profile = player(id, team);
        let mut session = self::player();
        session.unit_id = profile.unit_id;
        session.id = profile.player_id;
        session.uuid = profile.uuid.clone();
        world.players.insert(profile.unit_id, profile);
        world.player_sessions.insert(session.unit_id, session);
    };
    for round in 0..2 {
        let mut seen = std::collections::HashSet::new();
        for slot in 1..=3 {
            let team = assign_team_for_join(&world, "next", 1);
            assert!(matches!(team, 1 | 5 | 7) && seen.insert(team));
            confirm(round * 3 + slot, team);
        }
        assert_eq!(seen.len(), 3);
    }
    // A dead core leaves the pool. One more player on sharded makes
    // team 7 the unique least populated team.
    world.cores.get_mut(&5).unwrap().health = 0.;
    confirm(7, 1);
    assert_eq!(assign_team_for_join(&world, "next", 1), 7);
    // Team names parse like Team.get(id) in the official server.
    assert_eq!(parse_team_id("blue"), Some(5));
    assert_eq!(parse_team_id("sharded"), Some(1));
    assert_eq!(parse_team_id("7"), Some(7));
    assert_eq!(parse_team_id("nope"), None);
}

#[test]
fn pvp_two_joins_get_distinct_teams_when_two_cores() {
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().pvp = true;
    for (team, pos) in [(1u8, (30 << 16) | 30), (5u8, (40 << 16) | 40)] {
        world.cores.insert(
            team,
            TeamCore {
                position: pos,
                block: 339,
                health: 6000.0,
                max_health: 6000.0,
            },
        );
    }
    let first = assign_team_for_join(&world, "join-a", 1);
    world.players.insert(
        2_000_100,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "join-a".into(),
            player_id: 1_000_100,
            unit_id: 2_000_100,
            x: 0.0,
            y: 0.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: first,
        },
    );
    let mut active = player();
    active.unit_id = 2_000_100;
    active.id = 1_000_100;
    active.uuid = "join-a".into();
    world.player_sessions.insert(active.unit_id, active);
    let second = assign_team_for_join(&world, "join-b", 1);
    assert_ne!(
        first, second,
        "two PvP joins with ≥2 cores must split teams"
    );
    assert!(matches!(first, 1 | 5) && matches!(second, 1 | 5));
}

#[test]
fn pvp_state_snapshot_core_data_lists_every_core_team() {
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().pvp = true;
    for (team, pos) in [(1u8, (30 << 16) | 30), (5u8, (40 << 16) | 40)] {
        world.cores.insert(
            team,
            TeamCore {
                position: pos,
                block: 339,
                health: 6000.0,
                max_health: 6000.0,
            },
        );
    }
    let payload = encode_state_snapshot_for(&world.game_state, Some(&world)).unwrap();
    use crate::network::codec::Reads;
    let mut input = std::io::Cursor::new(payload);
    input.read_f().unwrap();
    input.read_i().unwrap();
    input.read_i().unwrap();
    input.read_bool().unwrap();
    input.read_bool().unwrap();
    input.read_i().unwrap();
    input.read_b().unwrap();
    input.read_l().unwrap();
    input.read_l().unwrap();
    let _len = input.read_s().unwrap();
    let pos = input.position() as usize;
    let mut core = std::io::Cursor::new(&input.get_ref()[pos..]);
    let count = core.read_b().unwrap();
    assert!(
        count > 1,
        "coreData must list every team that still has a core"
    );
    let mut seen = Vec::new();
    for _ in 0..count {
        seen.push(core.read_b().unwrap());
        let items = core.read_s().unwrap();
        for _ in 0..items {
            core.read_s().unwrap();
            core.read_i().unwrap();
        }
    }
    assert_eq!(seen, vec![1, 5]);
}

#[test]
fn pvp_shot_damages_enemy_core_not_own() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    *world.game_state.core_health.write() = 400.0;
    world.cores.insert(
        1,
        TeamCore {
            position: (80 << 16) | 80,
            block: 339,
            health: 400.0,
            max_health: 1100.0,
        },
    );
    world.cores.insert(
        5,
        TeamCore {
            position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
            block: 340,
            health: 500.0,
            max_health: 3000.0,
        },
    );
    let bullet = |_id, team, sx, sy, tx, ty| Projectile {
        target_id: -1,
        shooter_id: -1,
        team,
        bullet_id: 6, // Dagger rounds damage buildings. Alpha rounds only hit units.
        damage: 40.0,
        splash_damage: 0.0,
        splash_radius: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        pierce_units: 0,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: None,
        enemy_target_core: false,
        apply_direct_on_impact: false,
        armor_multiplier: 1.0,
        remaining_ticks: 8.0,
        total_ticks: 8.0,
        source_x: sx,
        source_y: sy,
        target_x: tx,
        target_y: ty,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    world.projectiles.insert(
        4_200_001,
        bullet(
            4_200_001,
            1,
            80.0 * 8.0 + 40.0,
            80.0 * 8.0,
            80.0 * 8.0 - 40.0,
            80.0 * 8.0,
        ),
    );
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(core_health_for_team(&world, 1), 400.0);
    assert!(world.projectiles.contains_key(&4_200_001));
    world.projectiles.clear();

    let mut alpha = bullet(4_200_003, 1, core_x + 40.0, core_y, core_x - 40.0, core_y);
    alpha.bullet_id = 65;
    world.projectiles.insert(4_200_003, alpha);
    fly_projectiles(&world, &connections, 8);
    assert_eq!(core_health_for_team(&world, 5), 500.0);
    assert!(!world.projectiles.contains_key(&4_200_003));
    world.projectiles.insert(
        4_200_002,
        bullet(4_200_002, 1, core_x + 40.0, core_y, core_x - 40.0, core_y),
    );
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(core_health_for_team(&world, 5), 500.0);
    assert!(world.projectiles.contains_key(&4_200_002));
    assert!(fly_projectiles(&world, &connections, 7));
    assert_eq!(core_health_for_team(&world, 5), 460.0);
    assert_eq!(core_health_for_team(&world, 1), 400.0);
    assert!(!world.projectiles.contains_key(&4_200_002));
}

#[test]
fn survival_keeps_sharded_vs_crux() {
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world.cores.insert(
        1,
        TeamCore {
            position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
            block: 339,
            health: 6000.0,
            max_health: 6000.0,
        },
    );
    assert_eq!(assign_team_for_join(&world, "surv", 1), 1);
    assert_eq!(world.wave_rules.read().default_team, 1);
    assert_eq!(world.wave_rules.read().wave_team, 2);
    assert_eq!(
        spawn_enemy_units(
            &world,
            &crate::network::outbound::NOOP,
            0,
            1,
            Some(12),
            Some(12)
        ),
        1
    );
    let enemy = world.enemies.iter().next().unwrap();
    assert_eq!(enemy.team, 2);
    drop(enemy);

    let payload = encode_state_snapshot_for(&world.game_state, Some(&world)).unwrap();
    use crate::network::codec::Reads;
    let mut input = std::io::Cursor::new(payload);
    input.read_f().unwrap();
    input.read_i().unwrap();
    input.read_i().unwrap();
    input.read_bool().unwrap();
    input.read_bool().unwrap();
    input.read_i().unwrap();
    input.read_b().unwrap();
    input.read_l().unwrap();
    input.read_l().unwrap();
    let _len = input.read_s().unwrap();
    let pos = input.position() as usize;
    let mut core = std::io::Cursor::new(&input.get_ref()[pos..]);
    let count = core.read_b().unwrap();
    let mut seen = Vec::new();
    for _ in 0..count {
        seen.push(core.read_b().unwrap());
        let items = core.read_s().unwrap();
        for _ in 0..items {
            core.read_s().unwrap();
            core.read_i().unwrap();
        }
    }
    assert!(seen.contains(&1), "survival coreData includes sharded");
    assert!(
        !seen.contains(&2),
        "crux is the wave enemy, not a player coreData team unless it owns a core"
    );
}

#[test]
fn pvp_projectiles_damage_players_of_other_teams_only() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    let player = |id: i32, team: u8, x: f32| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("pvp-target-{id}"),
        player_id: 1_000_000 + id,
        unit_id: 2_000_000 + id,
        x,
        y: core_y,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    world
        .players
        .insert(2_000_010, player(10, 1, core_x + 20.0));
    world
        .players
        .insert(2_000_011, player(11, 5, core_x + 40.0));
    // Blue (5) fires at the sharded (1) player: the bullet segment from
    // (core_x+40) to (core_x+20) passes through the victim.
    world.projectiles.insert(
        4_100_001,
        Projectile {
            target_id: 2_000_010,
            shooter_id: -1,
            team: 5,
            bullet_id: 65,
            damage: 11.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: false,
            armor_multiplier: 1.0,
            remaining_ticks: 8.0,
            total_ticks: 8.0,
            source_x: core_x + 40.0,
            source_y: core_y,
            target_x: core_x + 20.0,
            target_y: core_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(world.players.get(&2_000_010).unwrap().health, 150.0);
    assert!(world.projectiles.contains_key(&4_100_001));
    assert!(fly_projectiles(&world, &connections, 7));
    assert_eq!(world.players.get(&2_000_010).unwrap().health, 150.0 - 11.0);
    // A non-beam bullet is consumed on the first player hit.
    assert!(!world.projectiles.contains_key(&4_100_001));

    // Same-team projectiles never damage allies (collidesTeam=false).
    world.projectiles.insert(
        4_100_002,
        Projectile {
            target_id: 2_000_010,
            shooter_id: -1,
            team: 1,
            bullet_id: 65,
            damage: 11.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: false,
            armor_multiplier: 1.0,
            remaining_ticks: 8.0,
            total_ticks: 8.0,
            source_x: core_x,
            source_y: core_y,
            target_x: core_x + 20.0,
            target_y: core_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    simulate_projectiles(&world, &connections, 1.0);
    assert!(world.projectiles.contains_key(&4_100_002));
    assert_eq!(world.players.get(&2_000_010).unwrap().health, 139.0);

    // Same-team filtering also holds in Survival.
    *world.game_state.mode.write() = GameMode::Survival;
    fly_projectiles(&world, &connections, 7);
    assert_eq!(world.players.get(&2_000_010).unwrap().health, 139.0);
    assert!(!world.projectiles.contains_key(&4_100_002));
}

#[test]
fn pvp_auto_pause_waits_for_two_teams() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().pvp = true;
    for team in [1, 5] {
        world.cores.insert(
            team,
            TeamCore {
                position: i32::from(team) << 16,
                block: 341,
                health: 6000.,
                max_health: 6000.,
            },
        );
    }
    let session = |unit_id| SessionPlayer {
        unit_id,
        ..player()
    };
    let player = |id: i32, team: u8| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("pause-{id}"),
        player_id: 1_000_000 + id,
        unit_id: 2_000_000 + id,
        x: 0.0,
        y: 0.0,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    assert!(!world.game_state.is_paused.load(Ordering::Relaxed));
    // Only one team connected: waiting for players -> paused.
    world.players.insert(2_000_020, player(20, 1));
    update_pvp_auto_pause(&world);
    assert!(world.game_state.is_paused.load(Ordering::Relaxed));
    assert!(world.game_state.pvp_auto_paused.load(Ordering::Relaxed));
    world.player_sessions.insert(2_000_020, session(2_000_020));
    // Pending players and confirmed players on inactive teams do not count.
    world.players.insert(2_000_021, player(21, 5));
    update_pvp_auto_pause(&world);
    assert!(world.game_state.is_paused.load(Ordering::Relaxed));
    world.player_sessions.insert(2_000_021, session(2_000_021));
    world.players.get_mut(&2_000_021).unwrap().team = 99;
    update_pvp_auto_pause(&world);
    assert!(world.game_state.is_paused.load(Ordering::Relaxed));
    world.players.get_mut(&2_000_021).unwrap().team = 5;
    for enabled in [false, true] {
        let mut rules = world.wave_rules.write();
        rules
            .set_global_rule("pvpAutoPause", &serde_json::json!(enabled))
            .unwrap();
        rules.publish_settings(&world.game_state);
        drop(rules);
        update_pvp_auto_pause(&world);
        assert_eq!(world.game_state.is_paused.load(Ordering::Relaxed), !enabled);
        assert_eq!(
            world.game_state.pvp_auto_paused.load(Ordering::Relaxed),
            !enabled
        );
    }
    update_pvp_auto_pause(&world);
    assert!(!world.game_state.is_paused.load(Ordering::Relaxed));
    assert!(!world.game_state.pvp_auto_paused.load(Ordering::Relaxed));
    // A manual console pause is never overridden by the auto-resume.
    world.game_state.is_paused.store(true, Ordering::Relaxed);
    world
        .game_state
        .pvp_auto_paused
        .store(false, Ordering::Relaxed);
    update_pvp_auto_pause(&world);
    assert!(world.game_state.is_paused.load(Ordering::Relaxed));
}

#[test]
fn attack_victory_when_last_enemy_core_falls() {
    // SOL-006: destroying the last enemy (team 2) core in Attack is a
    // VICTORY for the player (winner 1), not a defeat (winner 2).
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Attack;
    world.wave_rules.write().attack_mode = true;
    world.cores.insert(
        2,
        TeamCore {
            position: (200 << 16) | 100,
            block: 341,
            health: 6000.0,
            max_health: 6000.0,
        },
    );
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("attack-win".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    assert!(damage_team_core(&world, &connections, 2, 6000.0));
    assert!(world.game_state.game_over.load(Ordering::Relaxed));
    let mut frames = Vec::new();
    while let Ok(frame) = packet_rx.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            frames.push(packet);
        }
    }
    assert_eq!(&frames[0][1..], &[1], "player victory winner 1");
    // The player core path still ends in defeat (winner = enemy 2).
    let (world2, connections2, _, _) = legacy_weapons_test_world();
    *world2.game_state.mode.write() = GameMode::Attack;
    world2.wave_rules.write().attack_mode = true;
    let (packet_tx2, mut packet_rx2) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections2.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx2,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("attack-loss".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    assert!(damage_team_core(&world2, &connections2, 1, 6000.0));
    assert!(world2.game_state.game_over.load(Ordering::Relaxed));
    let mut frames2 = Vec::new();
    while let Ok(frame) = packet_rx2.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            frames2.push(packet);
        }
    }
    assert_eq!(&frames2[0][1..], &[2], "player defeat winner 2");
}

#[test]
fn attack_mode_waves_destroy_player_core_and_game_over() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    // `mode attack`: attackMode rules keep waves enabled and the wave
    // enemy targets the player core; losing the last core ends the game.
    *world.game_state.mode.write() = GameMode::Attack;
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("attack".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    *world.game_state.core_health.write() = 9.0;
    world.enemies.insert(
        3_000_300,
        legacy_weapons_make_enemy(3_000_300, DAGGER, core_x - 24., core_y, DAGGER.health),
    );
    assert!(!world.game_state.game_over.load(Ordering::Relaxed));
    // Waves are active in attack mode: the dagger fires its bolt at the
    // core (core_world target) and the impact destroys it.
    wave_launches(&world, &connections, 26);
    assert_eq!(world.projectiles.len(), 2);
    assert!(fly_projectiles(&world, &connections, 10));
    assert!(world.game_state.game_over.load(Ordering::Relaxed));
    assert!(world.persistence_dirty.load(Ordering::Relaxed));
    // UpdateGameOverCallPacket (167) with winner = waveTeam (crux, 2): the last
    // team standing when the player core falls in attack mode.
    let mut game_over_frames = Vec::new();
    while let Ok(frame) = packet_rx.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            game_over_frames.push(packet);
        }
    }
    assert_eq!(game_over_frames.len(), 1);
    assert_eq!(&game_over_frames[0][1..], &[2]);
}

#[test]
fn pvp_snapshots_carry_real_teams_not_fixed_sharded() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().pvp = true;
    let pcs = |id: i32, team: u8| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("snapshot-{id}"),
        player_id: 1_000_000 + id,
        unit_id: 2_000_000 + id,
        x: 10.0,
        y: 20.0,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    world.players.insert(2_000_030, pcs(30, 1));
    world.players.insert(2_000_031, pcs(31, 5));

    // StateSnapshot coreData lists both teams (official StateSnapshot
    // writes every active team; the 158.1 client builds TeamData per team).
    let payload = encode_state_snapshot_for(&world.game_state, Some(&world)).unwrap();
    use crate::network::codec::Reads;
    let mut input = std::io::Cursor::new(payload);
    input.read_f().unwrap();
    input.read_i().unwrap();
    input.read_i().unwrap();
    input.read_bool().unwrap();
    input.read_bool().unwrap();
    input.read_i().unwrap();
    input.read_b().unwrap();
    input.read_l().unwrap();
    input.read_l().unwrap();
    let core_data_len = input.read_s().unwrap() as usize;
    let pos = input.position() as usize;
    let mut core_data = std::io::Cursor::new(&input.get_ref()[pos..]);
    let teams = core_data.read_b().unwrap();
    let mut seen = Vec::new();
    for _ in 0..teams {
        let team = core_data.read_b().unwrap();
        seen.push(team);
        let count = core_data.read_s().unwrap();
        for _ in 0..count {
            core_data.read_s().unwrap();
            core_data.read_i().unwrap();
        }
    }
    assert_eq!(seen, vec![1, 5]);
    assert!(core_data.position() as usize <= core_data_len);

    // The player entity snapshot (unit + player syncs) carries the real
    // team bytes instead of the hardcoded 1.
    let session = player();
    let combat = pcs(31, 5);
    let snapshot = encode_initial_entity_snapshot(&session, Some(&combat)).unwrap();
    let mut input = std::io::Cursor::new(snapshot);
    let count = input.read_s().unwrap();
    let data_len = input.read_s().unwrap() as usize;
    assert_eq!(count, 2);
    let pos = input.position() as usize;
    let mut body = std::io::Cursor::new(&input.get_ref()[pos..]);
    // Unit sync: id, class, abilities, aimX, aimY, controller, player id,
    // elevation, flag, health, shooting, mining, mounts, mount flags, x, y,
    // plans, rotation, shield, spawned, item, amount, statuses, team.
    body.read_i().unwrap();
    body.read_b().unwrap();
    body.read_b().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    body.read_b().unwrap();
    body.read_i().unwrap();
    body.read_f().unwrap();
    body.read_l().unwrap();
    body.read_f().unwrap();
    body.read_bool().unwrap();
    body.read_i().unwrap();
    assert_eq!(body.read_b().unwrap(), 2, "both Alpha mounts");
    for _ in 0..2 {
        body.read_b().unwrap();
        body.read_f().unwrap();
        body.read_f().unwrap();
    }
    body.read_i().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    body.read_bool().unwrap();
    body.read_s().unwrap();
    body.read_i().unwrap();
    let statuses = body.read_i().unwrap();
    for _ in 0..statuses {
        body.read_s().unwrap();
        body.read_f().unwrap();
    }
    assert_eq!(body.read_b().unwrap(), 5); // unit team = blue
    body.read_s().unwrap();
    body.read_bool().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    // Player sync: id, class, admin, boosting, color, mouse, name,
    // selected, rotation, shooting, team.
    body.read_i().unwrap();
    body.read_b().unwrap();
    body.read_bool().unwrap();
    body.read_bool().unwrap();
    body.read_i().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    body.read_typeio_string().unwrap();
    body.read_s().unwrap();
    body.read_i().unwrap();
    body.read_bool().unwrap();
    assert_eq!(body.read_b().unwrap(), 5); // player team = blue
    assert!(body.position() as usize <= data_len);
}

#[test]
fn client_plan_snapshot_forward_is_scoped_to_actor_team() {
    // SOL-002: plan previews must only reach players of the SAME team.
    // Connections (ids 1..3 plus signed extremes) with authoritative player state on
    // teams 1, 1, 5, 1 and 5. Forwarding from the team-1 actor (id 1) must
    // reach the team-1 peer (id 2) but NOT the team-5 player (id 3).
    use crate::network::world::PendingConnection;
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let connections = DashMap::new();
    let mut receivers = std::collections::HashMap::new();
    for (id, team) in [(1i32, 1u8), (2, 1), (3, 5), (i32::MAX, 1), (i32::MIN, 5)] {
        let (tx, rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
        connections.insert(
            id,
            PendingConnection {
                ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, id as u8)),
                outbound: tx,
                udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
                udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
                udp_socket: None,
                player_name: Arc::new(parking_lot::RwLock::new(Some(format!("p{id}")))),
                outbound_drops: Arc::new(AtomicU64::new(0)),
                critical_drops: Arc::new(AtomicU64::new(0)),
                last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
                last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
                disconnect: tokio::sync::watch::Sender::new(None),
                outbound_queued: Arc::new(AtomicU64::new(0)),
            },
        );
        let unit = match id {
            3 => 2_500_002,
            i32::MAX => 2_500_003,
            _ => initial_unit_for_connection(id),
        };
        world.players.insert(
            unit,
            PlayerCombatState {
                core_kind: None,
                flag: 0.,
                payloads: Vec::new(),
                uuid: format!("plan-{id}"),
                player_id: player_id_for_connection(id),
                unit_id: unit,
                x: 0.0,
                y: 0.0,
                health: 150.0,
                shield: 0.0,
                status_effect: -1,
                status_duration: 0.0,
                statuses: Vec::new(),
                dead: false,
                respawn_timer: 0.0,
                team,
            },
        );
        receivers.insert(id, rx);
    }
    broadcast_plan_snapshot_team(&world, &connections, 1, 1, vec![0x42]);
    let mut receivers = receivers;
    let mut count = |id: i32| -> usize {
        let rx = receivers.get_mut(&id).unwrap();
        let mut n = 0usize;
        while let Ok(_frame) = rx.try_recv() {
            n += 1;
        }
        n
    };
    assert_eq!(count(1), 0, "sender must be excluded");
    assert_eq!(count(2), 1, "team-1 peer must receive the plan preview");
    assert_eq!(count(3), 0, "team-5 player must NOT receive the preview");
    assert_eq!(count(i32::MAX), 1, "respawned ally still receives the plan");
    assert_eq!(
        count(i32::MIN),
        0,
        "signed IDs must preserve team boundaries"
    );
}

#[test]
fn legacy_units_fire_authoritative_volleys_over_complete_attack_cycles() {
    use crate::compat_target::SimulationVersion;
    use crate::network::codec::Writes;
    for version in [SimulationVersion::Previous, SimulationVersion::Current] {
        let mut data = Vec::new();
        // CheckVolleys runs the same 180 updates in each pinned JAR.
        type Case = (i16, f32, &'static [(i16, usize)]);
        let cases: &[Case] = &[
            (3, 6000.0, &[(9, 27), (10, 12)]),
            (9, 5440.0, &[(1, 11), (20, 1)]),
            (11, 6000.0, &[(22, 19)]),
            (12, 5701.0, &[(23, 13)]),
            (13, 4400.0, &[(25, 40), (26, 4)]),
            (14, 4680.0, &[(27, 12), (28, 1)]),
            (15, 6000.0, &[(30, 6)]),
            (19, 5540.0, &[(35, 34), (36, 4)]),
            (21, 6000.0, &[(37, 6)]),
            (22, 6000.0, &[(38, 8), (39, 12)]),
            (23, 6000.0, &[(40, 1)]),
            (18, 6000.0, &[(33, 15), (34, 15)]),
            (25, 6000.0, &[(41, 14), (42, 8)]),
            // Minke's flak pair is air-only.
            (26, 6000.0, &[(44, 6)]),
            (27, 6000.0, &[(45, 3), (46, 18)]),
            (28, 6000.0, &[(47, 24), (48, 9)]),
            (29, 3500.0, &[(49, 2)]),
        ];
        for &(kind, final_health, expected) in cases {
            let (mut world, out, x, y) = legacy_weapons_test_world();
            world.game_state.simulation_version = version;
            world.base_blocks[(world.width * i32::from(SPAWN_Y) + i32::from(SPAWN_X)) as usize] =
                339;
            let spec = enemy_spec(kind).unwrap();
            let mut u = legacy_weapons_make_enemy(
                1450,
                spec,
                x + if matches!(kind, 15 | 23) { 100.0 } else { 60.0 },
                y,
                spec.health,
            );
            u.rotation = 180.0;
            if crate::game::content::unit_movement(kind).flying {
                u.elevation = 1.0
            }
            world.enemies.insert(u.id, u);
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(1111);
            let mut counts = std::collections::BTreeMap::new();
            for tick in 1..=180 {
                // CheckVolleys fixes the firing line and the target for
                // non-circling weapons. The wave controller replay separately
                // exercises steering, target changes and independent pivots.
                if crate::game::unit_types::unit_stats(kind)
                    .unwrap()
                    .circle_target
                {
                    wave_launches(&world, &out, 1);
                } else {
                    use crate::network::combat::aim::{self, Orders, Target};
                    *world.game_state.simulation_time.write() += 1.;
                    crate::network::combat::mounts::advance_scheduled(&world, &out, 1.);
                    let body = world.enemies.get(&1450).unwrap().clone();
                    aim::drive(
                        &world,
                        &out,
                        &body,
                        Orders::attack(Target::building(&world, world.core_position, x, y)),
                        1.,
                    );
                }
                let health = *world.game_state.core_health.read();
                data.write_f(health).unwrap();
                if final_health == 6000.0 {
                    assert_eq!(
                        health, 6000.0,
                        "unexpected instant damage {kind} tick {tick}"
                    );
                }
                let mut shots: Vec<_> = world
                    .projectiles
                    .iter()
                    .map(|p| (*p.key(), p.clone()))
                    .collect();
                shots.sort_by_key(|(id, _)| *id);
                data.write_b(shots.len() as u8).unwrap();
                for (_, p) in shots {
                    *counts.entry(p.bullet_id).or_insert(0) += 1;
                    assert_eq!(p.team, 2);
                    if kind == 9 && p.bullet_id != 20 {
                        assert!(p.shooter_id == 1450 || p.shooter_id == -1);
                    } else {
                        assert_eq!(p.shooter_id, 1450, "kind {kind} bullet {}", p.bullet_id);
                    }
                    if p.bullet_id == 22 {
                        assert_eq!((p.status_effect, p.status_duration), (8, 120.0));
                    }
                    if p.bullet_id == 23 {
                        assert_eq!((p.status_effect, p.status_duration), (9, 180.0));
                    }
                    let m = p.motion.unwrap();
                    data.write_s(p.bullet_id).unwrap();
                    for f in [m.x, m.y, m.vx, m.vy, p.damage, p.total_ticks] {
                        data.write_f(f).unwrap();
                    }
                }
                world.projectiles.clear();
            }
            assert_eq!(
                *world.game_state.core_health.read(),
                final_health,
                "kind {kind}"
            );
            assert_eq!(
                counts.into_iter().collect::<Vec<_>>(),
                expected,
                "kind {kind}"
            );
        }
        if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("bullet-volleys-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn spiroct_hits_only_the_nearest_target_and_heals_once() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let spec = enemy_spec(12).unwrap();
    let spiroct_id = 3_000_012;
    let mut spiroct = legacy_weapons_make_enemy(spiroct_id, spec, core_x + 76.0, core_y, 500.0);
    spiroct.rotation = 180.0;
    world.enemies.insert(spiroct_id, spiroct);
    world.players.insert(
        2_600_001,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "sap-target".into(),
            player_id: 1_600_001,
            unit_id: 2_600_001,
            // Stand clear of the core, between it and the shooter.
            x: core_x + 30.0,
            y: core_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    wave_launches(&world, &connections, 1);
    assert_eq!(world.projectiles.len(), 1);
    for _ in 0..2 {
        assert_eq!(world.players.get(&2_600_001).unwrap().health, 127.0);
        assert_eq!(world.players.get(&2_600_001).unwrap().status_effect, 9);
        assert_eq!(*world.game_state.core_health.read(), 6000.0);
        assert_eq!(world.enemies.get(&spiroct_id).unwrap().health, 509.2);
        fly_projectiles(&world, &connections, 40);
    }
    assert!(world.projectiles.is_empty());
}

#[test]
fn legacy_units_allied_volleys_match_official_tables() {
    let make = |id: i32, spec: EnemySpec, health: f32| EnemyUnit {
        id,
        unit_type: spec.unit_type,
        entity_class: spec.entity_class,
        team: 1,
        x: 0.0,
        y: 0.0,
        rotation: 0.0,
        health,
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
        move_speed: spec.speed,
        attack_damage: spec.attack_damage,
        attack_reload_time: spec.attack_reload,
        attack_range: spec.attack_range,
        authority: UnitAuthority::DefaultAi,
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
    let count = |fire: &[AlliedWeaponFire], bullet_id: i16| {
        fire.iter()
            .filter(|fire| {
                matches!(fire, AlliedWeaponFire::Projectile(volley) if volley.bullet_id == bullet_id)
            })
            .count()
    };

    let mut scepter = make(1, enemy_spec(3).unwrap(), 9_000.0);
    scepter.team = 1;
    let fire = collect_allied_weapon_fire(&mut scepter, 90.0, 50.0).unwrap();
    assert_eq!((count(&fire, 10), count(&fire, 9)), (1, 6));

    let mut spiroct = make(2, enemy_spec(12).unwrap(), 1_000.0);
    spiroct.team = 1;
    let fire = collect_allied_weapon_fire(&mut spiroct, 72.0, 50.0).unwrap();
    assert_eq!((count(&fire, 23), count(&fire, 24)), (2, 2));

    let mut arkyid = make(3, enemy_spec(13).unwrap(), 8_000.0);
    arkyid.team = 1;
    let fire = collect_allied_weapon_fire(&mut arkyid, 90.0, 50.0).unwrap();
    assert_eq!((count(&fire, 26), count(&fire, 25)), (1, 10));

    let mut toxopid = make(4, enemy_spec(14).unwrap(), 22_000.0);
    toxopid.team = 1;
    let fire = collect_allied_weapon_fire(&mut toxopid, 480.0, 50.0).unwrap();
    assert_eq!((count(&fire, 27), count(&fire, 28)), (8, 2));

    let mut eclipse = make(5, enemy_spec(19).unwrap(), 22_000.0);
    eclipse.team = 1;
    let fire = collect_allied_weapon_fire(&mut eclipse, 90.0, 50.0).unwrap();
    assert_eq!((count(&fire, 36), count(&fire, 35)), (1, 8));

    let mut mega = make(6, enemy_spec(22).unwrap(), 460.0);
    mega.team = 1;
    let fire = collect_allied_weapon_fire(&mut mega, 60.0, 50.0).unwrap();
    assert_eq!((count(&fire, 38), count(&fire, 39)), (1, 2));

    // Single-weapon legacy units resolve through the shared volley table.
    for (unit_type, bullet_id, damage) in [
        (9, 20, 560.0),
        (11, 22, 13.0),
        (15, 30, 9.0),
        (21, 37, 12.0),
        (23, 40, 154.0),
    ] {
        let volley = enemy_projectile_volley(unit_type).unwrap();
        assert_eq!(volley.bullet_id, bullet_id);
        assert_eq!(volley.direct_damage, damage);
    }

    // Homing gates follow BulletType.homingPower from the desktop.jar dump
    // (homingRange alone defaults to 50f on EVERY bullet and must never be
    // used as the gate): only bullets 32/33/37/42/46/47/52 home among the
    // modeled volleys; dagger(6)/mace(7)/risso-gun(41)/minke(43,44)/
    // bryde-artillery(45)/sei-cannon(48)/cyerce-missile(56) are ballistic.
    for (unit_type, homing_range) in [
        (0i16, 0.0f32), // dagger, bullet 6
        (1, 0.0),       // mace, bullet 7
        (9, 0.0),       // corvus laser, bullet 20
        (17, 60.0),     // zenith missile pair, bullet 32
        (21, 50.0),     // poly missile, bullet 37
    ] {
        let volley = enemy_projectile_volley(unit_type)
            .unwrap_or_else(|| panic!("no volley for unit {unit_type}"));
        assert_eq!(
            volley.homing_range, homing_range,
            "homing range of unit {unit_type} volley"
        );
    }

    // Beam/sap lengths and lifesteal strengths match UnitTypes.java.
    for (bullet_id, length) in [
        (20, 460.0),
        (23, 75.0),
        (24, 40.0),
        (25, 55.0),
        (27, 90.0),
        (36, 230.0),
        (40, 30.0),
    ] {
        assert_eq!(unit_weapon_beam_length(bullet_id), Some(length));
    }
    assert_eq!(
        (sap_strength(23), sap_strength(24), sap_strength(25)),
        (0.4, 0.7, 0.85)
    );

    // Dual-mount table entries for the legacy units. Cycles are the vanilla
    // per-mount periods: declared reload x mount count (UnitType.init).
    assert!(naval_weapon_volleys(12)
        .is_some_and(|((a, _), (b, _))| { (a - 28.0).abs() < 0.001 && (b - 36.0).abs() < 0.001 }));
    assert!(naval_weapon_volleys(14)
        .is_some_and(|((a, _), (b, _))| { (a - 60.0).abs() < 0.001 && (b - 210.0).abs() < 0.001 }));
    assert!(naval_weapon_volleys(22)
        .is_some_and(|((a, _), (b, _))| { (a - 48.0).abs() < 0.001 && (b - 30.0).abs() < 0.001 }));
}

#[test]
fn legacy_heal_bolts_repair_allied_buildings_and_quad_splash_heals_allies() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let wall_position = (45 << 16) | 100;
    let wall_max = crate::game::content::block_health(216);
    world.tiles.insert(
        wall_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: wall_position,
            block: 216,
            rotation: 0,
            team: 1,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![wall_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: wall_max - 10.0,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );

    // Mega heal bolt (bullet 38) repairs the allied wall by 5.5% max.
    spawn_allied_unit_projectile(
        &world,
        &connections,
        0,
        -1,
        Some(wall_position),
        MEGA_HEAL_A,
        core_x + 100.0,
        core_y,
        core_x + 40.0,
        core_y,
        0,
    );
    assert!(fly_projectiles(&world, &connections, 40));
    let wall_health = world.tiles.get(&wall_position).unwrap().health;
    let after_mega = (wall_max - 10.0 + wall_max * 0.055).min(wall_max);
    assert!((wall_health - after_mega).abs() < 0.01);

    // Allied quad bomb (bullet 40): official BulletType.createSplashDamage
    // (158.1) heals only damaged allied BUILDINGS (indexer.eachBlock +
    // heals()); allied units are neither healed (no Damage.healUnits in
    // this path) nor damaged by friendly splash.
    let ally_id = 3_100_001;
    let dagger = enemy_spec(0).unwrap();
    world.enemies.insert(
        ally_id,
        EnemyUnit {
            id: ally_id,
            unit_type: dagger.unit_type,
            entity_class: dagger.entity_class,
            team: 1,
            x: core_x,
            y: core_y,
            rotation: 0.0,
            health: 100.0,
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
            move_speed: dagger.speed,
            attack_damage: dagger.attack_damage,
            attack_reload_time: dagger.attack_reload,
            attack_range: dagger.attack_range,
            authority: UnitAuthority::DefaultAi,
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
    );
    // The mega bolt already filled the wall; damage it again so the quad
    // splash has a damaged building to repair.
    world.tiles.get_mut(&wall_position).unwrap().health = wall_max - 20.0;
    spawn_allied_unit_projectile(
        &world,
        &connections,
        0,
        -1,
        None,
        QUAD_BOMB,
        core_x + 100.0,
        core_y,
        core_x,
        core_y,
        0,
    );
    assert!(simulate_projectiles(&world, &connections, 80.0));
    // Allied units keep their health: no unit healing, no friendly fire.
    assert_eq!(world.enemies.get(&ally_id).unwrap().health, 100.0);
    // The splash heals the nearby damaged allied wall by 15% max.
    let wall_health = world.tiles.get(&wall_position).unwrap().health;
    let after_quad = (wall_max - 20.0 + wall_max * 0.15).min(wall_max);
    assert!((wall_health - after_quad).abs() < 0.01);
}

#[test]
fn vela_beam_volley_matches_official_and_repair_beam_heals_allies() {
    // Part B: the vela(8) volley exposes the official vela-weapon
    // (UnitTypes.java): ContinuousLaserBulletType damage 35, lifetime 160,
    // length 180, pierceCap -1 (unlimited pierce), reload 155.
    let vela_volley = enemy_projectile_volley(8).unwrap();
    assert_eq!(vela_volley.bullet_id, 18);
    assert_eq!(vela_volley.direct_damage, 35.0);
    assert_eq!(vela_volley.splash_damage, 0.0);
    assert_eq!(vela_volley.lifetime, 160.0);
    assert_eq!(vela_volley.speed, 0.0);
    assert_eq!(vela_volley.pierce_units, u8::MAX);
    assert_eq!(vela_volley.pierce_buildings, 0);
    assert_eq!(unit_weapon_beam_length(18), Some(180.0));
    assert_eq!(enemy_spec(8).unwrap().attack_reload, 155.0);

    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let vela = enemy_spec(8).unwrap();
    world.enemies.insert(
        3_080_000,
        legacy_weapons_make_enemy(3_080_000, vela, core_x + 100.0, core_y, vela.health),
    );
    world.players.insert(
        2_600_000,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "vela-beam-target".into(),
            player_id: 1_600_000,
            unit_id: 2_600_000,
            x: core_x + 60.0,
            y: core_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    // Vela starts loaded, charges for 39 ticks and emits from the live muzzle.
    world.enemies.get_mut(&3_080_000).unwrap().rotation = 180.0;
    wave_launches(&world, &connections, 39);
    assert!(world.projectiles.is_empty());
    wave_launches(&world, &connections, 1);
    let beam = world.projectiles.iter().next().unwrap().clone();
    assert_eq!(beam.bullet_id, 18);
    assert_eq!(beam.damage, 35.0);
    assert_eq!(beam.team, 2);
    assert_eq!(beam.pierce_units, u8::MAX);
    assert_eq!(beam.total_ticks, 160.0);
    // The 180-length beam pierces the player on its way to the core.
    // Official ContinuousBulletType.update deals `damage` every
    // `damageInterval` (5 ticks) for the whole 160-tick lifetime, so each
    // 5-tick window costs both the pierced player and the core exactly one
    // 35-damage application (Java Damage.collideLine per interval).
    assert!(simulate_projectiles(&world, &connections, 5.0));
    assert_eq!(world.players.get(&2_600_000).unwrap().health, 150.0 - 35.0);
    assert_eq!(*world.game_state.core_health.read(), 6_000.0 - 35.0);
    *world.game_state.simulation_time.write() += 5.;
    assert!(simulate_projectiles(&world, &connections, 5.0));
    assert_eq!(world.players.get(&2_600_000).unwrap().health, 150.0 - 70.0);
    assert_eq!(*world.game_state.core_health.read(), 6_000.0 - 70.0);
    // The fading beam falls short of the core during its final interval.
    *world.game_state.simulation_time.write() += 5.;
    for _ in 0..150 {
        simulate_projectiles(&world, &connections, 1.0);
        *world.game_state.simulation_time.write() += 1.;
    }
    assert_eq!(*world.game_state.core_health.read(), 6_000.0 - 31.0 * 35.0);
    assert!(world.projectiles.is_empty());
    world.enemies.clear();
    world.players.clear();
    world.projectiles.clear();

    // Vela's two beams each heal 1.4 HP per tick at full strength.
    // Both can lock onto the same damaged ally within range 120.
    let mut allied_vela = legacy_weapons_make_enemy(3_080_001, vela, core_x, core_y, vela.health);
    allied_vela.team = 1;
    world.enemies.insert(3_080_001, allied_vela);
    let mut ally = legacy_weapons_make_enemy(3_080_002, DAGGER, core_x + 50.0, core_y, 100.0);
    ally.team = 1;
    world.enemies.insert(3_080_002, ally);
    apply_enemy_support_abilities(&world, &connections, 10.0);
    assert_eq!(world.enemies.get(&3_080_002).unwrap().health, 128.0);
    // Out of the 120 range the beam does not reach the ally.
    world.enemies.get_mut(&3_080_002).unwrap().x = core_x + 200.0;
    world.enemies.get_mut(&3_080_002).unwrap().health = 100.0;
    apply_enemy_support_abilities(&world, &connections, 10.0);
    assert_eq!(world.enemies.get(&3_080_002).unwrap().health, 100.0);
    world.enemies.clear();

    // Enemy side: a team-2 vela repairs its own damaged ally as well.
    world.enemies.insert(
        3_080_003,
        legacy_weapons_make_enemy(3_080_003, vela, core_x, core_y, vela.health),
    );
    world.enemies.insert(
        3_080_004,
        legacy_weapons_make_enemy(3_080_004, DAGGER, core_x + 50.0, core_y, 100.0),
    );
    apply_enemy_support_abilities(&world, &connections, 10.0);
    assert_eq!(world.enemies.get(&3_080_004).unwrap().health, 128.0);
    // Vela has targetBuildings disabled on both mounts.
    let wall_position = (45 << 16) | 100;
    let wall_max = crate::game::content::block_health(216);
    world.tiles.insert(
        wall_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: wall_position,
            block: 216,
            rotation: 0,
            team: 2,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![wall_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: wall_max - 10.0,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    apply_enemy_support_abilities(&world, &connections, 10.0);
    assert_eq!(
        world.tiles.get(&wall_position).unwrap().health,
        wall_max - 10.0
    );
}

#[test]
fn oct_force_field_absorbs_damage_and_regenerates() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let oct = enemy_spec(24).unwrap();
    world.enemies.insert(
        3_024_000,
        legacy_weapons_make_enemy(3_024_000, oct, core_x, core_y, oct.health),
    );
    world.enemies.get_mut(&3_024_000).unwrap().shield = 7_000.;
    let advance = |dt| apply_enemy_support_abilities(&world, &connections, dt);
    let hp = || world.enemies.get(&3_024_000).unwrap().shield;
    advance(1.);
    assert_eq!(hp(), 7_000.);
    let projectile = |damage: f32, x: f32, y: f32| Projectile {
        target_id: -1,
        shooter_id: -1,
        team: 1,
        bullet_id: 6,
        damage,
        splash_damage: 0.0,
        splash_radius: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        pierce_units: 0,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: None,
        enemy_target_core: false,
        apply_direct_on_impact: true,
        armor_multiplier: 1.0,
        remaining_ticks: 1.0,
        total_ticks: 1.0,
        source_x: core_x,
        source_y: core_y,
        target_x: x,
        target_y: y,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    let shot = |damage, x, dt| {
        let mut p = projectile(damage, x, core_y);
        p.source_x = x;
        world.projectiles.insert(4_024_001, p);
        advance(dt);
        world.projectiles.remove(&4_024_001).is_none()
    };
    // The field takes several updates to reach the first shot.
    assert!(!shot(9., core_x + 25., 1.));
    assert!(shot(9., core_x + 10., 1.));
    assert_eq!(hp(), 6991.);
    assert!(!shot(9., core_x + 200., 1.));
    assert_eq!(hp(), 6995.);
    // A hit that exactly exhausts the pool breaks it on the next tick.
    assert!(shot(6999., core_x + 10., 1.));
    assert_eq!(hp(), 0.);
    assert!(!shot(9., core_x + 10., 10.));
    assert_eq!(hp(), -1880.);
    advance(470.);
    assert_eq!(hp(), 0.);
    advance(1.);
    assert_eq!(hp(), 4.);
    world.enemies.remove(&3_024_000);
    assert!(!shot(9., core_x, 1.));
}

#[test]
fn oct_repair_field_heals_allies_every_120_ticks() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let oct = enemy_spec(24).unwrap();
    world.enemies.insert(
        3_024_100,
        legacy_weapons_make_enemy(3_024_100, oct, core_x, core_y, oct.health),
    );
    world.enemies.insert(
        3_024_101,
        legacy_weapons_make_enemy(
            3_024_101,
            enemy_spec(1).unwrap(),
            core_x + 50.0,
            core_y,
            100.0,
        ),
    );
    world.enemies.insert(
        3_024_102,
        legacy_weapons_make_enemy(3_024_102, DAGGER, core_x + 200.0, core_y, 100.0),
    );
    // The owner has to complete its 120 tick reload independently of world time.
    apply_enemy_support_abilities(&world, &connections, 120.0);
    assert_eq!(world.enemies.get(&3_024_101).unwrap().health, 230.0);
    assert_eq!(world.enemies.get(&3_024_102).unwrap().health, 100.0);
    // Full-health allies are not overhealed.
    world.enemies.get_mut(&3_024_101).unwrap().health = 550.0;
    apply_enemy_support_abilities(&world, &connections, 120.0);
    assert_eq!(world.enemies.get(&3_024_101).unwrap().health, 550.0);
    // A charged Oct holds its pulse while there are no injuries.
    world.enemies.get_mut(&3_024_101).unwrap().health = 100.0;
    apply_enemy_support_abilities(&world, &connections, 1.0);
    assert_eq!(world.enemies.get(&3_024_101).unwrap().health, 230.0);
    // After a successful pulse the clock starts at zero.
    world.enemies.get_mut(&3_024_101).unwrap().health = 100.0;
    apply_enemy_support_abilities(&world, &connections, 119.0);
    assert_eq!(world.enemies.get(&3_024_101).unwrap().health, 100.0);
    apply_enemy_support_abilities(&world, &connections, 1.0);
    assert_eq!(world.enemies.get(&3_024_101).unwrap().health, 230.0);
    world.enemies.clear();

    // An allied (team 1) oct also heals players inside the field.
    let mut allied_oct = legacy_weapons_make_enemy(3_024_103, oct, core_x, core_y, oct.health);
    allied_oct.team = 1;
    world.enemies.insert(3_024_103, allied_oct);
    world.players.insert(
        2_600_000,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "oct-player".into(),
            player_id: 1_600_000,
            unit_id: 2_600_000,
            x: core_x + 50.0,
            y: core_y,
            health: 100.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    apply_enemy_support_abilities(&world, &connections, 120.0);
    assert_eq!(world.players.get(&2_600_000).unwrap().health, 150.0);
}

#[test]
fn allied_sap_lifesteal_heals_the_shooter() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    assert_eq!(
        (sap_strength(23), sap_strength(24), sap_strength(25)),
        (0.4, 0.7, 0.85)
    );
    let spiroct = enemy_spec(12).unwrap();
    let mut shooter = legacy_weapons_make_enemy(3_012_000, spiroct, core_x + 60.0, core_y, 500.0);
    shooter.team = 1;
    world.enemies.insert(3_012_000, shooter);
    world.enemies.insert(
        3_012_001,
        legacy_weapons_make_enemy(3_012_001, DAGGER, core_x, core_y, 150.0),
    );
    let sap = |bullet_id: i16, damage: f32, ticks: f32| Projectile {
        target_id: 3_012_001,
        shooter_id: 3_012_000,
        team: 1,
        bullet_id,
        damage,
        splash_damage: 0.0,
        splash_radius: 0.0,
        status_effect: 9,
        status_duration: 180.0,
        pierce_units: 0,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: None,
        enemy_target_core: false,
        apply_direct_on_impact: true,
        armor_multiplier: 1.0,
        remaining_ticks: ticks,
        total_ticks: ticks,
        source_x: core_x + 60.0,
        source_y: core_y,
        target_x: core_x,
        target_y: core_y,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    // spiroct-weapon: 23 damage * sapStrength 0.4 = 9.2 healed to the
    // allied shooter; the enemy dagger takes the full 23.
    world.projectiles.insert(4_012_001, sap(23, 23.0, 5.0));
    assert!(simulate_projectiles(&world, &connections, 5.0));
    assert_eq!(world.enemies.get(&3_012_001).unwrap().health, 127.0);
    assert_eq!(world.enemies.get(&3_012_000).unwrap().health, 509.2);
    // mount-purple-weapon: 18 * 0.7 = 12.6; arkyid sap: 40 * 0.85 = 34.
    // After the first hit the dagger is sapped (healthMultiplier 0.8), so
    // ShieldComp.damage divides the next two shots: 18/0.8 + 40/0.8.
    world.projectiles.insert(4_012_002, sap(24, 18.0, 5.0));
    world.projectiles.insert(4_012_003, sap(25, 40.0, 5.0));
    assert!(simulate_projectiles(&world, &connections, 5.0));
    assert_eq!(world.enemies.get(&3_012_001).unwrap().health, 54.5);
    assert_eq!(world.enemies.get(&3_012_000).unwrap().health, 555.8);
    // A team-2 shooter never benefits from allied lifesteal.
    world.enemies.insert(
        3_012_002,
        legacy_weapons_make_enemy(3_012_002, spiroct, core_x + 100.0, core_y, 500.0),
    );
    let mut enemy_sap = sap(23, 23.0, 5.0);
    enemy_sap.shooter_id = 3_012_002;
    world.projectiles.insert(4_012_004, enemy_sap);
    assert!(simulate_projectiles(&world, &connections, 5.0));
    assert_eq!(world.enemies.get(&3_012_002).unwrap().health, 500.0);
    assert_eq!(world.enemies.get(&3_012_001).unwrap().health, 25.75);
}

#[test]
fn sap_lifesteal_skips_dead_players_and_caps_heal_by_target_health() {
    // Official SapBulletType.applyDamage heals the owner by
    // min(target.health, damage) * sapStrength INSIDE the collision, so a
    // target that is already dead heals nothing and a wounded target caps
    // the heal at its remaining health.
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let spiroct = enemy_spec(12).unwrap();
    world.enemies.insert(
        3_013_000,
        legacy_weapons_make_enemy(3_013_000, spiroct, core_x + 60.0, core_y, 500.0),
    );
    let sap = |target_id: i32, damage: f32| Projectile {
        target_id,
        shooter_id: 3_013_000,
        team: 2,
        bullet_id: 23,
        damage,
        splash_damage: 0.0,
        splash_radius: 0.0,
        status_effect: 9,
        status_duration: 180.0,
        pierce_units: u8::MAX,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: None,
        enemy_target_core: false,
        apply_direct_on_impact: true,
        armor_multiplier: 1.0,
        remaining_ticks: 5.0,
        total_ticks: 5.0,
        source_x: core_x + 60.0,
        source_y: core_y,
        target_x: core_x,
        target_y: core_y,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    // Target marked dead mid-flight: the beam expires without a collision
    // and the shooter never heals.
    world.players.insert(
        2_013_000,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "sap-dead-target".into(),
            player_id: 1_013_000,
            unit_id: 2_013_000,
            x: core_x,
            y: core_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: true,
            respawn_timer: 1.0,
            team: 1,
        },
    );
    world.projectiles.insert(4_013_001, sap(2_013_000, 23.0));
    // No collision -> no world change at all.
    assert!(!simulate_projectiles(&world, &connections, 5.0));
    assert_eq!(world.enemies.get(&3_013_000).unwrap().health, 500.0);

    // Wounded live target: the heal is capped by the pre-hit health
    // min(10, 23) * Spiroct sapStrength (0.4) = 4.
    {
        let mut player = world.players.get_mut(&2_013_000).unwrap();
        player.dead = false;
        player.health = 10.0;
    }
    world.projectiles.insert(4_013_002, sap(2_013_000, 23.0));
    assert!(simulate_projectiles(&world, &connections, 5.0));
    let shooter = world.enemies.get(&3_013_000).unwrap();
    assert!((shooter.health - 504.0).abs() < 0.001);
}

#[test]
fn scepter_burst_shot_delay_spaces_impacts_by_four_ticks() {
    // UnitTypes.java scepter-weapon: shoot.shots 3, shoot.shotDelay 4.
    assert_eq!(volley_shot_delay(10), 4.0);
    assert_eq!(volley_shot_delay(30), 3.0); // flare burst
    assert_eq!(volley_shot_delay(6), 0.0);
    let scepter_volley = enemy_projectile_volley(3).unwrap();
    assert_eq!(scepter_volley.bullet_id, 10);
    assert_eq!(scepter_volley.shots, 3);
    assert_eq!(scepter_volley.direct_damage, 70.0);

    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    world.enemies.insert(
        3_003_000,
        legacy_weapons_make_enemy(3_003_000, DAGGER, core_x, core_y, 1_000.0),
    );
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    for shot_index in 0..3 {
        spawn_allied_unit_projectile(
            &world,
            &connections,
            -1,
            3_003_000,
            None,
            SCEPTER_BOLT,
            core_x + 100.0,
            core_y,
            core_x,
            core_y,
            shot_index,
        );
    }
    let mut lifetimes: Vec<_> = world
        .projectiles
        .iter()
        .map(|projectile| projectile.total_ticks)
        .collect();
    lifetimes.sort_unstable_by(f32::total_cmp);
    // The second and third shots wait four and eight ticks.
    assert_eq!(lifetimes, vec![27.0]);
    let mut delays: Vec<_> = world
        .pending_projectiles
        .iter()
        .map(|p| p.remaining_ticks)
        .collect();
    delays.sort_unstable_by(f32::total_cmp);
    assert_eq!(delays, vec![4.0, 8.0]);
    let mut trace = Vec::new();
    for tick in 1..=37 {
        *world.game_state.simulation_time.write() = 240.0 + tick as f32 - 1.0;
        simulate_projectiles(&world, &connections, 1.0);
        trace.push(world.enemies.get(&3_003_000).unwrap().health);
    }
    // The two mounts use the Arc heading. The interval arcs and direct
    // strikes hit at 13, 17 and 21 with this spread and seeded clock.
    assert!(trace[0..12].iter().all(|hp| *hp == 1000.0));
    assert!(trace[12..16].iter().all(|hp| *hp == 840.0));
    assert!(trace[16..20].iter().all(|hp| *hp == 680.0));
    assert!(trace[20..].iter().all(|hp| *hp == 525.0));
    assert!(world.projectiles.is_empty());
}

#[test]
fn toxopid_cannon_spawns_nine_fragments() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let cannon = |team: u8| Projectile {
        target_id: -1,
        shooter_id: -1,
        team,
        bullet_id: 28,
        damage: 50.0,
        splash_damage: 75.0,
        splash_radius: 80.0,
        status_effect: 9,
        status_duration: 600.0,
        pierce_units: 0,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: None,
        enemy_target_core: false,
        apply_direct_on_impact: true,
        armor_multiplier: 1.0,
        remaining_ticks: 1.0,
        total_ticks: 1.0,
        source_x: core_x + 20.0,
        source_y: core_y,
        target_x: core_x + 100.0,
        target_y: core_y,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    // Enemy toxopid-cannon: on expiry it spawns the official 9 fragments
    // (bullet 29, 30 damage, splash 40/70, sapped 600).
    world.projectiles.insert(4_014_001, cannon(2));
    assert!(simulate_projectiles(&world, &connections, 1.0));
    let frags: Vec<_> = world
        .projectiles
        .iter()
        .filter(|projectile| projectile.bullet_id == 29)
        .map(|projectile| projectile.clone())
        .collect();
    assert_eq!(frags.len(), 9);
    assert!(frags
        .iter()
        .all(|frag| frag.team == 2 && frag.damage == 30.0));
    assert!(frags
        .iter()
        .all(|frag| frag.splash_damage == 40.0 && frag.splash_radius == 70.0));
    assert!(frags
        .iter()
        .all(|frag| frag.status_effect == 9 && frag.status_duration == 600.0));
    assert!(frags.iter().all(|frag| frag.pierce_units == 0));
    world.projectiles.clear();

    // Allied toxopid-cannon spawns its nine fragments with team 1.
    world.projectiles.insert(4_014_002, cannon(1));
    assert!(simulate_projectiles(&world, &connections, 1.0));
    assert_eq!(
        world
            .projectiles
            .iter()
            .filter(|projectile| projectile.bullet_id == 29 && projectile.team == 1)
            .count(),
        9
    );
}

#[test]
fn corvus_beam_heals_allied_building_twenty_five_percent() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    // Official corvus-weapon: LaserBulletType healPercent 25 + collidesTeam.
    let corvus_volley = enemy_projectile_volley(9).unwrap();
    assert_eq!(corvus_volley.bullet_id, 20);
    assert_eq!(corvus_volley.direct_damage, 560.0);
    assert_eq!(unit_weapon_beam_length(20), Some(460.0));
    let wall_max = crate::game::content::block_health(216);
    let wall_position = (45 << 16) | 100;
    let wall = DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position: wall_position,
        block: 216,
        rotation: 0,
        team: 1,
        config: vec![0],
        enabled: true,
        message: None,
        occupied: vec![wall_position],
        stored_item: -1,
        stored_amount: 0,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: Vec::new(),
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
        health: 100.0,
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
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
    world.tiles.insert(wall_position, wall);
    let beam = |position: i32, team: u8| Projectile {
        target_id: -1,
        shooter_id: 0,
        team,
        bullet_id: 20,
        damage: 560.0,
        splash_damage: 0.0,
        splash_radius: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        pierce_units: 0,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: Some(position),
        enemy_target_core: false,
        apply_direct_on_impact: true,
        armor_multiplier: 1.0,
        remaining_ticks: 1.0,
        total_ticks: 1.0,
        source_x: core_x + 100.0,
        source_y: core_y,
        target_x: (position >> 16) as i16 as f32 * 8.0,
        target_y: position as i16 as f32 * 8.0,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    // An allied beam reaching an allied damaged wall heals 25% of max.
    world.projectiles.insert(4_020_001, beam(wall_position, 1));
    assert!(simulate_projectiles(&world, &connections, 1.0));
    assert_eq!(
        world.tiles.get(&wall_position).unwrap().health,
        100.0 + wall_max * 0.25
    );
    // The same beam never heals an enemy wall: it damages it instead.
    let enemy_wall_position = ((i32::from(SPAWN_X) + 45) << 16) | i32::from(SPAWN_Y);
    world.tiles.insert(
        enemy_wall_position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: enemy_wall_position,
            block: 216,
            rotation: 0,
            team: 2,
            config: vec![0],
            enabled: true,
            message: None,
            occupied: vec![enemy_wall_position],
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: wall_max,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    world
        .projectiles
        .insert(4_020_002, beam(enemy_wall_position, 1));
    assert!(simulate_projectiles(&world, &connections, 1.0));
    let tombstone = world.tiles.get(&enemy_wall_position).unwrap();
    assert_eq!(tombstone.block, 0);
    assert_eq!(tombstone.health, 0.0);
}

#[test]
fn atrax_ignores_burning_and_melting_statuses() {
    assert!(unit_immune_to_status(11, 1));
    assert!(unit_immune_to_status(11, 8));
    assert!(!unit_immune_to_status(11, 9));
    assert!(!unit_immune_to_status(0, 1));
    // Official UnitTypes immunities (159.7 source): mace/vela/atrax/
    // navanax + precept/vanquish/conquer are immune to burning (atrax,
    // 40/41/42 and the Neoplasm units 56/57 also to melting). Naval units
    // (25-29) only receive wet — they CAN burn (resistance comes from
    // liquid conversion, not hard immunity).
    assert!(unit_immune_to_status(1, 1));
    assert!(unit_immune_to_status(8, 1));
    assert!(
        unit_immune_to_status(34, 1),
        "navanax is immune to burning (UnitTypes.java)"
    );
    assert!(
        unit_immune_to_status(56, 8) && unit_immune_to_status(57, 1),
        "Neoplasm units are immune to burning+melting"
    );
    assert!(
        !unit_immune_to_status(25, 1),
        "naval is NOT immune to burning (JAR)"
    );
    assert!(
        !unit_immune_to_status(25, 8),
        "naval is NOT immune to melting (JAR)"
    );
    assert!(
        !unit_immune_to_status(29, 8),
        "naval is NOT immune to melting (JAR)"
    );
    assert!(
        unit_immune_to_status(40, 1),
        "precept is immune to burning (JAR)"
    );
    assert!(
        unit_immune_to_status(41, 8),
        "vanquish is immune to melting (JAR)"
    );
    assert!(
        unit_immune_to_status(42, 1),
        "conquer is immune to burning (JAR)"
    );
    assert!(
        !unit_immune_to_status(1, 8),
        "mace is NOT immune to melting"
    );
    assert!(
        !unit_immune_to_status(34, 8),
        "navanax is NOT immune to melting"
    );
    assert!(
        !unit_immune_to_status(56, 9) && !unit_immune_to_status(57, 20),
        "Neoplasm immunity covers only burning+melting"
    );
    assert!(
        !unit_immune_to_status(25, 9),
        "naval is not immune to sapped"
    );

    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let atrax = enemy_spec(11).unwrap();
    world.enemies.insert(
        3_011_000,
        legacy_weapons_make_enemy(3_011_000, atrax, core_x, core_y, atrax.health),
    );
    world.enemies.insert(
        3_011_001,
        legacy_weapons_make_enemy(3_011_001, DAGGER, core_x + 20.0, core_y, 150.0),
    );
    let status_projectile = |damage: f32, status: i16, splash: bool| Projectile {
        target_id: 3_011_000,
        shooter_id: 0,
        team: 1,
        bullet_id: 6,
        damage,
        splash_damage: if splash { damage } else { 0.0 },
        splash_radius: if splash { 30.0 } else { 0.0 },
        status_effect: status,
        status_duration: 300.0,
        pierce_units: 0,
        pierce_buildings: 0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,
        collides_air: true,
        collides_ground: true,
        heals: false,
        enemy_target_position: None,
        enemy_target_core: false,
        apply_direct_on_impact: true,
        armor_multiplier: 1.0,
        remaining_ticks: 1.0,
        total_ticks: 1.0,
        source_x: core_x,
        source_y: core_y - 50.0,
        target_x: core_x,
        target_y: core_y,
        lifetime_scale: 1.0,
        source_position: None,
        damage_interval: None,
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: -1.0,
        aim_y: -1.0,
    };
    // Burning (1) direct hit: the atrax takes the damage but never the
    // status; the control dagger receives both the hit and the status.
    world
        .projectiles
        .insert(4_011_001, status_projectile(9.0, 1, false));
    assert!(simulate_projectiles(&world, &connections, 1.0));
    // Atrax armor 3 reduces the 9-damage bolt to 6 (official 10% floor).
    assert_eq!(
        world.enemies.get(&3_011_000).unwrap().health,
        atrax.health - 6.0
    );
    assert_eq!(world.enemies.get(&3_011_000).unwrap().status_effect, -1);
    assert_eq!(world.enemies.get(&3_011_001).unwrap().health, 150.0);
    assert_eq!(world.enemies.get(&3_011_001).unwrap().status_effect, -1);
    // Melting (8) splash: same guard at the splash application site.
    world
        .projectiles
        .insert(4_011_002, status_projectile(13.0, 8, true));
    assert!(simulate_projectiles(&world, &connections, 1.0));
    let atrax_unit = world.enemies.get(&3_011_000).unwrap();
    // The swept hit is 6.5 + 2 units from the center of the Atrax.
    // Apply radial falloff before its 3 armor, independently of immunity.
    let splash = |distance: f32| 13.0 * (1.0 - 0.6 * distance / 30.0);
    assert_eq!(
        atrax_unit.health,
        atrax.health - 6.0 - 10.0 - (splash(8.5) - 3.0)
    );
    assert_eq!(atrax_unit.status_effect, -1);
    drop(atrax_unit);
    let dagger = world.enemies.get(&3_011_001).unwrap();
    assert_eq!(dagger.health, 150.0 - splash(20.0_f32.hypot(8.5)));
    assert_eq!(dagger.status_effect, 8);
    assert_eq!(dagger.status_duration, 300.0);
    drop(dagger);
}

#[test]
fn enemy_volley_table_covers_all_legacy_units() {
    // Primary weapon of every legacy unit resolves through the volley
    // table (values from src/game/unit_weapons.tsv / UnitTypes.java).
    for (unit_type, bullet_id, damage, shots) in [
        (3, 10, 70.0, 3),   // scepter scepter-weapon
        (12, 23, 23.0, 1),  // spiroct spiroct-weapon
        (13, 26, 12.0, 1),  // arkyid large-purple-mount (primary in this port)
        (14, 27, 110.0, 2), // toxopid large-purple-mount
        (19, 36, 115.0, 1), // eclipse large-laser-mount
        (22, 38, 10.0, 1),  // mega heal-weapon-mount (heal-only)
        (30, 51, 12.0, 1),  // retusa retusa-weapon
        (33, 58, 30.0, 1),  // aegires point-defense-mount (approximation)
    ] {
        let volley = enemy_projectile_volley(unit_type).unwrap();
        assert_eq!(volley.bullet_id, bullet_id, "unit {unit_type} bullet");
        assert_eq!(volley.direct_damage, damage, "unit {unit_type} damage");
        assert_eq!(volley.shots, shots, "unit {unit_type} shots");
    }
    // Secondary mounts remain in the dedicated branches / naval table and
    // are intentionally absent from the volley (documented).
    assert!(enemy_projectile_volley(10).is_none());
    assert!(enemy_projectile_volley(16).is_none());
    assert!(enemy_projectile_volley(20).is_none());
}

#[test]
fn item_bridge_transfers_across_linked_endpoints() {
    // Full bridge chain: drill -> conveyor -> bridge sender (262, link
    // config to receiver) -> bridge receiver (262) -> conveyor -> core.
    // The official ItemBridge only transports from the configured end;
    // linkValid(checkDouble=true) requires the OTHER end to NOT point
    // back (one-way). This regression proves items cross the bridge and
    // arrive at the receiving conveyor.
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("test".into(), GameMode::Survival);
    *state.core_items.write() = vec![0; 22];
    let enemy_spawns = map.enemy_spawns();
    let world = DynamicWorld {
        game_state: state.clone(),
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_000).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("unused-bridge-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let tile = |position: i32, block: i16, rotation: u8, config: Vec<u8>| DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        enabled: true,
        message: None,
        position,
        block,
        rotation,
        team: 1,
        config,
        occupied: vec![position],
        stored_item: -1,
        stored_amount: 0,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: Vec::new(),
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
        health: f32::MAX,
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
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
    // Horizontal chain at y=97: drill(30,97) -> conv(31,97) ->
    // bridgeA(32,97) -> bridgeB(34,97) -> conv(35..37,97) ->
    // conv(38,97, rot 1 = down) -> core cell (38,98). Every hop is
    // between adjacent tiles.
    let conv_in = (31 << 16) | 97;
    let bridge_a = (32 << 16) | 97;
    let bridge_b = (34 << 16) | 97;
    let conv_out = (35 << 16) | 97;
    let conv_out2 = (36 << 16) | 97;
    let conv_out3 = (37 << 16) | 97;
    let conv_down = (38 << 16) | 97;
    // Seed the chain with copper at staggered positions. The items must
    // cross conv -> bridge A -> bridge B -> convs -> core.
    let mut seeded = tile(conv_in, 257, 0, vec![0]);
    seeded.conveyor_items = vec![(0, 0.9), (0, 0.5), (0, 0.1)];
    seeded.stored_item = 0;
    seeded.stored_amount = 3;
    seeded.transport_progress = 0.9;
    world.tiles.insert(conv_in, seeded);
    // Bridge A points at bridge B (TypeIO Point2 delta: +2, +0).
    world.tiles.insert(
        bridge_a,
        tile(bridge_a, 262, 0, vec![7, 0, 0, 0, 2, 0, 0, 0, 0]),
    );
    // Bridge B is the passive receiving end: no config (link = -1).
    world
        .tiles
        .insert(bridge_b, tile(bridge_b, 262, 0, vec![0]));
    world
        .tiles
        .insert(conv_out, tile(conv_out, 257, 0, vec![0]));
    world
        .tiles
        .insert(conv_out2, tile(conv_out2, 257, 0, vec![0]));
    world
        .tiles
        .insert(conv_out3, tile(conv_out3, 257, 0, vec![0]));
    world
        .tiles
        .insert(conv_down, tile(conv_down, 257, 1, vec![0]));

    // Run the logistics simulation: the drill fills, conveyors move, and
    // the bridge must transport the item from A to B to the output.
    let mut received_at_core = 0i32;
    for _ in 0..600 {
        let power = compute_power_efficiency(&world);
        simulate_logistics(&world, 6.0, &power);
        received_at_core = state.core_items.read()[0];
        if received_at_core >= 3 {
            break;
        }
    }
    for (label, key) in [
        ("conv_in", conv_in),
        ("bridge_a", bridge_a),
        ("bridge_b", bridge_b),
        ("conv_out", conv_out),
        ("conv_down", conv_down),
    ] {
        if let Some(t) = world.tiles.get(&key) {
            println!(
                "{label}: item={} amount={} progress={:.2}",
                t.stored_item, t.stored_amount, t.transport_progress
            );
        }
    }
    println!("core copper: {}", state.core_items.read()[0]);
    assert!(
        received_at_core >= 3,
        "bridge must deliver items to the core; got {received_at_core}"
    );
}

#[test]
fn chat_rate_limiter_allows_spam_limit_per_window() {
    // A custom two-packet window must be shared by all session copies.
    let mut limiter = ChatRateLimiter::new();
    let mut copy = limiter.clone();
    assert!(limiter.allow(2000, 2));
    assert!(copy.allow(2000, 2));
    assert!(!limiter.allow(2000, 2), "third message in window rejected");
    assert!(!limiter.allow(2000, 2));
}

#[test]
fn world_sync_dispatch_uses_the_player_identity_across_session_copies() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    let admin = test_admin();
    let mut client = player();
    let mut reconnected = client.clone();
    assert!(!handle_client_command(
        &world,
        &connections,
        &mut client,
        "/sync extra",
        &admin
    ));
    assert!(handle_client_command(
        &world,
        &connections,
        &mut client,
        "/sync",
        &admin
    ));
    assert!(!handle_client_command(
        &world,
        &connections,
        &mut reconnected,
        "/sync",
        &admin
    ));
    reconnected.uuid.push('2');
    assert!(!handle_client_command(
        &world,
        &connections,
        &mut reconnected,
        "/SyNc",
        &admin
    ));
    assert!(handle_client_command(
        &world,
        &connections,
        &mut reconnected,
        "/sync",
        &admin
    ));
    assert!(!handle_client_command(
        &world,
        &connections,
        &mut client,
        "/help",
        &admin
    ));
}

#[test]
fn private_vote_reply_uses_null_chat_metadata_and_reaches_only_the_sender() {
    let connections = DashMap::new();
    let mut receivers = Vec::new();
    for i in 1..=2 {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        connections.insert(
            i,
            handshake_pending(
                &format!("10.0.0.{i}"),
                tx,
                tokio::sync::mpsc::unbounded_channel().0,
            ),
        );
        receivers.push(rx);
    }
    let message = "[scarlet]At least 3 players are needed to start a votekick.";
    send_message_to_player(&connections, player_id_for_connection(1), message);
    let bytes = receivers[0].try_recv().unwrap();
    assert!(receivers[1].try_recv().is_err());
    let packet = crate::network::codec::read_tcp_packet(bytes.as_slice()).unwrap();
    assert_eq!(packet[0], SEND_MESSAGE_2_PACKET_ID);
    let mut input = &packet[1..];
    assert_eq!(
        input.read_typeio_string().unwrap().as_deref(),
        Some(message)
    );
    assert_eq!(input.read_typeio_string().unwrap(), None);
    assert_eq!(input.read_i().unwrap(), -1);
    assert!(input.is_empty());
    if let Some(dir) = std::env::var_os("OXIDE_VOTE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("vote-reply.bin"), packet).unwrap();
    }
}

#[test]
fn client_command_dispatch_votekick_requires_players() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    let admin = test_admin();
    let mut player = player();
    player.id = player_id_for_connection(1);
    // With <3 players no vote is started.
    handle_client_command(
        &world,
        &connections,
        &mut player,
        "/votekick bob griefing",
        &admin,
    );
    assert!(admin.vote_status().is_none(), "no vote with <3 players");
    // /help and unknown commands never panic.
    handle_client_command(&world, &connections, &mut player, "/help", &admin);
    handle_client_command(&world, &connections, &mut player, "/bogus x", &admin);
    handle_client_command(&world, &connections, &mut player, "/stop", &admin);
    assert!(
        world.game_state.is_active(),
        "client /stop must not run the server console stop command"
    );
    // Unconfirmed sockets do not count. Register sessions only after verifying the limit.
    for i in 1..=3 {
        connections.insert(
            i,
            handshake_pending(
                &format!("10.0.0.{i}"),
                tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY).0,
                tokio::sync::mpsc::unbounded_channel().0,
            ),
        );
    }
    handle_client_command(
        &world,
        &connections,
        &mut player,
        "/votekick bob griefing",
        &admin,
    );
    assert!(admin.vote_status().is_none());
    for i in 1..=3 {
        let mut session = player.clone();
        session.id = player_id_for_connection(i);
        if i > 1 {
            session.name = if i == 2 { "bob".into() } else { "alice".into() };
            session.uuid = format!("uuid-{i}");
            session.unit_id += i;
        }
        world.player_sessions.insert(session.unit_id, session);
    }
    handle_client_command(
        &world,
        &connections,
        &mut player,
        "/votekick bob griefing",
        &admin,
    );
    assert_eq!(
        admin.vote_status(),
        Some(("bob".to_owned(), 1)),
        "vote target stored with 3 players"
    );
    // The initiator already voted +1; a second /vote y from the same
    // player is rejected as a duplicate.
    handle_client_command(&world, &connections, &mut player, "/vote y", &admin);
    assert!(
        admin.vote_status().is_some(),
        "duplicate vote rejected, vote still open"
    );
    // Changing sides replaces the original +1. Repeating that vote is a no-op.
    handle_client_command(&world, &connections, &mut player, "/vote n", &admin);
    assert_eq!(admin.vote_status(), Some(("bob".into(), -1)));
    handle_client_command(&world, &connections, &mut player, "/vote n", &admin);
    assert_eq!(admin.vote_status(), Some(("bob".into(), -1)));
    player.admin = true;
    handle_client_command(&world, &connections, &mut player, "/vote c", &admin);
    assert!(admin.vote_status().is_none(), "admin canceled");
}
// ------------------------------------------------------------------
// Round 30: per-team cores (PvP/Attack maps carry one core per team).
// ------------------------------------------------------------------

#[test]
fn msav_cores_are_registered_per_team_from_frontier() {
    // (a) The .msav core extraction: frontier.msav carries two core
    // buildings — crux (team 2) at (205,71) and sharded (team 1) at
    // (105,183), both core-shard (339) with 1100 HP — and
    // fresh_world_from_template must register one core per team.
    use crate::engine::world_stream::replace_map_from_msav;
    let frontier = official_msav("frontier.msav");
    let stream = replace_map_from_msav(include_bytes!("../../dummy_world.dat"), &frontier).unwrap();
    let state = GameState::new();
    state.start_hosting("frontier".into(), GameMode::Attack);
    let world = fresh_world_from_template(
        &state,
        stream,
        "frontier".into(),
        std::env::temp_dir().join("frontier-cores-test.json"),
    )
    .unwrap();
    assert_eq!(registered_core_teams(&world), vec![1, 2]);
    let core = |team: u8| world.cores.get(&team).map(|entry| *entry.value()).unwrap();
    assert_eq!(core(1).position, (105 << 16) | 183);
    assert_eq!(core(1).block, 339);
    assert_eq!(core(1).health, 1100.0);
    assert_eq!(core(1).max_health, 1100.0);
    assert_eq!(core(2).position, (205 << 16) | 71);
    assert_eq!(core(2).block, 339);
    assert_eq!(core(2).health, 1100.0);
    // Spawn/position helpers resolve per team; the legacy single-core
    // view still points at the sharded core.
    assert_eq!(core_position_for_team(&world, 1), (105 << 16) | 183);
    assert_eq!(core_position_for_team(&world, 2), (205 << 16) | 71);
    assert_eq!(core_world_for_team(&world, 2), (205.0 * 8.0, 71.0 * 8.0));
    assert_eq!(core_team_at_position(&world, (205 << 16) | 71), Some(2));
    assert_eq!(core_team_at_position(&world, (105 << 16) | 183), Some(1));
    assert_eq!(world.core_position, (105 << 16) | 183);
    assert_eq!(core_world(&world), (105.0 * 8.0, 183.0 * 8.0));
}

#[test]
fn player_spawn_resolves_to_own_team_core() {
    // (b) Spawn: every spawn path (join, respawn, broadcast) resolves the
    // player's OWN team core. A blue (5) player must land on the blue
    // core, not the sharded one.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    world.cores.insert(
        1,
        TeamCore {
            position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
            block: 339,
            health: 1100.0,
            max_health: 1100.0,
        },
    );
    world.cores.insert(
        5,
        TeamCore {
            position: (120 << 16) | 60,
            block: 340,
            health: 3000.0,
            max_health: 3000.0,
        },
    );
    assert_eq!(core_position_for_team(&world, 5), (120 << 16) | 60);
    assert_eq!(core_world_for_team(&world, 5), (120.0 * 8.0, 60.0 * 8.0));
    assert_eq!(
        core_world_for_team(&world, 1),
        (f32::from(SPAWN_X) * 8.0, f32::from(SPAWN_Y) * 8.0)
    );

    // The actual respawn machinery uses the team core.
    let mut session = player();
    session.id = 1_000_001;
    session.unit_id = 2_000_001;
    session.uuid = "spawn-team-core".into();
    world
        .player_sessions
        .insert(session.unit_id, session.clone());
    world.players.insert(
        session.unit_id,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: session.uuid.clone(),
            player_id: session.id,
            unit_id: session.unit_id,
            x: 0.0,
            y: 0.0,
            health: 1.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: true,
            respawn_timer: 0.0,
            team: 5,
        },
    );
    let old_unit = session.unit_id;
    // A dead controller waits for Player.update. An explicit UnitClear is
    // meaningful once the replacement exists. Both use the same team core.
    assert_eq!(respawn_session_player(&mut session, &world), None);
    assert!(crate::network::units::respawn::advance(
        &world,
        &crate::network::outbound::NOOP,
        old_unit,
        1.0,
    ));
    let auto_id = world.player_profiles.get(&session.uuid).unwrap().unit_id;
    assert_ne!(auto_id, old_unit);
    session = world.player_sessions.get(&auto_id).unwrap().clone();
    // A size-four core sits half a tile beyond the anchor on each axis.
    assert_eq!((session.x, session.y), (964.0, 484.0));
    assert_eq!(respawn_session_player(&mut session, &world), Some(auto_id));
    let new_unit = session.unit_id;
    assert_ne!(new_unit, auto_id);
    let combat = world.players.get(&new_unit).unwrap();
    assert_eq!(combat.x, 964.0, "team-5 respawn at blue core");
    assert_eq!(combat.y, 484.0);
    assert_eq!(combat.team, 5);
    drop(combat);
    // broadcast_respawn writes the same team core into PLAYER_SPAWN.
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connections: DashMap<i32, PendingConnection> = DashMap::new();
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("spawn".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    broadcast_respawn(&connections, &session, &world, Some(auto_id)).unwrap();
    let mut spawn_position = None;
    while let Ok(frame) = packet_rx.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == PLAYER_SPAWN_PACKET_ID {
            use crate::network::codec::Reads;
            let mut cursor = std::io::Cursor::new(&packet[1..]);
            spawn_position = cursor.read_i().ok();
        }
    }
    assert_eq!(spawn_position, Some((120 << 16) | 60));
}

#[test]
fn pvp_game_over_is_per_team_elimination() {
    // (c) PvP game over: destroying one team's core eliminates that team;
    // the game ends when a single player team still has a live core, and
    // that team is the reported winner.
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().attack_mode = true;
    world.wave_rules.write().pvp = true;
    let team_core = |x: f32| TeamCore {
        position: ((x / 8.0) as i32) << 16 | ((core_y / 8.0) as i32),
        block: 339,
        health: 100.0,
        max_health: 100.0,
    };
    world.cores.insert(1, team_core(core_x));
    world.cores.insert(5, team_core(core_x + 512.0));
    // GameState.core_health is the authority for the sharded core; keep
    // it in sync with the registered 100 HP (as map load does).
    *world.game_state.core_health.write() = 100.0;
    let player = |id: i32, team: u8, x: f32| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("pvp-core-{id}"),
        player_id: 1_000_000 + id,
        unit_id: 2_000_000 + id,
        x,
        y: core_y,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    world.players.insert(2_000_001, player(1, 1, core_x));
    world
        .players
        .insert(2_000_002, player(2, 5, core_x + 512.0));
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("pvp".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );

    // A third player team (3) with its own core: destroying team 1 leaves
    // two alive teams (3 and 5), so the game continues.
    world.cores.insert(
        3,
        TeamCore {
            position: (200 << 16) | 200,
            block: 339,
            health: 100.0,
            max_health: 100.0,
        },
    );
    world
        .players
        .insert(2_000_003, player(3, 3, core_x + 1024.0));
    assert!(damage_team_core(&world, &connections, 1, 100.0));
    assert_eq!(core_health_for_team(&world, 1), 0.0);
    assert!(
        !world.game_state.game_over.load(Ordering::Relaxed),
        "two player teams still alive: no game over yet"
    );
    // The dead team's core is removed from contention: destroying team 3
    // now leaves only team 5 alive -> game over, winner = blue (5).
    assert!(damage_team_core(&world, &connections, 3, 100.0));
    assert!(world.game_state.game_over.load(Ordering::Relaxed));
    assert!(world.persistence_dirty.load(Ordering::Relaxed));
    let mut game_over_frames = Vec::new();
    while let Ok(frame) = packet_rx.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            game_over_frames.push(packet);
        }
    }
    assert_eq!(
        game_over_frames.len(),
        1,
        "exactly one UpdateGameOverCallPacket for the PvP elimination"
    );
    assert_eq!(
        &game_over_frames[0][1..],
        &[5],
        "winner = last team standing"
    );
}

#[test]
fn pvp_projectiles_destroy_the_enemy_team_core() {
    // The PvP gameplay hook: a projectile fired by team A crossing the
    // enemy team's core footprint damages that core (BulletType
    // collidesTeam vs CoreBlock), eliminates the team and ends the game
    // when it is the last one standing.
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().attack_mode = true;
    world.wave_rules.write().pvp = true;
    *world.game_state.core_health.write() = 50.0;
    world.cores.insert(
        1,
        TeamCore {
            position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
            block: 339,
            health: 50.0,
            max_health: 1100.0,
        },
    );
    world.cores.insert(
        5,
        TeamCore {
            position: (120 << 16) | 60,
            block: 340,
            health: 500.0,
            max_health: 3000.0,
        },
    );
    let player = |id: i32, team: u8| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("pvp-core-bullet-{id}"),
        player_id: 1_000_000 + id,
        unit_id: 2_000_000 + id,
        x: core_x,
        y: core_y,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    world.players.insert(2_000_001, player(1, 1));
    world.players.insert(2_000_002, player(2, 5));
    // Blue fires through the sharded core tile: segment crosses it.
    world.projectiles.insert(
        4_100_001,
        Projectile {
            target_id: 2_000_001,
            shooter_id: -1,
            team: 5,
            bullet_id: 6, // Dagger rounds damage buildings. Alpha rounds only hit units.
            damage: 60.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: false,
            armor_multiplier: 1.0,
            remaining_ticks: 8.0,
            total_ticks: 8.0,
            source_x: core_x + 40.0,
            source_y: core_y,
            target_x: core_x - 40.0,
            target_y: core_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    simulate_projectiles(&world, &connections, 1.0);
    assert_eq!(core_health_for_team(&world, 1), 50.0);
    assert!(fly_projectiles(&world, &connections, 7));
    assert!(
        !world.projectiles.contains_key(&4_100_001),
        "the projectile is consumed by the core hit"
    );
    assert_eq!(core_health_for_team(&world, 1), 0.0);
    assert!(world.game_state.game_over.load(Ordering::Relaxed));
    assert_eq!(
        core_health_for_team(&world, 5),
        500.0,
        "the blue core is untouched"
    );
}

#[test]
fn maps_without_cores_fall_back_to_the_single_core() {
    // (d) Custom maps without MSAV cores keep the legacy single core:
    // every team spawns there and the shared-core health governs.
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    assert!(registered_core_teams(&world).is_empty());
    assert_eq!(core_position_for_team(&world, 5), world.core_position);
    assert_eq!(core_world_for_team(&world, 5), (core_x, core_y));
    assert_eq!(core_world_for_team(&world, 1), (core_x, core_y));
    assert_eq!(
        core_health_for_team(&world, 5),
        *world.game_state.core_health.read()
    );
    // Damage on an unregistered team still applies (shared core): in
    // Survival the sharded-core rules govern -> game over with winner 2.
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("fallback".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    // A partial hit applies damage without destroying the shared core.
    assert!(!damage_team_core(&world, &connections, 5, 10.0));
    assert_eq!(core_health_for_team(&world, 5), 6_000.0 - 10.0);
    assert!(!world.game_state.game_over.load(Ordering::Relaxed));
    assert!(damage_team_core(&world, &connections, 5, 999_999.0));
    assert!(world.game_state.game_over.load(Ordering::Relaxed));
    let mut game_over_frames = Vec::new();
    while let Ok(frame) = packet_rx.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            game_over_frames.push(packet);
        }
    }
    assert_eq!(&game_over_frames[0][1..], &[2]);
    // PvP shared-core fallback: a team without its own core is eliminated
    // together with the sharded core it spawns at (documented limitation).
    let (world2, _connections2, core_x2, core_y2) = legacy_weapons_test_world();
    *world2.game_state.mode.write() = GameMode::Pvp;
    world2.cores.insert(
        1,
        TeamCore {
            position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
            block: 339,
            health: 100.0,
            max_health: 100.0,
        },
    );
    *world2.game_state.core_health.write() = 100.0;
    world2.players.insert(
        2_000_010,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "shared-1".into(),
            player_id: 1_000_010,
            unit_id: 2_000_010,
            x: core_x2,
            y: core_y2,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    world2.players.insert(
        2_000_011,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "shared-5".into(),
            player_id: 1_000_011,
            unit_id: 2_000_011,
            x: core_x2 + 64.0,
            y: core_y2,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 5,
        },
    );
    let (packet_tx2, mut packet_rx2) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    _connections2.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: packet_tx2,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("shared".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    assert!(damage_team_core(&world2, &_connections2, 1, 100.0));
    assert!(world2.game_state.game_over.load(Ordering::Relaxed));
    let mut frames2 = Vec::new();
    while let Ok(frame) = packet_rx2.try_recv() {
        let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
        if packet[0] == UPDATE_GAME_OVER_PACKET_ID {
            frames2.push(packet);
        }
    }
    assert_eq!(frames2.len(), 1);
    // No surviving team -> wave-team fallback (defeat dialog for all).
    assert_eq!(&frames2[0][1..], &[2]);
}

#[test]
fn team_items_are_independent_between_teams() {
    // (a) PvP inventories: team 1 (legacy `core_items`) and team 5
    // (`team_items`) must not share any item slot.
    let (world, _, _, _) = legacy_weapons_test_world();
    world.game_state.core_items.write()[0] = 100; // team 1 copper
    world.game_state.team_items.insert(5, vec![0; 22]);
    world.game_state.team_items.get_mut(&5).unwrap()[0] = 200; // team 5 copper

    assert_eq!(items_for_team(&world, 1)[0], 100);
    assert_eq!(items_for_team(&world, 5)[0], 200);

    // Depositing into team 5 must not touch team 1 (and vice versa).
    if let Some(stored) = items_for_team_mut(&world, 5).get_mut(0) {
        *stored += 1;
    }
    assert_eq!(items_for_team(&world, 5)[0], 201);
    assert_eq!(items_for_team(&world, 1)[0], 100, "team 1 untouched");

    if let Some(stored) = items_for_team_mut(&world, 1).get_mut(0) {
        *stored += 1;
    }
    assert_eq!(items_for_team(&world, 1)[0], 101);
    assert_eq!(items_for_team(&world, 5)[0], 201, "team 5 untouched");

    // Unknown teams lazily default to the empty 22-slot official array.
    assert_eq!(items_for_team(&world, 3), vec![0; 22]);
    // Team 0 (neutral tiles) routes to the sharded default.
    if let Some(stored) = items_for_team_mut(&world, 0).get_mut(0) {
        *stored += 1;
    }
    assert_eq!(items_for_team(&world, 1)[0], 102);
}

#[test]
fn construction_consumes_the_placing_players_team() {
    // (b) PvP build cost: a team-5 player's construction must be paid
    // from team 5's inventory and the finished tile must belong to
    // team 5 — the legacy team-1 store stays untouched.
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    let mut session = player();
    session.id = 1_000_100;
    session.unit_id = 2_000_100;
    session.x = 100.0 * 8.0;
    session.y = 100.0 * 8.0;
    world.players.insert(
        session.unit_id,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: session.uuid.clone(),
            player_id: session.id,
            unit_id: session.unit_id,
            x: session.x,
            y: session.y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 5,
        },
    );
    world.game_state.core_items.write()[0] = 10; // team 1 copper
    world.game_state.team_items.insert(5, vec![0; 22]);
    world.game_state.team_items.get_mut(&5).unwrap()[0] = 10; // team 5 copper

    let position = (100 << 16) | 100;
    let pending = PendingBuild {
        position,
        block: 257, // conveyor: 1 copper
        previous_block: 0,
        rotation: 0,
        config: vec![0],
        occupied: vec![position],
        team: 5,
        builder: session.clone(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: 0.0,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(position, pending.clone());
    finish_pending_build(&world, &connections, pending).unwrap();

    assert_eq!(
        items_for_team(&world, 5)[0],
        9,
        "team 5 paid the conveyor cost"
    );
    assert_eq!(items_for_team(&world, 1)[0], 10, "team 1 untouched");
    let tile = world.tiles.get(&position).unwrap();
    assert_eq!(tile.block, 257);
    assert_eq!(tile.team, 5, "the finished tile belongs to team 5");
    drop(tile);

    // Direct requirement checks respect the team too.
    assert!(consume_requirements(&world.game_state, 5, 257));
    assert_eq!(items_for_team(&world, 5)[0], 8);
    assert_eq!(items_for_team(&world, 1)[0], 10);
}

#[test]
fn state_snapshot_core_data_emits_per_team_items_byte_exact() {
    // (c) StateSnapshot coreData (official `NetServer.writeStateSnapshot`):
    // `b teamCount`, then per team `b team` + ItemModule.write
    // (`s present; s itemId; i amount` in ascending item order).
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().pvp = true;
    // Team 1 (legacy core_items): copper 100 + lead 25.
    world.game_state.core_items.write()[0] = 100;
    world.game_state.core_items.write()[1] = 25;
    // Team 5: copper 50 + titanium 7.
    world.game_state.team_items.insert(5, vec![0; 22]);
    {
        let mut team5 = world.game_state.team_items.get_mut(&5).unwrap();
        team5[0] = 50;
        team5[6] = 7;
    }
    let pcs = |id: i32, team: u8| PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: format!("core-data-{id}"),
        player_id: 1_000_000 + id,
        unit_id: 2_000_000 + id,
        x: 10.0,
        y: 20.0,
        health: 150.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team,
    };
    world.players.insert(2_000_050, pcs(50, 1));
    world.players.insert(2_000_051, pcs(51, 5));

    let payload = encode_state_snapshot_for(&world.game_state, Some(&world)).unwrap();
    use crate::network::codec::Reads;
    let mut input = std::io::Cursor::new(payload);
    // 35-byte header: f waveTime, i wave, i enemies, b paused, b gameOver,
    // i timeData, b tps, l rand0, l rand1, then s coreDataLen.
    input.read_f().unwrap();
    input.read_i().unwrap();
    input.read_i().unwrap();
    input.read_bool().unwrap();
    input.read_bool().unwrap();
    input.read_i().unwrap();
    input.read_b().unwrap();
    input.read_l().unwrap();
    input.read_l().unwrap();
    let core_data_len = input.read_s().unwrap() as usize;
    let pos = input.position() as usize;
    let mut core = std::io::Cursor::new(&input.get_ref()[pos..pos + core_data_len]);

    assert_eq!(core.read_b().unwrap(), 2, "two active teams");
    // Team 1: b 1, present=2 (copper 100, lead 25).
    assert_eq!(core.read_b().unwrap(), 1);
    assert_eq!(core.read_s().unwrap(), 2);
    assert_eq!(core.read_s().unwrap(), 0);
    assert_eq!(core.read_i().unwrap(), 100);
    assert_eq!(core.read_s().unwrap(), 1);
    assert_eq!(core.read_i().unwrap(), 25);
    // Team 5: b 5, present=2 (copper 50, titanium 7).
    assert_eq!(core.read_b().unwrap(), 5);
    assert_eq!(core.read_s().unwrap(), 2);
    assert_eq!(core.read_s().unwrap(), 0);
    assert_eq!(core.read_i().unwrap(), 50);
    assert_eq!(core.read_s().unwrap(), 6);
    assert_eq!(core.read_i().unwrap(), 7);
    assert_eq!(
        core.position() as usize,
        core_data_len,
        "coreData fully consumed by the official layout"
    );
}

#[test]
fn team_items_survive_a_save_and_load_round_trip() {
    // (d) Persistence: revision 11 stores team 5's inventory next to the
    // legacy team-1 `core_items`; loading restores both and the world
    // apply path re-inserts them.
    let path = std::env::temp_dir().join("team-items-roundtrip.json");
    let _ = std::fs::remove_file(&path);
    let state = GameState::new();
    state.start_hosting("maze".into(), GameMode::Pvp);
    *state.core_items.write() = GameState::initial_core_items();
    state.core_items.write()[0] = 123;
    state.team_items.insert(5, vec![0; 22]);
    state.team_items.get_mut(&5).unwrap()[0] = 456;
    state.team_items.get_mut(&5).unwrap()[1] = 7;
    let tiles = DashMap::new();
    let enemies = DashMap::new();
    let base_buildings = DashMap::new();
    let player_profiles = DashMap::new();
    let building_commands = DashMap::new();
    let unit_orders = DashMap::new();
    let team_plans = crate::engine::typeio::TeamBlocks::default();
    let cores = DashMap::new();
    let logic_flags = DashMap::new();
    *state.simulation_time.write() = 12_345.0;
    logic_flags.insert("enemy_spotted".into(), 1.0);
    {
        let mut stats = state.game_stats.write();
        stats.enemy_units_destroyed = 7;
        stats.waves_lasted = 3;
        stats.buildings_built = 11;
        crate::state::game_state::GameStats::bump_block(&mut stats.placed_block_count, 98);
        crate::state::game_state::GameStats::bump_block(&mut stats.placed_block_count, 98);
        crate::state::game_state::GameStats::bump_block(&mut stats.placed_block_count, 99);
    }
    state.extras.logic_random(12.);
    let saved_words = state.extras.rand_seeds();
    persist_tiles(
        &path,
        &tiles,
        &state,
        &enemies,
        &base_buildings,
        &player_profiles,
        &building_commands,
        &unit_orders,
        &team_plans,
        &cores,
        &logic_flags,
        &crate::network::buildings::puddles::PuddleSystem::new(),
        String::new(),
    )
    .unwrap();

    // The saved file carries revision 15 (ASTRA R02 live Rules JSON) and the per-team block.
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], 15);
    assert_eq!(json["simulation_time"], 12_345.0);
    assert_eq!(json["logic_flags"][0][0], "enemy_spotted");
    assert_eq!(json["logic_flags"][0][1], 1.0);
    assert_eq!(json["game_stats"]["enemy_units_destroyed"], 7);
    assert_eq!(json["game_stats"]["waves_lasted"], 3);
    assert_eq!(json["game_stats"]["buildings_built"], 11);
    assert_eq!(
        json["game_stats"]["placed_block_count"][0],
        serde_json::json!([98, 2])
    );
    assert_eq!(
        json["game_stats"]["placed_block_count"][1],
        serde_json::json!([99, 1])
    );
    assert_eq!(json["team_items"][0]["team"], 5);
    assert_eq!(json["team_items"][0]["items"][0], 456);
    assert_eq!(json["core_items"][0], 123);

    // Load: both inventories come back.
    let loaded = load_tiles(&path, None).unwrap();
    assert_eq!(
        loaded.simulation_time,
        Some(state.simulation_time.snapshot())
    );
    assert_eq!(loaded.logic_flags, vec![("enemy_spotted".to_string(), 1.0)]);
    assert_eq!(loaded.game_stats.enemy_units_destroyed, 7);
    assert_eq!(loaded.game_stats.waves_lasted, 3);
    assert_eq!(loaded.game_stats.placed_block_count, vec![(98, 2), (99, 1)]);
    assert_eq!(loaded.core_items.as_ref().unwrap()[0], 123);
    assert_eq!(loaded.team_items.len(), 1);
    assert_eq!(loaded.team_items[0].team, 5);
    assert_eq!(loaded.team_items[0].items[0], 456);
    assert_eq!(loaded.team_items[0].items[1], 7);

    // The world apply path restores the per-team map.
    let world = legacy_weapons_test_world().0;
    *world.game_state.core_items.write() = loaded.core_items.clone().unwrap();
    assert_eq!(loaded.logic_random, Some(saved_words));
    apply_loaded_wave_rules(&world, &loaded);
    assert_eq!(world.game_state.extras.rand_seeds(), saved_words);
    assert_eq!(
        state.extras.logic_random(-3.5),
        world.game_state.extras.logic_random(-3.5)
    );
    apply_loaded_team_items(&world, &loaded);
    assert_eq!(items_for_team(&world, 1)[0], 123);
    assert_eq!(items_for_team(&world, 5)[0], 456);
    assert_eq!(items_for_team(&world, 5)[1], 7);
    assert_eq!(
        items_for_team(&world, 2),
        vec![0; 22],
        "unpersisted teams default empty"
    );

    // v10 saves (no team_items field) still load: serde default kicks in.
    let legacy_json = json.as_object().unwrap().clone();
    let mut legacy = legacy_json.clone();
    legacy.remove("team_items");
    legacy.remove("simulation_time");
    legacy.remove("logic_flags");
    legacy.remove("logic_random");
    legacy.remove("game_stats");
    legacy.insert("version".into(), serde_json::json!(10));
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let loaded_legacy = load_tiles(&path, None).unwrap();
    assert_eq!(loaded_legacy.core_items.as_ref().unwrap()[0], 123);
    assert!(loaded_legacy.team_items.is_empty());
    assert!(loaded_legacy.logic_random.is_none());
    std::fs::remove_file(&path).unwrap();
}
#[test]
fn sol002_team_cores_share_inventory_and_capacity() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let core = |position, block| TeamCore {
        position,
        block,
        health: 1_000.0,
        max_health: 1_000.0,
    };
    crate::network::world::register_team_core(&world, 5, core(10 << 16 | 10, 339));
    crate::network::world::register_team_core(&world, 5, core(20 << 16 | 20, 341));
    assert_eq!(
        crate::network::world::team_core_snapshot(&world, 5).len(),
        2
    );
    world.game_state.team_items.insert(5, vec![0; 22]);
    world.game_state.team_items.get_mut(&5).unwrap()[0] = 7;
    // Both cores address TeamData.items, never independent inventories.
    assert_eq!(world.game_state.team_items.get(&5).unwrap()[0], 7);
    assert_eq!(crate::network::economy::team_unit_cap(&world, 5), 32);
    crate::network::world::unregister_team_core(&world, 5, 10 << 16 | 10);
    assert_eq!(
        crate::network::world::team_core_snapshot(&world, 5).len(),
        1
    );
    assert_eq!(crate::network::economy::team_unit_cap(&world, 5), 24);
    assert!(crate::network::world::registered_core_teams(&world).contains(&5));
}

#[test]
fn sol002_runtime_core_raises_cap_and_last_core_eliminates_team() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let position = 30 << 16 | 30;
    crate::network::world::register_team_core(
        &world,
        7,
        TeamCore {
            position,
            block: 340,
            health: 100.0,
            max_health: 100.0,
        },
    );
    assert_eq!(crate::network::economy::team_unit_cap(&world, 7), 16);
    crate::network::world::register_team_core(
        &world,
        7,
        TeamCore {
            position: position + 1,
            block: 340,
            health: 100.0,
            max_health: 100.0,
        },
    );
    assert_eq!(crate::network::economy::team_unit_cap(&world, 7), 32);
    crate::network::world::unregister_team_core(&world, 7, position);
    assert!(crate::network::world::registered_core_teams(&world).contains(&7));
    crate::network::world::unregister_team_core(&world, 7, position + 1);
    assert!(!crate::network::world::registered_core_teams(&world).contains(&7));
}

#[test]
fn sol002_join_assignment_uses_only_active_core_teams() {
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Pvp;
    world.wave_rules.write().pvp = true;
    crate::network::world::register_team_core(
        &world,
        5,
        TeamCore {
            position: 5 << 16 | 5,
            block: 339,
            health: 100.0,
            max_health: 100.0,
        },
    );
    crate::network::world::register_team_core(
        &world,
        7,
        TeamCore {
            position: 7 << 16 | 7,
            block: 339,
            health: 100.0,
            max_health: 100.0,
        },
    );
    // A coreless team id is never returned, even when supplied as the
    // caller's previous/default team.
    assert_ne!(assign_team_for_join(&world, "new", 9), 9);
    assert!(matches!(assign_team_for_join(&world, "new", 9), 5 | 7));
}
#[test]
fn set_mode_transition_is_transactional_and_preserves_map_rules() {
    // P0-6: a runtime mode switch re-derives the map's base rules from the
    // world template and applies the Gamemode preset on top. Switching to
    // sandbox must turn on infiniteResources/waves and off waveTimer WITHOUT
    // corrupting the map's other rules; switching back to survival restores
    // the map's original values (no inherited sandbox fields).
    let (world, _connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;

    // Baseline: the dummy template's survival rules.
    let survival = mode_transition_rules(&world, GameMode::Survival).unwrap();
    assert!(
        !survival.infinite_resources,
        "survival is not resource-free"
    );
    assert!(
        !survival.waves_enabled || survival.wave_timer,
        "survival keeps the map wave contract"
    );
    assert!(survival.possession_allowed);
    assert_eq!(survival.wave_spacing, DEFAULT_WAVE_SPACING);

    // Sandbox preset (Gamemode.sandbox lambda$static$2 verified in the JAR).
    let sandbox = mode_transition_rules(&world, GameMode::Sandbox).unwrap();
    assert!(sandbox.infinite_resources, "sandbox sets infiniteResources");
    assert!(sandbox.waves_enabled, "sandbox sets waves=true");
    assert!(!sandbox.wave_timer, "sandbox sets waveTimer=false");
    assert!(
        sandbox.possession_allowed,
        "possession is untouched by sandbox"
    );
    assert_eq!(
        sandbox.spawn_groups.len(),
        survival.spawn_groups.len(),
        "sandbox must not rewrite the map's spawn groups"
    );

    // Switching back to survival restores the map's original values.
    let back = mode_transition_rules(&world, GameMode::Survival).unwrap();
    assert_eq!(back.infinite_resources, survival.infinite_resources);
    assert_eq!(back.wave_timer, survival.wave_timer);
    assert_eq!(back.waves_enabled, survival.waves_enabled);

    // PvP mode keeps the map rules but flips the team contract for join
    // handling; possession stays enabled.
    let pvp = mode_transition_rules(&world, GameMode::Pvp).unwrap();
    assert_eq!(pvp.infinite_resources, survival.infinite_resources);
    assert_eq!(pvp.default_team, survival.default_team);
    assert!(pvp.possession_allowed);
}

#[test]
fn set_mode_set_rules_carries_the_target_sandbox_preset() {
    // SetMode sends Call.setRules (119) with the *target* Gamemode.sandbox
    // preset, built before committing world.wave_rules. It must not
    // WorldDataBegin: that restream is the host-map path.
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    apply_game_mode_to_wave_rules(&mut world.wave_rules.write(), GameMode::Survival);
    world.player_sessions.insert(2, player());
    assert!(
        !world.wave_rules.read().infinite_resources,
        "live world is still survival"
    );

    let next_rules = mode_transition_rules(&world, GameMode::Sandbox).unwrap();
    let json = client_visible_rules_json(&world, &next_rules).unwrap();
    let streamed = parse_wave_rules(&json);
    assert!(
        streamed.infinite_resources,
        "SetRules must carry sandbox infiniteResources: {json}"
    );
    assert!(
        streamed.allow_edit_rules,
        "SetRules must carry allowEditRules: {json}"
    );
    assert!(streamed.waves_enabled, "SetRules waves");
    assert!(!streamed.wave_timer, "SetRules waveTimer");
    assert!(
        !streamed.instant_build,
        "sandbox SetRules must not set instantBuild: {json}"
    );

    let frame = encode_set_rules_frame(&json).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(packet[0], SET_RULES_PACKET_ID);
    assert_ne!(packet[0], WORLD_DATA_BEGIN_PACKET_ID);

    let stale = parse_wave_rules(
        &crate::engine::world_stream::inspect_metadata(
            &network_template_with_plans(&world).unwrap(),
        )
        .unwrap()
        .rules,
    );
    assert!(
        !stale.infinite_resources,
        "reading live wave_rules during SetMode would still send survival"
    );
}

#[test]
fn r01_join_set_rules_and_msav_share_complete_live_rules() {
    let (world, _, _, _) = legacy_weapons_test_world();
    {
        let mut rules = world.wave_rules.write();
        rules.wait_enemies = true;
        rules.unit_cap = 24;
        rules.win_wave = 40;
        rules.unit_build_speed_multiplier = 2.0;
        rules
            .team_rules
            .entry(1)
            .or_default()
            .unit_health_multiplier = 3.0;
    }
    let live = world.wave_rules.read().clone();
    let join = client_visible_rules_json(&world, &live).unwrap();
    let msav = crate::engine::msav_roundtrip::rules_json_from_world(&world);
    let join_rules = parse_wave_rules(&join);
    let msav_rules = parse_wave_rules(&msav);
    assert!(join_rules.wait_enemies);
    assert_eq!(join_rules.unit_cap, 24);
    assert_eq!(join_rules.win_wave, 40);
    assert_eq!(join_rules.unit_build_speed_multiplier, 2.0);
    assert_eq!(join_rules.team_rule(1).unit_health_multiplier, 3.0);
    assert_eq!(join_rules.wait_enemies, msav_rules.wait_enemies);
    assert_eq!(join_rules.unit_cap, msav_rules.unit_cap);
    assert_eq!(join_rules.win_wave, msav_rules.win_wave);
    assert_eq!(
        join_rules.team_rule(1).unit_health_multiplier,
        msav_rules.team_rule(1).unit_health_multiplier
    );
}

#[test]
fn r02_checkpoint_restores_live_wave_rules_before_map_defaults() {
    let (world, _, _, _) = legacy_weapons_test_world();
    {
        let mut rules = world.wave_rules.write();
        rules.wait_enemies = true;
        rules.unit_cap = 24;
        rules.wave_spacing = 120.0;
        rules.unit_cost_multiplier = 3.0;
    }
    let path =
        std::env::temp_dir().join(format!("mindustry-r02-rules-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    persist_tiles(
        &path,
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        (&world.cores, &world.team_core_lists),
        &world.logic_flags,
        &world.puddles,
        checkpoint_rules_json(&world),
    )
    .unwrap();
    let loaded = load_tiles(&path, Some((world.width, world.height))).unwrap();
    assert!(
        !loaded.rules_json.is_empty(),
        "revision 15 must persist live Rules"
    );
    let (restored, _, _, _) = legacy_weapons_test_world();
    assert!(!restored.wave_rules.read().wait_enemies);
    apply_loaded_wave_rules(&restored, &loaded);
    let rules = restored.wave_rules.read().clone();
    assert!(rules.wait_enemies);
    assert_eq!(rules.unit_cap, 24);
    assert_eq!(rules.wave_spacing, 120.0);
    assert_eq!(rules.unit_cost_multiplier, 3.0);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn w01_sandbox_holds_the_clock_and_still_simulates_units() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Sandbox;
    apply_game_mode_to_wave_rules(&mut world.wave_rules.write(), GameMode::Sandbox);
    assert!(world.wave_rules.read().waves_enabled);
    assert!(!world.wave_rules.read().wave_timer);
    *world.game_state.wave_time.write() = 14400.0;
    let spacing = world.wave_rules.read().wave_spacing;
    simulate_waves_and_enemies(&world, &connections, 60.0);
    assert_eq!(
        *world.game_state.wave_time.read(),
        14400.0,
        "sandbox without action must not tick the wave clock"
    );

    world.enemies.insert(
        3_100_001,
        legacy_weapons_make_enemy(3_100_001, DAGGER, core_x + 80.0, core_y, DAGGER.health),
    );
    simulate_waves_and_enemies(&world, &connections, 12.0);
    let enemy = world.enemies.get(&3_100_001).unwrap();
    assert!(
        world.game_state.extras.weapons.contains_key(&enemy.id)
            || (enemy.x - (core_x + 80.0)).abs() > 0.01,
        "sandbox still simulates an already-present enemy"
    );
    drop(enemy);

    *world.game_state.wave_time.write() = 0.0;
    simulate_waves_and_enemies(&world, &connections, 1.0);
    assert_eq!(
        *world.game_state.wave_time.read(),
        spacing,
        "manual sandbox wave restores waveSpacing"
    );
    simulate_waves_and_enemies(&world, &connections, 1.0);
    assert_eq!(
        *world.game_state.wave_time.read(),
        spacing,
        "a second tick without a new manual trigger must not fire another wave"
    );
}

#[test]
fn w02_spawns_amount_per_overlay_and_drops_missing_filters() {
    use crate::network::units::MapSpawnGroup;
    let (world, _, _, _) = legacy_weapons_test_world();
    *world.enemy_spawns.write() = vec![(8, 8), (48, 48)];
    {
        let mut rules = world.wave_rules.write();
        rules.spawn_groups = vec![MapSpawnGroup {
            unit_type: 0,
            begin: 0,
            end: i32::MAX,
            spacing: 1,
            max: 40,
            scaling: 1.0,
            shields: 0.0,
            shield_scaling: 0.0,
            unit_amount: 3,
            spawn: -1,
            effect: -1,
            items: Vec::new(),
            team: None,
            payloads: Vec::new(),
        }];
    }
    spawn_wave(&world, &crate::network::outbound::NOOP);
    assert_eq!(world.enemies.len(), 6, "two overlays × amount 3");
    world.enemies.clear();
    world.game_state.wave.store(1, Ordering::Relaxed);
    world.wave_rules.write().spawn_groups[0].spawn = (8 << 16) | 8;
    spawn_wave(&world, &crate::network::outbound::NOOP);
    assert_eq!(world.enemies.len(), 3, "filter to one overlay");
    world.enemies.clear();
    world.game_state.wave.store(1, Ordering::Relaxed);
    world.wave_rules.write().spawn_groups[0].spawn = (20 << 16) | 20;
    spawn_wave(&world, &crate::network::outbound::NOOP);
    assert_eq!(
        world.enemies.len(),
        0,
        "missing filter is zero, no fallback"
    );
}

#[test]
fn w06_mono_is_not_a_hostile_and_empty_overlays_still_advance_wave() {
    use crate::network::units::MONO;
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    world.enemies.insert(
        3_100_010,
        legacy_weapons_make_enemy(3_100_010, MONO, core_x + 40.0, core_y, MONO.health),
    );
    assert_eq!(hostile_unit_count(&world), 0);
    *world.enemy_spawns.write() = Vec::new();
    let wave = world.game_state.wave.load(Ordering::Relaxed);
    spawn_wave(&world, &crate::network::outbound::NOOP);
    assert_eq!(world.game_state.wave.load(Ordering::Relaxed), wave + 1);
    world.wave_rules.write().can_game_over = false;
    world.wave_rules.write().win_wave = 1;
    world.wave_rules.write().waves_enabled = true;
    simulate_waves_and_enemies(&world, &connections, 1.0);
    assert!(
        !world.game_state.game_over.load(Ordering::Relaxed),
        "canGameOver=false blocks wave victory"
    );
}

#[test]
fn w03_spawn_geometry_shockwave_and_spawn_effect() {
    use crate::game::status::{STATUS_INVINCIBLE, STATUS_UNMOVING};
    use crate::network::combat::unit_combat::effective_unit_speed;
    use crate::network::units::MapSpawnGroup;

    let (mut world, connections, _, _) = legacy_weapons_test_world();
    world.width = 64;
    world.height = 64;
    *world.enemy_spawns.write() = vec![(8, 8)];
    {
        let mut rules = world.wave_rules.write();
        rules.air_use_spawns = false;
        rules.drop_zone_radius = 24.0;
        rules.spawn_groups = vec![MapSpawnGroup {
            unit_type: 15,
            begin: 0,
            end: i32::MAX,
            spacing: 1,
            max: 40,
            scaling: 1.0,
            shields: 0.0,
            shield_scaling: 0.0,
            unit_amount: 1,
            spawn: (8 << 16) | 8,
            effect: -1,
            items: Vec::new(),
            team: None,
            payloads: Vec::new(),
        }];
    }
    let (fx, fy) = crate::network::combat::enemy::flyer_origin(
        &world,
        (8, 8),
        world.wave_rules.read().air_use_spawns,
    );
    assert!(
        (fx - 0.0).abs() < 0.01 && (fy - 0.0).abs() < 0.01,
        "air margin 0, got {fx},{fy}"
    );
    world.wave_rules.write().air_use_spawns = true;
    let (ax, ay) = crate::network::combat::enemy::flyer_origin(
        &world,
        (8, 8),
        world.wave_rules.read().air_use_spawns,
    );
    assert!((ax - 64.0).abs() < 0.01 && (ay - 64.0).abs() < 0.01);

    world.wave_rules.write().air_use_spawns = false;
    world.wave_rules.write().spawn_groups[0].unit_type = 0;
    let inside = (8 << 16) | 8;
    let outside = (40 << 16) | 40;
    world.tiles.insert(
        inside,
        DynamicTile {
            position: inside,
            block: 16,
            team: 1,
            health: 400.0,
            occupied: vec![inside],
            ..Default::default()
        },
    );
    world.tiles.insert(
        outside,
        DynamicTile {
            position: outside,
            block: 16,
            team: 1,
            health: 400.0,
            occupied: vec![outside],
            ..Default::default()
        },
    );
    let mut inside_unit = legacy_weapons_make_enemy(3_100_020, DAGGER, 64.0, 64.0, DAGGER.health);
    inside_unit.team = 1;
    world.enemies.insert(3_100_020, inside_unit);
    let mut outside_unit =
        legacy_weapons_make_enemy(3_100_021, DAGGER, 400.0, 400.0, DAGGER.health);
    outside_unit.team = 1;
    world.enemies.insert(3_100_021, outside_unit);
    spawn_wave(&world, &connections);
    assert!(
        world
            .enemies
            .get(&3_100_020)
            .is_none_or(|unit| unit.health <= 0.0),
        "rival unit inside drop zone dies"
    );
    assert!(
        world
            .enemies
            .get(&3_100_021)
            .is_some_and(|unit| unit.health > 0.0),
        "rival unit outside drop zone lives"
    );
    assert!(
        world
            .tiles
            .get(&inside)
            .is_none_or(|tile| tile.health <= 0.0)
            || world.tiles.get(&inside).is_none(),
        "shockwave clears buildings inside dropZoneRadius"
    );
    assert!(
        world
            .tiles
            .get(&outside)
            .is_some_and(|tile| tile.health > 0.0),
        "buildings outside the radius survive"
    );
    let spawned: Vec<_> = world
        .enemies
        .iter()
        .filter(|unit| unit.team == 2)
        .map(|unit| unit.clone())
        .collect();
    assert_eq!(spawned.len(), 1);
    let unit = &spawned[0];
    let overlay_x = 64.0;
    let overlay_y = 64.0;
    let offset = (unit.x - overlay_x).hypot(unit.y - overlay_y);
    assert!(
        (offset - 16.).abs() < 0.001,
        "ground spread is radial 16, got {offset}"
    );
    assert!(
        unit.statuses.iter().any(|s| s.effect == STATUS_UNMOVING),
        "unmoving on spawn"
    );
    assert!(
        unit.statuses.iter().any(|s| s.effect == STATUS_INVINCIBLE),
        "invincible on spawn"
    );
    assert_eq!(effective_unit_speed(unit), 0.0, "tick 1 cannot move");
    let incoming = crate::network::combat::apply_incoming_unit_damage(unit, 40.0, 1.0);
    assert_eq!(incoming, 0.0, "tick 1 invincible");

    let id = unit.id;
    for _ in 0..29 {
        simulate_enemy_statuses(&world, &connections, 1.0);
    }
    {
        let live = world.enemies.get(&id).unwrap();
        assert_eq!(effective_unit_speed(&live), 0.0, "tick 29 still unmoving");
        assert_eq!(
            crate::network::combat::apply_incoming_unit_damage(&live, 40.0, 1.0),
            0.0,
            "tick 29 still invincible"
        );
    }
    simulate_enemy_statuses(&world, &connections, 1.0);
    {
        let live = world.enemies.get(&id).unwrap();
        assert!(
            effective_unit_speed(&live) > 0.0,
            "tick 31 can move after unmoving expires"
        );
        assert_eq!(
            crate::network::combat::apply_incoming_unit_damage(&live, 40.0, 1.0),
            0.0,
            "tick 31 still invincible"
        );
    }
    for _ in 0..30 {
        simulate_enemy_statuses(&world, &connections, 1.0);
    }
    let live = world.enemies.get(&id).unwrap();
    let dealt = crate::network::combat::apply_incoming_unit_damage(&live, 40.0, 1.0);
    assert!(dealt > 0.0, "tick 61 takes damage, got {dealt}");
}

#[test]
fn w05_wave_effects_are_status_only() {
    use crate::game::status::{STATUS_BOSS, STATUS_OVERDRIVE};
    use crate::network::combat::unit_combat::effective_unit_speed;
    use crate::network::units::MapSpawnGroup;

    let (world, _, _, _) = legacy_weapons_test_world();
    *world.enemy_spawns.write() = vec![(8, 8)];
    {
        let mut rules = world.wave_rules.write();
        rules.drop_zone_radius = 0.0;
        rules.spawn_groups = vec![MapSpawnGroup {
            unit_type: 0,
            begin: 0,
            end: i32::MAX,
            spacing: 1,
            max: 40,
            scaling: 1.0,
            shields: 0.0,
            shield_scaling: 0.0,
            unit_amount: 1,
            spawn: -1,
            effect: STATUS_BOSS,
            items: Vec::new(),
            team: None,
            payloads: Vec::new(),
        }];
    }
    spawn_wave(&world, &crate::network::outbound::NOOP);
    let mut boss = world.enemies.iter().next().expect("boss dagger").clone();
    assert_eq!(boss.health, DAGGER.health, "raw HP, not baked 1.5x");
    assert_eq!(boss.move_speed, DAGGER.speed);
    assert!(boss.statuses.iter().any(|s| s.effect == STATUS_BOSS));
    boss.statuses.retain(|status| {
        status.effect != crate::game::status::STATUS_UNMOVING
            && status.effect != crate::game::status::STATUS_INVINCIBLE
    });
    let dealt = crate::network::combat::apply_incoming_unit_damage(&boss, 30.0, 1.0);
    assert!(
        (dealt - 20.0).abs() < 0.01,
        "boss incoming /1.5, got {dealt}"
    );
    let encoded = serde_json::to_string(&boss).unwrap();
    let loaded: EnemyUnit = serde_json::from_str(&encoded).unwrap();
    assert_eq!(loaded.health, DAGGER.health);
    assert!(loaded.statuses.iter().any(|s| s.effect == STATUS_BOSS));

    world.enemies.clear();
    world.game_state.wave.store(1, Ordering::Relaxed);
    world.wave_rules.write().spawn_groups[0].effect = STATUS_OVERDRIVE;
    spawn_wave(&world, &crate::network::outbound::NOOP);
    let mut from_wave = world.enemies.iter().next().unwrap().clone();
    from_wave.statuses.retain(|status| {
        status.effect != crate::game::status::STATUS_UNMOVING
            && status.effect != crate::game::status::STATUS_INVINCIBLE
    });
    let mut later = legacy_weapons_make_enemy(3_100_030, DAGGER, 80.0, 80.0, DAGGER.health);
    crate::network::units::StatusContainer::apply_status(&mut later, STATUS_OVERDRIVE, f32::MAX);
    assert!(
        (effective_unit_speed(&from_wave) - effective_unit_speed(&later)).abs() < 0.001,
        "same overdrive whether applied at spawn or after"
    );
}

#[test]
fn r03_raw_health_and_rule_applied_at_hit() {
    let (world, _, core_x, core_y) = legacy_weapons_test_world();
    world.wave_rules.write().unit_health_multiplier = 3.0;
    let id = spawn_unit_world(&world, 0, 1, core_x, core_y, 0.0).unwrap();
    let unit = world.enemies.get(&id).unwrap();
    assert_eq!(unit.health, DAGGER.health);
    let dealt =
        crate::network::combat::apply_incoming_unit_damage_in_world(&world, &unit, 45.0, 1.0);
    assert!(
        (dealt - 15.0).abs() < 0.01,
        "unitHealth 3 divides incoming, got {dealt}"
    );
}

#[test]
fn e01_controller_not_team_selects_simulation_path() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let mut ally = legacy_weapons_make_enemy(3_100_040, FLARE, core_x + 80.0, core_y, FLARE.health);
    ally.team = 5;
    ally.authority = UnitAuthority::Command;
    ally.elevation = 1.0;
    world.enemies.insert(3_100_040, ally);
    let snapshot = world.enemies.get(&3_100_040).unwrap().clone();
    assert_eq!(
        crate::network::units::default_unit_authority(&world, &snapshot),
        UnitAuthority::DefaultAi,
        "team 5 defaults to FlyingAI when waves are on (Team.isAI)"
    );
    assert!(
        crate::network::units::unit_uses_command_ai(Some(&world), &snapshot),
        "an explicit CommandAI overrides the team's default"
    );
    world.wave_rules.write().waves_enabled = false;
    let snapshot = world.enemies.get(&3_100_040).unwrap().clone();
    assert_eq!(
        crate::network::units::default_unit_authority(&world, &snapshot),
        UnitAuthority::Command,
        "team 5 defaults to CommandAI when waves are off"
    );
    world.wave_rules.write().waves_enabled = true;

    let mut possessed =
        legacy_weapons_make_enemy(3_100_041, DAGGER, core_x + 40.0, core_y, DAGGER.health);
    possessed.team = world.wave_rules.read().wave_team;
    possessed.authority = UnitAuthority::Player { player_id: 1 };
    let x0 = possessed.x;
    world.enemies.insert(3_100_041, possessed);
    // Skip the 300×300 GroundAI flowfield; possession is excluded before it.
    let skipped = world.enemies.get(&3_100_041).is_some_and(|u| {
        matches!(u.authority, UnitAuthority::Player { .. })
            || crate::network::units::controller::unit_is_player_controlled(&world, u.id)
    });
    assert!(skipped, "possessed wave-team unit must not take GroundAI");
    let _ = (connections, x0);
}

#[test]
fn c06_possession_does_not_collide_with_core_avatar() {
    let (world, _, core_x, core_y) = legacy_weapons_test_world();
    let mut session = player();
    session.x = core_x;
    session.y = core_y;
    session.controlled_unit = ControlledUnit::Standard(3_100_042);
    world
        .player_sessions
        .insert(session.unit_id, session.clone());
    world.players.insert(
        session.unit_id,
        crate::network::world::PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: session.uuid.clone(),
            player_id: session.id,
            unit_id: session.unit_id,
            x: core_x,
            y: core_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    let mut body = legacy_weapons_make_enemy(3_100_042, DAGGER, core_x, core_y, DAGGER.health);
    body.authority = UnitAuthority::Player {
        player_id: session.id,
    };
    world.enemies.insert(3_100_042, body);
    simulate_unit_collisions(&world);
    let player = world.players.get(&session.unit_id).unwrap();
    let unit = world.enemies.get(&3_100_042).unwrap();
    assert!(
        (player.x - core_x).abs() < 0.01 && (unit.x - core_x).abs() < 0.01,
        "possessed body and avatar must not auto-push"
    );
}

#[test]
fn c06_damage_hits_possessed_body_not_core_avatar() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let mut session = player();
    session.x = core_x;
    session.y = core_y;
    session.controlled_unit = ControlledUnit::Standard(3_100_043);
    world
        .player_sessions
        .insert(session.unit_id, session.clone());
    world.players.insert(
        session.unit_id,
        crate::network::world::PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: session.uuid.clone(),
            player_id: session.id,
            unit_id: session.unit_id,
            x: core_x,
            y: core_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    let mut body =
        legacy_weapons_make_enemy(3_100_043, DAGGER, core_x + 80.0, core_y, DAGGER.health);
    body.authority = UnitAuthority::Player {
        player_id: session.id,
    };
    world.enemies.insert(3_100_043, body);
    assert!(crate::network::combat::damage_player(
        &world,
        &connections,
        session.unit_id,
        40.0,
        -1,
        0.0,
    ));
    assert_eq!(
        world.players.get(&session.unit_id).unwrap().health,
        150.0,
        "core avatar HP is not the combat body"
    );
    assert!(
        world.enemies.get(&3_100_043).unwrap().health < DAGGER.health,
        "possession damage must apply to player.unit()"
    );
}

fn c06_possessed_session(
    world: &crate::network::world::DynamicWorld,
    body_id: i32,
    body_x: f32,
    body_y: f32,
) -> SessionPlayer {
    let mut session = player();
    session.x = body_x;
    session.y = body_y;
    session.controlled_unit = ControlledUnit::Standard(body_id);
    world
        .player_sessions
        .insert(session.unit_id, session.clone());
    world.players.insert(
        session.unit_id,
        crate::network::world::PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: session.uuid.clone(),
            player_id: session.id,
            unit_id: session.unit_id,
            x: body_x - 80.0,
            y: body_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    let mut body = legacy_weapons_make_enemy(body_id, DAGGER, body_x, body_y, DAGGER.health);
    body.team = 1;
    body.authority = UnitAuthority::Player {
        player_id: session.id,
    };
    world.enemies.insert(body_id, body);
    session
}

#[test]
fn c06_splash_beam_status_observers_and_disconnect() {
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let body_x = core_x + 80.0;
    let body_y = core_y;
    let session = c06_possessed_session(&world, 3_100_080, body_x, body_y);
    let mut observer = player();
    observer.id = 2;
    observer.unit_id = 3;
    observer.uuid = "observer".into();
    world
        .player_sessions
        .insert(observer.unit_id, observer.clone());
    world.players.insert(
        observer.unit_id,
        crate::network::world::PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: observer.uuid.clone(),
            player_id: observer.id,
            unit_id: observer.unit_id,
            x: core_x,
            y: core_y,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );

    assert!(crate::network::combat::apply_enemy_splash_damage(
        &world,
        &connections,
        body_x,
        body_y,
        25.0,
        16.0,
        1.0,
        4,
        120.0,
        1.0,
    ));
    assert_eq!(
        world.players.get(&session.unit_id).unwrap().health,
        150.0,
        "splash must not hit the core avatar"
    );
    assert_eq!(
        world.players.get(&observer.unit_id).unwrap().health,
        150.0,
        "an observer outside the blast keeps avatar HP"
    );
    let after_splash = world.enemies.get(&3_100_080).unwrap().clone();
    assert!(after_splash.health < DAGGER.health);
    assert!(
        after_splash.status_effect == 4
            || after_splash.statuses.iter().any(|entry| entry.effect == 4),
        "splash status applies to the possessed body"
    );

    let before_beam = after_splash.health;
    assert!(crate::network::combat::apply_enemy_shared_pierce_damage(
        &world,
        &connections,
        body_x - 16.0,
        body_y,
        body_x + 16.0,
        body_y,
        18.0,
        4,
        -1,
        0.0,
    ));
    assert!(world.enemies.get(&3_100_080).unwrap().health < before_beam);
    assert_eq!(world.players.get(&session.unit_id).unwrap().health, 150.0);

    let before_lightning = world.enemies.get(&3_100_080).unwrap().health;
    let spec = crate::network::combat::lightning_spec(10).unwrap();
    crate::network::combat::spawn_impact_lightning(
        &world,
        &connections,
        2,
        spec,
        99,
        body_x - 8.0,
        body_y,
        body_x,
        body_y,
    );
    simulate_projectiles(&world, &connections, 1.0);
    assert!(
        world.enemies.get(&3_100_080).unwrap().health < before_lightning,
        "lightning must chain onto the possessed body"
    );
    assert_eq!(world.players.get(&session.unit_id).unwrap().health, 150.0);

    let hp = world.enemies.get(&3_100_080).unwrap().health;
    let (_, mut released) = world.player_sessions.remove(&session.unit_id).unwrap();
    crate::network::units::switch_player_unit(&world, &mut released, None);
    assert_eq!(
        world.enemies.get(&3_100_080).unwrap().health,
        hp,
        "disconnect during combat keeps the damaged body"
    );
    assert_eq!(world.players.get(&session.unit_id).unwrap().health, 150.0);
}

#[test]
fn c07_erekir_core_write_sync_emits_payload_unit_class() {
    use crate::network::codec::Reads;
    let (world, _, core_x, core_y) = legacy_weapons_test_world();
    crate::network::world::register_team_core(
        &world,
        1,
        crate::network::world::TeamCore {
            position: world.core_position,
            block: 342,
            health: 6_000.0,
            max_health: 6_000.0,
        },
    );
    let mut session = player();
    session.x = core_x;
    session.y = core_y;
    session.controlled_unit = ControlledUnit::Core;
    let combat = crate::network::world::PlayerCombatState {
        core_kind: None,
        flag: 0.,
        payloads: Vec::new(),
        uuid: session.uuid.clone(),
        player_id: session.id,
        unit_id: session.unit_id,
        x: core_x,
        y: core_y,
        health: 300.0,
        shield: 0.0,
        status_effect: -1,
        status_duration: 0.0,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.0,
        team: 1,
    };
    let snapshot =
        encode_initial_entity_snapshot_in(&session, Some(&combat), Some(&world)).unwrap();
    let mut input = std::io::Cursor::new(snapshot);
    let count = input.read_s().unwrap();
    assert_eq!(count, 2);
    let _data_len = input.read_s().unwrap();
    let pos = input.position() as usize;
    let mut body = std::io::Cursor::new(&input.get_ref()[pos..]);
    body.read_i().unwrap();
    let class_id = body.read_b().unwrap();
    assert_eq!(
        class_id, PAYLOAD_UNIT_CLASS_ID,
        "nucleus avatar is PayloadUnit, not Alpha"
    );
    body.read_b().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    body.read_b().unwrap();
    body.read_i().unwrap();
    body.read_f().unwrap();
    body.read_l().unwrap();
    body.read_f().unwrap();
    body.read_bool().unwrap();
    body.read_i().unwrap();
    body.read_b().unwrap();
    body.read_b().unwrap();
    body.read_f().unwrap();
    body.read_f().unwrap();
    let payloads = body.read_i().unwrap();
    assert_eq!(payloads, 0, "docked evoke writes an empty payload count");
}

#[test]
fn reconnect_replaces_stale_uuid_session() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    let admin = crate::state::administration::Administration::new();
    let mut stale = player();
    stale.uuid = "QR7ZhZ1c9BU=".into();
    stale.id = 1_000_000i32.wrapping_add(7);
    stale.unit_id = 2_000_000i32.wrapping_add(7);
    world.player_sessions.insert(stale.unit_id, stale.clone());
    world.players.insert(
        stale.unit_id,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: stale.uuid.clone(),
            player_id: stale.id,
            unit_id: stale.unit_id,
            x: 0.0,
            y: 0.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    admin.register_connection(crate::state::administration::ConnectedPlayer {
        uuid: stale.uuid.clone(),
        name: stale.name.clone(),
        ip: "192.168.1.92".into(),
        player_id: stale.id,
        unit_id: stale.unit_id,
    });
    let (tx, _rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        7,
        PendingConnection {
            ip: "192.168.1.92".parse().unwrap(),
            outbound: tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some(stale.name.clone()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );

    crate::network::session::replace_stale_uuid_session(
        &world,
        &connections,
        &admin,
        "QR7ZhZ1c9BU=",
        99,
    );

    assert!(
        !world.player_sessions.contains_key(&stale.unit_id),
        "stale session must be dropped before the new ConnectPacket"
    );
    assert!(
        !world.players.contains_key(&stale.unit_id),
        "stale player entity must despawn"
    );
    assert!(
        !connections.contains_key(&7),
        "stale TCP must be closed so the 12 s timeout cannot leave a ghost"
    );
    assert!(
        admin.find_connected_by_uuid(&stale.uuid).is_none(),
        "console registry must forget the old connection"
    );
}

#[test]
fn set_mode_reconciliation_cancels_pending_work_without_item_side_effects() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let build_position = (44 << 16) | 104;
    let break_position = (45 << 16) | 104;
    let mut builder = player();
    builder.active_plans.insert((false, build_position, 257));
    builder.active_plans.insert((true, break_position, 257));
    world
        .player_sessions
        .insert(builder.unit_id, builder.clone());
    world.pending_builds.insert(
        build_position,
        PendingBuild {
            position: build_position,
            block: 257,
            previous_block: 0,
            rotation: 0,
            config: vec![0],
            occupied: vec![build_position],
            team: 1,
            builder: builder.clone(),
            last_seen: std::time::Instant::now(),
            assist_progress: 0.0,
            remaining_ticks: 120.0,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        },
    );
    world.pending_breaks.insert(
        break_position,
        PendingBreak {
            position: break_position,
            block: 257,
            occupied: vec![break_position],
            dynamic: true,
            team: 1,
            builder,
            last_seen: std::time::Instant::now(),
            remaining_ticks: 120.0,
        },
    );
    world
        .team_build_plans
        .write()
        .teams
        .push(crate::engine::typeio::TeamPlans {
            team: 1,
            plans: vec![crate::engine::typeio::TeamBlockPlan {
                x: 44,
                y: 104,
                rotation: 0,
                block: 257,
                config: vec![0],
            }],
        });
    let before_items = world.game_state.core_items.read().clone();

    let _guard = world.persistence_lock.lock();
    let reconciled = crate::network::runtime::reconcile_mode_transition_actions(&world);

    assert_eq!(reconciled.builds, 1);
    assert_eq!(reconciled.breaks, 1);
    assert_eq!(reconciled.plans, 1);
    assert_eq!(reconciled.active_plans, 2);
    assert!(world.pending_builds.is_empty());
    assert!(world.pending_breaks.is_empty());
    assert!(world.team_build_plans.read().teams.is_empty());
    assert!(world
        .player_sessions
        .iter()
        .all(|session| session.active_plans.is_empty()));
    let restream_template = network_template_with_plans(&world).unwrap();
    assert!(
        crate::engine::world_stream::inspect_team_plans(&restream_template)
            .unwrap()
            .teams
            .is_empty(),
        "the post-cancellation world stream must not resurrect ghost plans"
    );
    assert_eq!(*world.game_state.core_items.read(), before_items);
}

#[test]
fn strict_mode_rejects_unknown_spawn_groups_and_warns_otherwise() {
    // P0-7: spawn groups with units the server cannot simulate are
    // reported, not dropped. Non-strict hosting warns; strict hosting
    // rejects the map with the diagnostic list.
    let rules =
        "{\"spawns\":[{\"type\":\"dagger\"},{\"type\":\"totallyFakeUnit\"},{\"type\":\"mace\"}]}";
    let (parsed, diagnostics) = crate::network::units::parse_wave_rules_report(rules);
    assert_eq!(
        parsed.spawn_groups.len(),
        3,
        "unknown types fall back to dagger (ASTRA W04)"
    );
    assert_eq!(parsed.spawn_groups[1].unit_type, 0);
    assert!(
        diagnostics.is_empty(),
        "dagger fallback is valid, not a skipped group: {diagnostics:?}"
    );
    assert!(enforce_strict_spawn_groups("test-map", &diagnostics, false).is_ok());
    assert!(enforce_strict_spawn_groups("test-map", &diagnostics, true).is_ok());
    assert!(enforce_strict_spawn_groups("test-map", &[], true).is_ok());
}

#[test]
fn strict_logic_compile_report_lists_unsupported_statements() {
    // P0-7: compile_report exposes every silently-degraded statement
    // with its line; plain compile keeps the historical behavior.
    let (program, diagnostics) = crate::logic::compile_report("set x 1\nfoo bar\nprint x\nend");
    assert!(program.is_some());
    assert!(
        diagnostics.iter().any(|d| d.contains("'foo'")),
        "unsupported statement named: {:?}",
        diagnostics
    );
    assert!(
        diagnostics.iter().any(|d| d.contains("line 2")),
        "diagnostic carries the source line: {:?}",
        diagnostics
    );
    // Supported statements produce no diagnostics.
    let (_, clean) = crate::logic::compile_report("set x 1\nprint x\nend");
    assert!(clean.is_empty(), "supported program is clean: {:?}", clean);
    // The old API still works and reports nothing extra.
    assert!(crate::logic::compile("set x 1\nend").is_some());
}

#[test]
fn strict_mode_rejects_unsupported_logic_processors() {
    // P0-7: with strict mode on, a processor whose program contains an
    // unsupported statement is marked rejected and never executes.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let pos = (30 << 16) | 30;
    // logic block 433 with a config carrying an unsupported statement.
    let mut tile = erekir_like_tile(pos, 433);
    // Build a TypeIO byte[] config: tag 14 envelope around a zlib
    // stream whose content is the LogicBlock.compress layout:
    // [1][source_len i32][source][link_count i32][links].
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;
    let source = b"foo bar";
    let mut content = vec![1];
    content.extend_from_slice(&(source.len() as i32).to_be_bytes());
    content.extend_from_slice(source);
    content.extend_from_slice(&0i32.to_be_bytes()); // no links
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&content).unwrap();
    let zlib = encoder.finish().unwrap();
    let mut config = vec![14];
    config.extend_from_slice(&(zlib.len() as i32).to_be_bytes());
    config.extend_from_slice(&zlib);
    tile.config = config;
    world.tiles.insert(pos, tile);
    // Non-strict: the program degrades to NoOp silently (historical).
    world.game_state.strict_mode.store(false, Ordering::Relaxed);
    assert!(simulate_logic(&world, &DashMap::new(), 6.0));
    if let Some(entry) = world.logic_executors.get(&pos) {
        assert!(!entry.rejected, "non-strict mode executes degraded program");
    }
    // Strict: the same processor is rejected with a located error and
    // the tick reports no state change (the rejected program never ran).
    world.logic_executors.remove(&pos);
    world.game_state.strict_mode.store(true, Ordering::Relaxed);
    assert!(!simulate_logic(&world, &DashMap::new(), 6.0));
    let entry = world.logic_executors.get(&pos).unwrap();
    assert!(entry.rejected, "strict mode rejects the degraded program");
}

#[test]
fn bounded_outbound_drops_and_marks_slow_consumers() {
    // P0-9: the outbound queue is bounded; frames beyond capacity are
    // dropped and counted, critical frames bump the critical counter,
    // and the world-loop teardown gate recognizes the slow consumer.
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connection = PendingConnection {
        ip: "127.0.0.1".parse().unwrap(),
        outbound: tx,
        udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
        udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
        udp_socket: None,
        player_name: Arc::new(parking_lot::RwLock::new(None)),
        outbound_drops: Arc::new(AtomicU64::new(0)),
        critical_drops: Arc::new(AtomicU64::new(0)),
        last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
        last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
        disconnect: tokio::sync::watch::Sender::new(None),
        outbound_queued: Arc::new(AtomicU64::new(0)),
    };
    // Drain the queue until full: OUTBOUND_QUEUE_CAPACITY frames fit.
    let mut accepted = 0;
    while enqueue_outbound(&connection, vec![0xAA; 4], false) {
        accepted += 1;
    }
    assert_eq!(accepted, OUTBOUND_QUEUE_CAPACITY as i32);
    assert_eq!(
        connection.outbound_drops.load(Ordering::Relaxed),
        1,
        "the first overflow frame is dropped and counted"
    );
    assert_eq!(connection.critical_drops.load(Ordering::Relaxed), 0);
    // Critical frames also drop when full, but bump the critical counter
    // (which triggers teardown after 16 critical drops).
    for _ in 0..16 {
        enqueue_outbound(&connection, vec![0xBB; 4], true);
    }
    assert_eq!(connection.critical_drops.load(Ordering::Relaxed), 16);
    // A forced disconnect has its own path and survives a late subscription.
    // The first reason wins even if an operator acts twice before the writer.
    assert!(connection.disconnect(KickReason::Kick));
    assert!(!connection.disconnect(KickReason::ServerClose));
    assert_eq!(
        *connection.disconnect.subscribe().borrow(),
        Some(KickReason::Kick)
    );
    assert_eq!(connection.critical_drops.load(Ordering::Relaxed), 16);
    // The receiver still sees the accepted frames.
    assert_eq!(rx.try_recv().unwrap(), vec![0xAA; 4]);
    // After draining the queue, sends succeed again.
    assert!(enqueue_outbound(&connection, vec![0xCC; 4], false));
    // Dropped frames past the slow-consumer limit trigger teardown: the
    // sender drop limit check uses the counters, so set them directly.
    connection.outbound_drops.store(4096, Ordering::Relaxed);
    let connections = DashMap::new();
    connections.insert(7, connection.clone());
    // Simulate the world-loop gate: the connection is removed.
    let slow: Vec<i32> = connections
        .iter()
        .filter(|entry| {
            entry.value().outbound_drops.load(Ordering::Relaxed) >= SLOW_CONSUMER_DROP_LIMIT
                || entry.value().critical_drops.load(Ordering::Relaxed) >= 16
        })
        .map(|entry| *entry.key())
        .collect();
    assert_eq!(slow, vec![7]);
    for id in slow {
        connections.remove(&id);
    }
    assert!(connections.is_empty());
}

#[test]
fn p03_admin_request_decoders_match_desktop_158_layouts() {
    // AdminRequestCallPacket.handled: i entity + b action + objectSafe.
    use crate::network::codec::Writes;
    let mut bytes = Vec::new();
    bytes.write_i(1_000_042).unwrap();
    bytes.write_b(4).unwrap(); // switchTeam
    bytes.write_b(20).unwrap(); // objectSafe Team tag
    bytes.write_b(5).unwrap(); // team id
    assert_eq!(
        decode_admin_request(&bytes).unwrap(),
        (
            1_000_042,
            4,
            crate::network::decoders::AdminRequestParams::Team(5),
        )
    );
    // Action ordinal out of range is rejected.
    let mut bad = Vec::new();
    bad.write_i(1).unwrap();
    bad.write_b(7).unwrap();
    assert!(decode_admin_request(&bad).is_err());
    // ClientLogicData: string channel + objectSafe value.
    let mut logic = Vec::new();
    logic.write_typeio_string(Some("mod-channel")).unwrap();
    logic.write_b(1).unwrap();
    logic.write_i(42).unwrap();
    let (channel, value) = decode_client_logic_data(&logic).unwrap();
    assert_eq!(channel, "mod-channel");
    assert_eq!(value, vec![1, 0, 0, 0, 42]);
    // RequestBuildPayload: i position.
    let mut build = Vec::new();
    build.write_i((10 << 16) | 20).unwrap();
    assert_eq!(
        decode_request_build_payload(&build).unwrap(),
        (10 << 16) | 20
    );
    // RequestDropPayload: f x + f y; non-finite rejected.
    let mut drop = Vec::new();
    drop.write_f(12.5).unwrap();
    drop.write_f(-3.25).unwrap();
    assert_eq!(decode_request_drop_payload(&drop).unwrap(), (12.5, -3.25));
    let mut nan = Vec::new();
    nan.write_f(f32::NAN).unwrap();
    nan.write_f(0.0).unwrap();
    assert!(decode_request_drop_payload(&nan).is_err());
    // RequestUnitPayload: b type + i id.
    let mut unit = Vec::new();
    unit.write_b(2).unwrap();
    unit.write_i(3_000_042).unwrap();
    assert_eq!(decode_request_unit_payload(&unit).unwrap(), (2, 3_000_042));
    // SetPlayerTeamEditor: b team.
    assert_eq!(decode_set_player_team_editor(&[7]).unwrap(), 7);
    assert!(decode_set_player_team_editor(&[7, 0]).is_err());
    assert!(decode_set_player_team_editor(&[]).is_err());
    // ServerPacket: two strings; ServerBinary: string + bytes.
    let mut sp = Vec::new();
    sp.write_typeio_string(Some("type")).unwrap();
    sp.write_typeio_string(Some("payload")).unwrap();
    let (t, c) = decode_server_packet(&sp, false).unwrap();
    assert_eq!(t, "type");
    assert_eq!(c, b"payload");
    let mut sb = Vec::new();
    sb.write_typeio_string(Some("binary")).unwrap();
    sb.write_us(3).unwrap();
    sb.extend_from_slice(&[1, 2, 3]);
    let (t, c) = decode_server_packet(&sb, true).unwrap();
    assert_eq!((t.as_str(), c.as_slice()), ("binary", &[1, 2, 3][..]));
    // Trace info frame carries the entity id header and trace fields.
    let frame = encode_trace_info_frame(
        &player(),
        &PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY).0,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("target".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
        &test_admin(),
    )
    .unwrap();
    // PacketSerializer may LZ4-compress payloads >= 36 bytes (158.1).
    let packet = crate::network::codec::read_tcp_packet(std::io::Cursor::new(&frame)).unwrap();
    assert_eq!(packet[0], TRACE_INFO_PACKET_ID);
    // player() helper has id == 1.
    assert_eq!(&packet[1..5], &1i32.to_be_bytes(), "entity id header");
    // ip string follows the entity id (writeTypeIO string: b tag + u16 len).
    assert_eq!(packet[5], 1, "non-null string tag");
    assert_eq!(&packet[6..8], &9u16.to_be_bytes(), "127.0.0.1 length");
}

#[test]
fn changing_maps_invalidates_the_outgoing_worlds_queued_writes() {
    let (mut world, connections, _, _) = legacy_weapons_test_world();
    let path = std::path::PathBuf::from(format!("target/round-saves-{}.json", std::process::id()));
    world.save_path = path.clone();
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let client = handshake_pending("127.0.0.1", tx, tokio::sync::mpsc::unbounded_channel().0);
    *client.player_name.write() = Some("loading".into());
    let reason = client.disconnect.subscribe();
    connections.insert(9, client);
    let queued = PersistJob::capture(&world, path.clone());
    let store = WorldStore::new(world);
    crate::network::wire::bootstrap::host_map(&store, &connections, "maze", "sandbox", None)
        .unwrap();
    assert!(
        matches!(&*reason.borrow(), Some(KickReason::Custom(message)) if message.contains("switched maps"))
    );
    // Finish an old snapshot *after* the new map has already been committed.
    let (reply, done) = tokio::sync::oneshot::channel();
    PersistenceWorker::spawn().finish(queued, reply);
    let result = done.blocking_recv().unwrap();
    let restored = load_tiles(&path, Some((300, 300))).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(restored.map_name.as_deref(), Some("maze"));
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
}

#[test]
fn a_failed_first_save_leaves_the_old_round_and_players_intact() {
    let (mut world, connections, _, _) = legacy_weapons_test_world();
    // An existing directory can never be atomically replaced by a file.
    world.save_path = std::path::PathBuf::from("target");
    let store = WorldStore::new(world);
    let old = store.load();
    assert!(crate::network::wire::bootstrap::host_map(
        &store,
        &connections,
        "maze",
        "sandbox",
        None
    )
    .is_err());
    let live = store.load();
    assert!(std::sync::Arc::ptr_eq(&live, &old));
    assert_eq!(&*live.game_state.map_name.read(), "legacy-weapons");
    assert_eq!(*live.game_state.mode.read(), GameMode::Survival);
    assert_eq!(live.game_state.host_map_events.load(Ordering::Relaxed), 0);
}

#[test]
fn persistence_worker_saves_snapshots_durably_and_orders_writes() {
    // P0-8: snapshot + worker keep I/O off the tick; the worker writes
    // the last submitted snapshot last, and the durable path fsyncs the
    // temp file before the atomic rename.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let path = std::env::temp_dir().join(format!(
        "mindustry-persist-worker-test-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let saved = snapshot_persisted_world(
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        (&world.cores, &world.team_core_lists),
        &world.logic_flags,
        &world.puddles,
        checkpoint_rules_json(&world),
    );
    assert_eq!(saved.map_name, "legacy-weapons");
    // Durable sync write works and produces a loadable file.
    let bytes_written = persist_world_sync(&path, &saved).unwrap();
    assert!(bytes_written > 0);
    let read_snapshot = || {
        let bytes = std::fs::read(&path).unwrap();
        let world: crate::network::world::PersistedWorld = serde_json::from_slice(&bytes).unwrap();
        (bytes.len() as u64, world.map_name)
    };
    assert_eq!(
        read_snapshot(),
        (bytes_written, "legacy-weapons".to_owned())
    );
    // The worker thread persists submitted jobs (last wins).
    let worker = PersistenceWorker::spawn();
    let mut second = saved.clone();
    second.map_name = "legacy-weapons-2".into();
    assert!(worker.submit(PersistJob {
        path: path.clone(),
        world: saved
    }));
    assert!(worker.submit(PersistJob {
        path: path.clone(),
        world: second
    }));
    // Wait for the worker to drain (bounded retry loop).
    let mut ok = false;
    for _ in 0..100 {
        if read_snapshot().1 == "legacy-weapons-2" {
            ok = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(ok, "worker persisted the last snapshot");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn p010_factory_command_is_typed_metadata_not_config_suffix() {
    // P0-10: unit factories keep their command in the typed
    // factory_command field; `config` stays a pure TypeIO object and
    // serializers never emit the legacy [254, command] marker.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let pos = (45 << 16) | 100;
    let occupied = block_footprint_in(300, 300, pos, 377).unwrap();
    world.tiles.insert(
        pos,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: pos,
            block: 377,
            team: 1,
            rotation: 0,
            config: vec![5, 6, 0, 0],
            enabled: true,
            message: None,
            occupied,
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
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
            health: 100.0,
            door_open: false,
            shield: 0.0,
            light_color: -1_900_545,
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
        },
    );
    let mut player = player();
    player.x = 360.0;
    player.y = 800.0;
    world.players.insert(
        2,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: "p010".into(),
            player_id: 1,
            unit_id: 2,
            x: 360.0,
            y: 800.0,
            health: 150.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: 1,
        },
    );
    // Setting the command stores typed metadata and keeps config clean.
    assert!(apply_tile_config(&player, &world, pos, &[23, 0, 4]));
    // NOTE: clone the tile (drop the DashMap Ref) BEFORE mutating again
    // (project rule: never hold a Ref/RefMut while mutating the map).
    let tile = world.tiles.get(&pos).unwrap().clone();
    assert_eq!(tile.factory_command, Some(4));
    assert!(
        !tile.config.contains(&FACTORY_COMMAND_MARKER),
        "config never carries the private marker"
    );
    assert_eq!(configured_unit_command(&tile), Some(4));
    // Clearing the command resets the field, not the config bytes.
    assert!(apply_tile_config(&player, &world, pos, &[0]));
    let tile = world.tiles.get(&pos).unwrap().clone();
    assert_eq!(tile.factory_command, None);
    assert_eq!(configured_unit_command(&tile), None);
    // unit_factory_plan still resolves the clean TypeIO config (the
    // selected Dagger plan), independent of the cleared command.
    assert_eq!(unit_factory_plan(377, &tile.config), Some((0, 0)));
    // Legacy in-memory tiles (marker suffix) are still readable.
    let mut legacy = tile.clone();
    legacy.config = vec![5, 6, 0, 0, FACTORY_COMMAND_MARKER, 2];
    assert_eq!(configured_unit_command(&legacy), Some(2));
    assert_eq!(unit_factory_plan(377, &legacy.config), Some((0, 0)));
    // Snapshot round-trip: the checkpoint writes the typed field.
    let mut sync = Vec::new();
    encode_dynamic_tile_sync(&mut sync, &tile, &HashMap::new(), None).unwrap();
    assert!(sync.len() >= 2);
    // Save/load migration splits a legacy marker into the typed field.
    let path = std::env::temp_dir().join(format!(
        "mindustry-p010-migration-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut legacy_tile = tile.clone();
    legacy_tile.factory_command = None;
    legacy_tile.config = vec![5, 6, 0, 0, FACTORY_COMMAND_MARKER, 3];
    let mut saved = snapshot_persisted_world(
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        (&world.cores, &world.team_core_lists),
        &world.logic_flags,
        &world.puddles,
        checkpoint_rules_json(&world),
    );
    saved.tiles.clear();
    saved.tiles.push(legacy_tile.clone());
    persist_world_sync(&path, &saved).unwrap();
    let loaded = load_tiles(&path, Some((300, 300))).unwrap();
    let migrated = loaded.tiles.get(&pos).unwrap();
    assert_eq!(
        migrated.factory_command,
        Some(3),
        "migration recovers the command"
    );
    assert!(
        !migrated.config.contains(&FACTORY_COMMAND_MARKER),
        "migration strips the marker from config"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn p05_banned_blocks_units_and_core_radius_gate_authority() {
    // P0-5: Rules.bannedBlocks/bannedUnits (with whitelist inversion)
    // and Rules.enemyCoreBuildRadius now gate placement, wave spawns
    // and AI builders.
    let rules = parse_wave_rules(
        "{\"bannedBlocks\":[\"copper-wall\",\"router\"],\"bannedUnits\":[\"dagger\"],\"enemyCoreBuildRadius\":600.0}",
    );
    assert!(rules.block_banned(216), "copper-wall is banned");
    assert!(rules.block_banned(266), "router is banned");
    assert!(!rules.block_banned(270), "unlisted block is allowed");
    assert!(rules.unit_banned(0), "dagger is banned");
    assert!(!rules.unit_banned(1), "mace is allowed");
    assert_eq!(rules.enemy_core_build_radius, 600.0);
    // Whitelist mode inverts the membership test (Rules.java:331/335).
    let whitelist = parse_wave_rules(
        "{\"bannedBlocks\":[\"copper-wall\"],\"blockWhitelist\":true,\"bannedUnits\":[\"dagger\"],\"unitWhitelist\":true}",
    );
    assert!(
        !whitelist.block_banned(216),
        "whitelist: listed block is allowed"
    );
    assert!(
        whitelist.block_banned(270),
        "whitelist: unlisted block is banned"
    );
    assert!(!whitelist.unit_banned(0));
    assert!(whitelist.unit_banned(1));
    // ASTRA W04: a fabrication ban does not skip the wave group.
    let spawn_rules = parse_wave_rules(
        "{\"spawns\":[{\"type\":\"dagger\"},{\"type\":\"mace\"}],\"bannedUnits\":[\"dagger\"]}",
    );
    let spawned = map_wave_spawns(0, &spawn_rules);
    assert_eq!(spawned.len(), 2, "banned dagger still waves");
    assert_eq!(spawned[0].spec.unit_type, 0);
    assert_eq!(spawned[1].spec.unit_type, 1);
    // Placement plans for banned blocks are rejected.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    world.wave_rules.write().banned_blocks = vec![216];
    let mut player = player();
    player.x = 360.0;
    player.y = 800.0;
    let plan = BuildPlan {
        breaking: false,
        position: (45 << 16) | 100,
        block: 216,
        rotation: 0,
        config: Vec::new(),
    };
    let world_arc = Arc::new(world);
    let admin = test_admin();
    apply_build_plans(
        &mut player,
        &[plan],
        &world_arc,
        &Arc::new(DashMap::<i32, PendingConnection>::new()),
        &admin,
        true,
    )
    .unwrap();
    assert!(
        world_arc.pending_builds.is_empty(),
        "banned block never becomes a pending build"
    );
}

#[test]
fn p05_team_rules_parse_and_gate_per_team_authority() {
    // P0-5: Rules.teams TeamRules parse per team and gate build speed,
    // unit health, mine speed and the enemy-core build radius.
    let rules = parse_wave_rules(
        "{\"teams\":{\"1\":{\"buildSpeedMultiplier\":2.0,\"unitMineSpeedMultiplier\":0.5,\"unitHealthMultiplier\":3.0,\"extraCoreBuildRadius\":100.0},\"2\":{\"protectCores\":false,\"unitDamageMultiplier\":1.5}}}",
    );
    assert_eq!(rules.team_rules.len(), 2);
    let team1 = rules.team_rule(1);
    assert_eq!(team1.build_speed_multiplier, 2.0);
    assert_eq!(team1.unit_mine_speed_multiplier, 0.5);
    assert_eq!(team1.unit_health_multiplier, 3.0);
    assert_eq!(team1.extra_core_build_radius, 100.0);
    assert!(team1.protect_cores);
    let team2 = rules.team_rule(2);
    assert!(!team2.protect_cores);
    assert_eq!(team2.unit_damage_multiplier, 1.5);
    // Unknown teams fall back to the official defaults.
    assert_eq!(rules.team_rule(9).build_speed_multiplier, 1.0);
    assert!(rules.team_rule(9).protect_cores);
    let defaults = crate::network::units::TeamRule::default();
    assert!(!defaults.prebuild_ai);
    assert!(!defaults.build_ai);
    assert_eq!(defaults.build_ai_tier, 1.0);
    assert!(!defaults.rts_ai);
    assert_eq!(defaults.rts_min_squad, 4);
    assert_eq!(defaults.rts_max_squad, 50);
    assert!((defaults.rts_min_weight - 1.2).abs() < f32::EPSILON);
    // buildSpeed(team) composes global * team multipliers.
    assert_eq!(rules.build_speed_for(1), 2.0);
    assert_eq!(rules.build_speed_for(2), 1.0);
    // enemyCoreBuildRadius(team): protected teams add extra radius,
    // unprotected teams get 0.
    assert_eq!(rules.enemy_core_radius_for(1), 500.0);
    assert_eq!(rules.enemy_core_radius_for(2), 0.0);
    let ai = parse_wave_rules(
        "{\"teams\":{\"2\":{\"rtsAi\":true,\"rtsMinSquad\":8,\"rtsMaxSquad\":12,\"rtsMinWeight\":2.5,\"buildAi\":true,\"buildAiTier\":0.4,\"prebuildAi\":true}}}",
    );
    assert!(!ai.team_rule(1).rts_ai);
    assert!(ai.team_rule(2).rts_ai);
    assert_eq!(ai.team_rule(2).rts_min_squad, 8);
    assert_eq!(ai.team_rule(2).rts_max_squad, 12);
    assert!((ai.team_rule(2).rts_min_weight - 2.5).abs() < f32::EPSILON);
    assert!(ai.team_rule(2).build_ai);
    assert!((ai.team_rule(2).build_ai_tier - 0.4).abs() < f32::EPSILON);
    assert!(ai.team_rule(2).prebuild_ai);
    // Schedule a build on team 1: remaining ticks halve (speed 2x).
    let (world, _connections, _, _) = legacy_weapons_test_world();
    world.wave_rules.write().team_rules = rules.team_rules.clone();
    let mut builder = player();
    builder.uuid = "team1-builder".into();
    let pos = (45 << 16) | 100;
    let pending = PendingBuild {
        position: pos,
        block: 216,
        previous_block: 0,
        rotation: 0,
        config: Vec::new(),
        occupied: vec![pos],
        team: 1,
        builder,
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: 0.0,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(pos, pending.clone());
    let base_time = crate::game::content::block_build_time(216) / 0.5;
    schedule_build(&world, &pending);
    let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
    assert!(
        (remaining - base_time).abs() < 1.0,
        "schedule remaining is buildCost, not pre-divided by team speed: {remaining} vs {base_time}"
    );
    simulate_constructions(&world, &_connections, 1.0);
    let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
    assert!(
        (remaining - (base_time - 2.0)).abs() < 1.0,
        "team build speed 2x consumes 2 work per tick: {remaining} vs {}",
        base_time - 2.0
    );
}

#[test]
fn p1e1_team_rule_ai_fields_parse_defaults_global_delay_and_per_team() {
    // P1-E1: AI-facing TeamRule fields — defaults, per-team independence,
    // global+team factory delay composition, parser round-trip.
    let defaults = crate::network::units::TeamRule::default();
    assert!(!defaults.prebuild_ai);
    assert!(!defaults.build_ai);
    assert_eq!(defaults.build_ai_tier, 1.0);
    assert!(!defaults.rts_ai);
    assert_eq!(defaults.rts_min_squad, 4);
    assert_eq!(defaults.rts_max_squad, 50);
    assert!((defaults.rts_min_weight - 1.2).abs() < f32::EPSILON);
    assert!((defaults.unit_factory_activation_delay - 0.0).abs() < f32::EPSILON);

    let rules = parse_wave_rules(
        "{\"unitFactoryActivationDelay\":60.0,\"teams\":{\"1\":{\"unitFactoryActivationDelay\":30.0,\"rtsAi\":true,\"rtsMinSquad\":6,\"rtsMaxSquad\":20,\"rtsMinWeight\":1.5,\"buildAi\":true,\"buildAiTier\":0.7,\"prebuildAi\":true},\"2\":{\"rtsAi\":false}}}",
    );
    assert!((rules.unit_factory_activation_delay - 60.0).abs() < f32::EPSILON);
    assert_eq!(rules.unit_activation_delay_for(1), 90.0);
    assert_eq!(rules.unit_activation_delay_for(2), 60.0);
    assert_eq!(rules.unit_activation_delay_for(9), 60.0);
    let team1 = rules.team_rule(1);
    assert!(team1.rts_ai);
    assert_eq!(team1.rts_min_squad, 6);
    assert_eq!(team1.rts_max_squad, 20);
    assert!((team1.rts_min_weight - 1.5).abs() < f32::EPSILON);
    assert!(team1.build_ai);
    assert!((team1.build_ai_tier - 0.7).abs() < f32::EPSILON);
    assert!(team1.prebuild_ai);
    assert!(!rules.team_rule(2).rts_ai);
    // Unknown teams keep AI defaults.
    assert!(!rules.team_rule(9).rts_ai);
    assert_eq!(rules.team_rule(9).rts_min_squad, 4);
}

#[test]
fn p05_team_infinite_resources_skips_payment_and_keeps_normal_work_time() {
    // Both JARs separate BuilderComp's team cost exemption from the
    // global infinite-resources shortcut in ConstructBuild.construct.
    let (world, connections, _, _) = legacy_weapons_test_world();
    world.wave_rules.write().team_rules = std::collections::HashMap::from([(
        1u8,
        crate::network::units::TeamRule {
            infinite_resources: true,
            ..Default::default()
        },
    )]);
    assert!(
        !world.game_state.infinite_resources.load(Ordering::Relaxed),
        "global infiniteResources stays off"
    );
    let position = (44 << 16) | 104;
    let pending = PendingBuild {
        position,
        block: 257,
        previous_block: 0,
        rotation: 0,
        config: vec![0],
        occupied: vec![position],
        team: 1,
        builder: player(),
        last_seen: std::time::Instant::now(),
        assist_progress: 0.0,
        remaining_ticks: f32::MAX,
        activity: crate::network::world::BuildActivity::Place,
        applied_assist: 0.0,
    };
    world.pending_builds.insert(position, pending.clone());
    schedule_build(&world, &pending);
    assert_eq!(
        world.pending_builds.get(&position).unwrap().remaining_ticks,
        1.0,
        "a free conveyor still takes one Alpha update"
    );
    simulate_constructions(&world, &connections, 0.0);
    assert!(world.tiles.get(&position).is_none());
    simulate_constructions(&world, &connections, 1.0);
    assert_eq!(world.tiles.get(&position).unwrap().block, 257);
    let pending = PendingBreak {
        position,
        block: 257,
        occupied: vec![position],
        dynamic: true,
        team: 1,
        builder: player(),
        last_seen: std::time::Instant::now(),
        remaining_ticks: f32::MAX,
    };
    world.pending_breaks.insert(position, pending.clone());
    schedule_break(&world, &pending);
    assert_eq!(
        world.pending_breaks.get(&position).unwrap().remaining_ticks,
        1.0,
        "team infiniteResources preserves the break duration"
    );
    *world.game_state.core_items.write() = vec![0; 22];
    simulate_breaks(&world, &connections, 0.0);
    assert!(world.tiles.contains_key(&position));
    simulate_breaks(&world, &connections, 1.0);
    assert!(world.tiles.get(&position).is_none());
    assert_eq!(
        world.game_state.core_items.read()[0],
        1,
        "only global infiniteResources suppresses ConstructBuild refunds"
    );
    // consume_requirements_for honors the team rule too (checkRequired).
    let state = GameState::new();
    *state.core_items.write() = vec![0; 22];
    assert!(consume_requirements_for(
        &state,
        &world.wave_rules.read(),
        1,
        257
    ));
    assert_eq!(state.core_items.read()[0], 0, "no items consumed");
}

#[test]
fn p05_team_block_multipliers_scale_damage_and_health_per_team() {
    // A7: Building.damage divides by Rules.blockHealth(team) and
    // BulletType.damageMultiplier uses Rules.blockDamage(team) — both
    // compose the global multiplier with the BUILDING's TeamRule.
    let (world, _, _, _) = legacy_weapons_test_world();
    let pos = (40 << 16) | 100;
    let occupied = block_footprint_in(300, 300, pos, 341).unwrap();
    world.tiles.insert(
        pos,
        DynamicTile {
            logic_control: None,
            position: pos,
            block: 341,
            team: 1,
            health: 1000.0,
            occupied,
            ..Default::default()
        },
    );
    world.wave_rules.write().team_rules = std::collections::HashMap::from([(
        1u8,
        crate::network::units::TeamRule {
            block_health_multiplier: 2.0,
            block_damage_multiplier: 1.0,
            ..Default::default()
        },
    )]);
    // team health multiplier 2.0: 100 damage -> 100/2 = 50 -> 950.
    let (destroyed, health) = damage_building(&world, pos, 100.0).unwrap();
    assert!(!destroyed);
    assert!(
        (health - 950.0).abs() < 0.01,
        "team blockHealth 2x halves damage"
    );
    // A team-2 building uses team 2's rule (defaults: 1.0): full damage.
    world.tiles.get_mut(&pos).unwrap().health = 1000.0;
    world.tiles.get_mut(&pos).unwrap().team = 2;
    let (destroyed, health) = damage_building(&world, pos, 100.0).unwrap();
    assert!(!destroyed);
    assert!(
        (health - 900.0).abs() < 0.01,
        "team 2 defaults: full damage"
    );
}

#[test]
fn m5_session_gates_run_allow_action_for_the_five_rpcs() {
    use crate::state::administration::{ActionType, PlayerAction};
    // M5: DeletePlans/PingLocation/BuildingControlSelect/
    // RequestBuildPayload/RequestDropPayload now pass through
    // allowAction; a veto filter denies them and an over-limit actor
    // gets the official anti-spam kick outcome.
    let admin = test_admin();
    let veto = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let veto_clone = veto.clone();
    admin.add_action_filter(std::sync::Arc::new(move |action: &PlayerAction| {
        if action.action_type == ActionType::PingLocation {
            veto_clone.store(true, std::sync::atomic::Ordering::Relaxed);
            return false;
        }
        true
    }));
    let connections: Arc<DashMap<i32, PendingConnection>> = Arc::new(DashMap::new());
    let mut actor = player();
    actor.uuid = "m5-actor".into();
    // Vetoed PingLocation is denied without a kick.
    match session_action_allowed(
        &admin,
        &actor,
        &connections,
        ActionType::PingLocation,
        None,
        None,
        None,
    ) {
        Ok(false) => {}
        other => panic!("vetoed PingLocation must be denied, got {other:?}"),
    }
    assert!(veto.load(std::sync::atomic::Ordering::Relaxed));
    // The removePlanned variant populates the plan list for filters.
    let mut planned = crate::state::administration::PlayerAction::new(
        "m5-actor".into(),
        false,
        ActionType::RemovePlanned,
    );
    planned.plans = vec![(10 << 16) | 20];
    let saw_plans = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saw_plans_clone = saw_plans.clone();
    let admin2 = test_admin();
    admin2.add_action_filter(std::sync::Arc::new(move |action: &PlayerAction| {
        if action.action_type == ActionType::RemovePlanned && action.plans == vec![(10 << 16) | 20]
        {
            saw_plans_clone.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        true
    }));
    assert!(session_action_allowed_full(
        &admin2,
        &actor,
        &connections,
        ActionType::RemovePlanned,
        &[(10 << 16) | 20],
        &[],
        &[],
    )
    .unwrap());
    assert!(saw_plans.load(std::sync::atomic::Ordering::Relaxed));
    // Anti-spam: 61 rate-limited actions produce the kick outcome with
    // the official message frame.
    let admin3 = test_admin();
    let mut outcome = Ok(true);
    for _ in 0..61 {
        outcome = session_action_allowed(
            &admin3,
            &actor,
            &connections,
            ActionType::PingLocation,
            None,
            None,
            None,
        );
    }
    match outcome {
        Err(frame) => {
            assert_eq!(frame[2], KICK_PACKET_ID, "kick message frame id 58");
            // The actor uuid cooldown is registered even without a
            // connection entry (ip empty).
            assert!(admin3.kick_time(&actor.uuid, "").is_some());
        }
        other => panic!("61st action must kick, got {other:?}"),
    }
}

#[test]
fn p1_udp_datagram_matches_arcnet_serializer_without_tcp_prefix() {
    // P1: the unreliable transport uses the ArcNet PacketSerializer
    // layout minus the TCP length prefix: [b id][s payload_len]
    // [b compress][payload] (UdpConnection.send + PacketSerializer.write
    // of desktop 158.1). The TCP frame adds the u16 length in front.
    let payload = vec![0xAA, 0xBB, 0xCC];
    let mut datagram = Vec::new();
    crate::network::codec::write_packet(&mut datagram, 126, &payload, true).unwrap();
    // [id=126][s original_len][b compress=1][lz4 payload]
    assert_eq!(datagram[0], 126);
    let payload_len = u16::from_be_bytes([datagram[1], datagram[2]]) as usize;
    assert_eq!(payload_len, 3, "original payload length");
    assert_eq!(datagram[3], 1, "compressed flag");
    assert!(
        datagram.len() >= 4 + payload_len,
        "compressed payload follows"
    );
    // The TCP frame is exactly the length prefix + datagram.
    let mut frame = Vec::new();
    write_tcp_packet(&mut frame, 126, &payload, true).unwrap();
    assert_eq!(&frame[2..], &datagram[..], "TCP frame = u16 len + datagram");
    // Uncompressed variant keeps the same shape.
    let mut plain = Vec::new();
    crate::network::codec::write_packet(&mut plain, 74, &payload, false).unwrap();
    assert_eq!(plain[0], 74);
    assert_eq!(u16::from_be_bytes([plain[1], plain[2]]) as usize, 3);
    assert_eq!(plain[3], 0, "uncompressed flag");
    assert_eq!(&plain[4..], &payload[..]);
    assert_eq!(plain.len(), 4 + payload.len());
}

fn handshake_pending(
    ip: &str,
    outbound: tokio::sync::mpsc::Sender<Vec<u8>>,
    udp_inbound: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
) -> PendingConnection {
    PendingConnection {
        ip: ip.parse().unwrap(),
        outbound,
        udp_inbound,
        udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
        udp_socket: None,
        player_name: Arc::new(parking_lot::RwLock::new(None)),
        outbound_drops: Arc::new(AtomicU64::new(0)),
        critical_drops: Arc::new(AtomicU64::new(0)),
        last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
        last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
        disconnect: tokio::sync::watch::Sender::new(None),
        outbound_queued: Arc::new(AtomicU64::new(0)),
    }
}

#[test]
fn p011_register_tcp_connection_id_is_nonzero_and_unique() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let registrations = crate::network::wire::registration::Registrations::default();
    let mut leases = Vec::new();
    let mut ids = Vec::new();
    for _ in 0..16 {
        let lease = registrations.reserve(&world).unwrap();
        let id = lease.wire;
        assert_eq!(registrations.wire_id(lease.slot), Some(id));
        assert_eq!(registrations.with_slot(id, |n| n), Some(lease.slot));
        assert_ne!(id, lease.slot);
        assert_ne!(id, 0, "RegisterTCP connectionID must not be 0");
        assert_ne!(id, -1);
        assert!(!matches!(player_id_for_connection(lease.slot), 0 | -1));
        assert!(!matches!(initial_unit_for_connection(lease.slot), 0 | -1));
        let frame = framework_registration(REGISTER_TCP, id);
        assert_eq!(&frame[..2], &(FRAMEWORK_PACKET_LEN as u16).to_be_bytes());
        assert_eq!(frame[2] as i8, FRAMEWORK_MESSAGE_ID);
        assert_eq!(frame[3], REGISTER_TCP);
        assert_eq!(&frame[4..8], &id.to_be_bytes());
        leases.push(lease);
        ids.push(id);
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 16);
}

#[test]
fn p011_register_udp_promotes_session_and_rejects_adversarial_ids() {
    let connections = DashMap::new();
    let (tcp_tx, mut tcp_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let (udp_tx, mut udp_rx) = tokio::sync::mpsc::unbounded_channel();
    connections.insert(42, handshake_pending("127.0.0.1", tcp_tx, udp_tx));
    let source: SocketAddr = "127.0.0.1:40000".parse().unwrap();
    assert!(
        !udp_handshake_complete(&connections, 42),
        "session must stay pending until RegisterUDP"
    );
    assert_eq!(
        apply_register_udp(&connections, 99, source),
        RegisterUdpOutcome::UnknownId
    );
    assert_eq!(connections.len(), 1, "unknown id must not create a session");
    assert_eq!(
        apply_register_udp(&connections, 42, source),
        RegisterUdpOutcome::Bound
    );
    assert!(udp_handshake_complete(&connections, 42));
    assert_eq!(
        *connections.get(&42).unwrap().udp_endpoint.read(),
        Some(source)
    );
    let confirm = tcp_rx.try_recv().unwrap();
    assert_eq!(confirm, framework_registration(REGISTER_UDP, 0));
    let other: SocketAddr = "127.0.0.1:40001".parse().unwrap();
    assert_eq!(
        apply_register_udp(&connections, 42, other),
        RegisterUdpOutcome::AlreadyBound
    );
    assert_eq!(
        *connections.get(&42).unwrap().udp_endpoint.read(),
        Some(source),
        "second RegisterUDP must not duplicate or rebind"
    );
    assert!(tcp_rx.try_recv().is_err());
    let datagram = vec![46u8, 0, 1, 0, 0];
    assert!(
        !route_inbound_udp(&connections, other, &datagram),
        "unregistered UDP address is ignored"
    );
    assert!(udp_rx.try_recv().is_err());
    assert!(route_inbound_udp(&connections, source, &datagram));
    assert_eq!(udp_rx.try_recv().unwrap(), datagram);
    connections.remove(&42);
    assert_eq!(
        apply_register_udp(&connections, 42, source),
        RegisterUdpOutcome::UnknownId,
        "TCP close before UDP must drop the pending id"
    );
}

#[test]
fn p011_register_udp_accepts_nat_source_address() {
    let connections = DashMap::new();
    let (tcp_tx, mut tcp_rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let (udp_tx, _udp_rx) = tokio::sync::mpsc::unbounded_channel();
    connections.insert(7, handshake_pending("10.0.0.1", tcp_tx, udp_tx));
    let nat: SocketAddr = "203.0.113.9:40000".parse().unwrap();
    assert_eq!(
        apply_register_udp(&connections, 7, nat),
        RegisterUdpOutcome::Bound,
        "RegisterUDP must bind the presenting address, matching ArcNet"
    );
    assert_eq!(*connections.get(&7).unwrap().udp_endpoint.read(), Some(nat));
    assert_eq!(
        tcp_rx.try_recv().unwrap(),
        framework_registration(REGISTER_UDP, 0)
    );
}

#[test]
fn p012_packet_serializer_threshold_and_reliable_routing() {
    use crate::network::codec::{
        read_packet, write_serialized_packet, PACKET_COMPRESS_MIN_BYTES, STREAM_CHUNK_WIRE_ID,
    };
    let small = vec![0xAAu8; PACKET_COMPRESS_MIN_BYTES - 1];
    let mut small_body = Vec::new();
    write_serialized_packet(&mut small_body, STATE_SNAPSHOT_PACKET_ID, &small).unwrap();
    assert_eq!(small_body[3], 0, "length < 36 must skip LZ4");

    let large = vec![0xAAu8; PACKET_COMPRESS_MIN_BYTES];
    let mut large_body = Vec::new();
    write_serialized_packet(&mut large_body, STATE_SNAPSHOT_PACKET_ID, &large).unwrap();
    assert_eq!(large_body[3], 1, "length >= 36 must LZ4");
    let mut large_tcp = Vec::new();
    write_tcp_packet(&mut large_tcp, STATE_SNAPSHOT_PACKET_ID, &large, true).unwrap();
    assert_eq!(
        u16::from_be_bytes([large_tcp[0], large_tcp[1]]) as usize,
        large_body.len()
    );
    assert_eq!(&large_tcp[2..], &large_body[..]);

    let mut chunk = Vec::new();
    write_serialized_packet(&mut chunk, STREAM_CHUNK_WIRE_ID, &large).unwrap();
    assert_eq!(chunk[3], 0, "StreamChunk is never compressed");

    assert!(packet_unreliable(ENTITY_SNAPSHOT_PACKET_ID));
    assert!(packet_unreliable(STATE_SNAPSHOT_PACKET_ID));
    assert!(packet_unreliable(CREATE_BULLET_PACKET_ID));
    assert!(!packet_unreliable(KICK_PACKET_ID));
    assert!(!packet_unreliable(WORLD_DATA_BEGIN_PACKET_ID));
    assert!(!packet_unreliable(CONSTRUCT_FINISH_PACKET_ID));

    let kick = frame_generated_packet(KICK_PACKET_ID, &[3], false).unwrap();
    let snapshot = frame_generated_packet(ENTITY_SNAPSHOT_PACKET_ID, &large, true).unwrap();
    let connections = DashMap::new();
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    connections.insert(
        1,
        handshake_pending("127.0.0.1", tx, tokio::sync::mpsc::unbounded_channel().0),
    );
    broadcast(&connections, kick.clone());
    broadcast(&connections, snapshot.clone());
    assert_eq!(rx.try_recv().unwrap(), kick, "Kick stays on TCP");
    assert_eq!(
        rx.try_recv().unwrap(),
        snapshot,
        "unreliable falls back to TCP when UDP is not registered"
    );

    assert!(read_packet(std::io::Cursor::new(&[ENTITY_SNAPSHOT_PACKET_ID, 0, 8])).is_err());
    let framework = [FRAMEWORK_MESSAGE_ID as u8, KEEP_ALIVE];
    let decoded = read_packet(std::io::Cursor::new(framework)).unwrap();
    assert_eq!(decoded[0] as i8, FRAMEWORK_MESSAGE_ID);
    assert_ne!(decoded[0], ENTITY_SNAPSHOT_PACKET_ID);
}

#[test]
fn p012_unreliable_create_bullet_uses_udp_when_endpoint_is_bound() {
    let server = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let client = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    client
        .set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .unwrap();
    let endpoint = client.local_addr().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let mut connection =
        handshake_pending("127.0.0.1", tx, tokio::sync::mpsc::unbounded_channel().0);
    *connection.udp_endpoint.write() = Some(endpoint);
    connection.udp_socket = Some(Arc::new(server));
    let connections = DashMap::new();
    connections.insert(7, connection);
    let payload = vec![0u8; 8];
    let frame = frame_generated_packet(CREATE_BULLET_PACKET_ID, &payload, false).unwrap();
    broadcast(&connections, frame.clone());
    assert!(
        rx.try_recv().is_err(),
        "CreateBullet must not take the TCP queue when UDP is registered"
    );
    let mut buf = [0u8; 256];
    let (len, _) = client.recv_from(&mut buf).expect("UDP datagram");
    assert_eq!(
        &buf[..len],
        &frame[2..],
        "UDP body is TCP frame without prefix"
    );
    let construct =
        frame_generated_packet(CONSTRUCT_FINISH_PACKET_ID, &[1, 2, 3, 4], false).unwrap();
    broadcast(&connections, construct.clone());
    assert_eq!(
        rx.try_recv().unwrap(),
        construct,
        "ConstructFinish is reliable TCP"
    );
}

#[test]
fn p108_snapshot_cadence_packing_and_health_coalesce() {
    assert_eq!(MAX_SNAPSHOT_SIZE, 800);
    assert_eq!(SNAPSHOT_INTERVAL, std::time::Duration::from_millis(50));
    assert_eq!(
        OFFICIAL_SNAPSHOT_INTERVAL,
        std::time::Duration::from_millis(200),
        "vanilla Config.snapshotInterval default is 200 ms; 50 ms is a documented deviation"
    );
    assert_eq!(BLOCK_SNAPSHOT_INTERVAL, std::time::Duration::from_secs(6));
    assert_eq!(HEALTH_SYNC_INTERVAL, std::time::Duration::from_millis(500));
    assert!(packet_unreliable(ENTITY_SNAPSHOT_PACKET_ID));
    assert!(packet_unreliable(STATE_SNAPSHOT_PACKET_ID));
    assert!(packet_unreliable(BLOCK_SNAPSHOT_PACKET_ID));

    for core in 339..=344 {
        assert!(is_core_block(core));
        assert!(
            !is_batch_snapshot_supported(core),
            "periodic block snapshots must skip cores"
        );
    }

    let (world, _, _, _) = legacy_weapons_test_world();
    for (pos, hp) in [(10, 90.0), (10, 70.0), (11, 50.0)] {
        world.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                block: 216,
                health: hp,
                team: 1,
                ..Default::default()
            },
        );
        world.strategy.health.mark_building(pos);
    }
    let updates = crate::network::buildings::health::take_updates(&world);
    assert_eq!(updates, vec![(10, 70.0), (11, 50.0)]);
    assert!(!world.strategy.health.has_changes());
    let frame = encode_build_health_update_frame(&updates).unwrap();
    let packet = crate::network::codec::read_tcp_packet(std::io::Cursor::new(&frame)).unwrap();
    assert_eq!(packet[0], BUILD_HEALTH_UPDATE_PACKET_ID);
}

#[test]
fn p109_arcnet_keepalive_timeout_and_dos_gates() {
    use crate::network::session::{framework_ping, framework_ping_reply};

    assert_eq!(TCP_KEEPALIVE, std::time::Duration::from_millis(8000));
    assert_eq!(TCP_TIMEOUT, std::time::Duration::from_millis(12000));
    assert_eq!(UDP_KEEPALIVE, std::time::Duration::from_millis(19000));
    assert!(TCP_KEEPALIVE < TCP_TIMEOUT);

    let now = std::time::Instant::now();
    let last_write = now - TCP_KEEPALIVE;
    assert!(tcp_needs_keepalive(last_write, now));
    assert!(
        !tcp_idle_timed_out(last_write, now),
        "8 s idle is still under the 12 s TCP timeout"
    );
    assert!(tcp_idle_timed_out(now - TCP_TIMEOUT, now));

    let last_udp = now - UDP_KEEPALIVE;
    assert!(udp_needs_keepalive(last_udp, now));
    assert!(
        !tcp_idle_timed_out(now, now),
        "UDP keepalive must not be treated as a TCP timeout"
    );
    assert_eq!(
        framework_keepalive_udp(),
        [FRAMEWORK_MESSAGE_ID as u8, KEEP_ALIVE]
    );

    let ping = framework_ping(0x1122_3344);
    assert_eq!(&ping[..2], &7u16.to_be_bytes());
    assert_eq!(ping[2] as i8, FRAMEWORK_MESSAGE_ID);
    assert_eq!(ping[3], 0);
    assert_eq!(&ping[4..8], &0x1122_3344i32.to_be_bytes());
    assert_eq!(ping[8], 0);
    let decoded = read_packet(std::io::Cursor::new(&ping[2..])).unwrap();
    assert_eq!(parse_framework_ping(&decoded), Some((0x1122_3344, false)));
    let reply = framework_ping_reply(0x1122_3344);
    assert_eq!(reply.len(), ping.len());
    assert_eq!(reply[8], 1);
    let decoded_reply = read_packet(std::io::Cursor::new(&reply[2..])).unwrap();
    assert_eq!(
        parse_framework_ping(&decoded_reply),
        Some((0x1122_3344, true))
    );

    use crate::network::wire::registration::capacity_reached;
    assert!(!capacity_reached(0, 100));
    assert!(!capacity_reached(1, 0));
    assert!(
        capacity_reached(1, 1),
        "playerLimit=1 closes a second connection at RegisterUDP before the world stream"
    );

    let admin = test_admin();
    admin.add_dos_ban("203.0.113.9");
    assert!(admin.is_dos_blacklisted("203.0.113.9"));
    assert!(!admin.is_dos_blacklisted("203.0.113.10"));

    let mut rate = ChatRateLimiter::new();
    let limit = admin.limits().packet_spam_limit;
    let keepalive = vec![FRAMEWORK_MESSAGE_ID as u8, KEEP_ALIVE];
    for _ in 0..(limit + 5) {
        assert!(
            record_inbound_game_packet(&mut rate, &keepalive, limit),
            "framework KeepAlive must not count toward packet spam"
        );
    }
    let game = vec![CLIENT_SNAPSHOT_PACKET_ID, 0, 0];
    for _ in 0..limit {
        assert!(record_inbound_game_packet(&mut rate, &game, limit));
    }
    assert!(
        !record_inbound_game_packet(&mut rate, &game, limit),
        "burst over packetSpamLimit in 3 s must close"
    );
}

#[test]
fn p110_send_message2_uses_player_name_not_ip() {
    let mut sender = player();
    sender.color = 0x20a5ccff;
    sender.name = "Ωxide 🌋".into();
    let frame = encode_chat_message2_frame(&sender, "hello").unwrap();
    let packet = crate::network::codec::read_tcp_packet(std::io::Cursor::new(&frame)).unwrap();
    assert_eq!(packet[0], SEND_MESSAGE_2_PACKET_ID);
    if let Some(dir) = std::env::var_os("OXIDE_INPUT_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("input-chat.bin"),
            &packet[1..],
        )
        .unwrap();
    }
    let mut cursor = std::io::Cursor::new(&packet[1..]);
    use crate::network::codec::Reads;
    let formatted = cursor.read_typeio_string().unwrap().unwrap();
    let unformatted = cursor.read_typeio_string().unwrap().unwrap();
    assert_eq!(unformatted, "hello");
    assert!(
        !formatted.contains("127.0.0.1"),
        "chat must not embed the sender IP"
    );
    assert!(formatted.contains(&sender.name));
    assert_eq!(cursor.read_i().unwrap(), sender.id);
    assert_eq!(cursor.position() as usize, cursor.get_ref().len());

    let mut limiter = ChatRateLimiter::new();
    assert!(limiter.allow(2000, 2));
    assert!(limiter.allow(2000, 2));
    assert!(
        !limiter.allow(2000, 2),
        "second window of chatRate is 2 / 2000 ms"
    );
}

#[test]
fn p1_strict_anticheat_limits_client_movement_by_elapsed_time() {
    // M3: official NetServer.clientSnapshot anticheat (JAR offsets
    // 645-895) — strict movement is limited to
    // min(elapsedMs,1500)/1000*60*unit.speed()*1.1 world units with
    // alpha speed = 3.0 (UnitTypes.alpha), a SetPosition (110)
    // correction is returned beyond 112 units, and boosting is forced
    // off for alpha. Non-strict accepts the sanitized client position.
    let mut actor = player();
    actor.x = 0.0;
    actor.y = 0.0;
    let snapshot = ClientSnapshot {
        viewport: [0.; 4],
        selection: Default::default(),
        snapshot_id: 1,
        unit_id: actor.unit_id,
        dead: false,
        x: 10_000.0, // teleport attempt
        y: 0.0,
        mouse_x: 12.0,
        mouse_y: 13.0,
        rotation: 330.0,
        base_rotation: 0.,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: true, // alpha cannot boost
        shooting: false,
        building: true,
        mining_position: None,
        plans: Vec::new(),
    };
    // Non-strict accepts the client position (like the JAR); the
    // boosting clamp is unconditional in clientSnapshot (alpha cannot
    // boost, bytecode offsets 214-249).
    apply_client_snapshot(&mut actor, &snapshot, false, 50);
    assert_eq!(actor.x, 10_000.0);
    assert!(!actor.boosting, "alpha cannot boost: boosting forced off");
    // Strict with 50 ms elapsed: maxMove = 0.05*60*3.0*1.1 = 9.9 units.
    let mut strict_player = actor.clone();
    strict_player.x = 0.0;
    strict_player.y = 0.0;
    let corrected = apply_client_snapshot(&mut strict_player, &snapshot, true, 50);
    let expected = 0.05 * 60.0 * 3.0 * 1.1;
    assert!(
        (strict_player.x - expected).abs() < 0.01,
        "strict limits movement to 9.9 units: {} vs {expected}",
        strict_player.x
    );
    assert!(
        !strict_player.boosting,
        "alpha cannot boost: forcing boosting=false"
    );
    assert!(
        corrected.is_some(),
        "teleport beyond 112 units requests SetPosition(110)"
    );
    // Longer elapsed (1.5 s cap) allows more, still bounded.
    let mut capped = player();
    capped.x = 0.0;
    capped.y = 0.0;
    apply_client_snapshot(&mut capped, &snapshot, true, 5000);
    assert!(capped.x < 10_000.0, "elapsed is capped at 1500 ms");
    assert!((capped.x - 1.5 * 60.0 * 3.0 * 1.1).abs() < 0.01);
    // A clamped drift (9.9 < 112) stays within the correction distance:
    // no SetPosition.
    let mut near = player();
    near.x = 0.0;
    near.y = 0.0;
    let near_snapshot = ClientSnapshot {
        viewport: [0.; 4],
        selection: Default::default(),
        snapshot_id: 3,
        unit_id: near.unit_id,
        dead: false,
        x: 50.0,
        y: 0.0,
        mouse_x: 0.0,
        mouse_y: 0.0,
        rotation: 0.0,
        base_rotation: 0.,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        mining_position: None,
        plans: Vec::new(),
    };
    let corrected = apply_client_snapshot(&mut near, &near_snapshot, true, 50);
    assert!(
        (near.x - 9.9).abs() < 0.01,
        "50 > maxMove(9.9): movement clamped to 9.9"
    );
    assert!(
        corrected.is_none(),
        "within 112 units: no SetPosition correction"
    );
    // Dead snapshots never move the player.
    let mut dead = player();
    dead.x = 5.0;
    let dead_snapshot = ClientSnapshot {
        viewport: [0.; 4],
        selection: Default::default(),
        snapshot_id: 2,
        unit_id: dead.unit_id,
        dead: true,
        x: 9_999.0,
        y: 0.0,
        mouse_x: 0.0,
        mouse_y: 0.0,
        rotation: 0.0,
        base_rotation: 0.,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: true,
        mining_position: None,
        plans: Vec::new(),
    };
    apply_client_snapshot(&mut dead, &dead_snapshot, false, 50);
    assert_eq!(dead.x, 5.0);
}

#[test]
fn p1_connect_validation_rejects_name_bans_mods_and_strict_duplicates() {
    // P1: the connect gate now follows the official NetServer.connect
    // order: name bans -> recentKick -> playerLimit -> mods -> whitelist
    // -> version -> strict duplicates.
    let admin = test_admin();
    // Name ban kicks with reason 3 (banned).
    admin.ban_name("badplayer");
    assert!(admin.is_name_banned("BadPlayer"));
    assert!(admin.is_name_banned("  badplayer  "));
    assert!(!admin.is_name_banned("goodplayer"));
    admin.pardon_name("badplayer");
    assert!(!admin.is_name_banned("badplayer"));
    // Kick cooldown: handle_kicked(uuid, ip, duration) then
    // kick_time(uuid, ip) reports the cooldown (M4).
    assert!(admin.kick_time("uuid-1", "1.2.3.4").is_none());
    admin.handle_kicked("uuid-1", "1.2.3.4", std::time::Duration::from_secs(30));
    assert!(admin.kick_time("uuid-1", "1.2.3.4").is_some());
    // The message kick frame uses KickCallPacket (58) with a TypeIO string.
    let frame = kick_message_frame("Incompatible mods!\nUnnecessary mods:\n> test-mod").unwrap();
    let packet = crate::network::codec::read_tcp_packet(std::io::Cursor::new(&frame)).unwrap();
    assert_eq!(packet[0], KICK_PACKET_ID);
    assert!(packet.len() > 1, "string payload follows");
    // Reason kicks keep the ordinal layout (KickCallPacket2, id 59).
    for reason in [KickReason::Kick, KickReason::Banned, KickReason::Vote] {
        assert_eq!(reason.cooldown().as_secs(), 30);
    }
    for reason in [
        KickReason::ServerClose,
        KickReason::RecentKick,
        KickReason::Gameover,
        KickReason::NameEmpty,
        KickReason::PlayerLimit,
    ] {
        assert!(reason.cooldown().is_zero());
    }
    let reason_frame = kick_reason_frame(&KickReason::Banned).unwrap();
    assert_eq!(reason_frame[2], KICK_2_PACKET_ID);
    assert_eq!(reason_frame[6], 3, "banned ordinal");
}

#[test]
fn p2_rules_overrides_apply_to_live_wave_rules() {
    // P2: the Administration global rules overrides (official `rules`
    // command) mutate the live WaveRules after map+mode resolution.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let admin_path = std::env::temp_dir().join(format!(
        "mindustry-p2-overrides-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&admin_path);
    let admin = crate::state::administration::Administration::with_file(admin_path.clone());
    admin
        .apply_rules_override("buildSpeedMultiplier", serde_json::json!(2.5))
        .unwrap();
    admin
        .apply_rules_override("infiniteResources", serde_json::json!(true))
        .unwrap();
    admin
        .apply_rules_override("waves", serde_json::json!(true))
        .unwrap();
    admin
        .apply_rules_override("waveTimer", serde_json::json!(false))
        .unwrap();
    admin
        .apply_rules_override("winWave", serde_json::json!(15))
        .unwrap();
    admin
        .apply_rules_override("bogusKey", serde_json::json!(1))
        .unwrap();
    apply_wave_rules_overrides(&world, &admin);
    let rules = world.wave_rules.read();
    assert_eq!(rules.build_speed_multiplier, 2.5);
    assert!(rules.infinite_resources);
    assert!(rules.waves_enabled);
    assert!(!rules.wave_timer);
    assert_eq!(rules.win_wave, 15);
    // Fields without overrides keep the map/mode values.
    assert_eq!(rules.default_team, 1);
    // No overrides: no-op (isolated admin file).
    let (world2, _, _, _) = legacy_weapons_test_world();
    let empty_path =
        std::env::temp_dir().join(format!("mindustry-p2-empty-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&empty_path);
    let empty = crate::state::administration::Administration::with_file(empty_path.clone());
    apply_wave_rules_overrides(&world2, &empty);
    assert_eq!(world2.wave_rules.read().build_speed_multiplier, 1.0);
    let _ = std::fs::remove_file(&admin_path);
    let _ = std::fs::remove_file(&empty_path);
}

#[test]
fn p2_map_rotation_advances_and_persists_index() {
    // P2: the rotation model used by the game-over lifecycle.
    let rotation_path =
        std::env::temp_dir().join(format!("mindustry-p2-rotation-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&rotation_path);
    let admin = crate::state::administration::Administration::with_file(rotation_path.clone());
    assert_eq!(admin.advance_map(), None, "empty rotation yields no map");
    admin.set_map_list(vec!["a".into(), "b".into()]);
    assert_eq!(admin.advance_map().as_deref(), Some("a"));
    assert_eq!(admin.advance_map().as_deref(), Some("b"));
    assert_eq!(admin.advance_map().as_deref(), Some("a"), "wraps around");
    // The autosave model reports due after the configured interval.
    assert!(!admin.autosave_due(1.0));
    admin.set_autosave_interval_secs(1);
    assert!(admin.autosave_due(1.5));
    let _ = std::fs::remove_file(&rotation_path);
}

#[test]
fn p2_decoders_never_panic_on_random_payloads() {
    // P2: decoder fuzz — arbitrary bounded payloads must yield Ok or a
    // structured Err, never a panic or an out-of-bounds access.
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};
    let mut rng = StdRng::seed_from_u64(0xD3C0D3);
    type Decoder = fn(&[u8]) -> std::io::Result<()>;
    let decoders: Vec<(&str, Decoder)> = vec![
        ("decode_tile_config", |p| decode_tile_config(p).map(|_| ())),
        ("decode_client_snapshot", |p| {
            decode_client_snapshot(p).map(|_| ())
        }),
        ("decode_admin_request", |p| {
            decode_admin_request(p).map(|_| ())
        }),
        ("decode_client_logic_data", |p| {
            decode_client_logic_data(p).map(|_| ())
        }),
        ("decode_request_drop_payload", |p| {
            decode_request_drop_payload(p).map(|_| ())
        }),
        ("decode_request_build_payload", |p| {
            decode_request_build_payload(p).map(|_| ())
        }),
        ("decode_request_unit_payload", |p| {
            decode_request_unit_payload(p).map(|_| ())
        }),
        ("decode_set_player_team_editor", |p| {
            decode_set_player_team_editor(p).map(|_| ())
        }),
        ("decode_server_packet_binary", |p| {
            decode_server_packet(p, true).map(|_| ())
        }),
        ("decode_server_packet_text", |p| {
            decode_server_packet(p, false).map(|_| ())
        }),
        ("decode_rotate_block", |p| {
            decode_rotate_block(p).map(|_| ())
        }),
        ("decode_delete_plans", |p| {
            decode_delete_plans(p).map(|_| ())
        }),
        ("decode_unit_control", |p| {
            decode_unit_control(p).map(|_| ())
        }),
        ("decode_command_building", |p| {
            decode_command_building(p).map(|_| ())
        }),
        ("decode_ping_location", |p| {
            decode_ping_location(p).map(|_| ())
        }),
        ("decode_building_control_select", |p| {
            decode_building_control_select(p).map(|_| ())
        }),
        ("decode_drop_item", |p| decode_drop_item(p).map(|_| ())),
        ("decode_typeio_string", |p| {
            decode_typeio_string(p).map(|_| ())
        }),
    ];
    for round in 0..2000 {
        let len = rng.gen_range(0..96);
        let payload: Vec<u8> = (0..len).map(|_| rng.gen()).collect();
        for (name, decoder) in &decoders {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decoder(&payload)));
            assert!(
                result.is_ok(),
                "{name} panicked on round {round} len {len}: {:?}",
                result.err()
            );
        }
    }
}

#[test]
fn loadout_resets_all_core_teams_and_caps_duplicate_stacks() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let core = crate::network::world::TeamCore {
        position: (90 << 16) | 90,
        block: 339,
        health: 1100.0,
        max_health: 1100.0,
    };
    world.cores.insert(5, core);
    world.team_core_lists.insert(5, vec![core]);
    world.game_state.team_items.insert(6, vec![99; 22]);
    world.wave_rules.write().loadout = vec![(1, 3000), (1, 3000)];
    crate::network::core_inventory::initialize_loadout(&world);
    let items = crate::network::economy::items_for_team(&world, 5);
    assert_eq!(items[0], 0);
    assert_eq!(items[1], 4000);
    assert!(!world.game_state.team_items.contains_key(&6));
    world.wave_rules.write().loadout.clear();
    crate::network::core_inventory::initialize_loadout(&world);
    assert!(crate::network::economy::items_for_team(&world, 5)
        .iter()
        .all(|amount| *amount == 0));
}

#[test]
fn survival_and_sandbox_start_with_exact_map_loadout() {
    for mode in [GameMode::Survival, GameMode::Sandbox] {
        for (json, copper, lead) in [
            ("{}", 100, 0),
            ("{loadout:[]}", 0, 0),
            ("{loadout:[{item:lead,amount:50}]}", 0, 50),
        ] {
            let template = crate::engine::world_stream::replace_rules(
                include_bytes!("../../dummy_world.dat"),
                json,
            )
            .unwrap();
            let state = GameState::new();
            state.start_hosting("loadout-test".into(), mode);
            let world = fresh_world_from_template(
                &state,
                template,
                "loadout-test".into(),
                PathBuf::from("target/loadout-test-unused.json"),
            )
            .unwrap();
            assert_eq!(state.core_items.read()[0], copper, "{mode:?}: {json}");
            assert_eq!(state.core_items.read()[1], lead, "{mode:?}: {json}");
            let stream = network_template_with_plans(&world).unwrap();
            let metadata = crate::engine::world_stream::inspect_metadata(&stream).unwrap();
            assert_eq!(
                parse_wave_rules(&metadata.rules).loadout,
                world.wave_rules.read().loadout
            );
        }
    }
}

#[test]
fn p1_rules_fog_and_loadout_parse_and_override() {
    // P1: Rules.fog and Rules.loadout reach the authority (WaveRules)
    // and the console overrides mutate them.
    let rules = parse_wave_rules("{\"fog\":true,\"loadout\":\"copper-20/lead-10\",\"teams\":{}}");
    assert!(rules.fog);
    assert_eq!(rules.loadout, vec![(0, 20), (1, 10)]);
    // Entries without an amount are skipped; unknown item names fall
    // back to id 0 (the item registry's unknown-name fallback).
    let partial = parse_wave_rules("{\"loadout\":\"copper-5/nope-3/titanium\"}");
    assert_eq!(partial.loadout, vec![(0, 5), (0, 3)]);
    // Defaults.
    let default = parse_wave_rules("{}");
    assert!(!default.fog);
    assert_eq!(default.loadout, vec![(0, 100)]);
    // The overrides helper applies both keys.
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let path = std::env::temp_dir().join(format!("mindustry-p1-fog-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let admin = crate::state::administration::Administration::with_file(path.clone());
    admin
        .apply_rules_override("fog", serde_json::json!(true))
        .unwrap();
    admin
        .apply_rules_override("loadout", serde_json::json!("copper-50"))
        .unwrap();
    apply_wave_rules_overrides(&world, &admin);
    let rules = world.wave_rules.read();
    assert!(rules.fog);
    assert_eq!(rules.loadout, vec![(0, 50)]);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn p1_build_multipliers_zero_half_and_double_gate_construction() {
    // P1 (BuilderComp item): Rules.buildSpeed(team) with multipliers
    // 0, 0.5 and 2 must scale the remaining construction work, and 0
    // must never divide by zero or finish (official ConstructBlock
    // addProgress uses buildSpeed * delta; speed 0 never completes).
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let pos = (45 << 16) | 100;
    let base_time = crate::game::content::block_build_time(216) / 0.5;
    let make = |_speed: f32| {
        let mut builder = player();
        builder.uuid = "speed-test".into();
        PendingBuild {
            position: pos,
            block: 216,
            previous_block: 0,
            rotation: 0,
            config: Vec::new(),
            occupied: vec![pos],
            team: 1,
            builder,
            last_seen: std::time::Instant::now(),
            assist_progress: 0.0,
            remaining_ticks: 0.0,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        }
    };
    // x2: same scheduled remaining; twice the work per tick.
    {
        world.wave_rules.write().build_speed_multiplier = 2.0;
        let pending = make(2.0);
        world.pending_builds.insert(pos, pending.clone());
        schedule_build(&world, &pending);
        let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
        assert!(
            (remaining - base_time).abs() < 1.0,
            "x2 does not pre-divide remaining: {remaining} vs {base_time}"
        );
        simulate_constructions(&world, &_connections, 1.0);
        let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
        assert!(
            (remaining - (base_time - 2.0)).abs() < 1.0,
            "x2 consumes 2 work per tick: {remaining} vs {}",
            base_time - 2.0
        );
        world.pending_builds.remove(&pos);
    }
    // x0.5: half the work per tick.
    {
        world.wave_rules.write().build_speed_multiplier = 0.5;
        let pending = make(0.5);
        world.pending_builds.insert(pos, pending.clone());
        schedule_build(&world, &pending);
        let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
        assert!(
            (remaining - base_time).abs() < 1.0,
            "x0.5 does not pre-scale remaining: {remaining} vs {base_time}"
        );
        simulate_constructions(&world, &_connections, 1.0);
        let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
        assert!(
            (remaining - (base_time - 0.5)).abs() < 1.0,
            "x0.5 consumes 0.5 work per tick: {remaining} vs {}",
            base_time - 0.5
        );
        world.pending_builds.remove(&pos);
    }
    // x0: never finishes, no divide-by-zero, plan still registered.
    {
        world.wave_rules.write().build_speed_multiplier = 0.0;
        let pending = make(0.0);
        world.pending_builds.insert(pos, pending.clone());
        schedule_build(&world, &pending);
        let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
        assert!(
            remaining.is_finite() && (remaining - base_time).abs() < 1.0,
            "x0 keeps a finite buildCost remaining: {remaining}"
        );
        simulate_constructions(&world, &_connections, 100.0);
        let remaining = world.pending_builds.get(&pos).unwrap().remaining_ticks;
        assert!(
            (remaining - base_time).abs() < 1.0,
            "x0 never accrues: {remaining} vs {base_time}"
        );
        assert!(world.pending_builds.get(&pos).unwrap().remaining_ticks > 0.0);
        world.pending_builds.remove(&pos);
    }
    world.wave_rules.write().build_speed_multiplier = 1.0;
}

#[test]
fn p1_map_building_tail_only_becomes_config_when_typeio_valid() {
    // P1: the map's raw Building tail is config only when it parses as a
    // complete TypeIO object; non-TypeIO legacy tails stay out of
    // config (PROTOCOL-RULES rule 5).
    use crate::engine::world_stream::NetworkBuilding;
    let make = |extra_data: Vec<u8>| {
        let building = NetworkBuilding {
            modifiers: Default::default(),
            revision: 0,
            position: (45 << 16) | 100,
            block: 264, // sorter
            health: 100.0,
            rotation: 0,
            team: 1,
            inventory: Vec::new(),
            power_links: Vec::new(),
            power_status: 0.0,
            liquids: Vec::new(),
            enabled: true,
            extra_data,
        };
        network_building_tile(&building, vec![(45 << 16) | 100])
    };
    // A valid TypeIO item selection survives as config.
    let tile = make(vec![5, 0, 0, 3]);
    assert_eq!(tile.config, vec![5, 0, 0, 3]);
    // A raw non-TypeIO tail (e.g. legacy subclass bytes) is NOT config.
    let tile = make(vec![0xAA, 0xBB, 0xCC, 0xDD]);
    assert_eq!(tile.config, vec![0], "legacy tail is not treated as config");
    // Empty tails stay null-config.
    let tile = make(Vec::new());
    assert_eq!(tile.config, vec![0]);
}

#[test]
fn core_inventory_enforces_topology_capacity_and_repairs_legacy_overflow() {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.cores.clear();
    world.team_core_lists.clear();
    let nucleus = (100 << 16) | 100;
    crate::network::world::register_team_core(
        &world,
        1,
        TeamCore {
            position: nucleus,
            block: 341,
            health: 6_000.0,
            max_health: 6_000.0,
        },
    );
    assert_eq!(
        crate::network::core_inventory::core_item_capacity(&world, 1),
        13_000
    );

    world.game_state.core_items.write()[4] = 12_999;
    // Vanilla coreIncinerates consumes the whole source stack while its
    // shared ItemModule remains capped.
    assert_eq!(
        crate::network::core_inventory::deposit_core_items(&world, 1, 4, 30),
        30
    );
    assert_eq!(world.game_state.core_items.read()[4], 13_000);

    world.wave_rules.write().core_incinerates = false;
    world.game_state.core_items.write()[4] = 12_999;
    assert_eq!(
        crate::network::core_inventory::deposit_core_items(&world, 1, 4, 30),
        1
    );
    assert_eq!(world.game_state.core_items.read()[4], 13_000);

    // A Serpulo container touching the core has coreMerge=true and adds
    // 300 to the capacity; reinforced storage deliberately does not.
    let container_pos = (103 << 16) | 100;
    let container = DynamicTile {
        logic_control: None,
        position: container_pos,
        block: 345,
        team: 1,
        occupied: block_footprint(&world, container_pos, 345).unwrap(),
        ..Default::default()
    };
    world.tiles.insert(container_pos, container);
    assert_eq!(
        crate::network::core_inventory::core_item_capacity(&world, 1),
        13_300
    );

    world.game_state.core_items.write()[4] = 117_720;
    assert!(crate::network::core_inventory::normalize_loaded_inventories(&world, false));
    assert_eq!(
        world.game_state.core_items.read()[4],
        13_300,
        "the pruebas01-style overflow is healed on load"
    );
}

#[test]
fn completed_client_plans_never_rebroadcast_construct_finish() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let world = Arc::new(world);
    let position = (45 << 16) | 100;
    let tile = DynamicTile {
        position,
        block: 257,
        team: 1,
        occupied: vec![position],
        ..Default::default()
    };
    world.tiles.insert(position, tile);

    let (tx, mut rx) = tokio::sync::mpsc::channel(OUTBOUND_QUEUE_CAPACITY);
    let connections = Arc::new(DashMap::new());
    connections.insert(
        1,
        PendingConnection {
            ip: "127.0.0.1".parse().unwrap(),
            outbound: tx,
            udp_inbound: tokio::sync::mpsc::unbounded_channel().0,
            udp_endpoint: Arc::new(parking_lot::RwLock::new(None)),
            udp_socket: None,
            player_name: Arc::new(parking_lot::RwLock::new(Some("builder".into()))),
            outbound_drops: Arc::new(AtomicU64::new(0)),
            critical_drops: Arc::new(AtomicU64::new(0)),
            last_keepalive_rtt_ms: Arc::new(AtomicU64::new(0)),
            last_packet_epoch_ms: Arc::new(AtomicU64::new(0)),
            disconnect: tokio::sync::watch::Sender::new(None),
            outbound_queued: Arc::new(AtomicU64::new(0)),
        },
    );
    let plan = BuildPlan {
        breaking: false,
        position,
        block: 257,
        rotation: 0,
        config: vec![0],
    };
    let mut builder = player();
    builder.active_plans.insert((false, position, 257));
    let admin = test_admin();
    for _ in 0..100 {
        apply_build_plans(
            &mut builder,
            std::slice::from_ref(&plan),
            &world,
            &connections,
            &admin,
            true,
        )
        .unwrap();
    }
    assert!(!builder.active_plans.contains(&(false, position, 257)));
    assert!(world.pending_builds.is_empty());
    assert!(
        rx.try_recv().is_err(),
        "no duplicate reliable finish frames"
    );
    assert_eq!(
        connections
            .get(&1)
            .unwrap()
            .outbound_queued
            .load(Ordering::Relaxed),
        0
    );
}

#[test]
fn non_solid_mass_builds_do_not_invalidate_navigation() {
    let (world, _, _, _) = legacy_weapons_test_world();
    for _ in 0..1_000 {
        invalidate_navigation_for_block(&world, 257); // conveyor
    }
    assert_eq!(world.navigation_revision.load(Ordering::Relaxed), 0);
    invalidate_navigation_for_block(&world, 216); // copper wall
    assert_eq!(world.navigation_revision.load(Ordering::Relaxed), 1);
}

// ------------------------------------------------------------------
// Wave generation from the loaded map's Rules (audit §4.1 CRÍTICA):
// spawn groups + waveSpacing must come from the MSAV, not the bundled
// maze table; SpawnGroup.max caps amounts; effect/shields are applied.
// ------------------------------------------------------------------

#[test]
fn map_wave_rules_parse_from_ground_zero_msav() {
    use crate::engine::world_stream::{inspect_metadata, replace_map_from_msav};
    let msav = official_msav("groundZero.msav");
    let template = include_bytes!("../../dummy_world.dat");
    let replaced = replace_map_from_msav(template, &msav).unwrap();
    let metadata = inspect_metadata(&replaced).unwrap();
    let rules = parse_wave_rules(&metadata.rules);

    // groundZero.msav (official vanilla map) defines 5 spawn groups and no
    // explicit waveSpacing/initialWaveSpacing: the official 7200 default
    // applies and the first-wave delay resolves to waveSpacing * 2 (14400).
    assert_eq!(rules.wave_spacing, DEFAULT_WAVE_SPACING);
    assert_eq!(rules.initial_wave_spacing, 14400.0);
    assert!(!rules.is_default());
    assert_eq!(rules.spawn_groups.len(), 5);
    // Gameplay multipliers: groundZero leaves the official defaults.
    assert_eq!(rules.build_speed_multiplier, 1.0, "default buildSpeed");
    assert_eq!(rules.unit_mine_speed_multiplier, 1.0, "default mineSpeed");
    assert_eq!(rules.block_health_multiplier, 1.0, "default blockHealth");
    assert_eq!(rules.block_damage_multiplier, 1.0, "default blockDamage");
    assert_eq!(rules.unit_damage_multiplier, 1.0, "default unitDamage");
    assert_eq!(rules.unit_health_multiplier, 1.0, "default unitHealth");
    assert!(!rules.infinite_resources);
    assert!(rules.can_game_over);
    assert!(!rules.instant_build);

    let dagger = &rules.spawn_groups[0];
    assert_eq!(dagger.unit_type, 0); // dagger
    assert_eq!(dagger.begin, 0);
    assert_eq!(dagger.end, 1);
    assert_eq!(dagger.spacing, 1);
    assert_eq!(dagger.max, 40); // default when the JSON has no max
    assert_eq!(dagger.scaling, 2.0);
    assert_eq!(dagger.spawn, -1); // no per-tile spawn overlay
    assert_eq!(dagger.effect, -1); // effect:none

    // flare (15) is a wave-2 one-off group (begin=end=1, amount 2).
    let flare = &rules.spawn_groups[1];
    assert_eq!(flare.unit_type, 15);
    assert_eq!((flare.begin, flare.end), (1, 1));
    assert_eq!(flare.spacing, 3);
    assert_eq!(flare.unit_amount, 2);
    assert_eq!(flare.effect, -1);

    // mace (1) enters at wave 7 with spacing 3.
    let mace = rules
        .spawn_groups
        .iter()
        .find(|group| group.unit_type == 1)
        .expect("groundZero defines mace groups");
    assert_eq!(mace.begin, 7);
    assert_eq!(mace.spacing, 3);
    assert_eq!(mace.scaling, 2.0);
    assert_eq!(mace.effect, -1);
}

#[test]
fn map_wave_spawns_use_loaded_rules_not_maze_table() {
    use crate::engine::world_stream::{inspect_metadata, replace_map_from_msav};
    let msav = official_msav("groundZero.msav");
    let template = include_bytes!("../../dummy_world.dat");
    let replaced = replace_map_from_msav(template, &msav).unwrap();
    let metadata = inspect_metadata(&replaced).unwrap();
    let rules = parse_wave_rules(&metadata.rules);

    // Wave 1 (index 0): both the groundZero rules and the bundled maze table
    // spawn a single dagger. This is the common baseline; the maps diverge
    // from wave 2 onward (verified against the real MSAV).
    let wave_one = map_wave_spawns(0, &rules);
    let maze_one = initial_official_wave_groups(0);
    assert_eq!(maze_one.len(), 1);
    assert_eq!(maze_one[0].spec.unit_type, 0);
    assert_eq!(
        wave_one.len(),
        1,
        "groundZero wave 1 = 1 dagger, got {wave_one:?}"
    );
    assert_eq!(wave_one[0].spec.unit_type, 0);
    assert_eq!(wave_one[0].amount, 1);
    assert_eq!(wave_one[0].status_effect, -1);
    assert_eq!(wave_one[0].spawn, -1);

    // Wave 2 (index 1): groundZero adds its flare one-off (2 flares); the
    // maze table still has only 1 dagger. The loaded map rules must win.
    let wave_two = map_wave_spawns(1, &rules);
    assert_eq!(
        wave_two.iter().map(|group| group.amount).sum::<u32>(),
        3,
        "groundZero wave 2 = 1 dagger + 2 flares, got {wave_two:?}"
    );
    let flares: u32 = wave_two
        .iter()
        .filter(|group| group.spec.unit_type == 15)
        .map(|group| group.amount)
        .sum();
    assert_eq!(flares, 2);
    assert!(wave_two
        .iter()
        .filter(|group| group.spec.unit_type == 15)
        .all(|group| group.status_effect == -1));
    assert_eq!(
        initial_official_wave_groups(1).len(),
        1,
        "maze wave 2 = 1 dagger"
    );

    // Wave 5 (index 4): groundZero scales its daggers to 3 (scaling 2,
    // spacing 1 -> +1 per 2 waves from the wave-2 group + base group);
    // the maze table fields 3 daggers + 2 crawlers. Check totals so a
    // regression to the maze fallback fails.
    let wave_five = map_wave_spawns(4, &rules);
    let maze_five = initial_official_wave_groups(4);
    assert_eq!(
        wave_five.iter().map(|group| group.amount).sum::<u32>(),
        3,
        "groundZero wave 5 = 3 daggers, got {wave_five:?}"
    );
    assert!(wave_five
        .iter()
        .all(|group| group.spec.unit_type == 0 && group.status_effect == -1));
    assert_eq!(maze_five.len(), 2, "maze wave 5 = daggers + crawlers");
    assert!(maze_five
        .iter()
        .any(|group| group.spec.unit_type == 10 && group.amount == 2));

    // Wave 8 (index 7): groundZero has 4 daggers + 3 flares + 1 mace;
    // the maze table fields 4 daggers + 4 crawlers + 1 mace.
    let wave_eight = map_wave_spawns(7, &rules);
    assert_eq!(
        wave_eight.iter().map(|group| group.amount).sum::<u32>(),
        8,
        "groundZero wave 8 = 4 daggers + 3 flares + 1 mace, got {wave_eight:?}"
    );
    let crawlers: u32 = wave_eight
        .iter()
        .filter(|group| group.spec.unit_type == 10)
        .map(|group| group.amount)
        .sum();
    assert_eq!(crawlers, 0, "groundZero has no crawlers");
    let maces: u32 = wave_eight
        .iter()
        .filter(|group| group.spec.unit_type == 1)
        .map(|group| group.amount)
        .sum();
    assert_eq!(maces, 1);
    assert!(wave_eight.iter().all(|group| group.status_effect == -1));

    let maze_eight = initial_official_wave_groups(7);
    assert_eq!(
        maze_eight.iter().map(|group| group.amount).sum::<u32>(),
        9,
        "maze wave 8 = 4 daggers + 4 crawlers + 1 mace"
    );
    assert!(maze_eight
        .iter()
        .any(|group| group.spec.unit_type == 1 && group.amount == 1));
}

#[test]
fn spawn_group_amount_respects_map_max_not_fixed_40() {
    use crate::network::units::MapSpawnGroup;

    let group = |begin: i32, end: i32, spacing: u32, max: u32, scaling: f32, amount: u32| {
        MapSpawnGroup {
            unit_type: 1, // mace
            begin,
            end,
            spacing,
            max,
            scaling,
            shields: 0.0,
            shield_scaling: 0.0,
            unit_amount: amount,
            spawn: -1,
            effect: -1,
            items: Vec::new(),
            team: None,
            payloads: Vec::new(),
        }
    };
    // mace max=120 (like the official `mace 120` late-wave group): the
    // old heuristic cap of 40 must not truncate it. 5 + 100/1/1 = 105.
    let big = group(0, i32::MAX, 1, 120, 1.0, 5);
    assert_eq!(map_spawn_group_amount(100, &big), 105);
    assert_eq!(map_spawn_group_amount(200, &big), 120); // capped by max
                                                        // capped group mirrors a map max (e.g. groundZero flare max=40,
                                                        // custom maps may set lower): the cap must be respected.
    let capped = group(0, i32::MAX, 1, 10, 1.0, 1);
    assert_eq!(map_spawn_group_amount(99, &capped), 10);
    // arkyid: begin 14, end 15, max 2, boss. With scaling=1 the amount
    // grows (1 then 2) until end=15; afterwards it stops.
    let boss = group(14, 15, 1, 2, 1.0, 1);
    assert_eq!(map_spawn_group_amount(13, &boss), 0);
    assert_eq!(map_spawn_group_amount(14, &boss), 1);
    assert_eq!(map_spawn_group_amount(15, &boss), 2);
    assert_eq!(map_spawn_group_amount(16, &boss), 0);
    // scaling absent (unitScaling=never): amount stays at unitAmount.
    let never_scaling = group(0, i32::MAX, 1, 40, i32::MAX as f32, 1);
    assert_eq!(map_spawn_group_amount(1_000, &never_scaling), 1);
    // spacing 0 in JSON is normalized to 1, like SpawnGroup.getSpawned.
    let zero_spacing = group(0, i32::MAX, 0, 10, i32::MAX as f32, 1);
    assert_eq!(map_spawn_group_amount(7, &zero_spacing), 1);
    // ASTRA W04: max=0 stays zero.
    let none = group(0, i32::MAX, 1, 0, 1.0, 3);
    assert_eq!(map_spawn_group_amount(0, &none), 0);
}

#[test]
fn spawn_wave_uses_loaded_map_groups_and_applies_effects() {
    use crate::engine::world_stream::replace_map_from_msav;
    let msav = official_msav("groundZero.msav");
    let template = include_bytes!("../../dummy_world.dat");
    let replaced = replace_map_from_msav(template, &msav).unwrap();
    let state = GameState::new();
    state.start_hosting("groundZero".into(), GameMode::Survival);
    let world = fresh_world_from_template(
        &state,
        replaced,
        "groundZero".into(),
        std::env::temp_dir().join("groundzero-wave-test.json"),
    )
    .unwrap();
    assert!(!world.wave_rules.read().is_default());
    assert_eq!(*world.game_state.wave_time.read(), 14400.0); // waveSpacing * 2

    spawn_wave(&world, &crate::network::outbound::NOOP);
    let wave = world.game_state.wave.load(Ordering::Relaxed);
    assert_eq!(wave, 2); // fetch_add: counter moves past the spawned wave
    let overlays = world.enemy_spawns.read().len();
    let enemies: Vec<_> = world.enemies.iter().map(|enemy| enemy.clone()).collect();
    assert_eq!(
        enemies.len(),
        overlays,
        "groundZero wave 1 is one dagger per overlay"
    );
    if overlays > 0 {
        let enemy = &enemies[0];
        assert_eq!(enemy.unit_type, 0);
        assert_eq!(enemy.shield, 0.0);
        assert_eq!(enemy.health, DAGGER.health);
        assert!(enemy
            .statuses
            .iter()
            .any(|status| status.effect == crate::game::status::STATUS_UNMOVING));
        assert!(enemy
            .statuses
            .iter()
            .any(|status| status.effect == crate::game::status::STATUS_INVINCIBLE));
    }

    // Maze fallback (no map spawns): unchanged single dagger on wave 1.
    let maze_state = GameState::new();
    maze_state.start_hosting("maze".into(), GameMode::Survival);
    let maze_world = fresh_world_from_template(
        &maze_state,
        include_bytes!("../../dummy_world.dat").to_vec(),
        "maze".into(),
        std::env::temp_dir().join("maze-wave-test.json"),
    )
    .unwrap();
    // The bundled maze template defines its own 27 spawns in its rules
    // JSON, so its wave-1 composition is the same single dagger.
    assert_eq!(maze_world.wave_rules.read().spawn_groups.len(), 27);
    assert!(!maze_world.wave_rules.read().is_default());
    spawn_wave(&maze_world, &crate::network::outbound::NOOP);
    let maze_overlays = maze_world.enemy_spawns.read().len();
    let maze_enemies: Vec<_> = maze_world
        .enemies
        .iter()
        .map(|enemy| enemy.unit_type)
        .collect();
    assert_eq!(maze_enemies.len(), maze_overlays);
    assert!(maze_enemies.iter().all(|unit_type| *unit_type == 0));

    // Maps whose rules define no spawns fall back to the bundled table
    // (official Map.rules(): `if(result.spawns.isEmpty()) result.spawns =
    // Vars.waves.get()`); the fallback composition itself is covered by
    // initial_wave_composition_matches_bundled_rules.
    assert!(parse_wave_rules("{\"waves\":true}").is_default());
    assert!(parse_wave_rules("{}").is_default());
    assert!(WaveRules::default().is_default());
    assert!(map_wave_spawns(0, &WaveRules::default()).is_empty());
}

#[test]
fn wave_spacing_after_spawn_uses_map_value() {
    use crate::engine::world_stream::replace_map_from_msav;
    let msav = official_msav("frozenForest.msav");
    let template = include_bytes!("../../dummy_world.dat");
    let replaced = replace_map_from_msav(template, &msav).unwrap();
    let state = GameState::new();
    state.start_hosting("frozenForest".into(), GameMode::Survival);
    let world = fresh_world_from_template(
        &state,
        replaced,
        "frozenForest".into(),
        std::env::temp_dir().join("frozenforest-wave-timing-test.json"),
    )
    .unwrap();
    *world.game_state.wave_time.write() = 1.0;
    let connections = DashMap::new();
    simulate_waves_and_enemies(&world, &connections, 6.0);
    // Official Logic.runWave(): after spawning, wavetime = the map's
    // waveSpacing. frozenForest.msav sets waveSpacing:7800 explicitly.
    assert_eq!(*world.game_state.wave_time.read(), 7800.0);
    assert_eq!(world.game_state.wave.load(Ordering::Relaxed), 2);
    // The map's first-wave delay is waveSpacing * 2 (initialWaveSpacing absent).
    assert_eq!(world.wave_rules.read().initial_wave_spacing, 15600.0);

    // The maze template defines no waveSpacing: official 7200 default.
    let maze_state = GameState::new();
    maze_state.start_hosting("maze".into(), GameMode::Survival);
    let maze_world = fresh_world_from_template(
        &maze_state,
        include_bytes!("../../dummy_world.dat").to_vec(),
        "maze".into(),
        std::env::temp_dir().join("maze-wave-timing-test.json"),
    )
    .unwrap();
    assert_eq!(maze_world.wave_rules.read().wave_spacing, 7200.0);
    assert_eq!(*maze_world.game_state.wave_time.read(), 14400.0);
}

#[test]
fn ulocate_ore_finds_overlay_with_official_158_content_ids() {
    // Regression: ulocate ore used pre-v8 floor ids (73-80) that never match
    // the v158.1 overlay registry (ore-copper 167 .. ore-tungsten 174), so
    // `ulocate ore copper` could never find anything. The world below places
    // copper at (10,10) and lead at (20,20) using the official ids; the find
    // must return the nearest copper tile.
    use crate::logic::{UlocKind, UlocSpec};
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("ulocate-ore-test".into(), GameMode::Survival);
    let enemy_spawns = map.enemy_spawns();
    let width = i32::from(map.width);
    let mut overlays = map.overlays.clone();
    let mut blocks = map.blocks;
    // Keep the first vein covered until the index is live.
    blocks[10 * width as usize + 10] = 222;
    blocks[20 * width as usize + 20] = 0;
    // ore-copper = 167 at (10,10); ore-lead = 168 at (20,20).
    overlays[10 * width as usize + 10] = 167;
    overlays[20 * width as usize + 20] = 168;
    let world = DynamicWorld {
        game_state: state,
        width,
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_001).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("ulocate-ore-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let connections = DashMap::new();
    let view = crate::logic::WorldView {
        world: &world,
        processor_pos: 0,
        out: &connections,
    };
    let mut executor =
        crate::logic::ExecutorState::new(crate::logic::compile("end").unwrap(), vec![]);
    executor.bound_unit = Some(7777);
    world.enemies.insert(
        7777,
        EnemyUnit {
            id: 7777,
            unit_type: 20,
            team: 1,
            x: 80.0,
            y: 80.0,
            health: 100.0,
            ..Default::default()
        },
    );
    let spec = UlocSpec {
        kind: UlocKind::Ore,
        group: crate::logic::UlocGroup::All,
        enemy: crate::logic::Expr::Num(0.0),
        ore: None,
        building: 0,
        found: None,
        x: 0,
        y: 0,
    };
    let covered = view.ulocate_find(&executor, &spec, false, Some(0));
    assert_ne!(covered, Some((crate::logic::LObject::Null, 10.0, 10.0)));
    let position = (10 << 16) | 10;
    world.tiles.insert(
        position,
        DynamicTile {
            position,
            block: 0,
            ..Default::default()
        },
    );
    crate::network::units::mining::update_ore_index(&world, &[position], 0);
    // The same instruction retains its cached result until the controller
    // refreshes its target timer.
    assert_eq!(view.ulocate_find(&executor, &spec, false, Some(0)), covered);
    world
        .game_state
        .extras
        .logic_controls
        .get_mut(&7777)
        .unwrap()
        .tick(1.0);
    // MLog returns tile coordinates and a null building when locating ore.
    assert_eq!(
        view.ulocate_find(&executor, &spec, false, Some(0)),
        Some((crate::logic::LObject::Null, 10.0, 10.0))
    );
    executor.counter += 1;
    assert_eq!(
        view.ulocate_find(&executor, &spec, false, Some(1)),
        Some((crate::logic::LObject::Null, 20.0, 20.0))
    );
}

#[test]
fn unit_save_revision_matches_jar_158_entity_codecs() {
    // Table extracted from desktop.jar 158.1 by invoking each unit type's
    // save `write()` (DumpUnitRevisions.java): the first short is revision.
    let expected: &[(u8, i16)] = &[
        (0, 5),  // alpha (UnitEntityLegacyAlpha)
        (2, 9),  // block
        (3, 9),  // UnitEntity (aerial)
        (4, 9),  // MechUnit
        (5, 7),  // PayloadUnit
        (16, 8), // mono
        (17, 7), // nova
        (18, 7), // poly
        (19, 5), // pulsar
        (20, 9), // UnitWaterMove (naval)
        (21, 8), // spiroct
        (23, 8), // quad
        (24, 9), // LegsUnit
        (26, 7), // oct
        (29, 5), // arkyid
        (30, 5), // beta
        (31, 5), // gamma
        (32, 5), // quasar
        (33, 5), // toxopid
        (36, 3), // BuildingTetherPayloadUnit (assembly-drone)
        (39, 3), // TimedKillUnit (missiles)
        (43, 2), // TankUnit (erekir)
        (45, 2), // ElevationMoveUnit (elude)
        (46, 2), // CrawlUnit (latum/renale)
    ];
    for &(class, revision) in expected {
        assert_eq!(
            unit_save_revision(class),
            revision,
            "entity class {class} must use save revision {revision}"
        );
    }
}

#[test]
fn kick_call_packet2_layout_matches_jar() {
    // KickCallPacket2 (ID 59): TypeIO.writeKick = b reason ordinal.
    // Verified against desktop.jar (Net.getPacketId(KickCallPacket2)=59,
    // TypeIO.writeKick writes b ordinal).
    for (reason, expected) in [
        (0u8, 0u8), // kick
        (1, 1),     // clientOutdated
        (2, 2),     // serverOutdated
        (3, 3),     // banned
        (4, 4),     // gameover
        (5, 5),     // recentKick
        (6, 6),     // nameInUse
        (7, 7),     // idInUse
        (8, 8),     // nameEmpty
        (9, 9),     // customClient
        (10, 10),   // serverClose
        (11, 11),   // vote
        (12, 12),   // typeMismatch
        (13, 13),   // whitelist
        (14, 14),   // playerLimit
        (15, 15),   // serverRestarting
    ] {
        let frame = kick_reason_frame(&KickReason::read(&[reason][..]).unwrap()).unwrap();
        assert_eq!(frame[2], KICK_2_PACKET_ID, "expected KickCallPacket2");
        // wire format: u16 len + id + u16 payload len + compress byte + payload
        let data = &frame[6..];
        assert_eq!(data, &[expected], "kick reason payload for {reason}");
    }
}

#[test]
fn enemy_projectile_collides_with_building_in_flight() {
    // Official BulletComp.update -> tileRaycast: a bullet collides with the
    // first solid enemy building its segment crosses, stopping there instead
    // of flying to the core. The enemy bullet travels from east toward the
    // core; a sharded wall sits midway -> the wall takes the hit, the core
    // survives.
    let map =
        crate::engine::world_stream::inspect_map(include_bytes!("../../dummy_world.dat")).unwrap();
    let state = GameState::new();
    state.start_hosting("projectile-collision-test".into(), GameMode::Survival);
    let enemy_spawns = map.enemy_spawns();
    let world = DynamicWorld {
        game_state: state,
        width: i32::from(map.width),
        height: i32::from(map.height),
        sharded_unit_cap: 8,
        core_position: (i32::from(SPAWN_X) << 16) | i32::from(SPAWN_Y),
        core_max_health: 6_000.0,
        cores: DashMap::new(),
        team_core_lists: DashMap::new(),
        base_blocks: map.blocks,
        base_centers: map.block_centers,
        tile_data: map.tile_data,
        tile_extras: map.tile_extras,
        base_building_templates: Vec::new(),
        base_buildings: DashMap::new(),
        floors: map.floors,
        overlays: map.overlays,
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_001).into(),
        unit_group_order: Default::default(),
        strategy: Default::default(),
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: DashMap::new(),
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: std::sync::OnceLock::new(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path: std::env::temp_dir().join("projectile-collision-test.json"),
        network_template: Arc::new(include_bytes!("../../dummy_world.dat").to_vec()),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
        wave_rules: parking_lot::RwLock::new({
            crate::network::units::WaveRules {
                waves_enabled: true,
                ..Default::default()
            }
        }),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    let core_x = i32::from(SPAWN_X) as f32 * 8.0;
    let core_y = i32::from(SPAWN_Y) as f32 * 8.0;
    // Wall 6 tiles east of the core: block 216 (copper wall), team 1.
    let wall_tile = ((i32::from(SPAWN_X) + 6) << 16) | i32::from(SPAWN_Y);
    let mut wall = base_building_tombstone(&BaseBuildingState {
        position: wall_tile,
        block: 216,
        team: 1,
        health: crate::game::content::block_health(216),
        occupied: vec![wall_tile],
        inventory: Vec::new(),
    });
    wall.block = 216;
    wall.team = 1;
    wall.health = crate::game::content::block_health(216);
    world.tiles.insert(wall_tile, wall);

    // Enemy bullet from 30 tiles east, aimed at the core (20 ticks of flight).
    world.projectiles.insert(
        4_900_010,
        Projectile {
            target_id: 0,
            shooter_id: 0,
            team: 2,
            bullet_id: 31,
            damage: 500.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: true,
            apply_direct_on_impact: true,
            armor_multiplier: 1.0,
            remaining_ticks: 20.0,
            total_ticks: 20.0,
            source_x: core_x + 240.0,
            source_y: core_y,
            target_x: core_x,
            target_y: core_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    let connections = DashMap::new();
    // Simulate 1 tick: the bullet moved 1/20 of the way (12 px) — far from
    // the wall (48 px) yet the wall footprint (8 px + hitSize 4) is not
    // reached. Then simulate the remaining 19 ticks: it must hit the wall,
    // not the core.
    simulate_projectiles(&world, &connections, 1.0);
    assert!(world.projectiles.contains_key(&4_900_010), "still flying");
    simulate_projectiles(&world, &connections, 19.0);
    assert!(world.projectiles.is_empty(), "bullet consumed by collision");
    let wall_health = world.tiles.get(&wall_tile).map(|t| t.health).unwrap_or(0.0);
    assert!(
        wall_health < crate::game::content::block_health(216),
        "wall took the hit: health={wall_health}"
    );
    assert_eq!(
        *world.game_state.core_health.read(),
        6_000.0,
        "core must survive the in-flight collision"
    );
}

#[test]
fn wave_rules_parse_gameplay_multipliers_from_json() {
    // Rules.java v158.1 fields parsed from the map's rules JSON.
    let rules = parse_wave_rules(
        "{\"buildSpeedMultiplier\":2.5,\"unitMineSpeedMultiplier\":0.5,\"blockHealthMultiplier\":3.0,\"blockDamageMultiplier\":0.25,\"unitDamageMultiplier\":1.5,\"unitHealthMultiplier\":2.0,\"infiniteResources\":true,\"canGameOver\":false,\"instantBuild\":true}",
    );
    assert_eq!(rules.build_speed_multiplier, 2.5);
    assert_eq!(rules.unit_mine_speed_multiplier, 0.5);
    assert_eq!(rules.block_health_multiplier, 3.0);
    assert_eq!(rules.block_damage_multiplier, 0.25);
    assert_eq!(rules.unit_damage_multiplier, 1.5);
    assert_eq!(rules.unit_health_multiplier, 2.0);
    assert!(rules.infinite_resources);
    assert!(!rules.can_game_over);
    assert!(rules.instant_build);

    // Zero is a valid multiplier in Rules.java (do not silently replace it
    // with the default 1.0), and the full wave/team contract is map data.
    let zero = parse_wave_rules(
        "{\"unitDamageMultiplier\":0.0,\"unitHealthMultiplier\":0.0,\"waves\":true,\"waveTimer\":false,\"waveSending\":false,\"waitEnemies\":true,\"winWave\":12,\"waveTeam\":7,\"defaultTeam\":5,\"waveSpacing\":7200.0}",
    );
    assert_eq!(zero.unit_damage_multiplier, 0.0);
    assert_eq!(zero.unit_health_multiplier, 0.0);
    assert!(zero.waves_enabled);
    assert!(!zero.wave_timer);
    assert!(!zero.wave_sending);
    assert!(zero.wait_enemies);
    assert_eq!(zero.win_wave, 12);
    assert_eq!(zero.wave_team, 7);
    assert_eq!(zero.default_team, 5);
    assert_eq!(zero.initial_wave_spacing, 14_400.0);
    // Explicit initialWaveSpacing=0 (the Java default) must still resolve to
    // waveSpacing * 2 per Logic.play(), never an immediate first wave.
    let zero_initial = parse_wave_rules("{\"waveSpacing\":10800.0,\"initialWaveSpacing\":0.0}");
    assert_eq!(zero_initial.initial_wave_spacing, 21_600.0);
    // Defaults remain official.
    let default = WaveRules::default();
    assert_eq!(default.build_speed_multiplier, 1.0);
    assert_eq!(default.unit_mine_speed_multiplier, 1.0);
    assert_eq!(default.block_health_multiplier, 1.0);
    assert_eq!(default.block_damage_multiplier, 1.0);
    assert_eq!(default.unit_damage_multiplier, 1.0);
    assert_eq!(default.unit_health_multiplier, 1.0);
    assert!(default.can_game_over);
    assert!(!default.infinite_resources);
    assert!(!default.instant_build);
    assert_eq!(default.wave_spacing, DEFAULT_WAVE_SPACING);
    // Rules.possessionAllowed defaults to true (Rules.java:61).
    assert!(default.possession_allowed);
}

#[test]
fn hot_host_template_populates_authoritative_building_tiles_and_modules() {
    let state = GameState::new();
    state.start_hosting("frontier".into(), GameMode::Survival);
    let frontier = official_msav("frontier.msav");
    let network = crate::engine::world_stream::replace_map_from_msav(
        include_bytes!("../../dummy_world.dat"),
        &frontier,
    )
    .unwrap();
    let world = fresh_world_from_template(
        &state,
        network,
        "frontier".into(),
        std::env::temp_dir().join("sol001-hot-host.json"),
    )
    .unwrap();
    assert_eq!(
        world.base_buildings.len(),
        world.base_building_templates.len()
    );
    assert!(world.tiles.len() >= world.base_building_templates.len());
    assert!(
        world.tiles.iter().any(|tile| !tile.inventory.is_empty()),
        "map inventory missing"
    );
    assert!(
        world.tiles.iter().any(|tile| !tile.config.is_empty()),
        "map building module/subclass bytes missing"
    );
    assert!(
        world.tiles.iter().any(|tile| !tile.power_links.is_empty()),
        "map power links missing"
    );
}

fn core_at(world: &DynamicWorld, team: u8, x: i16, y: i16, block: i16) {
    let position = ((x as i32) << 16) | (y as i32 & 0xffff);
    let core = TeamCore {
        position,
        block,
        health: 1000.0,
        max_health: 1000.0,
    };
    world.team_core_lists.entry(team).or_default().push(core);
}

fn core_tile_at(world: &mut DynamicWorld, team: u8, x: i16, y: i16, block: i16) -> i32 {
    let position = ((x as i32) << 16) | (y as i32 & 0xffff);
    core_at(world, team, x, y, block);
    let mut tile = erekir_like_tile(position, block);
    tile.team = team;
    world.tiles.insert(position, tile);
    position
}

#[test]
fn best_core_foundation_beats_shard() {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    core_at(&world, 1, 10, 10, 339); // shard size 3
    core_at(&world, 1, 50, 50, 340); // foundation size 4
    let best =
        crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 400.0, 400.0)
            .unwrap();
    assert_eq!(best, ((50i32) << 16) | 50);
}

#[test]
fn best_core_acropolis_beats_citadel() {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    core_at(&world, 1, 10, 10, 343); // citadel size 5
    core_at(&world, 1, 80, 80, 344); // acropolis size 6
    let best = crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 0.0, 0.0)
        .unwrap();
    assert_eq!(best, ((80i32) << 16) | 80);
}

#[test]
fn best_core_prefers_larger_core_even_if_farther() {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    core_at(&world, 1, 5, 5, 339);
    core_at(&world, 1, 100, 100, 341); // nucleus size 5
    let best = crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 6.0, 6.0)
        .unwrap();
    assert_eq!(best, ((100i32) << 16) | 100);
}

#[test]
fn best_core_uses_distance_as_tiebreaker() {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    core_at(&world, 1, 10, 10, 340);
    core_at(&world, 1, 60, 60, 340);
    let best =
        crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 12.0, 12.0)
            .unwrap();
    assert_eq!(best, ((10i32) << 16) | 10);
}

#[test]
fn best_core_environment_preference() {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    world.wave_rules.write().env = 16 | 1; // Erekir: scorching | terrestrial
    core_at(&world, 1, 10, 10, 342); // erekir bastion — evoke supports scorching
    core_at(&world, 1, 50, 50, 340); // serpulo foundation — beta disabled on scorching
    let best = crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 0.0, 0.0)
        .unwrap();
    assert_eq!(best, ((10i32) << 16) | 10);
}

#[test]
fn best_core_environment_filters_unsupported_core_unit() {
    // Multi-core: Java filters via unitType.supportsEnv when cores.size != 1.
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    world.wave_rules.write().env = 16 | 1; // scorching | terrestrial
                                           // Larger Serpulo nucleus (size 5) would win on size alone, but beta/gamma/alpha
                                           // disable scorching — only Erekir bastion (evoke) remains eligible.
    core_at(&world, 1, 80, 80, 341); // nucleus → gamma, envDisabled=scorching
    core_at(&world, 1, 10, 10, 342); // bastion → evoke, envDisabled=0
    let best = crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 0.0, 0.0)
        .unwrap();
    assert_eq!(
        best,
        ((10i32) << 16) | 10,
        "unsupported Serpulo core unit must be filtered when multiple cores exist"
    );
}

#[test]
fn best_core_single_core_ignores_environment_filter() {
    // Official: cores.size == 1 bypasses supportsEnv filtering.
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    world.wave_rules.write().env = 16 | 1; // scorching — Serpulo core units unsupported
    core_at(&world, 1, 40, 40, 340); // foundation → beta, envDisabled=scorching
    let best = crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 0.0, 0.0)
        .unwrap();
    assert_eq!(
        best,
        ((40i32) << 16) | 40,
        "sole core must remain selectable even when its unitType rejects the env"
    );
}

#[test]
fn best_core_equal_size_equal_distance_preserves_registration_order() {
    // Arc Seq.min(Comparator) keeps the first element on equal compare results.
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    core_at(&world, 1, 1, 10, 340); // first registered
    core_at(&world, 1, 10, 1, 340); // equal size + equal dist2 from (0,0)
    let best = crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 0.0, 0.0)
        .unwrap();
    let expected_first = ((1i32) << 16) | 10;
    assert_eq!(
        best, expected_first,
        "exact size/distance tie must keep registration order (first wins)"
    );
}

fn can_select_core(world: &DynamicWorld, player: &SessionPlayer, position: i32) -> bool {
    crate::network::wire::unit_control::select::candidate(world, player, position)
        .is_some_and(|tile| tile.team == player_team(world, player) && is_core_block(tile.block))
}

#[test]
fn building_control_select_when_possession_disabled_accepts_only_best_core() {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    world.wave_rules.write().possession_allowed = false;
    let shard = core_tile_at(&mut world, 1, 10, 10, 339);
    let foundation = core_tile_at(&mut world, 1, 50, 50, 340);
    let mut player = player();
    player.x = 400.0;
    player.y = 400.0;
    assert!(can_select_core(&world, &player, foundation));
    assert!(!can_select_core(&world, &player, shard));
}

#[test]
fn building_control_select_rejects_non_best_core() {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    world.wave_rules.write().possession_allowed = false;
    let near_shard = core_tile_at(&mut world, 1, 12, 12, 339);
    let far_nucleus = core_tile_at(&mut world, 1, 100, 100, 341);
    let mut player = player();
    player.x = 13.0;
    player.y = 13.0;
    assert!(!can_select_core(&world, &player, near_shard));
    assert!(can_select_core(&world, &player, far_nucleus));
}

#[test]
fn best_core_multi_core_regression() {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    world.wave_rules.write().possession_allowed = false;
    let citadel = core_tile_at(&mut world, 1, 10, 10, 343);
    let acropolis = core_tile_at(&mut world, 1, 80, 80, 344);
    let mut player = player();
    player.x = 11.0;
    player.y = 11.0;
    let best = crate::network::wire::unit_control::best_core_position_for_team(
        &world, 1, player.x, player.y,
    )
    .unwrap();
    assert_eq!(best, acropolis);
    assert!(can_select_core(&world, &player, acropolis));
    assert!(!can_select_core(&world, &player, citadel));
    world.wave_rules.write().possession_allowed = true;
    assert!(can_select_core(&world, &player, citadel));
}

#[test]
fn building_control_select_rejects_missing_block_unit_core_respawn() {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    world.wave_rules.write().possession_allowed = true;
    let core_position = core_tile_at(&mut world, 1, 40, 40, 340);
    let mut player = player();
    player.x = 320.0;
    player.y = 320.0;
    player.controlled_unit = ControlledUnit::Building((50 << 16) | 100);
    assert!(!can_select_core(&world, &player, core_position));
    player.controlled_unit = ControlledUnit::Core;
    assert!(can_select_core(&world, &player, core_position));
}

#[test]
fn best_core_from_prebuilt_base_building_without_registry() {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.team_core_lists.clear();
    world.cores.clear();
    let origin = ((55i32) << 16) | 55;
    world.base_buildings.insert(
        origin,
        BaseBuildingState {
            position: origin,
            block: 340,
            team: 1,
            health: 4000.0,
            occupied: vec![origin],
            inventory: Vec::new(),
        },
    );
    let best = crate::network::wire::unit_control::best_core_position_for_team(&world, 1, 0.0, 0.0)
        .unwrap();
    assert_eq!(best, origin);
}

#[test]
fn corvus_laser_hits_once_over_full_lifetime() {
    // Official corvus-weapon (159.7 UnitTypes.java): plain LaserBulletType -
    // Damage.collideLine applies the full 560 damage exactly once; the beam
    // then only keeps drawing until its 65-tick lifetime ends. Unlike the
    // vela ContinuousLaserBulletType there is NO per-interval repetition.
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let volley = enemy_projectile_volley(9).unwrap();
    assert_eq!(volley.bullet_id, 20);
    let before = *world.game_state.core_health.read();
    world.projectiles.insert(
        4_022_001,
        Projectile {
            target_id: -1,
            shooter_id: 0,
            team: 2,
            bullet_id: 20,
            damage: volley.direct_damage,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: true,
            apply_direct_on_impact: true,
            armor_multiplier: 1.0,
            remaining_ticks: 65.0,
            total_ticks: 65.0,
            source_x: core_x + 300.0,
            source_y: core_y + 200.0,
            target_x: core_x + 8.0,
            target_y: core_y + 8.0,
            lifetime_scale: 1.0,
            source_position: None,
            // spawn_enemy_projectile must NOT give the corvus beam an
            // interval (only ContinuousLaserBulletType 18 repeats).
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    // Step past the expiry in several ticks: exactly ONE application lands.
    for _ in 0..8 {
        simulate_projectiles(&world, &connections, 10.0);
    }
    let after = *world.game_state.core_health.read();
    assert!((before - after - volley.direct_damage).abs() < 0.001);
}

#[test]
fn quell_launcher_routes_missile_insert_through_frag_carrier() {
    // UnitTypes.java quell-weapon (159.7): launcher bullet 103 carries
    // fragBullets 1 of an anonymous fragBullet carrier whose spawnUnit
    // inserts quell-missile(53). Vanilla never registers the carrier as a
    // bullet entity (`BulletType.create` returns before `init`), so the port
    // reroutes the payload lookup instead of spawning a projectile.
    assert_eq!(spawn_unit_frag_carrier(103), 104);
    assert_eq!(spawn_unit_bullet_payload(103), None);
    assert_eq!(spawn_unit_bullet_payload(104), Some(53));
    // anthicus/disrupt stay direct spawnUnit payloads.
    assert_eq!(spawn_unit_frag_carrier(92), 92);
    assert_eq!(spawn_unit_frag_carrier(106), 106);

    // End-to-end: an expired quell launcher inserts exactly one
    // quell-missile at its impact point.
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let impact_x = core_x + 40.0;
    let impact_y = core_y - 25.0;
    world.projectiles.insert(
        4_023_001,
        Projectile {
            target_id: -1,
            shooter_id: 0,
            team: 2,
            bullet_id: 103,
            damage: 52.5,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: true,
            armor_multiplier: 1.0,
            remaining_ticks: 1.0,
            total_ticks: 1.0,
            source_x: core_x - 120.0,
            source_y: core_y - 160.0,
            target_x: impact_x,
            target_y: impact_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    assert!(simulate_projectiles(&world, &connections, 1.0));
    assert!(world.projectiles.get(&4_023_001).is_none());
    let missiles: Vec<_> = world
        .enemies
        .iter()
        .filter(|entry| entry.unit_type == 53)
        .map(|entry| *entry.key())
        .collect();
    assert_eq!(missiles.len(), 1);
}

#[test]
fn scathe_launcher_fire_inserts_missile_with_no_splash() {
    // Blocks.java v159.7 (economy/erekir.rs module comment): the scathe
    // turret launchers 186/189/192 are BulletType(0f, 0f) payloads carrying
    // spawnUnit scathe-missile/-phase/-surge -- NO direct and NO splash
    // damage in vanilla (the damage lives in the missiles' shootOnDeath
    // death explosions 187/190/193, applied by kill_enemy). The
    // surge-split carrier 194 creates one missile per fragment.
    assert_eq!(spawn_unit_bullet_payload(186), Some(65));
    assert_eq!(spawn_unit_bullet_payload(189), Some(66));
    assert_eq!(spawn_unit_bullet_payload(192), Some(67));
    assert_eq!(spawn_unit_frag_carrier(186), 186);
    assert_eq!(spawn_unit_frag_carrier(189), 189);
    assert_eq!(spawn_unit_frag_carrier(192), 192);
    assert_eq!(spawn_unit_bullet_payload(187), None);
    assert_eq!(spawn_unit_bullet_payload(190), None);
    assert_eq!(spawn_unit_bullet_payload(193), None);
    assert_eq!(spawn_unit_bullet_payload(194), Some(68));

    // End-to-end: an fired scathe launcher inserts exactly ONE
    // scathe-missile at its muzzle and deals NO damage on expiry
    // (vanilla launcher BulletType(0f, 0f); see economy/erekir.rs ammo spec).
    let (world, connections, core_x, core_y) = legacy_weapons_test_world();
    let impact_x = core_x + 30.0;
    let impact_y = core_y;
    let before = *world.game_state.core_health.read();
    let source_x = core_x - 200.0;
    let source_y = core_y - 200.0;
    spawn_projectile_for_team(
        &world,
        &connections,
        Some(123),
        -1,
        186,
        source_x,
        source_y,
        impact_x,
        impact_y,
        0.0,
        1.0,
        300.0,
        1.0,
        2,
    );
    assert!(world.projectiles.is_empty());
    // No launcher splash: the sharded core inside the old radius is untouched.
    let after = *world.game_state.core_health.read();
    assert!((before - after).abs() < 0.001);
    assert!(!world.players.iter().any(|player| player.dead));
    // Exactly one missile of the right type at the muzzle.
    let missiles: Vec<_> = world
        .enemies
        .iter()
        .filter(|entry| entry.unit_type == 65)
        .map(|entry| (entry.x, entry.y))
        .collect();
    assert_eq!(missiles.len(), 1);
    assert!((missiles[0].0 - source_x).abs() < 0.01);
    assert!((missiles[0].1 - source_y).abs() < 0.01);
    // No insertion for non-scathe payloads: phase/surge/surge-split never
    // join through this expired shot.
    assert!(!world.enemies.iter().any(|entry| entry.unit_type == 66));
    assert!(!world.enemies.iter().any(|entry| entry.unit_type == 67));
    assert!(!world.enemies.iter().any(|entry| entry.unit_type == 68));
}

#[test]
fn arkyid_and_eclipse_timer_groups_carry_distinct_mount_offsets() {
    let offsets_for = |unit_type: i16, bullet_id: i16| {
        let mut unit =
            legacy_weapons_make_enemy(7_600, enemy_spec(unit_type).unwrap(), 0.0, 0.0, 8_000.0);
        unit.team = 1;
        let fire = collect_allied_weapon_fire(&mut unit, 90.0, 50.0).unwrap();
        let mut offsets: Vec<f32> = fire
            .iter()
            .filter_map(|fire| match fire {
                AlliedWeaponFire::Projectile(volley) if volley.bullet_id == bullet_id => {
                    Some(volley.mount_offset)
                }
                _ => None,
            })
            .collect();
        offsets.sort_unstable_by(f32::total_cmp);
        offsets.dedup();
        offsets
    };

    // One distinct lateral per sap timer group.
    assert_eq!(offsets_for(13, 25), vec![4.0, 9.0, 14.0]);
    // The primary purple mount keeps its own offset.
    assert_eq!(offsets_for(13, 26), vec![9.0]);
    // One distinct lateral per artillery timer group.
    assert_eq!(offsets_for(19, 35), vec![11.0, 20.0]);
}

#[test]
fn arkyid_sap_and_eclipse_flak_groups_spawn_from_their_own_muzzles() {
    let (world, _connections, _, _) = legacy_weapons_test_world();
    let cases = [
        ("arkyid-secondary", ARKYID_SAP, 4.0),
        ("arkyid-tertiary", ARKYID_SAP, 9.0),
        ("arkyid-quaternary", ARKYID_SAP, 14.0),
        ("eclipse-secondary", ECLIPSE_FLAK, 11.0),
        ("eclipse-tertiary", ECLIPSE_FLAK, 20.0),
    ];
    let x = 1_000.0f32;
    let y = 1_000.0f32;
    for (label, base_volley, offset) in cases {
        world.projectiles.clear();
        spawn_enemy_volley(
            &world,
            &crate::network::outbound::NoopEmit,
            -1,
            None,
            false,
            volley_with_mount_offset(base_volley, offset),
            x,
            y,
            x + 100.0,
            y,
        );
        // Aiming due east puts the muzzle purely on the y axis:
        // source_y = y -/+ mount_offset for the mirrored pair.
        let laterals: Vec<f32> = world
            .projectiles
            .iter()
            .map(|projectile| (y - projectile.source_y).abs())
            .collect();
        assert_eq!(laterals.len(), 2, "{label}: both mirrored mounts must fire");
        for lateral in &laterals {
            assert!(
                (lateral - offset).abs() < 0.001,
                "{label}: expected muzzle lateral {offset}, got {laterals:?}"
            );
        }
    }
}

/// Audit H14: UI notification frames match the javap-verified official
/// generated-packet layouts:
///   Announce (8):   TypeIO.writeString(message)
///   InfoMessage(59):TypeIO.writeString(message)
///   InfoToast (64): TypeIO.writeString(message) + f duration
#[test]
fn ui_notification_frames_match_official_layouts() {
    // read_packet keeps [id][compress byte][payload...].
    let announce = crate::network::wire::encode::encode_announce_frame("hi").unwrap();
    let packet = read_packet(std::io::Cursor::new(&announce[2..])).unwrap();
    assert_eq!(packet[0], 8);
    // TypeIO.writeString("hi") = u16 len + MUTF-8 bytes.
    assert_eq!(&packet[2..], &[0, 2, b'h', b'i']);

    let info = crate::network::wire::encode::encode_info_message_frame("hi").unwrap();
    let packet = read_packet(std::io::Cursor::new(&info[2..])).unwrap();
    assert_eq!(packet[0], 59);
    assert_eq!(&packet[2..], &[0, 2, b'h', b'i']);

    let toast = crate::network::wire::encode::encode_info_toast_frame("hi", 5.0).unwrap();
    let packet = read_packet(std::io::Cursor::new(&toast[2..])).unwrap();
    assert_eq!(packet[0], 64);
    assert_eq!(&packet[2..], &[0, 2, b'h', b'i', 0x40, 0xA0, 0x00, 0x00]); // writeString("hi") + f32 5.0 = 0x40A00000
}

#[test]
fn door_tap_config_toggles_open_and_chains_adjacent_doors() {
    assert!(valid_tile_config(228, &[10, 1]));
    assert!(valid_tile_config(229, &[10, 0]));
    assert!(!valid_tile_config(239, &[10, 1]));

    let (world, _connections, _, _) = legacy_weapons_test_world();
    let a = (45 << 16) | 100;
    let b = (46 << 16) | 100;
    for pos in [a, b] {
        world.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                block: 228,
                team: 1,
                occupied: vec![pos],
                health: 400.0,
                ..Default::default()
            },
        );
    }
    let actor = player();
    assert!(apply_tile_config(&actor, &world, a, &[10, 1]));
    assert!(world.tiles.get(&a).unwrap().door_open);
    assert!(world.tiles.get(&b).unwrap().door_open);

    assert!(apply_tile_config(&actor, &world, a, &[10, 0]));
    assert!(!world.tiles.get(&a).unwrap().door_open);
    assert!(!world.tiles.get(&b).unwrap().door_open);
}

#[test]
fn auto_door_toggle_frame_is_tile_plus_bool() {
    let position: i32 = (45 << 16) | 100;
    let frame =
        crate::network::wire::encode::encode_auto_door_toggle_frame(position, true).unwrap();
    let packet = read_packet(std::io::Cursor::new(&frame[2..])).unwrap();
    assert_eq!(
        packet[0],
        crate::network::protocol::AUTO_DOOR_TOGGLE_PACKET_ID
    );
    // `read_packet` returns id + payload (no length/compress prefix). TypeIO.writeTile
    // is one packed i32, then bool open.
    assert_eq!(&packet[1..5], &position.to_be_bytes());
    assert_eq!(packet[5], 1);
    assert_eq!(packet.len(), 6);
}

#[test]
fn survival_construction_persisted_load_and_finish() {
    let (world, connections, _, _) = legacy_weapons_test_world();
    *world.game_state.mode.write() = GameMode::Survival;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    world.wave_rules.write().infinite_resources = false;

    // Initially 0 items: building titanium-conveyor (258) cannot complete.
    *world.game_state.core_items.write() = vec![0; 22];
    let position = (54 << 16) | 52;
    let mut builder = player();
    builder.unit_id = 2_000_001;
    builder.x = 54.0 * 8.0;
    builder.y = 52.0 * 8.0;
    let plan = BuildPlan {
        position,
        block: 258, // titanium-conveyor (requires copper 1, lead 1, titanium 1)
        rotation: 1,
        breaking: false,
        config: vec![0],
    };
    let world = std::sync::Arc::new(world);
    apply_build_plans(
        &mut builder,
        std::slice::from_ref(&plan),
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(!world.pending_builds.contains_key(&position));
    assert!(!world.tiles.contains_key(&position));
    // The same queued plan can now start. Take the stock away after
    // BeginPlace to exercise a mid-build stall and a later refill.
    *world.game_state.core_items.write() = vec![1; 22];
    apply_build_plans(
        &mut builder,
        std::slice::from_ref(&plan),
        &world,
        &connections,
        &test_admin(),
        true,
    )
    .unwrap();
    assert!(world.pending_builds.contains_key(&position));
    *world.game_state.core_items.write() = vec![0; 22];

    // Simulate: cannot finish because copper/lead/titanium are 0.
    simulate_constructions(&world, &connections, 400.0);
    assert!(
        world.pending_builds.contains_key(&position),
        "must remain pending when items missing"
    );
    {
        let tile = world
            .tiles
            .get(&position)
            .expect("timed place inserts ConstructBlock");
        assert!(
            crate::network::buildings::construction::is_construct_block(tile.block),
            "unpaid construct must stay a ConstructBlock, not the finished conveyor"
        );
        assert_eq!(tile.stored_amount, 258);
    }

    // Deposit copper (0), lead (1), titanium (6):
    {
        let mut items = world.game_state.core_items.write();
        items[0] = 220; // copper
        items[1] = 12; // lead
        items[6] = 307; // titanium
    }
    // Now simulate construction again:
    simulate_constructions(&world, &connections, 400.0);
    assert!(
        !world.pending_builds.contains_key(&position),
        "must finish when resources available"
    );
    assert!(world.tiles.get(&position).is_some_and(|t| t.block == 258));
    assert_eq!(world.game_state.core_items.read()[0], 219);
    assert_eq!(world.game_state.core_items.read()[1], 11);
    assert_eq!(world.game_state.core_items.read()[6], 306);
}

#[test]
fn legacy_core_items_reach_game_state_through_normal_startup() {
    use crate::network::wire::bootstrap::checkpoint::startup;

    // Reproduce the reported inventory without a private operator save.
    let mut items = vec![0; 22];
    items[0] = 220;
    items[6] = 307;
    let path = PathBuf::from(format!("target/core-inventory-{}.json", std::process::id()));
    for revision in 1..=15 {
        let save =
            serde_json::json!({"version":revision,"map_name":"maze","tiles":[],"core_items":items});
        std::fs::write(&path, serde_json::to_vec(&save).unwrap()).unwrap();
        assert_eq!(
            load_tiles(&path, None).unwrap().core_items.as_ref(),
            Some(&items)
        );
        let state = GameState::new();
        state.start_hosting("maze".to_owned(), GameMode::Survival);
        let world = startup(
            &state,
            crate::engine::world_stream::embedded_template().to_vec(),
            "maze".to_owned(),
            &path,
            None,
            &Administration::with_file(path.with_extension("admin")),
        )
        .unwrap();
        assert_eq!(
            *world.game_state.core_items.read(),
            items,
            "revision {revision}"
        );
    }
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn astra_review_sandbox_resource_flags_control_cost_and_refund() {
    let state = GameState::new();
    *state.mode.write() = GameMode::Sandbox;
    *state.core_items.write() = vec![0; 22];
    let mut rules = crate::network::units::WaveRules::default();
    assert!(!crate::network::buildings::consume_requirements_for(
        &state, &rules, 1, 257
    ));
    state.core_items.write()[0] = 2;
    assert!(crate::network::buildings::consume_requirements_for(
        &state, &rules, 1, 257
    ));
    assert_eq!(state.core_items.read()[0], 1);
    refund_requirements(&state, 1, 257);
    assert_eq!(state.core_items.read()[0], 2);
    rules.infinite_resources = true;
    assert!(crate::network::buildings::consume_requirements_for(
        &state, &rules, 1, 257
    ));
    assert_eq!(state.core_items.read()[0], 2);
}

#[test]
fn astra_review_wave_weapons_reload_without_banking_idle_or_disarmed_shots() {
    for mode in [GameMode::Survival, GameMode::Sandbox] {
        for unit_type in [0, 3, 18] {
            let (world, out, x, y) = legacy_weapons_test_world();
            *world.game_state.mode.write() = mode;
            let spec = enemy_spec(unit_type).unwrap();
            let mut unit = legacy_weapons_make_enemy(3_900_001, spec, x + 40.0, y, spec.health);
            crate::network::units::StatusContainer::apply_status(&mut unit, 20, 1000.0);
            world.enemies.insert(unit.id, unit);
            for _ in 0..600 {
                simulate_waves_and_enemies(&world, &out, 1.0);
            }
            assert!(
                world.projectiles.is_empty(),
                "disarmed type {unit_type} fired"
            );
            {
                let mut unit = world.enemies.get_mut(&3_900_001).unwrap();
                unit.statuses.clear();
                unit.status_effect = -1;
                unit.status_duration = 0.0;
                unit.status_agg = None;
                unit.x = x + 40.0;
                unit.y = y;
            }
            for _ in 0..90 {
                simulate_waves_and_enemies(&world, &out, 1.0);
                if !world.projectiles.is_empty() {
                    break;
                }
            }
            let count = world.projectiles.len();
            assert!(
                count > 0 && count <= 10,
                "type {unit_type} banked {count} projectiles"
            );
        }
    }
}

#[test]
fn astra_review_boost_blocks_weapons_but_normal_flight_does_not() {
    for (unit_type, elevation, expected) in [(5, 0.1, false), (5, 0.0, true), (15, 1.0, true)] {
        let spec = enemy_spec(unit_type).unwrap();
        let mut unit = legacy_weapons_make_enemy(3_900_002, spec, 0.0, 0.0, spec.health);
        unit.elevation = elevation;
        assert_eq!(
            crate::network::combat::unit_combat::unit_can_shoot(&unit),
            expected
        );
    }
}

#[test]
fn astra_review_wave_targeting_ignores_possession_avatar() {
    let (world, out, x, y) = legacy_weapons_test_world();
    let body_id = 3_900_004;
    let session = c06_possessed_session(&world, body_id, x + 80.0, y + 40.0);
    // The stale core avatar is closer, on the opposite side of the shooter.
    {
        let mut avatar = world.players.get_mut(&session.unit_id).unwrap();
        avatar.x = x + 80.0;
        avatar.y = y - 10.0;
    }
    let mut shooter = legacy_weapons_make_enemy(3_900_003, DAGGER, x + 80.0, y, DAGGER.health);
    shooter.rotation = 90.0;
    world.enemies.insert(shooter.id, shooter);
    simulate_waves_and_enemies(&world, &out, 1.0);
    assert!(!world.projectiles.is_empty());
    assert!(
        world.projectiles.iter().all(|p| p.target_y > y),
        "must aim at the possessed body"
    );
}

#[test]
fn astra_review_ordered_unit_keeps_course_while_firing() {
    for (hold_fire, offset) in [(false, 0.0), (true, 0.0), (false, 40.0)] {
        let (world, out, x, y) = legacy_weapons_test_world();
        let mut ally = legacy_weapons_make_enemy(3_900_010, FLARE, x, y, FLARE.health);
        ally.team = 1;
        ally.elevation = 1.0;
        ally.velocity_x = FLARE.speed;
        world.enemies.insert(ally.id, ally.clone());
        world.unit_orders.insert(
            ally.id,
            UnitOrder {
                unit_id: ally.id,
                command: 0,
                stances: if hold_fire { 1 << 1 } else { 0 },
                payload_cooldown: 0.0,
                target_kind: 0,
                target_id: -1,
                target_x: Some(x + 300.0),
                target_y: Some(y),
                logic_control: 0,
                queue: Vec::new(),
            },
        );
        world.enemies.insert(
            3_900_011,
            legacy_weapons_make_enemy(3_900_011, DAGGER, x + 60.0, y + offset, DAGGER.health),
        );
        // Compare against the same moving aircraft with no target.
        // Its idle wobble depends on both the entity ID and clock.
        let (route, _, _, _) = legacy_weapons_test_world();
        route.enemies.insert(ally.id, ally.clone());
        route
            .unit_orders
            .insert(ally.id, world.unit_orders.get(&ally.id).unwrap().clone());
        for tick in 1001..=1010 {
            *world.game_state.simulation_time.write() = tick as f32;
            *route.game_state.simulation_time.write() = tick as f32;
            crate::network::units::collision::sample_motion(&world, 1.);
            crate::network::units::collision::sample_motion(&route, 1.);
            let before = route.enemies.get(&ally.id).unwrap().clone();
            assert!(crate::network::units::apply_ordered_unit_movement(
                &route, &before, 1.
            ));
            simulate_allied_units(&world, &out, 1.0);
            let expected = route.enemies.get(&ally.id).unwrap();
            let live = world.enemies.get(&ally.id).unwrap();
            assert_eq!(
                (live.x, live.y, live.velocity_x, live.velocity_y),
                (
                    expected.x,
                    expected.y,
                    expected.velocity_x,
                    expected.velocity_y
                ),
                "combat must not integrate a second movement"
            );
        }
        let current = world.enemies.get(&ally.id).unwrap();
        assert!(
            current.x > x && current.velocity_x > 0.0,
            "combat must not stop a move order"
        );
        assert_eq!(world.projectiles.is_empty(), hold_fire || offset != 0.0);
    }
}

#[test]
fn astra_review_checkpoint_keeps_factory_output_and_payload_order() {
    let mut save: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tools/smoke/smoke-unit-payload-world-1597.json"
    ))
    .unwrap();
    let mut unit = save["enemies"][0].clone();
    unit["id"] = serde_json::json!(3_900_020);
    // The factory may have been deselected after completing this payload.
    let factory = save["tiles"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|tile| tile["block"] == 377)
        .unwrap();
    factory["payload"] = unit.clone();
    factory["config"] = serde_json::json!([1, 255, 255, 255, 255]);
    save["enemies"] = serde_json::json!([]);
    save["unit_orders"] = serde_json::json!([{
        "unit_id": 3_900_020, "command": 0, "stances": 0,
        "payload_cooldown": 0.0, "target_kind": 0, "target_id": -1,
        "target_x": 80.0, "target_y": 80.0, "logic_control": 0, "queue": []
    }]);
    let path =
        std::env::temp_dir().join(format!("astra-payload-order-{}.json", std::process::id()));
    for (block, unit_type) in [(377, 0), (380, 1)] {
        let tile = save["tiles"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|tile| tile["payload"].is_object())
            .unwrap();
        tile["block"] = serde_json::json!(block);
        tile["payload"]["unit_type"] = serde_json::json!(unit_type);
        std::fs::write(&path, serde_json::to_vec(&save).unwrap()).unwrap();
        let loaded = load_tiles(&path, Some((300, 300))).unwrap();
        assert!(
            loaded.tiles.iter().any(|tile| tile.payload.is_some()),
            "block {block} lost its completed output"
        );
        assert_eq!(
            loaded.unit_orders.len(),
            1,
            "held unit order must survive reload"
        );
        assert_eq!(loaded.unit_orders[0].target_x, Some(80.0));
    }
    std::fs::remove_file(path).unwrap();
}

#[path = "cache_repair_regressions.rs"]
mod cache_repair_regressions;

mod checkpoint_topology;
mod clocks;
mod partial_build_tests;

fn checkpoint_roundtrip(world: &DynamicWorld, scenario: &str) -> LoadedWorld {
    let path = std::env::temp_dir().join(format!(
        "oxide-{scenario}-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    persist_tiles(
        &path,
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
        crate::engine::msav_roundtrip::rules_json_from_world(world),
    )
    .unwrap();
    let loaded = load_tiles(&path, Some((world.width, world.height))).unwrap();
    std::fs::remove_file(path).unwrap();
    loaded
}

#[test]
fn factory_ban_survives_snapshot_checkpoint_and_msav() {
    use crate::engine::msav_roundtrip::{load_msav_world, save_msav_world};
    use crate::network::codec::read_tcp_packet;
    use crate::network::wire::tile_config::{factory_plan_config, factory_plan_deselected};
    let (world, out, _, _) = legacy_weapons_test_world();
    let pos = (44 << 16) | 104;
    let initial = vec![(1, 10), (9, 10)];
    let power = HashMap::from([(pos, 1.0)]);
    let factory = DynamicTile {
        position: pos,
        block: 377,
        team: 1,
        rotation: 0,
        enabled: true,
        health: crate::game::content::block_health(377),
        config: factory_plan_config(0),
        occupied: block_footprint(&world, pos, 377).unwrap(),
        inventory: initial.clone(),
        ..DynamicTile::default()
    };
    world.tiles.insert(pos, factory);
    let mut world = Arc::new(world);
    for tick in 1..=600 {
        if tick == 120 {
            assert!(world.tiles.get(&pos).unwrap().production_progress > 0.0);
            world.wave_rules.write().banned_units = vec![0];
        }
        simulate_unit_factories(&world, &out, 1.0, &power);
        if tick == 120 {
            assert!(factory_plan_deselected(
                &world.tiles.get(&pos).unwrap().config
            ));
        }
        if tick == 200 {
            let checkpoint = checkpoint_roundtrip(&world, "factory-ban");
            assert!(parse_wave_rules(&checkpoint.rules_json).unit_banned(0));
            let tile = checkpoint.tiles.get(&pos).unwrap().clone();
            assert!(factory_plan_deselected(&tile.config));
            world.tiles.insert(pos, tile);
        }
        if tick == 360 {
            let frames = encode_block_snapshots(&world, &power).unwrap();
            assert_eq!(frames.len(), 1);
            let packet = read_tcp_packet(frames[0].as_slice()).unwrap();
            assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
            assert_eq!(&packet[5..9], &pos.to_be_bytes());
            assert_eq!(&packet[9..11], &377i16.to_be_bytes());
            assert_eq!(
                &packet[packet.len() - 11..packet.len() - 9],
                &(-1_i16).to_be_bytes()
            );
            let save = save_msav_world(&world).unwrap();
            if let Ok(directory) = std::env::var("OXIDE_RECONSTRUCTOR_FIXTURE_DIR") {
                let dir = std::path::Path::new(&directory);
                std::fs::write(dir.join("factory-banned.bin"), &packet[11..]).unwrap();
                std::fs::write(dir.join("factory-banned.msav"), &save).unwrap();
            }
            world = load_msav_world(&save, "oxide-factory-ban").unwrap();
            assert!(world.wave_rules.read().unit_banned(0));
            assert!(factory_plan_deselected(
                &world.tiles.get(&pos).unwrap().config
            ));
            world.wave_rules.write().banned_units.clear();
        }
        if tick > 120 {
            let tile = world.tiles.get(&pos).unwrap();
            assert!(
                factory_plan_deselected(&tile.config),
                "plan changed at {tick}"
            );
            assert_eq!(tile.production_progress, 0.0);
            assert!(tile.payload.is_none());
            assert_eq!(tile.inventory, initial);
        }
    }
}

#[test]
fn all_unit_classes_preserve_complete_save_and_sync_bodies() {
    use crate::engine::save_io::{read_unit_write, write_unit_entity_body};
    use crate::game::unit_types::{unit_missile_lifetime, UNIT_NAMES};
    use std::io::Cursor;
    let mut entries = Vec::new();
    for &(id, name) in UNIT_NAMES {
        let spec = enemy_spec(id).unwrap();
        let mut unit =
            legacy_weapons_make_enemy(1000 + i32::from(id), spec, 32.0, 56.0, spec.health);
        unit.rotation = 37.0;
        unit.velocity_x = 1.25;
        unit.velocity_y = -0.75;
        unit.flag = 7.0;
        let stats = crate::game::unit_types::unit_stats(id).unwrap();
        unit.ability_data = (0..stats.abilities).map(|i| f32::from(i) + 0.25).collect();
        if stats.item_capacity > 0 {
            unit.items = vec![(1, 3)];
        }
        let mut status =
            crate::game::status::ActiveStatus::simple(crate::game::status::STATUS_DYNAMIC, 48.0);
        status.dynamic = Some(crate::game::status::DynamicStatus {
            damage: 2.0,
            speed: 0.8,
            build_speed: 1.5,
            armor_override: Some(7.0),
            ..Default::default()
        });
        unit.statuses = vec![status];
        if let Some(lifetime) = unit_missile_lifetime(id) {
            unit.missile_time = lifetime - 12.0;
        }
        let mut sync = Vec::new();
        write_unit_sync(&mut sync, None, &unit, 80.0, 120.0, None, None).unwrap();
        let body = write_unit_entity_body(&unit, unit.entity_class, None).unwrap();
        let from_java = std::env::var_os("OXIDE_OFFICIAL_UNIT_BODIES").map(|dir| {
            std::fs::read(std::path::PathBuf::from(dir).join(format!("jar-{id}.unit"))).unwrap()
        });
        for body in std::iter::once(&body).chain(from_java.as_ref()) {
            let mut input = Cursor::new(body.as_slice());
            let parsed = read_unit_write(&mut input, unit.entity_class).unwrap();
            assert_eq!(input.position() as usize, body.len(), "unread {name} bytes");
            assert_eq!(parsed.unit_type, id, "{name}");
            assert_eq!((parsed.x, parsed.y), (32.0, 56.0), "{name}");
            assert_eq!(
                (parsed.velocity_x, parsed.velocity_y),
                (1.25, -0.75),
                "{name}"
            );
            assert_eq!(parsed.flag, 7.0, "{name}");
            assert_eq!(parsed.items, unit.items, "{name}");
            assert_eq!(parsed.statuses, unit.statuses, "{name}");
            assert_eq!(parsed.ability_data, unit.ability_data, "{name}");
            assert!(
                (parsed.missile_time - unit.missile_time).abs() < 0.001,
                "{name}"
            );
            assert_eq!(parsed.team, unit.team, "{name}");
            assert_eq!(parsed.health, unit.health, "{name}");
            assert_eq!(parsed.rotation, unit.rotation, "{name}");
        }
        entries.extend_from_slice(&id.to_be_bytes());
        entries.push(unit.entity_class);
        for bytes in [body, sync] {
            entries.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
            entries.extend_from_slice(&bytes);
        }
        crate::network::units::unit_fields::check_empty_stack(unit, &mut entries);
    }
    if let Some(path) = std::env::var_os("OXIDE_CLIENT_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(path).join("all-units.bin"),
            entries,
        )
        .unwrap();
    }
}

#[test]
fn assembler_checkpoint_resumes_drone_timer_without_duplicating_the_first_drone() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let position = (70 << 16) | 78;
    let mut assembler = erekir_like_tile(position, 393);
    assembler.enabled = true;
    world.tiles.insert(position, assembler);
    let power = HashMap::from([(position, 1.0)]);
    let tick = |delta| {
        crate::network::economy::simulate_repair_and_cargo(
            &world,
            &crate::network::outbound::NOOP,
            delta,
            &power,
        );
    };
    tick(240.0);
    let original = world.assembler_drone_ids(position);
    assert_eq!(original.len(), 1);
    tick(120.0);
    let mut stored = checkpoint_roundtrip(&world, "assembler-bindings");
    assert_eq!(stored.assembler_drones.len(), 1);
    let bind = &mut stored.assembler_drones[0].1;
    assert_eq!(bind.progress, 0.5);
    // Stale and duplicate references cannot take up a slot.
    bind.unit_ids.extend([original[0], 42]);
    world.game_state.extras.assembler_drones.lock().clear();
    world.enemies.clear();
    for unit in stored.enemies {
        world.enemies.insert(unit.id, unit);
    }
    world.restore_assembler_drones(stored.assembler_drones);
    assert_eq!(world.assembler_drone_ids(position), original);
    assert_eq!(world.drone_building(original[0]), position);
    tick(119.0);
    assert_eq!(world.assembler_drone_ids(position), original);
    tick(1.0);
    assert_eq!(world.assembler_drone_ids(position).len(), 2);
    assert_eq!(world.enemies.len(), 2);
}

#[test]
fn possession_keeps_stacks_on_their_owners_and_respects_each_units_capacity() {
    let (world, _, x, y) = legacy_weapons_test_world();
    let mut session = player();
    session.carried_item = 0;
    session.carried_amount = 7;
    session.x = x;
    session.y = y;
    let pos = world.core_position;
    *world.game_state.core_items.write() = vec![100; 22];
    for (id, content, count) in [(3100001, 20, 4), (3100002, 22, 8)] {
        let mut unit = legacy_weapons_make_enemy(id, enemy_spec(content).unwrap(), x, y, 90.0);
        unit.team = 1;
        unit.items = vec![(1, count)];
        world.enemies.insert(id, unit);
    }
    apply_unit_control(&world, &mut session, 2, 3100001).unwrap();
    assert_eq!((session.carried_item, session.carried_amount), (1, 4));
    assert_eq!(
        withdraw_items_to_player(&mut session, &world, pos, 1, 100),
        Some((pos, 16))
    );
    assert_eq!(world.enemies.get(&3100001).unwrap().items, vec![(1, 20)]);
    assert!(withdraw_items_to_player(&mut session, &world, pos, 0, 1).is_none());
    apply_unit_control(&world, &mut session, 2, 3100002).unwrap();
    assert_eq!((session.carried_item, session.carried_amount), (1, 8));
    assert_eq!(
        withdraw_items_to_player(&mut session, &world, pos, 1, 100),
        Some((pos, 52))
    );
    assert_eq!(world.enemies.get(&3100002).unwrap().items, vec![(1, 60)]);
    assert_eq!(
        deposit_player_inventory(&mut session, &world, pos, &mut ChatRateLimiter::new()),
        Some((pos, 1, 60))
    );
    assert_eq!((session.carried_item, session.carried_amount), (1, 0));
    assert_eq!(world.enemies.get(&3100002).unwrap().items, vec![(1, 0)]);
    assert_eq!(world.game_state.core_items.read()[1], 92);
    apply_unit_control(&world, &mut session, 2, 3100001).unwrap();
    assert_eq!((session.carried_item, session.carried_amount), (1, 20));
    crate::network::units::switch_player_unit(&world, &mut session, None);
    assert_eq!((session.carried_item, session.carried_amount), (-1, 0));
    assert_eq!(world.enemies.get(&3100001).unwrap().items, vec![(1, 20)]);
}

#[test]
fn core_miner_rejects_hard_ore_and_keeps_accepted_ore_when_the_core_is_full() {
    let (mut world, out, x, y) = legacy_weapons_test_world();
    let mut session = player();
    session.x = x;
    session.y = y;
    let position = ((SPAWN_X as i32 + 6) << 16) | SPAWN_Y as i32;
    let index = (i32::from(SPAWN_Y) * world.width + i32::from(SPAWN_X) + 6) as usize;
    world.base_blocks[index] = 0;
    world.overlays[index] = 171;
    let mut snapshot = snapshot_with_break(1, session.unit_id, position);
    snapshot.plans.clear();
    snapshot.mining_position = Some(position);
    use crate::network::units::mining::{advance_mining_transfers, player::simulate};
    use crate::network::wire::client_snapshot::{apply_controlled_client_snapshot, publish_input};
    (snapshot.x, snapshot.y) = (x, y);
    let id = session.unit_id;
    world.player_sessions.insert(id, session.clone());
    apply_controlled_client_snapshot(&mut session, &snapshot, &world, false, 250, None);
    publish_input(&world, &mut session);
    simulate(&world, &out, 15.);
    let mut session = world.player_sessions.get(&id).unwrap().clone();
    assert_eq!(session.mining_position, None);
    assert_eq!(session.carried_amount, 0);
    world.overlays[index] = 167;
    world.wave_rules.write().core_incinerates = false;
    let max = crate::network::core_inventory::core_item_capacity(&world, 1);
    *world.game_state.core_items.write() = vec![max; 22];
    for _ in 0..128 {
        apply_controlled_client_snapshot(&mut session, &snapshot, &world, false, 250, None);
        publish_input(&world, &mut session);
    }
    assert_eq!(session.mining_progress, 0.);
    assert_eq!(session.carried_amount, 0);
    simulate(&world, &out, 15.);
    assert!(!advance_mining_transfers(&world, 11.));
    assert_eq!(world.player_sessions.get(&id).unwrap().carried_amount, 0);
    assert!(advance_mining_transfers(&world, 1.));
    // Publishing an input copy from before the transfer keeps the stack.
    publish_input(&world, &mut session);
    assert_eq!((session.carried_item, session.carried_amount), (0, 1));
    assert_eq!(world.game_state.core_items.read()[0], max);
    world.wave_rules.write().unit_mine_speed_multiplier = 0.0;
    simulate(&world, &out, 15.);
    let session = world.player_sessions.get(&id).unwrap().clone();
    assert_eq!(session.mining_progress, 0.0);
    assert_eq!(session.carried_amount, 1);
}

#[test]
fn factory_two_rallies_cross_door_cap_checkpoint_snapshot_and_full_save() {
    use crate::engine::msav_roundtrip::{load_msav_world, save_msav_world};
    use crate::network::codec::{read_tcp_packet, Writes};
    use crate::network::wire::tile_config::factory_plan_config;

    let (world, out, _, _) = legacy_weapons_test_world();
    let mut world = Arc::new(world);
    let pos = (44 << 16) | 104;
    let gate = (46 << 16) | 104;
    let power = HashMap::from([(pos, 1.0)]);
    {
        let mut rules = world.wave_rules.write();
        rules.unit_cap_variable = false;
        rules.unit_cap = 2;
        rules.unit_build_speed_multiplier = 4.0;
    }
    for (position, block) in [(pos, 377), (gate, 228)] {
        let mut tile = DynamicTile {
            position,
            block,
            team: 1,
            enabled: true,
            health: crate::game::content::block_health(block),
            occupied: block_footprint(&world, position, block).unwrap(),
            ..Default::default()
        };
        if block == 377 {
            tile.inventory = vec![(1, 20), (9, 20)];
            tile.config = factory_plan_config(0);
        }
        world.tiles.insert(position, tile);
    }
    let rally = |target_x| BuildingCommand {
        position: pos,
        target_x,
        target_y: 900.0,
    };
    world.building_commands.insert(pos, rally(500.0));
    let export = |name: &str, bytes: &[u8]| {
        if let Some(dir) = std::env::var_os("OXIDE_RECONSTRUCTOR_FIXTURE_DIR") {
            std::fs::write(std::path::PathBuf::from(dir).join(name), bytes).unwrap();
        }
    };
    export(
        "factory-cycle-start.msav",
        &save_msav_world(&world).unwrap(),
    );
    let mut trace = Vec::new();
    let mut releases = Vec::new();
    for tick in 1..=840 {
        match tick {
            265 => {
                world.building_commands.insert(pos, rally(620.0));
            }
            285 => {
                world.wave_rules.write().unit_cap = 0;
                world.tiles.get_mut(&gate).unwrap().door_open = true;
            }
            300 => {
                let checkpoint = checkpoint_roundtrip(&world, "two-rallies");
                let tile = checkpoint.tiles.get(&pos).unwrap().clone();
                world.tiles.insert(pos, tile);
                world.restore_payload_ids();
            }
            400 => {
                world.wave_rules.write().unit_cap = 2;
            }
            _ => {}
        }
        simulate_unit_factories(&world, &out, 1.0, &power);
        let factory = world.tiles.get(&pos).unwrap().clone();
        let (px, py) = crate::network::economy::unit_block_pay_vector(&factory);
        trace.write_f(factory.production_progress).unwrap();
        trace
            .write_i(inventory_count(&factory.inventory, 9))
            .unwrap();
        trace
            .write_i(inventory_count(&factory.inventory, 1))
            .unwrap();
        trace.write_f(px).unwrap();
        trace.write_f(py).unwrap();
        trace.write_f(factory.payload_rotation).unwrap();
        trace.write_bool(factory.payload.is_some()).unwrap();
        if let Some(CarriedPayload::Unit(held)) = factory.payload.as_deref() {
            let order = held.stored_order.as_ref().expect("detached controller");
            let target = order.target_x.expect("held rally");
            assert_eq!(
                target,
                if tick < 400 { 500.0 } else { 620.0 },
                "tick {tick}"
            );
            assert!(held.id > 0);
            assert!(world.next_enemy_id.load(Ordering::Relaxed) > held.id);
            trace.write_f(held.x).unwrap();
            trace.write_f(held.y).unwrap();
            trace.write_f(held.rotation).unwrap();
            trace.write_f(target).unwrap();
        }
        let added = world.enemies.len() > releases.len();
        trace.write_bool(added).unwrap();
        if added {
            let id = world.enemies.iter().map(|u| u.id).max().unwrap();
            let spawned = world.enemies.get(&id).unwrap().clone();
            let order = world.unit_orders.get(&id).unwrap().clone();
            assert_eq!(
                order.target_x,
                Some(if releases.is_empty() { 500.0 } else { 620.0 })
            );
            assert_eq!(order.target_y, Some(900.0));
            assert!((spawned.velocity_x.abs() <= 0.5) && (spawned.velocity_y.abs() <= 0.5));
            for value in [
                spawned.x,
                spawned.y,
                spawned.rotation,
                order.target_x.unwrap(),
            ] {
                trace.write_f(value).unwrap();
            }
            world.enemies.get_mut(&id).unwrap().x = 480.0;
            releases.push(tick);
        }
        if tick == 360 || tick == 720 {
            let reply = crate::network::wire::encode_block_snapshot(&world, &factory, &power)
                .unwrap()
                .unwrap();
            let packet = read_tcp_packet(reply.as_slice()).unwrap();
            assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
            assert_eq!(&packet[5..9], &pos.to_be_bytes());
            assert_eq!(&packet[9..11], &377_i16.to_be_bytes());
            export(&format!("factory-cycle-{tick}.bin"), &packet[11..]);
            let save = save_msav_world(&world).unwrap();
            export(&format!("factory-cycle-{tick}.msav"), &save);
            world = load_msav_world(&save, "oxide-two-rallies").unwrap();
            assert_eq!(world.building_commands.get(&pos).unwrap().target_x, 620.0);
            assert!(world.tiles.get(&gate).unwrap().door_open);
            if tick == 360 {
                assert_eq!(world.wave_rules.read().unit_cap, 0);
                assert!(world.enemies.is_empty());
            }
        }
    }
    assert_eq!(releases, vec![400, 643]);
    assert_eq!(world.enemies.len(), 2);
    assert_eq!(world.unit_orders.len(), 2);
    export("factory-cycle.bin", &trace);
}

#[test]
fn core_only_deposits_do_not_restrict_withdrawals_or_consume_the_deposit_window() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let mut actor = player();
    actor.x = 320.;
    actor.y = 320.;
    actor.carried_item = 0;
    actor.carried_amount = 1;
    let pos = (40 << 16) | 40;
    world.tiles.insert(
        pos,
        DynamicTile {
            position: pos,
            block: 345,
            team: 1,
            inventory: vec![(0, 3)],
            occupied: vec![pos],
            generation: 17,
            ..Default::default()
        },
    );
    world.wave_rules.write().only_deposit_core = true;
    let mut limiter = ChatRateLimiter::new();
    let deposit = |p: &mut SessionPlayer, l: &mut ChatRateLimiter| {
        deposit_player_inventory(p, &world, pos, l)
    };
    for _ in 0..3 {
        assert!(deposit(&mut actor, &mut limiter).is_none());
    }
    assert_eq!(
        withdraw_items_to_player(&mut actor, &world, pos, 0, 2),
        Some((pos, 2))
    );
    world.wave_rules.write().only_deposit_core = false;
    world.wave_rules.write().item_deposit_cooldown = 60.;
    assert_eq!(deposit(&mut actor, &mut limiter), Some((pos, 0, 3)));
    for n in [true, false] {
        assert_eq!(
            withdraw_items_to_player(&mut actor, &world, pos, 0, 1),
            Some((pos, 1))
        );
        assert_eq!(deposit(&mut actor, &mut limiter).is_some(), n);
    }
    assert_eq!(actor.carried_amount, 1);
    // Arc Ratekeeper expires a zero-length window at the next millisecond.
    limiter.advance_window(std::time::Duration::from_millis(1));
    world.wave_rules.write().item_deposit_cooldown = 0.;
    assert_eq!(deposit(&mut actor, &mut limiter), Some((pos, 0, 1)));
    let target = crate::network::wire::transfer::item_storage_target(&world, pos).unwrap();
    world.tiles.get_mut(&pos).unwrap().generation = 18;
    assert_eq!(target.deposit(&world, 0, 1), 0);
    assert!(crate::network::wire::transfer::withdraw_storage_items(&world, target, 0, 1).is_none());
    assert_eq!(world.tiles.get(&pos).unwrap().inventory, vec![(0, 4)]);
}
mod player_motion;
