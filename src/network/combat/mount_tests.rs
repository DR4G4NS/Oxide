mod speed;

use super::*;
use crate::network::outbound::NOOP;

#[derive(Default)]
pub(super) struct Creations(std::cell::RefCell<Vec<u8>>);
impl crate::network::outbound::FrameEmit for Creations {
    fn broadcast(&self, frame: Vec<u8>) {
        let packet = crate::network::codec::read_packet(&frame[2..]).unwrap();
        if packet[0] == CREATE_BULLET_PACKET_ID {
            self.0.borrow_mut().extend(packet);
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}
impl Creations {
    pub(super) fn packets(self) -> Vec<u8> {
        self.0.into_inner()
    }
}

fn save(name: &str, data: Vec<u8>) {
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(name), data).unwrap();
    }
}

#[test]
fn death_weapons_use_the_actual_muzzle_and_wait_for_projectile_update() {
    let (mut world, _) = tests::test_world();
    world.core_position = (34 << 16) | 34;
    let mut data = Vec::new();
    let wall = (14 << 16) | 10;
    for kind in [10, 46, 53, 55, 65, 66, 67, 68] {
        for (seed, angle) in [
            (1111, 90.0),
            (98, 0.0),
            (1, 37.0),
            (572, 185.0),
            (1080, 270.0),
        ] {
            for mode in 0..3 {
                world.enemies.clear();
                world.projectiles.clear();
                world.tiles.clear();
                *world.game_state.simulation_time.write() = 240.0;
                let mut source = tests::enemy_unit(41);
                source.unit_type = kind;
                source.x = 96.0;
                source.y = 80.0;
                source.rotation = angle;
                world.enemies.insert(41, source);
                if mode != 1 {
                    let mut target = tests::enemy_unit(42);
                    target.x = 112.0;
                    target.y = 80.0;
                    target.team = 1;
                    target.health = 5000.0;
                    world.enemies.insert(42, target);
                }
                if mode != 0 {
                    tests::insert_wall_at_team(&world, wall, 216, 1, 5000.0);
                }
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(seed);
                kill_enemy(&world, &NOOP, 41);
                assert!(!world.enemies.contains_key(&41));
                assert_eq!(world.projectiles.len(), 1);
                data.write_s(kind).unwrap();
                data.write_l(seed).unwrap();
                data.write_f(angle).unwrap();
                data.write_b(mode).unwrap();
                for tick in 0..=26 {
                    if tick > 0 {
                        simulate_projectiles(&world, &NOOP, 1.0);
                        // Time.update flushes tile damage after bullet collisions.
                        super::advance_destruction(&world, &NOOP, 1.);
                        *world.game_state.simulation_time.write() += 1.0;
                    }
                    let unit = world.enemies.get(&42);
                    let hp = unit.as_ref().map_or(0.0, |u| u.health);
                    let building = world.tiles.get(&wall).map_or(0.0, |t| t.health);
                    if tick == 0 {
                        if mode != 1 {
                            assert_eq!(hp, 5000.0);
                        }
                        if mode != 0 {
                            assert_eq!(building, 5000.0);
                        }
                    }
                    for f in [
                        hp,
                        unit.as_ref().map_or(0.0, |u| u.velocity_x),
                        unit.as_ref().map_or(0.0, |u| u.velocity_y),
                        building,
                    ] {
                        data.write_f(f).unwrap();
                    }
                    drop(unit);
                    let mut shots: Vec<_> = world
                        .projectiles
                        .iter()
                        .map(|p| {
                            let m = p.motion.unwrap();
                            (
                                p.bullet_id,
                                m.x,
                                m.y,
                                m.vx,
                                m.vy,
                                m.age,
                                p.total_ticks,
                                p.damage,
                            )
                        })
                        .collect();
                    shots.sort_by(|a, b| {
                        a.0.cmp(&b.0)
                            .then(a.1.total_cmp(&b.1))
                            .then(a.2.total_cmp(&b.2))
                    });
                    data.write_s(shots.len() as i16).unwrap();
                    for (kind, x, y, vx, vy, age, life, damage) in shots {
                        data.write_s(kind).unwrap();
                        for f in [x, y, vx, vy, age, life, damage] {
                            data.write_f(f).unwrap();
                        }
                    }
                    let mut splits: Vec<_> = world
                        .enemies
                        .iter()
                        .filter(|u| u.unit_type == 68)
                        .map(|u| (u.x, u.y, u.rotation, u.velocity_x, u.velocity_y))
                        .collect();
                    splits.sort_by(|a, b| a.2.total_cmp(&b.2));
                    assert_eq!(splits.len(), if kind == 67 && tick > 0 { 5 } else { 0 });
                    data.write_b(splits.len() as u8).unwrap();
                    for (x, y, a, vx, vy) in splits {
                        for f in [x, y, a, vx, vy] {
                            data.write_f(f).unwrap();
                        }
                    }
                }
                data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
                    .unwrap();
            }
        }
    }
    save("bullet-death-weapons.bin", data);
}

