use super::{authority_tests::authority_world, *};
use crate::{
    compat_target::SimulationVersion,
    game::{
        mounts::weapon_mounts,
        unit_types::{unit_stats, WaveAI, UNIT_COUNT},
    },
    network::{
        buildings::{construction::block_footprint, data::BuildingData},
        codec::Writes,
        combat::{aim::command::wave, mounts},
        outbound::NOOP,
        world::{register_team_core, DynamicTile, ProjectileHit, TeamCore},
    },
    state::weapons::Armament,
};

pub(super) fn place(world: &DynamicWorld, at: i32, block: i16, team: u8) {
    let occupied = block_footprint(world, at, block).unwrap();
    for p in &occupied {
        world.tile_footprint.insert(*p, at);
    }
    let health = crate::game::content::block_health(block);
    if crate::network::buildings::snapshot::is_core_block(block) {
        register_team_core(
            world,
            team,
            TeamCore {
                position: at,
                block,
                health,
                max_health: health,
            },
        );
    }
    world.tiles.insert(
        at,
        DynamicTile {
            position: at,
            block,
            team,
            occupied,
            health,
            inventory: if matches!(block, 308 | 315 | 182) {
                vec![(0, 1)]
            } else {
                vec![]
            },
            ..Default::default()
        },
    );
}

fn target_key(hit: Option<ProjectileHit>) -> i32 {
    match hit {
        None => -1,
        Some(ProjectileHit::Building(p) | ProjectileHit::Core(_, p)) => p,
        Some(ProjectileHit::Unit(id) | ProjectileHit::Player(id)) => id,
    }
}

#[test]
fn wave_controllers_track_chassis_mounts_flag_priorities_and_escorts() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        compare(version, Routes::Regular);
    }
}

#[test]
fn strategic_wave_targets_drive_actual_routes_and_mount_locks() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        compare(version, Routes::Strategic);
    }
}

#[test]
fn saved_wave_builders_keep_command_ai_while_delegating_movement_and_targeting() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        compare(version, Routes::Workers);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Routes {
    Regular,
    Strategic,
    Workers,
}

