use super::{erekir_test_world, erekir_tile, ground_unit_on_tile};
use crate::network::{
    buildings::{block_footprint, payload_conveyor, payload_production::fresh_build},
    codec::Writes,
    economy::{
        apply_move_in, initialize_received_unit_payload, move_out_payload, payload::push_output,
        unit_block_pay_vector,
    },
    outbound::NOOP,
    world::{CarriedPayload, DynamicTile, DynamicWorld, EnemyUnit},
};

const AT: i32 = (16 << 16) | 16;
const KINDS: [i16; 8] = [0, 1, 3, 4, 9, 11, 15, 38];

fn unit(id: i32, kind: i16, x: f32, y: f32, elevation: f32) -> EnemyUnit {
    let mut u = ground_unit_on_tile(id, kind, AT, 100., elevation);
    u.x = x;
    u.y = y;
    u.rotation = 135.;
    u
}
fn near_end(out: &mut Vec<u8>, world: &DynamicWorld) {
    for (kind, id) in [(1, 216), (1, 217), (6, 0), (6, 9), (6, 11)] {
        out.write_b(kind).unwrap();
        out.write_s(id).unwrap();
        let cargo = if kind == 1 {
            fresh_build(world, 1, id).unwrap()
        } else {
            CarriedPayload::Unit(unit(99, id, 128., 128., 0.))
        };
        for progress in [0.45, 0.55, 0.56, 0.65, 0.78, 0.95, 0.96, 1.] {
            out.write_f(progress).unwrap();
            world.enemies.clear();
            let mut next = 0;
            for k in KINDS {
                for h in [0., 0.0005, 0.001, 0.03, 1.] {
                    for (dx, dy) in [
                        (0., 0.),
                        (1., 0.),
                        (3., 4.),
                        (-4., -2.5),
                        (0., 7.5),
                        (8., 0.),
                        (9., 9.),
                        (22.75, -2.),
                        (44., -3.),
                    ] {
                        let u = unit(next, k, 128. + dx, 128. + dy, h);
                        out.write_s(k).unwrap();
                        out.write_f(h).unwrap();
                        out.write_f(u.x).unwrap();
                        out.write_f(u.y).unwrap();
                        world.enemies.insert(next, u);
                        next += 1;
                    }
                }
            }
            push_output(world, &cargo, (128., 128.), progress);
            for id in 0..next {
                let u = world.enemies.get(&id).unwrap();
                out.write_f(u.velocity_x).unwrap();
                out.write_f(u.velocity_y).unwrap();
            }
        }
    }
}

fn entry(out: &mut Vec<u8>) {
    for b in [380, 383, 389, 392, 393, 396, 402, 404, 405, 417] {
        for k in KINDS {
            for (x, y) in [(-80., 0.), (3., -4.), (42., 60.), (1., -67.)] {
                let mut t = erekir_tile(AT, b, 2);
                let u = unit(0, k, 128. + x, 128. + y, 0.);
                out.write_s(b).unwrap();
                out.write_s(k).unwrap();
                out.write_f(u.x).unwrap();
                out.write_f(u.y).unwrap();
                t.payload = Some(Box::new(CarriedPayload::Unit(u)));
                initialize_received_unit_payload(&mut t, 0., 0., 0.);
                for tick in 0..=36 {
                    let dt = [0.5, 1., 1.5, 2.][tick % 4];
                    let arrived = tick > 0 && apply_move_in(&mut t, dt);
                    let (vx, vy) = unit_block_pay_vector(&t);
                    let Some(CarriedPayload::Unit(u)) = t.payload.as_deref() else {
                        unreachable!()
                    };
                    out.write_f(dt).unwrap();
                    out.write_bool(arrived).unwrap();
                    for val in [vx, vy, t.payload_rotation, u.x, u.y, u.rotation] {
                        out.write_f(val).unwrap();
                    }
                }
            }
        }
    }
}

fn put(world: &DynamicWorld, mut t: DynamicTile) {
    t.occupied = block_footprint(world, AT, t.block).unwrap();
    world.tiles.clear();
    world.tile_footprint.clear();
    world.enemies.clear();
    for p in &t.occupied {
        world.tile_footprint.insert(*p, AT);
    }
    world.tiles.insert(AT, t);
}

fn transport(out: &mut Vec<u8>, world: &DynamicWorld) {
    for b in [398, 399, 400, 401, 416] {
        for rot in 0..4 {
            let mut t = erekir_tile(AT, b, rot);
            t.payload = Some(Box::new(fresh_build(world, 1, 217).unwrap()));
            if b != 416 {
                payload_conveyor::receive(&mut t, None, 240.);
            }
            put(world, t);
            out.write_s(b).unwrap();
            out.write_b(rot).unwrap();
            let (dx, dy) = [(1., 0.), (0., 1.), (-1., 0.), (0., -1.)][rot as usize];
            let mut now = 240.;
            for tick in 0..180 {
                let dt = [1., 1.5, 0.5, 2., 0.75][tick % 5];
                now += dt;
                *world.game_state.simulation_time.write() = now;
                let enabled = b == 416 || tick % 64 > 4;
                world.tiles.get_mut(&AT).unwrap().enabled = enabled;
                out.write_f(dt).unwrap();
                out.write_bool(enabled).unwrap();
                for (id, k) in KINDS.into_iter().enumerate() {
                    let r = if id % 2 == 1 { 13. } else { 0. };
                    let h = if tick % 17 == 0 { 0.001 } else { 0. };
                    let u = unit(id as i32, k, 128. + dx * r, 128. + dy * r, h);
                    out.write_s(k).unwrap();
                    for v in [u.x, u.y, h] {
                        out.write_f(v).unwrap();
                    }
                    world.enemies.insert(id as i32, u);
                }
                if b == 416 {
                    move_out_payload(world, &NOOP, AT, dt);
                } else {
                    payload_conveyor::advance(world, &NOOP, dt);
                }
                for id in 0..KINDS.len() as i32 {
                    let u = world.enemies.get(&id).unwrap();
                    for val in [u.x, u.y, u.velocity_x, u.velocity_y] {
                        out.write_f(val).unwrap();
                    }
                }
            }
        }
    }
}

#[test]
fn payload_contact_matches_the_chassis_layer_mass_and_entry_angle() {
    let world = erekir_test_world();
    let mut data = vec![];
    near_end(&mut data, &world);
    entry(&mut data);
    transport(&mut data, &world);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("payload-motion.bin"), data).unwrap();
    }
}