#[test]
fn initialized_unit_mounts_track_turns_alternation_charging_and_delayed_rounds() {
    use crate::compat_target::SimulationVersion;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        trace_mounts(version);
    }
}

fn trace_mounts(version: crate::compat_target::SimulationVersion) {
    use crate::game::mounts::weapon_mounts;
    use crate::state::weapons::Command;
    let (mut world, _) = tests::test_world();
    world.game_state.simulation_version = version;
    world.core_position = (34 << 16) | 34;
    let mut data = Vec::new();
    let mut count = 0;
    let mut kinds = 0;
    let out = Creations::default();
    let mut spawned = 0;
    let mut queued = 0;
    for kind in 0..69 {
        let weapons: Vec<_> = weapon_mounts(kind)
            .iter()
            .filter(|w| mounts::controlled(w))
            .collect();
        if weapons.is_empty() {
            continue;
        }
        kinds += 1;
        count += weapons.len();
        world.enemies.clear();
        world.projectiles.clear();
        world.game_state.extras.weapons.clear();
        world.game_state.extras.rounds.lock().clear();
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        data.write_s(kind).unwrap();
        data.write_b(weapons.len() as u8).unwrap();
        for w in &weapons {
            data.write_b(w.index).unwrap();
        }
        let mut unit = tests::enemy_unit(42);
        unit.unit_type = kind;
        unit.team = 1;
        unit.elevation = if crate::game::content::unit_movement(kind).flying {
            1.0
        } else {
            0.0
        };
        for tick in 1..=540 {
            *world.game_state.simulation_time.write() = (240 + tick) as f32;
            mounts::advance_scheduled(&world, &out, 1.0);
            unit.x = 85.0 + ((tick / 4) % 7) as f32;
            unit.y = 88.0 + ((tick / 8) % 3) as f32;
            unit.rotation = match tick {
                1..=130 => 0.0,
                131..=220 => 90.0,
                221..=340 => 35.7,
                341..=402 => 182.0,
                _ => 0.0,
            };
            unit.velocity_x = if (250..=321).contains(&tick) {
                0.0
            } else {
                3.0
            };
            unit.velocity_y = if (350..=400).contains(&tick) {
                -0.6
            } else {
                0.0
            };
            let aim = match tick {
                1..=112 => (202.0, 88.0),
                113..=205 => (85.0, 206.0),
                206..=313 => (200.0, 169.0),
                314..=411 => (10.0, 85.0),
                _ => (202.0, 88.0),
            };
            let command = Command {
                aim,
                shoot: !(150..=189).contains(&tick) && !(391..=427).contains(&tick),
                rotate: !(175..=197).contains(&tick),
            };
            for v in [
                unit.x,
                unit.y,
                unit.rotation,
                unit.velocity_x,
                unit.velocity_y,
                aim.0,
                aim.1,
            ] {
                data.write_f(v).unwrap();
            }
            data.write_bool(command.shoot).unwrap();
            data.write_bool(command.rotate).unwrap();
            world.enemies.insert(unit.id, unit.clone());
            mounts::update(&world, &out, &unit, command, 1.0);
            let state = world.game_state.extras.weapons.get(&42).unwrap();
            for w in &weapons {
                let m = state.mounts[usize::from(w.index)];
                for v in [m.rotation, m.target_rotation, m.warmup, m.reload] {
                    data.write_f(v).unwrap();
                }
                data.write_bool(m.side).unwrap();
                data.write_bool(m.charging).unwrap();
                data.write_i(m.shots).unwrap();
                data.write_i(m.barrel).unwrap();
            }
            drop(state);
            if tick % 29 == 0 {
                // Continue the real JAR comparison after replacing every weapon
                // timer and callback with the result of its JSON round trip.
                let bodies = std::slice::from_ref(&unit);
                let state = &world.game_state;
                let saved = checkpoint::Saved::capture(state, bodies, &[], &world.tiles);
                let bytes = serde_json::to_vec(&saved).unwrap();
                let read: checkpoint::Saved = serde_json::from_slice(&bytes)
                    .unwrap_or_else(|e| panic!("kind={kind} tick={tick} {e}"));
                read.validate(bodies).unwrap();
                state.extras.weapons.clear();
                queued += state.extras.rounds.lock().len();
                state.extras.rounds.lock().clear();
                state.extras.destruction.lock().rand.set_seed(7);
                read.restore(state);
            }
            crate::network::wire::encode::write_unit_mounts(
                &mut data,
                Some(&world),
                unit.id,
                unit.unit_type,
                aim,
                command.shoot,
            )
            .unwrap();
            let mut shots: Vec<_> = world
                .projectiles
                .iter()
                .map(|p| (*p.key(), p.clone()))
                .collect();
            shots.sort_by_key(|s| s.0);
            data.write_s(shots.len() as i16).unwrap();
            spawned += shots.len();
            for (_, p) in shots {
                let m = p.motion.unwrap();
                data.write_s(p.bullet_id).unwrap();
                for f in [
                    m.x,
                    m.y,
                    m.vx,
                    m.vy,
                    p.total_ticks,
                    p.damage,
                    p.aim_x,
                    p.aim_y,
                ] {
                    data.write_f(f).unwrap();
                }
            }
            let mut ids: Vec<_> = world
                .enemies
                .iter()
                .filter(|u| u.id != 42)
                .map(|u| *u.key())
                .collect();
            ids.sort_unstable();
            data.write_b(ids.len() as u8).unwrap();
            for id in ids {
                let (_, u) = world.enemies.remove(&id).unwrap();
                world.unregister_unit_group(id);
                data.write_s(u.unit_type).unwrap();
                for f in [u.x, u.y, u.rotation, u.velocity_x, u.velocity_y] {
                    data.write_f(f).unwrap();
                }
            }
            if !world.projectiles.is_empty() {
                world.projectiles.clear();
            }
        }
        data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
            .unwrap();
    }
    assert_eq!((kinds, count), (50, 120));
    assert!(spawned > 1200);
    assert!(out.packets().is_empty());
    assert!(queued > 0);
    save(&format!("bullet-mounts-{}.bin", version.name()), data);
}

