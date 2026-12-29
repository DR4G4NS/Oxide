//! Compare velocity integration, treads and contact damage on the same frame.
use super::{authority_tests::authority_world, *};
use crate::{
    game::unit_types::unit_stats,
    network::{
        codec::Writes,
        combat::{terrain_drag, terrain_speed},
        outbound::NOOP,
        world::BaseBuildingState,
    },
};

fn blocks(world: &mut DynamicWorld, base: bool, data: &mut Vec<u8>) -> Vec<i32> {
    let mut sites = vec![];
    let layout = [
        (21, 20, 262, 2),
        (21, 21, 277, 2),
        (20, 21, 302, 2),
        (19, 21, 317, 2),
        (19, 20, 442, 2),
        (19, 19, 262, 1),
        (20, 19, 216, 2),
        (21, 19, 216, 1),
        (18, 17, 217, 2),
        (22, 19, 217, 2),
        (17, 20, 217, 1),
    ];
    data.write_i(layout.len() as i32).unwrap();
    for (x, y, block, team) in layout {
        let at = (x << 16) | y;
        data.write_i(at).unwrap();
        data.write_s(block).unwrap();
        data.write_b(team).unwrap();
        sites.push(at);
        wave_tests::place(world, at, block, team);
        if base {
            let (_, t) = world.tiles.remove(&at).unwrap();
            for &p in &t.occupied {
                let i = ((p & 0xffff) * 40 + (p >> 16)) as usize;
                world.base_blocks[i] = block;
                world.base_centers[i] = p == at;
                world.tile_footprint.remove(&p);
            }
            world.base_buildings.insert(
                at,
                BaseBuildingState {
                    position: at,
                    block,
                    team,
                    health: t.health,
                    occupied: t.occupied,
                    inventory: vec![],
                },
            );
        }
    }
    sites
}

#[test]
fn treads_crush_fragile_enemies_walls_and_props_while_crawlers_follow_motion() {
    let mut data = Vec::new();
    let mut destroyed = 0;
    for kind in [38, 39, 40, 41, 42, 56, 57] {
        for base in [false, true] {
            for mode in 0..6 {
                let mut world = authority_world();
                world.floors.fill(33);
                world.base_blocks[20 * 40 + 20] = 107;
                world.wave_rules.write().unit_damage_multiplier = 0.6;
                data.write_s(kind).unwrap();
                data.write_b(mode).unwrap();
                data.write_bool(base).unwrap();
                let sites = blocks(&mut world, base, &mut data);
                let id = spawn_unit_world(&world, kind, 1, 160., 160., 0.).unwrap();
                let mut u = world.enemies.get(&id).unwrap().clone();
                if mode == 3 || mode == 4 {
                    u.apply_status(if mode == 3 { 20 } else { 14 }, 1000.);
                }
                let stats = unit_stats(kind).unwrap();
                for tick in 0..120 {
                    let dt = [1., 0.75, 1.25, 0.5][tick % 4];
                    crate::network::combat::advance_destruction(&world, &NOOP, dt);
                    if mode == 1 || mode == 4 || mode == 3 {
                        steering::walked(&world, &u);
                    }
                    collision::sample_motion(&world, dt);
                    // Mode 1 presses against a wall with no displacement.
                    u.velocity_x = if mode >= 2 && (mode != 5 || tick % 30 < 20) {
                        if tick % 2 == 0 {
                            0.25
                        } else {
                            -0.25
                        }
                    } else {
                        0.
                    };
                    u.velocity_y = 0.;
                    world
                        .game_state
                        .extras
                        .destruction
                        .lock()
                        .rand
                        .set_seed(5880 + tick as i64);
                    let drag = terrain_drag(&world, &u);
                    integrate_world_velocity(&world, &NOOP, &mut u, dt, drag);
                    unit_orders::waypoint::commit(&world, &u);
                    terrain::resolve_footfalls(&world, &NOOP, id, 1, stats);
                    terrain::simulate_drowning(&world, &NOOP, dt);
                    if mode != 3 && mode != 4 {
                        data.write_f(world.game_state.extras.destruction.lock().rand.next_float())
                            .unwrap();
                    }
                    data.write_f(u.x).unwrap();
                    data.write_f(u.y).unwrap();
                    data.write_f(terrain_speed(&world, &u)).unwrap();
                    data.write_s(terrain::surface_block(&world, 20, 20).unwrap().0)
                        .unwrap();
                    for &site in &sites {
                        let hp = if base {
                            world.base_buildings.get(&site).map_or(0., |b| b.health)
                        } else {
                            world
                                .tiles
                                .get(&site)
                                .filter(|b| b.block > 0)
                                .map_or(0., |b| b.health)
                        };
                        if tick == 119 && hp == 0. {
                            destroyed += 1;
                        }
                        data.write_f(hp).unwrap();
                    }
                }
            }
        }
    }
    assert_eq!(destroyed, 266);
    if let Some(path) = std::env::var_os("OXIDE_TERRAIN_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("tracks.bin"), data).unwrap();
    }
}

#[test]
fn a_prepared_track_contact_is_consumed_by_exactly_one_integration() {
    let mut w = authority_world();
    w.floors.fill(21);
    let id = spawn_unit_world(&w, 38, 1, 160., 160., 0.).unwrap();
    let mut u = w.enemies.get(&id).unwrap().clone();
    let body = terrain::Body::at(&u, (u.x, u.y)).unwrap();
    let (delta, _) = body.contact(&w, &NOOP, 1., true);
    assert!(delta > 0.);
    // A second pass in the same turn must reuse the contact even if
    // the surface has already changed. Later steps must sample afresh.
    for (floor, deep) in [(33, 21), (33, 0), (21, 21), (33, 0)] {
        w.floors.fill(floor);
        integrate_world_velocity(&w, &NOOP, &mut u, 1., 1.);
        assert_eq!(
            w.game_state
                .extras
                .ground_contacts
                .get(&id)
                .unwrap()
                .deep_floor,
            deep
        );
    }
}
