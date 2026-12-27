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