#[test]
fn pvp_projectiles_hit_the_live_core_ship_or_the_intervening_wall() {
    use super::secondary::{Owner, Shot};
    use crate::game::unit_types::core_block_unit_type;
    let (mut world, _) = tests::test_world();
    world.core_position = (4 << 16) | 4;
    *world.game_state.mode.write() = crate::state::game_state::GameMode::Pvp;
    let mut data = Vec::new();
    let wall = (14 << 16) | 16;
    for block in 339..=344 {
        world.team_core_lists.clear();
        register_team_core(
            &world,
            1,
            TeamCore {
                position: world.core_position,
                block,
                health: 4000.0,
                max_health: 4000.0,
            },
        );
        let kind = core_block_unit_type(block).unwrap();
        for bullet in [6, 65, 66, 67] {
            for offset in [0.0, 5.95, 6.25, 7.1] {
                for (team, obstacle, multiplier) in [
                    (5, false, 1.0),
                    (5, true, 1.0),
                    (1, false, 1.0),
                    (2, false, 1.5),
                ] {
                    world.projectiles.clear();
                    world.tiles.clear();
                    world.wave_rules.write().unit_health_multiplier = multiplier;
                    let (x, y) = (152.0, 128.0 + offset);
                    let health = avatar::spawn_health(&world, 1, x, y);
                    assert_eq!(
                        crate::network::wire::unit_control::player_core_unit_content_id(
                            &world, 1, x, y
                        ),
                        kind
                    );
                    world.players.insert(
                        42,
                        PlayerCombatState {
                            core_kind: None,
                            flag: 0.,
                            payloads: Vec::new(),
                            uuid: "test".into(),
                            player_id: 1,
                            unit_id: 42,
                            team: 1,
                            x,
                            y,
                            health,
                            shield: 4.0,
                            status_effect: -1,
                            status_duration: 0.0,
                            statuses: Vec::new(),
                            dead: false,
                            respawn_timer: 0.0,
                        },
                    );
                    if obstacle {
                        tests::insert_wall_at_team(&world, wall, 216, 1, 320.0);
                    }
                    Shot {
                        owner: Owner::team(team),
                        kind: bullet,
                        at: (70.0, 128.0),
                        angle: 0.0,
                        speed: 1.0,
                        life: 1.0,
                        damage: None,
                    }
                    .create(&world, &NOOP)
                    .unwrap();
                    data.write_s(block).unwrap();
                    data.write_s(bullet).unwrap();
                    data.write_f(offset).unwrap();
                    data.write_b(team).unwrap();
                    data.write_bool(obstacle).unwrap();
                    data.write_f(multiplier).unwrap();
                    for tick in 0..=40 {
                        if tick > 0 {
                            simulate_projectiles(&world, &NOOP, 1.0);
                        }
                        let p = world.players.get(&42).unwrap();
                        if tick <= 18 || team == 1 || obstacle || kind >= 58 {
                            assert_eq!((p.health, p.shield), (health, 4.0));
                        }
                        if tick == 40 && team == 5 && !obstacle && kind < 58 && offset == 0.0 {
                            assert!(p.health < health);
                        }
                        data.write_f(p.health).unwrap();
                        data.write_f(p.shield).unwrap();
                        drop(p);
                        data.write_f(world.tiles.get(&wall).map_or(0.0, |t| t.health))
                            .unwrap();
                        data.write_b(world.projectiles.len() as u8).unwrap();
                    }
                }
            }
        }
    }
    save("bullet-pvp.bin", data);
}

