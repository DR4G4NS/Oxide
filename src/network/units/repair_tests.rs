use super::{authority_tests::authority_world, *};
use crate::{
    game::content::block_health,
    network::{
        buildings::construction::block_footprint, codec::Writes, outbound::NOOP,
        simulation::simulate_allied_units, world::DynamicTile,
    },
};

fn site(world: &DynamicWorld, position: i32, block: i16, damaged: bool) {
    let occupied = block_footprint(world, position, block).unwrap();
    for p in &occupied {
        world.tile_footprint.insert(*p, position);
    }
    world.tiles.insert(
        position,
        DynamicTile {
            position,
            team: 1,
            block,
            occupied,
            health: if damaged { 20. } else { block_health(block) },
            ..Default::default()
        },
    );
}

#[test]
fn repair_acquisition_clock_survives_a_hundred_idle_ticks() {
    let mut data = Vec::new();
    for kind in [21, 22] {
        for team in [1, 5] {
            for (seed, first) in [
                (1111, 106),
                (1, 113),
                (2, 113),
                (3, 106),
                (5, 106),
                (6, 112),
                (7, 103),
                (21, 105),
                (244, 113),
            ] {
                let mut w = authority_world();
                w.floors.fill(33);
                // New GameState without waves, as in CheckRepairOrders.
                // Both teams must receive CommandAI at creation.
                w.wave_rules.write().waves_enabled = false;
                w.wave_rules.write().unit_cap = 1000;
                let id = spawn_unit_world(&w, kind, team, 68., 68., 0.).unwrap();
                w.unit_orders.insert(id, fresh_command_order(id, 1));
                w.game_state.extras.destruction.lock().rand.set_seed(seed);
                let position = (20 << 16) | 8;
                for t in 1..=119 {
                    if t == 101 {
                        site(&w, position, 216, true);
                        let mut b = w.tiles.get_mut(&position).unwrap();
                        b.health = 40.;
                        b.team = team;
                    }
                    *w.game_state.simulation_time.write() = t as f32;
                    simulate_allied_units(&w, &NOOP, 1.);
                    let shooting = w
                        .game_state
                        .extras
                        .weapons
                        .get(&id)
                        .unwrap()
                        .mounts
                        .iter()
                        .any(|m| m.command.shoot);
                    assert_eq!(
                        shooting,
                        t >= first,
                        "kind={kind} team={team} seed={seed} t={t}"
                    );
                    data.write_bool(shooting).unwrap();
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_SUPPORT_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("repair-clock.bin"), data).unwrap();
    }
}

#[test]
fn repair_orders_keep_the_same_building_until_the_next_scan_and_retreat_after_idle() {
    let mut data = Vec::new();
    let (mut triggers, mut launches) = (0, 0);
    for kind in 21..=23 {
        for mode in 0..5 {
            let mut world = authority_world();
            world.width = 112;
            world.height = 112;
            world.floors = vec![33; 112 * 112];
            world.base_blocks = vec![0; 112 * 112];
            world.overlays = vec![0; 112 * 112];
            world.base_centers = vec![false; 112 * 112];
            let id = spawn_unit_world(&world, kind, 1, 480., 445., 137.).unwrap();
            data.write_i(id).unwrap();
            let mut order = fresh_command_order(id, 1);
            order.stances = match mode {
                1 => 1 << 6,
                2 => 1 << 1,
                _ => 0,
            };
            world.unit_orders.insert(id, order);
            let a = ((if mode == 4 { 60 } else { 72 }) << 16) | 56;
            let b = (28 << 16) | 83;
            site(&world, a, 216, matches!(mode, 1 | 2 | 4));
            site(&world, b, 217, mode < 3);
            spawn_unit_world(&world, 0, 2, 506., 487., 0.).unwrap();
            // Same initial scan phase as CheckRepairOrders.
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(1111);
            for t in 1..=600 {
                *world.game_state.simulation_time.write() = 1000. + t as f32;
                match t {
                    163 => world.tiles.get_mut(&a).unwrap().health = block_health(216),
                    253 => world.tiles.get_mut(&b).unwrap().health = block_health(217),
                    409 if mode < 3 => world.tiles.get_mut(&a).unwrap().health = 20.,
                    _ => {}
                }
                collision::sample_motion(&world, 1.);
                simulate_allied_units(&world, &NOOP, 1.);
                let u = world.enemies.get(&id).unwrap().clone();
                let aim = world.weapon_aims.get(&(false, id)).map_or((0., 0.), |a| *a);
                for x in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    aim.0,
                    aim.1,
                ] {
                    assert!(x.is_finite());
                    data.write_f(x).unwrap();
                }
                let state = world.game_state.extras.weapons.get(&id).unwrap();
                let shoot = state.mounts.iter().any(|m| m.command.shoot);
                data.write_bool(shoot).unwrap();
                if mode == 1 {
                    assert_eq!((u.velocity_x, u.velocity_y), (0., 0.));
                    if (163..=166).contains(&t) {
                        assert_eq!(shoot, t < 166, "keep last target for the 15 tick interval");
                    }
                }
                if mode == 3 {
                    assert!(!shoot);
                    if t < 180 {
                        assert_eq!((u.velocity_x, u.velocity_y), (0., 0.));
                    }
                    if t == 180 {
                        assert!(u.velocity_x < 0. && u.velocity_y < 0.);
                    }
                }
                triggers += i32::from(shoot);
                for m in &state.mounts {
                    data.write_bool(m.command.shoot).unwrap();
                    data.write_bool(m.command.rotate).unwrap();
                    for x in [m.command.aim.0, m.command.aim.1, m.reload, m.rotation] {
                        data.write_f(x).unwrap();
                    }
                }
                drop(state);
                let spawned = world.projectiles.len() as i32;
                launches += spawned;
                data.write_i(spawned).unwrap();
                world.projectiles.clear();
            }
        }
    }
    assert_eq!((triggers, launches), (3024, 177));
    if let Ok(dir) = std::env::var("OXIDE_SUPPORT_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/repair-orders.bin"), data).unwrap();
    }
}