fn compare(version: SimulationVersion, group: Routes) {
    let strategic = group == Routes::Strategic;
    let workers = group == Routes::Workers;
    let mut data = Vec::new();
    let (mut routes, mut ticks, mut shots, mut triggers) = (0, 0, 0, 0);
    for kind in 0..UNIT_COUNT as i16 {
        let s = unit_stats(kind).unwrap();
        if s.internal
            || matches!(
                s.wave_ai,
                WaveAI::No | WaveAI::Cargo | WaveAI::Assembler | WaveAI::Missile
            )
        {
            continue;
        }
        let selected: Vec<_> = weapon_mounts(kind)
            .iter()
            .filter(|w| mounts::controlled(w) && w.ai_controllable && !w.no_attack)
            .collect();
        // Compare both a fully repacked map and the normal incremental
        // TileChange events when a tank destroys a wall under its tracks.
        let modes = if workers {
            16..18
        } else if strategic {
            if !matches!(kind, 0 | 10 | 11 | 15 | 25 | 38 | 43 | 45 | 49 | 52 | 54) {
                continue;
            }
            6..16
        } else if (38..=42).contains(&kind) {
            0..6
        } else {
            0..5
        };
        for scenario in modes {
            let live = scenario == 5;
            let command = if workers { (scenario - 14) as u8 } else { 0 };
            if workers && !crate::game::unit_types::unit_type_allows_command(kind, command) {
                continue;
            }
            let mode = if workers {
                0
            } else if live {
                1
            } else {
                scenario
            };
            if matches!(mode, 2 | 3)
                && !matches!(
                    s.wave_ai,
                    WaveAI::Flying | WaveAI::FlyingFollow | WaveAI::Builder
                )
            {
                continue;
            }
            if mode == 4 && !matches!(s.wave_ai, WaveAI::FlyingFollow | WaveAI::Defender) {
                continue;
            }
            let mut world = authority_world();
            world.game_state.simulation_version = version;
            let floor = if s.water_move { 22 } else { 33 };
            world.width = 72;
            world.height = 72;
            world.floors = vec![floor; 72 * 72];
            world.base_blocks = vec![0; 72 * 72];
            world.base_centers = vec![false; 72 * 72];
            world.overlays = vec![0; 72 * 72];
            world.core_position = (58 << 16) | 36;
            world.wave_rules.write().waves_enabled = true;
            world.wave_rules.write().random_wave_ai = mode == 3 || (6..14).contains(&mode);
            world.wave_rules.write().core_capture = mode == 15;
            world.game_state.wave.store(
                if strategic { mode as u32 - 5 } else { 17 },
                Ordering::Relaxed,
            );
            let mut buildings = vec![(58, 36, 339, 1)];
            if (6..14).contains(&mode) {
                // Lead different movement classes away from the core.
                buildings.extend([
                    (39, 10, 308, 1),
                    (32, 58, 345, 1),
                    (41, 56, 182, 1),
                    (55, 16, 315, 1),
                    (31, 52, 426, 1),
                    (45, 61, 325, 1),
                    (46, 15, 384, 1),
                    (44, 56, 345, 1),
                    (25, 27, 345, 2),
                ]);
            } else if mode >= 14 {
                buildings.push((32, 13, 339, 0));
            }
            if mode == 1 {
                buildings.extend((21..=36).map(|y| (32, y, 216, 1)));
                buildings.push((25, 36, 217, 1));
            }
            if matches!(mode, 2 | 3) {
                buildings.extend([
                    (42, 19, 308, 1),
                    (32, 17, 345, 1),
                    (51, 46, 182, 1),
                    (31, 51, 306, 1),
                    (27, 8, 426, 1),
                    (45, 56, 315, 1),
                    (26, 47, 325, 1),
                ]);
            }
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(9000 + i64::from(kind));
            let id = spawn_unit_world(&world, kind, 2, 96., 207., 137.).unwrap();
            let crawler = matches!(kind, 56 | 57);
            let pools = [(11 << 16) | 30, (16 << 16) | 35, (21 << 16) | 37];
            if crawler {
                *world.game_state.wave_time.write() = 9999.;
                world.enemies.get_mut(&id).unwrap().health = 10.;
                for pos in pools {
                    assert!(world.puddles.deposit(pos, 4, 19.25));
                }
            }
            let mut state = Armament::new(kind);
            // Isolate controller requests from weapon damage and knockback.
            // The independent live-volley fixture checks launches and hits.
            for m in &mut state.mounts {
                m.reload = 1_000_000.;
            }
            if kind == 34 {
                for plasma in &mut world.enemies.get_mut(&id).unwrap().navanax_lasers {
                    plasma.reload = 1_000_000.;
                }
            }
            world.game_state.extras.weapons.insert(id, state);
            let mobile = matches!(mode, 1 | 2 | 4);
            let mut other = -1;
            if mobile {
                let (k, team) = match mode {
                    4 => (3, 2),
                    2 => (15, 1),
                    _ => (0, 1),
                };
                other = spawn_unit_world(&world, k, team, 240., 244., 0.).unwrap();
                world.enemies.get_mut(&other).unwrap().health = 1_000_000.;
                if mode == 4 {
                    spawn_unit_world(&world, 0, 2, 115., 175., 0.).unwrap();
                }
            }
            data.write_s(kind).unwrap();
            data.write_i(id).unwrap();
            data.write_s(floor).unwrap();
            data.write_i(scenario).unwrap();
            data.write_i(other).unwrap();
            data.write_i(buildings.len() as i32).unwrap();
            for (x, y, block, team) in buildings {
                let pos = (x << 16) | y;
                place(&world, pos, block, team);
                // CheckWaveAI initializes building efficiency to one
                // before advancing the controller in an otherwise static map.
                if block == 426 {
                    world.tiles.get_mut(&pos).unwrap().building_data =
                        Some(Box::new(BuildingData::LaunchEfficiency(1.)));
                }
                if strategic && matches!(block, 325 | 345 | 384 | 426) {
                    world.tiles.get_mut(&pos).unwrap().enabled = false;
                }
                data.write_i(pos).unwrap();
                data.write_s(block).unwrap();
                data.write_b(team).unwrap();
            }
            if workers {
                let mut body = world.enemies.get(&id).unwrap().clone();
                assert_eq!(body.authority, UnitAuthority::DefaultAi);
                body.authority = UnitAuthority::Command;
                body.stored_order = Some(Box::new(fresh_command_order(id, command)));
                let mut bytes = Vec::new();
                write_unit_controller_sync(&mut bytes, Some(&world), &body).unwrap();
                data.write_s(bytes.len() as i16).unwrap();
                data.extend_from_slice(&bytes);
                let saved = read_unit_controller(&mut std::io::Cursor::new(bytes), id).unwrap();
                assert_eq!(saved.tag, 9);
                apply_controller_snapshot(&world, id, saved);
                finalize_controller_after_load(&world, id);
            }
            data.write_i(selected.len() as i32).unwrap();
            for w in &selected {
                data.write_b(w.index).unwrap();
            }
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(4810);
            let mut frames = Vec::new();
            let mut duration = 0;
            crate::network::buildings::construction::index_world(&mut world);
            let steps = if strategic { 159 } else { 480 };
            for tick in 1..=steps {
                *world.game_state.simulation_time.write() = 1000. + tick as f32;
                world
                    .game_state
                    .world_ticks
                    .store(tick as u64, Ordering::Relaxed);
                if mobile {
                    let x = 243. + ((tick - 145) as f32).abs() * 0.31;
                    let y = 192. + ((tick % 150) - 75i32).abs() as f32 * 0.44;
                    frames.write_f(x).unwrap();
                    frames.write_f(y).unwrap();
                    if mode != 4 && tick == 285 {
                        world.enemies.remove(&other);
                    } else if let Some(mut unit) = world.enemies.get_mut(&other) {
                        unit.x = x;
                        unit.y = y;
                    }
                }
                collision::sample_motion(&world, 1.);
                let pulse =
                    crate::game::abilities::field(kind, crate::game::abilities::STATUS).is_some();
                if pulse {
                    let mut unit = world.enemies.get_mut(&id).unwrap();
                    tick_unit_statuses_with_floor(&mut unit, &world, 1.);
                }
                let detonate = if workers {
                    crate::network::simulation::simulate_allied_units(&world, &NOOP, 1.);
                    assert_eq!(
                        world.enemies.get(&id).unwrap().authority,
                        UnitAuthority::Command
                    );
                    assert_eq!(world.unit_orders.get(&id).unwrap().command, command);
                    false
                } else if crawler {
                    // Include the normal support and motion passes. A pool
                    // becomes visible on the tick the chassis crosses a tile.
                    assert!(
                        crate::network::simulation::simulate_waves_and_enemies(&world, &NOOP, 1.).0
                    );
                    false
                } else {
                    let u = world.enemies.get(&id).unwrap().clone();
                    let mut lanes = wave::Lanes::new(&world);
                    wave::drive(&world, &NOOP, &mut lanes, u, 1.)
                };
                if mode == 1 && !live {
                    // The full map probe initializes a fresh Pathfinder
                    // after a wall falls. Match the map-load invalidation.
                    let mut removed = world.strategy.near_solid.write();
                    if !removed.is_empty() {
                        removed.clear();
                        world.navigation_revision.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if pulse {
                    crate::network::combat::enemy::apply_enemy_support_abilities(&world, &NOOP, 1.);
                }
                focus::finish(&world, id, kind);
                let u = world.enemies.get(&id).unwrap().clone();
                let point = crate::network::combat::aim::focus(&world, id, None);
                let firing = crate::network::wire::visibility::firing(&world, &u, None);
                focus::check_sensors(&world, id, firing, point);
                frames.write_bool(firing).unwrap();
                frames.write_f(point.0).unwrap();
                frames.write_f(point.1).unwrap();
                for v in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    u.elevation,
                ] {
                    assert!(v.is_finite());
                    frames.write_f(v).unwrap();
                }
                focus::write_pose(&mut frames, &world, &u, tick);
                let state = world.game_state.extras.weapons.get(&id).unwrap();
                frames
                    .write_i(target_key(state.tracking.main.map(|t| t.hit)))
                    .unwrap();
                frames.write_i(state.guidance.leader.unwrap_or(-1)).unwrap();
                frames.write_bool(detonate).unwrap();
                for w in &selected {
                    let m = state.mounts[w.index as usize];
                    frames.write_i(target_key(m.lock.map(|t| t.hit))).unwrap();
                    frames.write_bool(m.command.rotate).unwrap();
                    frames.write_bool(m.command.shoot).unwrap();
                    frames.write_f(m.command.aim.0).unwrap();
                    frames.write_f(m.command.aim.1).unwrap();
                    shots += i32::from(m.command.shoot);
                }
                if crawler {
                    let first_contact = if kind == 56 { 22 } else { 9 };
                    if tick <= first_contact {
                        let expected = if tick == first_contact { 14.25 } else { 19.25 };
                        assert_eq!(
                            world.puddles.puddles.get(&pools[0]).unwrap().amount,
                            expected
                        );
                    }
                    frames.write_f(u.health).unwrap();
                    for pos in pools {
                        frames
                            .write_f(world.puddles.puddles.get(&pos).unwrap().amount)
                            .unwrap();
                    }
                    frames
                        .write_f(world.game_state.extras.destruction.lock().rand.next_float())
                        .unwrap();
                }
                duration += 1;
                if detonate {
                    triggers += 1;
                    break;
                }
            }
            data.write_i(duration).unwrap();
            data.extend(frames);
            ticks += duration;
            routes += 1;
        }
    }
    eprintln!(
        "wave controllers {} routes={routes} ticks={ticks} shots={shots} triggers={triggers}",
        version.name()
    );
    let group = if workers {
        assert_eq!((routes, ticks, shots, triggers), (22, 10_560, 9_064, 0));
        "wave-workers"
    } else if strategic {
        assert_eq!((routes, ticks, shots, triggers), (110, 17_490, 13_600, 0));
        "wave-diversions"
    } else {
        assert_eq!((routes, ticks, shots, triggers), (162, 77_347, 103_277, 2));
        "wave-ai"
    };
    if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("{group}-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}

/// Integrate the actual wave pass, facing, mount reloads and launches.
/// Clear rounds after emission, before travel can kill the target core.
#[test]
fn mobile_wave_attackers_launch_after_steering_and_apply_instant_damage() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        live(version);
    }
}

fn live(version: SimulationVersion) {
    use crate::network::{combat::advance_destruction, simulation::simulate_waves_and_enemies};
    let mut data = Vec::new();
    let (mut routes, mut ticks, mut launches, mut missiles) = (0, 0, 0, 0);
    for kind in 0..UNIT_COUNT as i16 {
        let s = unit_stats(kind).unwrap();
        if s.internal || !matches!(s.wave_ai, WaveAI::Ground | WaveAI::Flying) || !s.can_attack {
            continue;
        }
        let mut world = authority_world();
        world.game_state.simulation_version = version;
        let floor = if s.water_move { 22 } else { 33 };
        world.width = 128;
        world.height = 128;
        world.floors = vec![floor; 128 * 128];
        world.base_blocks = vec![0; 128 * 128];
        world.base_centers = vec![false; 128 * 128];
        world.overlays = vec![0; 128 * 128];
        world.core_position = (64 << 16) | 64;
        world.wave_rules.write().waves_enabled = true;
        *world.game_state.wave_time.write() = 9999.;
        *world.game_state.core_health.write() = 50_000.;
        world.core_max_health = 50_000.;
        place(&world, world.core_position, 339, 1);
        register_team_core(
            &world,
            1,
            TeamCore {
                block: 339,
                position: world.core_position,
                health: 50_000.,
                max_health: 50_000.,
            },
        );
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(9000 + i64::from(kind));
        let id = spawn_unit_world(&world, kind, 2, 632., 522., 157.).unwrap();
        data.write_s(kind).unwrap();
        data.write_i(id).unwrap();
        data.write_s(floor).unwrap();
        let duration = 360;
        data.write_i(duration).unwrap();
        for t in 1..=duration {
            *world.game_state.simulation_time.write() = 240. + t as f32;
            world
                .game_state
                .world_ticks
                .store(t as u64, Ordering::Relaxed);
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(7000 + i64::from(t));
            advance_destruction(&world, &NOOP, 1.);
            mounts::advance_scheduled(&world, &NOOP, 1.);
            collision::sample_motion(&world, 1.);
            // Prepare timed abilities as the live server does. Pulsar's
            // shield consumes a pitch draw before its simultaneous volley.
            crate::network::simulation::simulate_enemy_statuses(&world, &NOOP, 1.);
            assert!(simulate_waves_and_enemies(&world, &NOOP, 1.).0);
            // First stage of simulate_projectiles, before any travel.
            mounts::plasma::update(&world, &NOOP, 1.);
            let u = world.enemies.get(&id).unwrap().clone();
            let health = *world.game_state.core_health.read();
            for f in [u.x, u.y, u.velocity_x, u.velocity_y, u.rotation, health] {
                assert!(f.is_finite());
                data.write_f(f).unwrap();
            }
            let mut rounds: Vec<_> = world
                .projectiles
                .iter()
                .map(|p| (*p.key(), p.clone()))
                .collect();
            rounds.sort_by_key(|(id, _)| *id);
            launches += rounds.len();
            data.write_s(rounds.len() as i16).unwrap();
            for (_, p) in rounds {
                data.write_s(p.bullet_id).unwrap();
                let m = p.motion.unwrap();
                for f in [m.x, m.y, m.vx, m.vy, p.damage, p.total_ticks] {
                    data.write_f(f).unwrap();
                }
            }
            world.projectiles.clear();
            let mut spawned: Vec<_> = world
                .enemies
                .iter()
                .filter(|u| u.entity_class == 39)
                .map(|u| u.clone())
                .collect();
            spawned.sort_by_key(|u| u.id);
            data.write_b(spawned.len() as u8).unwrap();
            missiles += spawned.len();
            for m in spawned {
                data.write_s(m.unit_type).unwrap();
                data.write_i(m.id).unwrap();
                for f in [m.x, m.y, m.rotation, m.velocity_x, m.velocity_y] {
                    data.write_f(f).unwrap();
                }
                world.enemies.remove(&m.id);
                world.unregister_unit_group(m.id);
            }
            ticks += 1;
        }
        routes += 1;
    }
    assert_eq!(
        (routes, ticks, launches, missiles),
        (
            45,
            16200,
            if version == SimulationVersion::Current {
                1219
            } else {
                1216
            },
            6
        )
    );
    eprintln!(
        "Mobile volleys {} routes={routes} ticks={ticks} launches={launches} missiles={missiles}",
        version.name()
    );
    if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("wave-live-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}

#[test]
fn e02_fortress_skips_air_and_picks_ground() {
    let mut world = authority_world();
    world.core_position = -1;
    let id = spawn_unit_world(&world, 2, 2, 128., 128., 0.).unwrap();
    spawn_unit_world(&world, 15, 1, 142., 128., 0.).unwrap();
    let ground = spawn_unit_world(&world, 0, 1, 208., 128., 0.).unwrap();
    let body = world.enemies.get(&id).unwrap().clone();
    let hit = wave::first_target(&world, body);
    assert_eq!(hit, Some(ProjectileHit::Unit(ground)));
}

#[test]
fn wave_avoidance_uses_rounded_tiles_and_excludes_players_and_rts_teams() {
    let world = authority_world();
    world.wave_rules.write().waves_enabled = true;
    world
        .wave_rules
        .write()
        .team_rules
        .entry(4)
        .or_default()
        .rts_ai = true;
    // Unit at a half-tile on both axes rounds up. Its radius does not
    // cover the diagonal tile that flooring would have selected.
    let id = spawn_unit_world(&world, 0, 3, 84., 84., 0.).unwrap();
    spawn_unit_world(&world, 0, 4, 40., 40., 0.).unwrap();
    spawn_unit_world(&world, 0, 1, 16., 16., 0.).unwrap();
    spawn_unit_world(&world, 15, 2, 152., 152., 0.).unwrap();
    let requests = unit_avoidance_requests(&world);
    assert_eq!(requests.len(), 1);
    assert!(mining::navigation_tile_avoided(&requests, id + 1, 11, 11));
    assert!(!mining::navigation_tile_avoided(&requests, id + 1, 10, 10));
    assert!(!mining::navigation_tile_avoided(&requests, id, 11, 11));
    world.wave_rules.write().pvp = true;
    assert!(unit_avoidance_requests(&world).is_empty());
}

#[test]
fn wave_controller_replacement_discards_escort_but_keeps_gun_state() {
    let world = authority_world();
    let id = spawn_unit_world(&world, 52, 2, 128., 128., 0.).unwrap();
    let ally = spawn_unit_world(&world, 3, 2, 184., 192., 0.).unwrap();
    let unit = world.enemies.get(&id).unwrap().clone();
    wave::first_target(&world, unit);
    {
        let mut state = world.game_state.extras.weapons.get_mut(&id).unwrap();
        assert_eq!(state.guidance.leader, Some(ally));
        state.mounts[0].reload = 21.;
        state.turning_away = true;
    }
    orders::clear_on_first_logic_takeover(&world, id);
    let state = world.game_state.extras.weapons.get(&id).unwrap();
    assert_eq!(state.guidance.leader, None);
    assert!(!state.turning_away);
    assert!(state.tracking.main.is_none());
    assert_eq!(state.mounts[0].reload, 21.);
}

pub(super) mod focus;
mod formation;
mod lift;
mod miners;
mod naval;