#[test]
fn mount_lead_and_range_under_logic_control_match_moving_and_point_targets() {
    use super::aim::{firing, focus};
    use crate::compat_target::SimulationVersion;
    use crate::game::mounts::weapon_mounts;
    use crate::state::game_state::LogicAim;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (mut world, _) = tests::test_world();
        world.game_state.simulation_version = version;
        *world.game_state.core_health.write() = 0.0;
        let mut data = Vec::new();
        let mut checked = 0;
        for boosted in [false, true] {
            for kind in 0..70 {
                let weapons: Vec<_> = weapon_mounts(kind)
                    .iter()
                    .filter(|w| mounts::controlled(w) && !w.no_attack)
                    .collect();
                if weapons.is_empty() {
                    continue;
                }
                let mut u = tests::enemy_unit(41);
                u.unit_type = kind;
                u.team = 1;
                world.weapon_aims.remove(&(false, u.id));
                world.game_state.extras.weapons.remove(&u.id);
                world.game_state.extras.logic_controls.remove(&u.id);
                u.x = 80.0;
                u.y = 86.0;
                data.write_s(kind).unwrap();
                data.write_b(weapons.len() as u8).unwrap();
                for w in &weapons {
                    data.write_b(w.index).unwrap();
                }
                for i in 0..72 {
                    let a = (i as f32 * 41.3).to_radians();
                    let r = [2.0, 8.0, 42.0, 76.5, 128., 201., 393., 95., 115.][i % 9];
                    let point = (u.x + a.cos() * r, u.y + a.sin() * r);
                    let mut velocity = (0., 0.);
                    let body = i % 3 != 0;
                    if body {
                        velocity = match (i / 3) % 4 {
                            0 => (0.0, 1.4),
                            1 => (-1.0, 0.0),
                            2 => (2.0, -0.67),
                            _ => (-3.0, 4.0),
                        };
                    }
                    u.rotation = (i as f32 * 73.0 + 17.0) % 360.0;
                    (u.velocity_x, u.velocity_y) =
                        if i % 2 == 0 { (1.4, -0.6) } else { (0.0, 0.0) };
                    world.enemies.clear();
                    world.enemies.insert(u.id, u.clone());
                    world.projectiles.clear();
                    world.game_state.extras.rounds.lock().clear();
                    let shoot = i % 5 != 0;
                    for f in [
                        u.rotation,
                        u.velocity_x,
                        u.velocity_y,
                        point.0,
                        point.1,
                        velocity.0,
                        velocity.1,
                    ] {
                        data.write_f(f).unwrap();
                    }
                    data.write_bool(body).unwrap();
                    data.write_bool(shoot).unwrap();
                    // CheckAim supplies a reference to a detached Dagger.
                    // Only units added to the world can trigger auto drops.
                    let sight = if body {
                        let mut target = tests::enemy_unit(313);
                        (target.x, target.y) = point;
                        (target.velocity_x, target.velocity_y) = velocity;
                        super::aim::Target::unit(&target)
                    } else {
                        super::aim::Target::position(point.0, point.1)
                    };
                    let boost = boosted && i % 4 < 3;
                    data.write_bool(boost).unwrap();
                    {
                        let mut c = world
                            .game_state
                            .extras
                            .logic_controls
                            .entry(u.id)
                            .or_default();
                        c.boost = boost;
                        c.aim = Some(LogicAim {
                            building: None,
                            target: Some(sight),
                            unit: None,
                            bullet: None,
                            shoot,
                        });
                    }
                    crate::network::simulation::logic::simulate_logic_fire(&world, &NOOP, &u, 1.);
                    let (x, y) = focus(&world, u.id, None);
                    data.write_bool(firing(&world, &u, None)).unwrap();
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                    data.write_f(world.enemies.get(&41).unwrap().rotation)
                        .unwrap();
                    let state = world.game_state.extras.weapons.get(&41).unwrap();
                    for w in &weapons {
                        let cmd = state.mounts[usize::from(w.index)].command;
                        data.write_bool(cmd.shoot).unwrap();
                        data.write_bool(cmd.rotate).unwrap();
                        data.write_f(cmd.aim.0).unwrap();
                        data.write_f(cmd.aim.1).unwrap();
                        checked += 1;
                    }
                    let (px, py) = super::aim::pointer(&u, point);
                    data.write_f(px).unwrap();
                    data.write_f(py).unwrap();
                }
            }
        }
        assert_eq!(checked, 2 * 118 * 72);
        save(
            &format!("bullet-controller-aim-{}.bin", version.name()),
            data,
        );
    }
}