// Run the actual controller dispatch. The presence of a damaged ally
// must not change where a move command points either plasma mount.
#[test]
fn oxynoe_plasma_uses_command_targets_while_a_damaged_ally_is_in_range() {
    use crate::{compat_target::SimulationVersion, network::combat::aim};
    assert!(!crate::game::unit_types::unit_type_allows_command(31, 1));
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut shots = [0; 7];
        for team in [1, 5] {
            for (mode, count) in shots.iter_mut().enumerate() {
                let mut world = authority_world();
                world.game_state.simulation_version = version;
                world.wave_rules.write().default_team = team;
                world.wave_rules.write().waves_enabled = true;
                world.floors.fill(22);
                let id = spawn_unit_world(&world, 31, team, 80., 80., 0.).unwrap();
                let mut order = fresh_command_order(id, 0);
                if mode == 4 {
                    order.stances = 1 << 1;
                }
                world.unit_orders.insert(id, order);
                let wall = (14 << 16) | 10;
                site(&world, wall, 216, true);
                world.tiles.get_mut(&wall).unwrap().team = team;
                if mode == 5 {
                    StatusContainer::apply_status(
                        &mut *world.enemies.get_mut(&id).unwrap(),
                        20,
                        500.,
                    );
                }
                let foe = if mode == 0 {
                    None
                } else {
                    let (kind, x, y) = match mode {
                        2 => (0, 80., 128.),
                        3 => (15, 128., 80.),
                        _ => (0, 128., 80.),
                    };
                    // The foe supplies an input position. Only the Oxynoe acts.
                    Some(spawn_unit_world(&world, kind, 2, x, y, 0.).unwrap())
                };
                crate::network::buildings::construction::index_world(&mut world);
                data.write_i(id).unwrap();
                for t in 1..=120 {
                    *world.game_state.simulation_time.write() = 1000. + t as f32;
                    if mode == 6 && t == 61 {
                        world.enemies.remove(&foe.unwrap());
                        world.unregister_unit_group(foe.unwrap());
                    }
                    if t == 76 {
                        world.tiles.get_mut(&wall).unwrap().health = block_health(216);
                    }
                    collision::sample_motion(&world, 1.);
                    simulate_allied_units(&world, &NOOP, 1.);
                    let u = world.enemies.get(&id).unwrap().clone();
                    let (x, y) = aim::focus(&world, id, None);
                    data.write_bool(aim::firing(&world, &u, None)).unwrap();
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                    data.write_f(u.rotation).unwrap();
                    let w = world.game_state.extras.weapons.get(&id).unwrap();
                    for m in &w.mounts[..2] {
                        data.write_bool(m.command.shoot).unwrap();
                        data.write_bool(m.command.rotate).unwrap();
                        for v in [m.command.aim.0, m.command.aim.1, m.reload, m.rotation] {
                            data.write_f(v).unwrap();
                        }
                    }
                    drop(w);
                    let incoming = world.projectiles.len();
                    data.write_i(incoming as i32).unwrap();
                    assert!(world
                        .projectiles
                        .iter()
                        .all(|b| b.bullet_id == 53 && b.team == team && b.shooter_id == id));
                    *count += incoming;
                    world.projectiles.clear();
                }
            }
        }
        // No fire without a ground target, with hold fire, or while disarmed.
        assert_eq!(shots, [0, 44, 40, 0, 0, 0, 22]);
        if let Some(dir) = std::env::var_os("OXIDE_SUPPORT_FIXTURES") {
            let path = std::path::Path::new(&dir).join(format!("plasma-{}.bin", version.name()));
            std::fs::write(path, data).unwrap();
        }
    }
}
