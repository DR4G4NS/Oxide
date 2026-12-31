use super::*;
use crate::network::buildings::construction::{construction_ticks, pending_construct_progress};
use crate::network::codec::read_tcp_packet;
use crate::network::outbound::FrameEmit;
use crate::network::world::BuildActivity;
use std::cell::RefCell;

const ORIGIN: i32 = (44 << 16) | 104;
const WALL: i16 = 221;

#[derive(Default)]
struct Events(RefCell<Vec<u8>>);

impl FrameEmit for Events {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().push(generated_packet_id(&frame));
    }
    fn enqueue_to(&self, _: i32, frame: Vec<u8>, _: bool) -> bool {
        self.broadcast(frame);
        true
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn setup() -> (Arc<DynamicWorld>, SessionPlayer, BuildPlan, BuildPlan) {
    let (world, _, _, _) = legacy_weapons_test_world();
    world.wave_rules.write().instant_build = false;
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![100; 22];
    let mut builder = player();
    builder.x = 44.0 * 8.0;
    builder.y = 104.0 * 8.0;
    let place = BuildPlan {
        position: ORIGIN,
        block: WALL,
        rotation: 0,
        breaking: false,
        config: vec![0],
    };
    let remove = BuildPlan {
        position: ORIGIN,
        block: -1,
        rotation: 0,
        breaking: true,
        config: vec![0],
    };
    (Arc::new(world), builder, place, remove)
}

fn fixture(name: &str, bytes: &[u8]) {
    if let Some(path) = std::env::var_os("OXIDE_CLIENT_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(path).join(name), bytes).unwrap();
    }
}

#[test]
fn partial_construct_reverses_on_tick_481_and_preserves_breaking_plan() {
    let (world, mut builder, place, remove) = setup();
    let events = Events::default();
    let admin = test_admin();
    apply_build_plans(&mut builder, &[place], &world, &events, &admin, true).unwrap();
    let total = construction_ticks(WALL, 1.0);
    assert!(total > 240.0);
    for _ in 0..240 {
        simulate_constructions(&world, &events, 1.0);
    }
    let progress = pending_construct_progress(&world, &world.pending_builds.get(&ORIGIN).unwrap());
    assert!((progress - 240.0 / total).abs() < 1e-5);
    assert_eq!(world.game_state.core_items.read()[2], 96);
    assert_eq!(world.game_state.core_items.read()[10], 90);
    apply_build_plans(
        &mut builder,
        std::slice::from_ref(&remove),
        &world,
        &events,
        &admin,
        true,
    )
    .unwrap();
    assert!(world.pending_breaks.is_empty());
    assert_eq!(events.0.borrow().as_slice(), &[BEGIN_PLACE_PACKET_ID]);
    for tick in 241..=480 {
        if tick % 12 == 0 {
            apply_build_plans(
                &mut builder,
                std::slice::from_ref(&remove),
                &world,
                &events,
                &admin,
                true,
            )
            .unwrap();
        }
        simulate_constructions(&world, &events, 1.0);
        if tick < 480 {
            let tile = world
                .tiles
                .get(&ORIGIN)
                .expect("reverse build removed too early");
            assert!((tile.production_progress - (480 - tick) as f32 / total).abs() < 1e-5);
        }
        if tick == 360 {
            let frames = encode_block_snapshots(&world, &HashMap::new()).unwrap();
            assert_eq!(frames.len(), 1);
            let packet = read_tcp_packet(frames[0].as_slice()).unwrap();
            assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
            assert_eq!(&packet[5..9], &ORIGIN.to_be_bytes());
            fixture("partial-360.bin", &packet[1..]);
            let entity = encode_initial_entity_snapshot_in(&builder, None, Some(&world)).unwrap();
            fixture("partial-entity-360.bin", &entity);
            // Two counts, entity id, class, abilities, aim, controller,
            // elevation, flag, health, shooting, mine tile and both Alpha mounts.
            let queue = 4 + 4 + 1 + 1 + 8 + 5 + 4 + 8 + 4 + 1 + 4 + 1 + 2 * 9;
            assert_eq!(&entity[queue..queue + 4], &1i32.to_be_bytes());
            assert_eq!(entity[queue + 4], 1, "remote beam must be a break");
            assert_eq!(&entity[queue + 5..queue + 9], &ORIGIN.to_be_bytes());
        }
    }
    // Both JARs retain one positive float remainder on tick 480.
    let remainder = world.tiles.get(&ORIGIN).unwrap().production_progress;
    assert_eq!(remainder, 3.7252903e-8);
    fixture("partial-480.bin", &remainder.to_be_bytes());
    simulate_constructions(&world, &events, 1.0);
    assert!(world.tiles.get(&ORIGIN).is_none());
    assert!(world.pending_builds.is_empty());
    assert!(world.tile_footprint.iter().all(|cell| *cell != ORIGIN));
    assert_eq!(world.game_state.core_items.read()[2], 98);
    assert_eq!(world.game_state.core_items.read()[10], 95);
    simulate_constructions(&world, &events, 1.0);
    assert_eq!(
        events.0.borrow().as_slice(),
        &[BEGIN_PLACE_PACKET_ID, DECONSTRUCT_FINISH_PACKET_ID]
    );
}

#[test]
fn campaign_dismantling_only_refunds_unlocked_materials() {
    use crate::network::codec::Writes;
    use crate::state::campaign::Base;
    let mut data = Vec::new();
    for mask in 0..=4 {
        let (world, mut builder, place, remove) = setup();
        let admin = test_admin();
        let events = Events::default();
        apply_build_plans(&mut builder, &[place], &world, &events, &admin, true).unwrap();
        for _ in 0..240 {
            simulate_constructions(&world, &events, 1.);
        }
        world.game_state.core_items.write().fill(0);
        let sector = "serpulo-170";
        world.wave_rules.write().details.sector = Some(sector.into());
        {
            let mut c = world.game_state.extras.campaign.lock();
            c.active = Some(sector.into());
            c.bases.insert(
                sector.into(),
                Base {
                    has_core: true,
                    waves: true,
                    ..Default::default()
                },
            );
            if mask & 1 != 0 {
                c.discover(0, 2);
            }
            if mask & 2 != 0 {
                c.discover(0, 10);
            }
        }
        apply_build_plans(
            &mut builder,
            std::slice::from_ref(&remove),
            &world,
            &events,
            &admin,
            true,
        )
        .unwrap();
        for tick in 241..=481 {
            if tick % 12 == 0 {
                apply_build_plans(
                    &mut builder,
                    std::slice::from_ref(&remove),
                    &world,
                    &events,
                    &admin,
                    true,
                )
                .unwrap();
            }
            if mask == 4 && tick == 361 {
                world.game_state.extras.campaign.lock().discover(0, 10);
            }
            simulate_constructions(&world, &events, 1.);
            let stock = world.game_state.core_items.read();
            for item in [2, 10] {
                data.write_i(stock[item]).unwrap();
            }
            drop(stock);
            if tick == 360 {
                let frames = encode_block_snapshots(&world, &HashMap::new()).unwrap();
                let packet = read_tcp_packet(frames[0].as_slice()).unwrap();
                assert_eq!(packet[0], BLOCK_SNAPSHOT_PACKET_ID);
                fixture(&format!("refund-{mask}.bin"), &packet[1..]);
            }
        }
        assert!(world.tiles.get(&ORIGIN).is_none());
        assert_eq!(
            world.game_state.core_items.read()[2],
            if mask & 1 != 0 { 2 } else { 0 }
        );
        assert_eq!(
            world.game_state.core_items.read()[10],
            if mask & 2 != 0 {
                5
            } else if mask == 4 {
                3
            } else {
                0
            }
        );
    }
    fixture("campaign-refunds.bin", &data);
}

#[test]
fn partial_construct_stalls_then_survives_pause_reload_and_resume() {
    let (world, mut builder, place, remove) = setup();
    let events = Events::default();
    let admin = test_admin();
    world.game_state.core_items.write()[10] = 0;
    apply_build_plans(
        &mut builder,
        std::slice::from_ref(&place),
        &world,
        &events,
        &admin,
        true,
    )
    .unwrap();
    assert!(world.tiles.get(&ORIGIN).is_none());
    assert!(world.pending_builds.is_empty());
    world.game_state.core_items.write()[10] = 1;
    apply_build_plans(
        &mut builder,
        std::slice::from_ref(&place),
        &world,
        &events,
        &admin,
        true,
    )
    .unwrap();
    world.game_state.core_items.write()[10] = 0;
    simulate_constructions(&world, &events, 500.0);
    assert_eq!(world.tiles.get(&ORIGIN).unwrap().production_progress, 0.0);
    assert_eq!(world.game_state.core_items.read()[2], 100);
    world.game_state.core_items.write()[10] = 100;
    simulate_constructions(&world, &events, 240.0);
    apply_build_plans(&mut builder, &[remove], &world, &events, &admin, true).unwrap();
    simulate_constructions(&world, &events, 100.0);
    apply_build_plans(&mut builder, &[], &world, &events, &admin, true).unwrap();
    let saved = world.tiles.get(&ORIGIN).unwrap().clone();
    assert_eq!(
        world.pending_builds.get(&ORIGIN).unwrap().activity,
        BuildActivity::Idle
    );
    simulate_constructions(&world, &events, 500.0);
    assert_eq!(
        world.tiles.get(&ORIGIN).unwrap().production_progress,
        saved.production_progress
    );
    let loaded = checkpoint_roundtrip(&world, "partial");
    let restored = loaded
        .tiles
        .get(&ORIGIN)
        .expect("ConstructBlock missing from checkpoint")
        .clone();
    assert_eq!(restored.payload_accum, saved.payload_accum);
    assert_eq!(restored.production_progress, saved.production_progress);
    world.tiles.insert(ORIGIN, restored);
    world.pending_builds.clear();
    *world.game_state.core_items.write() = loaded.core_items.unwrap();
    crate::network::simulation::remaining::restore_pending_from_construct(&world);
    assert!(!simulate_constructions(&world, &events, 500.0));
    apply_build_plans(&mut builder, &[place], &world, &events, &admin, true).unwrap();
    simulate_constructions(&world, &events, 500.0);
    assert_eq!(world.tiles.get(&ORIGIN).unwrap().block, WALL);
    // This one large step consumes more than the outstanding balance.
    // ConstructBuild never credits a negative remainder at settlement.
    let mut balances = Vec::new();
    for (item, expected) in [(2, 88), (10, 74)] {
        let actual = world.game_state.core_items.read()[item];
        assert_eq!(actual, expected);
        balances.extend_from_slice(&actual.to_be_bytes());
    }
    fixture("site-finish.bin", &balances);
    assert_eq!(
        events.0.borrow().as_slice(),
        &[BEGIN_PLACE_PACKET_ID, CONSTRUCT_FINISH_PACKET_ID]
    );
}

#[tokio::test]
async fn joining_replays_autonomous_sites_and_actual_builder_refs_before_snapshot() {
    use crate::network::{
        buildings::construction::construct_block_id,
        codec::Writes,
        protocol::{
            BEGIN_BREAK_PACKET_ID, BEGIN_PLACE_PACKET_ID, CONSTRUCT_FINISH_PACKET_ID,
            SET_TILE_PACKET_ID,
        },
        session::{replay_dynamic_tiles, replay_pending_breaks, replay_pending_builds},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    let (world, mut owner, _, _) = setup();
    world.tiles.clear();
    world.pending_builds.clear();
    world.pending_breaks.clear();
    owner.controlled_unit = ControlledUnit::Standard(87654);
    // First a completed wall awaiting a player's break. The remaining
    // positions hold an active player, a restored job and two unit sites.
    for x in [40, 44, 48, 52, 56] {
        let pos = (x << 16) | 48;
        let cells = vec![pos, pos + 1, pos + 65536, pos + 65537];
        let block = 217;
        let team = 2;
        let last_seen = std::time::Instant::now();
        let mut tile = DynamicTile {
            position: pos,
            block,
            occupied: cells.clone(),
            team,
            enabled: true,
            health: 100.,
            ..Default::default()
        };
        if x == 40 {
            world.pending_breaks.insert(
                pos,
                PendingBreak {
                    position: pos,
                    block,
                    occupied: cells,
                    dynamic: true,
                    team,
                    builder: owner.clone(),
                    last_seen,
                    remaining_ticks: crate::game::content::block_build_time(block),
                },
            );
        } else {
            tile.block = construct_block_id(block);
            tile.stored_item = if x == 56 { block } else { 0 };
            tile.stored_amount = i32::from(block);
            tile.production_progress = (x - 40) as f32 / 32.;
            tile.payload_accum = vec![0., 0., 12.];
            if x <= 48 {
                let mut builder = owner.clone();
                if x == 48 {
                    builder.unit_id = -1;
                    builder.controlled_unit = ControlledUnit::Core;
                }
                world.pending_builds.insert(
                    pos,
                    PendingBuild {
                        activity: BuildActivity::Idle,
                        position: pos,
                        block,
                        previous_block: 0,
                        rotation: 0,
                        config: vec![0],
                        occupied: cells,
                        team,
                        builder,
                        last_seen,
                        assist_progress: 0.,
                        remaining_ticks: 40.,
                        applied_assist: 0.,
                    },
                );
            }
        }
        world.tiles.insert(pos, tile);
    }
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = TcpStream::connect(server.local_addr().unwrap())
        .await
        .unwrap();
    let (_, mut writer) = server.accept().await.unwrap().0.into_split();
    replay_dynamic_tiles(&mut writer, &world).await.unwrap();
    replay_pending_builds(&mut writer, &world.pending_builds)
        .await
        .unwrap();
    replay_pending_breaks(&mut writer, &world).await.unwrap();
    for frame in encode_block_snapshots(&world, &HashMap::new()).unwrap() {
        writer.write_all(&frame).await.unwrap();
    }
    writer.shutdown().await.unwrap();
    let mut raw = Vec::new();
    client.read_to_end(&mut raw).await.unwrap();
    let mut remaining = raw.as_slice();
    let mut data = Vec::new();
    for (i, kind) in [
        CONSTRUCT_FINISH_PACKET_ID,
        SET_TILE_PACKET_ID,
        SET_TILE_PACKET_ID,
        BEGIN_PLACE_PACKET_ID,
        BEGIN_PLACE_PACKET_ID,
        BEGIN_BREAK_PACKET_ID,
        BLOCK_SNAPSHOT_PACKET_ID,
    ]
    .into_iter()
    .enumerate()
    {
        let packet = read_tcp_packet(&mut remaining).unwrap();
        assert_eq!(packet[0], kind);
        match i {
            0 => assert_eq!(&packet[7..12], &[0; 5]),
            3 | 5 => {
                assert_eq!(packet[1], 2);
                assert_eq!(&packet[2..6], &87654i32.to_be_bytes());
                assert_eq!(packet[if i == 3 { 8 } else { 6 }], 2);
            }
            4 => assert_eq!(&packet[1..6], &[0; 5]),
            6 => assert_eq!(&packet[1..3], &5i16.to_be_bytes()),
            _ => {}
        }
        data.write_i((packet.len() - 1) as i32).unwrap();
        data.extend_from_slice(&packet[1..]);
    }
    assert!(remaining.is_empty());
    fixture("replay-builders.bin", &data);
}

#[test]
fn player_drill_rechecks_live_ground_ore_and_planet_before_installing_a_site() {
    let (world, mut owner, mut drill, _) = setup();
    let events = Events::default();
    let admin = test_admin();
    let extras = &world.game_state.extras;
    drill.block = 325;
    let mut send = || {
        apply_build_plans(
            &mut owner,
            std::slice::from_ref(&drill),
            &world,
            &events,
            &admin,
            true,
        )
        .unwrap();
        world.pending_builds.contains_key(&ORIGIN)
    };
    for p in [ORIGIN, ORIGIN + 1, ORIGIN + 65536, ORIGIN + 65537] {
        extras.floor_overrides.insert(p, 33);
        extras.overlay_overrides.insert(p, 0);
    }
    assert!(!send(), "stone has no ore");
    extras.overlay_overrides.insert(ORIGIN, 172);
    assert!(!send(), "a mechanical drill cannot mine thorium");
    extras.overlay_overrides.insert(ORIGIN, 167);
    extras.floor_overrides.insert(ORIGIN + 65537, 21);
    assert!(!send(), "one deep corner is enough");
    extras.floor_overrides.insert(ORIGIN + 65537, 33);
    world.wave_rules.write().planet = "erekir".to_owned();
    assert!(!send(), "the drill is unavailable on Erekir");
    assert!(!world.tiles.contains_key(&ORIGIN));
    assert!(events.0.borrow().is_empty());
    world.wave_rules.write().planet = "serpulo".to_owned();
    assert!(send());
    assert!(events.0.borrow().contains(&BEGIN_PLACE_PACKET_ID));
    let site = world.tiles.get(&ORIGIN).unwrap();
    assert_eq!(site.stored_amount, 325);
    assert_eq!(site.occupied.len(), 4);
}

#[test]
fn bigger_replacement_retires_all_old_centers_and_keeps_map_tiles_empty_after_removal() {
    use crate::network::buildings::construction::{dynamic_at, effective_block};
    for immediate in [false, true] {
        let (mut world, mut owner, mut wall, mut remove) = setup();
        let admin = test_admin();
        let events = Events::default();
        wall.block = 217;
        let cells = [ORIGIN, ORIGIN + 1, ORIGIN + 65536, ORIGIN + 65537];
        let w = Arc::get_mut(&mut world).unwrap();
        w.wave_rules.write().instant_build = immediate;
        w.wave_rules.write().infinite_resources = immediate;
        for (i, &p) in cells.iter().enumerate() {
            let index = ((p as i16 as i32) * w.width + (p >> 16)) as usize;
            w.base_blocks[index] = if i < 2 { 216 } else { 0 };
            w.base_centers[index] = true;
            w.floors[index] = 33;
            if i < 2 {
                w.base_buildings.insert(
                    p,
                    BaseBuildingState {
                        position: p,
                        block: 216,
                        team: 1,
                        health: 320.,
                        occupied: vec![p],
                        inventory: vec![],
                    },
                );
            } else {
                w.tiles.insert(
                    p,
                    DynamicTile {
                        position: p,
                        block: 216,
                        team: 1,
                        occupied: vec![p],
                        health: 320.,
                        ..Default::default()
                    },
                );
                w.tile_footprint.insert(p, p);
            }
        }
        apply_build_plans(&mut owner, &[wall], &world, &events, &admin, true).unwrap();
        assert!(world.base_buildings.is_empty());
        assert_eq!(world.tiles.len(), 1);
        for &p in &cells {
            assert_eq!(dynamic_at(&world, p).unwrap().position, ORIGIN);
        }
        if !immediate {
            assert_eq!(world.tiles.get(&ORIGIN).unwrap().block, 6);
            world.wave_rules.write().infinite_resources = true;
            simulate_constructions(&world, &events, 1.);
        }
        assert_eq!(world.tiles.get(&ORIGIN).unwrap().block, 217);
        remove.position = cells[3];
        apply_build_plans(&mut owner, &[remove], &world, &events, &admin, true).unwrap();
        assert!(world.pending_breaks.is_empty());
        assert!(world.pending_builds.is_empty());
        assert_eq!(world.tiles.len(), 2);
        for p in cells {
            assert_eq!(effective_block(&world, p), 0, "map block reappeared at {p}");
            assert!(!world.tile_footprint.contains_key(&p));
        }
    }
}

#[test]
fn rotating_and_reclaiming_retain_instance_damage_and_items_without_charging_a_build() {
    for previous_team in [0, 1] {
        let (world, mut owner, mut plan, _) = setup();
        *world.game_state.core_items.write() = vec![0; 22];
        plan.block = 257;
        plan.rotation = 2;
        world.tiles.insert(
            ORIGIN,
            DynamicTile {
                position: ORIGIN,
                block: 257,
                team: previous_team,
                rotation: 0,
                occupied: vec![ORIGIN],
                health: 37.,
                inventory: vec![(0, 1)],
                generation: 5678,
                enabled: previous_team != 0,
                ..Default::default()
            },
        );
        let admin = test_admin();
        let events = Events::default();
        apply_build_plans(
            &mut owner,
            std::slice::from_ref(&plan),
            &world,
            &events,
            &admin,
            true,
        )
        .unwrap();
        apply_build_plans(&mut owner, &[plan], &world, &events, &admin, true).unwrap();
        assert!(world.pending_builds.is_empty());
        let t = world.tiles.get(&ORIGIN).unwrap();
        assert_eq!(
            (t.team, t.rotation, t.health, t.generation),
            (1, 2, 37., 5678)
        );
        assert!(t.enabled);
        assert_eq!(t.inventory, vec![(0, 1)]);
        assert_eq!(events.0.borrow().as_slice(), [BEGIN_PLACE_PACKET_ID]);
        assert_eq!(world.game_state.core_items.read()[0], 0);
    }
}

#[test]
fn player_wall_waits_for_ground_unit_before_begin_place_then_accepts_repeated_plan() {
    let (world, mut owner, plan, _) = setup();
    let admin = test_admin();
    let events = Events::default();
    let mut walker = EnemyUnit {
        id: 3100,
        unit_type: 0,
        team: 2,
        health: 100.,
        x: owner.x,
        y: owner.y,
        ..Default::default()
    };
    world.enemies.insert(walker.id, walker.clone());
    apply_build_plans(
        &mut owner,
        std::slice::from_ref(&plan),
        &world,
        &events,
        &admin,
        true,
    )
    .unwrap();
    assert!(!world.tiles.contains_key(&ORIGIN));
    assert!(world.pending_builds.is_empty());
    assert!(events.0.borrow().is_empty());
    assert_eq!(world.game_state.core_items.read()[0], 100);
    walker.x += 100.;
    world.enemies.insert(walker.id, walker);
    apply_build_plans(&mut owner, &[plan], &world, &events, &admin, true).unwrap();
    assert!(world.pending_builds.contains_key(&ORIGIN));
    assert_eq!(*events.0.borrow(), [BEGIN_PLACE_PACKET_ID]);
}

#[test]
fn paid_break_reloads_and_can_continue_or_change_direction_without_duplicate_refund() {
    use crate::network::wire::persistence::apply_loaded_tiles;
    for restore in [false, true] {
        let (world, mut owner, mut wall, remove) = setup();
        let admin = test_admin();
        let events = Events::default();
        wall.block = 217;
        world.wave_rules.write().infinite_resources = true;
        apply_build_plans(
            &mut owner,
            std::slice::from_ref(&wall),
            &world,
            &events,
            &admin,
            true,
        )
        .unwrap();
        world.wave_rules.write().infinite_resources = false;
        events.0.borrow_mut().clear();
        world.tiles.get_mut(&ORIGIN).unwrap().health *= 0.5;
        apply_build_plans(
            &mut owner,
            std::slice::from_ref(&remove),
            &world,
            &events,
            &admin,
            true,
        )
        .unwrap();
        for _ in 0..61 {
            assert!(simulate_breaks(&world, &events, 1.));
        }
        let before = world.tiles.get(&ORIGIN).unwrap().clone();
        assert_eq!(before.block, 6);
        assert_eq!(before.health, crate::game::content::block_health(6) * 0.5);
        assert_eq!(world.game_state.core_items.read()[0], 105);
        apply_build_plans(&mut owner, &[], &world, &events, &admin, true).unwrap();
        assert!(!simulate_breaks(&world, &events, 400.));
        assert!(world.pending_breaks.is_empty());
        let loaded = checkpoint_roundtrip(&world, "partial-break");
        apply_loaded_tiles(&world, &loaded);
        *world.game_state.core_items.write() = loaded.core_items.unwrap();
        crate::network::simulation::remaining::restore_pending_from_construct(&world);
        let restored = world.tiles.get(&ORIGIN).unwrap().clone();
        assert_eq!(restored.payload_accum, before.payload_accum);
        assert_eq!(restored.production_progress, before.production_progress);
        assert_eq!(restored.health, before.health);
        let next = if restore { wall } else { remove };
        apply_build_plans(&mut owner, &[next], &world, &events, &admin, true).unwrap();
        assert_eq!(
            world.tiles.get(&ORIGIN).unwrap().production_progress,
            before.production_progress
        );
        for _ in 0..180 {
            simulate_breaks(&world, &events, 1.);
            simulate_constructions(&world, &events, 1.);
        }
        assert!(world.pending_builds.is_empty() && world.pending_breaks.is_empty());
        let last = if restore {
            assert_eq!(world.tiles.get(&ORIGIN).unwrap().block, 217);
            assert_eq!(world.game_state.core_items.read()[0], 100);
            CONSTRUCT_FINISH_PACKET_ID
        } else {
            assert!(world.tiles.get(&ORIGIN).is_none_or(|site| site.block == 0));
            assert_eq!(world.game_state.core_items.read()[0], 112);
            DECONSTRUCT_FINISH_PACKET_ID
        };
        assert_eq!(*events.0.borrow(), [BEGIN_BREAK_PACKET_ID, last]);
    }
}

mod proxies;

mod ledger;
mod player_turns;
mod site_versions;