#[test]
fn beam_kill_before_the_victims_turn_survives_the_wave_pass() {
    let (mut world, _) = tests::test_world();
    // Keep the enemy core outside the radius that redirects the chassis.
    world.core_position = (34 << 16) | 34;
    world.wave_rules.write().waves_enabled = true;
    *world.game_state.wave_time.write() = 900.0;
    let mut quasar = tests::enemy_unit(42);
    quasar.unit_type = 7;
    quasar.x = 64.0;
    quasar.y = 96.0;
    quasar.attack_range = 150.0;
    let mut dagger = tests::enemy_unit(41);
    dagger.team = 3;
    dagger.x = 112.0;
    dagger.y = 95.0;
    dagger.attack_range = 150.0;
    dagger.health = 10.0;
    for unit in [quasar, dagger] {
        world.register_unit_group(unit.id);
        world.enemies.insert(unit.id, unit);
    }
    crate::network::simulation::simulate_waves_and_enemies(&world, &NOOP, 1.0);
    assert!(world.projectiles.iter().any(|p| p.bullet_id == 17));
    assert!(!world.enemies.contains_key(&41));
    assert!(!world.game_state.extras.weapons.contains_key(&41));
    assert!(world.projectiles.iter().all(|p| p.shooter_id != 41));
    assert_eq!(world.active_unit_ids(), vec![42]);
}

#[test]
fn replacement_of_a_stale_id_preserves_the_live_order_even_at_equal_count() {
    let (world, _) = tests::test_world();
    for id in [45, 41, 42] {
        world.enemies.insert(id, tests::enemy_unit(id));
        world.register_unit_group(id);
    }
    world.enemies.remove(&41);
    world.enemies.insert(43, tests::enemy_unit(43));
    assert_eq!(world.active_unit_ids(), vec![45, 42, 43]);
}

#[test]
fn flying_attack_runs_turn_past_the_target_and_obey_release_windows() {
    use crate::network::combat::aim;
    let (mut world, _) = tests::test_world();
    world.core_position = (64 << 16) | 64;
    world.width = 128;
    world.height = 128;
    world.floors = vec![33; 128 * 128];
    world.base_blocks = vec![0; 128 * 128];
    world.base_centers = vec![false; 128 * 128];
    world.overlays = vec![0; 128 * 128];
    let mut data = Vec::new();
    let mut total = 0;
    for kind in [15, 16, 23] {
        world.game_state.extras.unit_motion.lock().clear();
        world.enemies.clear();
        world.game_state.extras.weapons.clear();
        world.game_state.extras.rounds.lock().clear();
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        let mut u = tests::enemy_unit(1450);
        let stats = crate::game::unit_types::unit_stats(kind).unwrap();
        u.unit_type = kind;
        u.entity_class = stats.entity_class;
        u.move_speed = stats.speed;
        u.elevation = 1.0;
        u.x = 612.0;
        u.y = 512.0;
        u.rotation = 180.0;
        world.enemies.insert(1450, u);
        let mut lanes = aim::command::wave::Lanes::new(&world);
        for tick in 1..=480 {
            *world.game_state.simulation_time.write() = 240.0 + tick as f32;
            mounts::advance_scheduled(&world, &NOOP, 1.0);
            let u = world.enemies.get(&1450).unwrap().clone();
            crate::network::units::collision::sample_motion(&world, 1.);
            aim::command::wave::drive(&world, &NOOP, &mut lanes, u, 1.);
            let u = world.enemies.get(&1450).unwrap().clone();
            let m = world.game_state.extras.weapons.get(&1450).unwrap().mounts[0];
            for f in [
                u.x,
                u.y,
                u.velocity_x,
                u.velocity_y,
                u.rotation,
                m.command.aim.0,
                m.command.aim.1,
                m.reload,
            ] {
                data.write_f(f).unwrap();
            }
            data.write_bool(m.command.shoot).unwrap();
            let mut shots: Vec<_> = world
                .projectiles
                .iter()
                .map(|p| (*p.key(), p.clone()))
                .collect();
            shots.sort_by_key(|p| p.0);
            data.write_b(shots.len() as u8).unwrap();
            total += shots.len();
            for (_, shot) in shots {
                data.write_s(shot.bullet_id).unwrap();
                let m = shot.motion.unwrap();
                for f in [m.x, m.y, m.vx, m.vy, shot.damage, shot.total_ticks] {
                    data.write_f(f).unwrap();
                }
            }
            world.projectiles.clear();
        }
        data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
            .unwrap();
    }
    assert!(total > 20, "released {total} rounds");
    save("bullet-flights.bin", data);
}

#[test]
fn point_defense_follows_moving_targets_and_tracks_each_initialized_mount() {
    use super::secondary::{Owner, Shot};
    use crate::game::mounts::weapon_mounts;
    let (world, _) = tests::test_world();
    let mut data = Vec::new();
    let mut intercepted = 0;
    for kind in [31, 33, 44] {
        for scenario in 0..12 {
            world.enemies.clear();
            world.game_state.extras.weapons.clear();
            world.projectiles.clear();
            let mut u = tests::enemy_unit(41);
            u.unit_type = kind;
            u.team = 1;
            u.x = 432.0;
            u.y = 432.0;
            u.rotation = scenario as f32 * 30.0;
            world.enemies.insert(41, u);
            world.wave_rules.write().unit_damage_multiplier =
                if scenario % 2 == 0 { 1.0 } else { 0.75 };
            let ids: Vec<_> = (0..7)
                .map(|i| {
                    Shot {
                        owner: Owner::team(if i == 0 { 1 } else { 2 }),
                        kind: if i == 1 { 7 } else { 6 },
                        at: (432.0, 432.0),
                        angle: 0.0,
                        speed: 1.0,
                        life: 1.0,
                        damage: Some(match i {
                            2 => 13.0,
                            3 => 133.0,
                            4 => 48.0,
                            _ => 240.0,
                        }),
                    }
                    .create(&world, &NOOP)
                    .unwrap()
                })
                .collect();
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(1111);
            for tick in 1..=96 {
                let t = tick as f32;
                let dir = if scenario % 3 == 1 { -1.0 } else { 1.0 };
                let offsets = [
                    (0.0, 0.0),
                    (5.0, 1.0),
                    (61.0 - t * 0.75, 34.0),
                    (-150.0 + t * 2.0, -12.0),
                    (65.0, 98.0 - t),
                    (-62.0, 7.0 - t),
                    (-18.0 + t * 0.1, 142.0 - t * 2.5),
                ];
                for (&id, (dx, dy)) in ids.iter().zip(offsets) {
                    let (x, y) = (432.0 + dir * dx, 432.0 + dy);
                    if let Some(mut p) = world.projectiles.get_mut(&id) {
                        let m = p.motion.as_mut().unwrap();
                        (m.x, m.y) = (x, y);
                    }
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                }
                // Groups.bullet.updatePhysics runs once for all mounts.
                super::contacts::begin(&world);
                mounts::defense::update(&world, &NOOP, 1.0);
                let state = world.game_state.extras.weapons.get(&41).unwrap();
                for w in weapon_mounts(kind).iter().filter(|w| w.point_defense) {
                    let m = state.mounts[usize::from(w.index)];
                    data.write_bool(m.command.shoot).unwrap();
                    data.write_bool(m.command.rotate).unwrap();
                    for f in [
                        m.command.aim.0,
                        m.command.aim.1,
                        m.rotation,
                        m.target_rotation,
                        m.reload,
                        m.retarget,
                        m.warmup,
                    ] {
                        data.write_f(f).unwrap();
                    }
                }
                drop(state);
                for id in &ids {
                    let b = world.projectiles.get(id);
                    data.write_bool(b.is_some()).unwrap();
                    data.write_f(b.map_or(0.0, |p| p.damage)).unwrap();
                }
                for (index, damage) in [(0, 240.0), (1, 240.0)] {
                    assert_eq!(world.projectiles.get(&ids[index]).unwrap().damage, damage);
                }
            }
            intercepted += ids.len() - world.projectiles.len();
            data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
                .unwrap();
        }
    }
    assert_eq!(intercepted, 82);
    save("bullet-defense.bin", data);
}

#[test]
fn navanax_plasma_tracks_live_targets_and_updates_beam_position_and_pulses() {
    use crate::compat_target::SimulationVersion;
    for version in [SimulationVersion::Previous, SimulationVersion::Current] {
        trace_plasma(version);
    }
}

fn trace_plasma(version: crate::compat_target::SimulationVersion) {
    use crate::network::world::ProjectileHit;
    let (mut world, _) = tests::test_world();
    world.core_position = (3 << 16) | 3;
    world.game_state.simulation_version = version;
    let mut data = Vec::new();
    let mut shots = 0;
    let cargo = crate::network::world::CarriedPayload::test_wall(2);
    let mut cargo_counts = [0usize; 5];
    for mode in 0..7 {
        let carrier = mode >= 4;
        if mode == 4 {
            assert_eq!(shots, 32);
        }
        world.enemies.clear();
        world.projectiles.clear();
        world.game_state.extras.weapons.clear();
        let mut u = tests::enemy_unit(42);
        u.unit_type = 34;
        u.team = 1;
        u.x = 160.0;
        u.y = 160.0;
        u.rotation = 90.0;
        world.enemies.insert(42, u);
        for id in [43, 44] {
            let mut victim = tests::enemy_unit(id);
            if carrier && id == 43 {
                victim.unit_type = 58 + (mode - 4);
                victim.elevation = 1.;
                crate::network::units::StatusContainer::refresh_status_aggregate(&mut victim);
            }
            victim.health = 100_000.0;
            world.enemies.insert(id, victim);
        }
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        for tick in 1..=420 {
            *world.game_state.simulation_time.write() = 240.0 + tick as f32;
            let t = tick as f32;
            let phase = ((tick % 120) as f32 - 60.0).abs();
            let (x, y, rotation) = match mode {
                0 | 4..=6 => (160.0, 160.0, 90.0),
                1 => (160.0 + phase * 0.06, 160.0, 90.0),
                2 => (150.0, 140.0 + phase * 0.5, t * 0.76),
                _ => (160.0, 160.0, 0.0),
            };
            for f in [x, y, rotation] {
                data.write_f(f).unwrap();
            }
            {
                let mut u = world.enemies.get_mut(&42).unwrap();
                (u.x, u.y, u.rotation) = (x, y, rotation);
            }
            let pos = match mode {
                0 => [(160.0, 210.0), (302.0, 300.0)],
                _ if carrier => {
                    let alternate = if (98..=180).contains(&tick) {
                        (185., 220.)
                    } else {
                        (302., 300.)
                    };
                    [(160., 210.), alternate]
                }
                1 => [(85.0 + phase, 195.0), (225.0 - phase * 0.4, 210.0)],
                2 => [(84.0 + phase, 210.0), (200.0 + phase, 145.0)],
                _ => [(158.0 + phase * 2.1, 200.0), (260.0, 140.0 - phase * 1.9)],
            };
            let loaded = !matches!(tick, 2|11..=27|39|65..=79|115..=143|187..=205|292..=339|360|370|381..=395);
            if carrier {
                data.write_bool(loaded).unwrap();
                let mut victim = world.enemies.get_mut(&43).unwrap();
                victim.payloads.clear();
                if loaded {
                    victim.payloads.push(cargo.clone());
                }
            }
            for (id, (x, y)) in [43, 44].into_iter().zip(pos) {
                let mut victim = world.enemies.get_mut(&id).unwrap();
                victim.velocity_x = x - victim.x;
                victim.velocity_y = y - victim.y;
                (victim.x, victim.y) = (x, y);
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
            }
            simulate_projectiles(&world, &NOOP, 1.0);
            if tick % 19 == 0 {
                checkpoint::replay::reload_body(&world, 42);
                checkpoint::replay::interrupt(&world);
            }
            let locks = world.enemies.get(&42).unwrap().navanax_lasers.clone();
            let state = world.game_state.extras.weapons.get(&42).unwrap().clone();
            for (lock, m) in locks.into_iter().zip(&state.mounts[2..]) {
                let target = match lock.target.map(|l| l.hit) {
                    None => 0,
                    Some(ProjectileHit::Unit(id)) => id,
                    _ => panic!("unexpected lock"),
                };
                if carrier {
                    cargo_counts[0] += 1;
                    cargo_counts[1] += usize::from(target == 43);
                    cargo_counts[2] += usize::from(target == 43 && !loaded);
                    cargo_counts[3] += usize::from(target == 44);
                    cargo_counts[4] += usize::from(m.command.shoot);
                }
                data.write_i(target).unwrap();
                data.write_bool(m.command.shoot).unwrap();
                data.write_bool(m.command.rotate).unwrap();
                for f in [
                    m.command.aim.0,
                    m.command.aim.1,
                    m.reload,
                    m.retarget,
                    m.rotation,
                    m.warmup,
                ] {
                    data.write_f(f).unwrap();
                }
                let projectile = m.continuous.and_then(|id| world.projectiles.get(&id));
                data.write_bool(projectile.is_some()).unwrap();
                if let Some(p) = projectile {
                    let b = p.motion.unwrap();
                    shots += usize::from(b.age == 1.0);
                    for f in [b.x, b.y, b.age, b.initial_angle, p.aim_x, p.aim_y, p.damage] {
                        data.write_f(f).unwrap();
                    }
                }
            }
            for id in [43, 44] {
                data.write_f(world.enemies.get(&id).unwrap().health)
                    .unwrap();
            }
            let fires = world.puddles.fire_snapshot();
            data.write_i(fires.len() as i32).unwrap();
            for (pos, _) in fires {
                data.write_i(pos).unwrap();
            }
            data.write_l(
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .clone()
                    .next_long(),
            )
            .unwrap();
        }
        data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
            .unwrap();
    }
    assert_eq!(shots, 56);
    // Mount turns, carrier locks, empty carrier locks, fallback locks and firing.
    assert_eq!(cargo_counts, [5040, 1656, 0, 660, 2316], "{version:?}");
    save(&format!("bullet-plasma-{}.bin", version.name()), data);
}
