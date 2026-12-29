use super::{assembler_positioned_drone_fraction, fly_assembler_drone};
use crate::{
    engine::save_io::{read_unit_write, write_unit_entity_body},
    network::{
        buildings::snapshot::encode_unit_assembler_sync,
        codec::{read_packet, Writes},
        economy::tests::{erekir_test_world, erekir_tile},
        outbound::NOOP,
        units::tether,
        wire::encode::write_unit_sync,
    },
};
use std::{collections::HashMap, io::Cursor};

const POS: i32 = (20 << 16) | 20;

fn blob(buffer: &mut Vec<u8>, bytes: &[u8]) {
    buffer
        .write_us(u16::try_from(bytes.len()).unwrap())
        .unwrap();
    buffer.extend_from_slice(bytes);
}

#[test]
fn assembly_flight_and_formation_follow_live_tethers_through_power_changes() {
    let mut data = Vec::new();
    let mut spawned = 0;
    let mut placed = 0;
    let mut snapshots = 0;
    for scenario in 0..12 {
        let mut world = erekir_test_world();
        world.floors = vec![33; 1600];
        let team = if scenario % 2 == 0 { 1 } else { 5 };
        let block = 393 + scenario / 4;
        let rotation = (scenario % 4) as u8;
        let mut tile = erekir_tile(POS, block, rotation);
        tile.team = team;
        tile.health = crate::game::content::block_health(block);
        tile.generation = 78;
        world.tiles.insert(POS, tile);
        data.write_b(team).unwrap();
        data.write_s(block).unwrap();
        data.write_b(rotation).unwrap();
        let mut power = HashMap::new();
        for step in 0..2160 {
            let dt = if scenario % 3 == 0 {
                1.
            } else {
                [1.25, 0.5, 1., 2.][step % 4]
            };
            let speed = if (380..750).contains(&step) { 1.75 } else { 1. };
            let status = match step {
                131..=188 => 0.,
                460..=641 => 0.35,
                1012..=1055 => 0.7,
                _ => 1.,
            };
            let enabled = !matches!(step,280..=324 | 885..=940 | 1690..=1780);
            *world.game_state.simulation_time.write() += dt;
            world.wave_rules.write().unit_build_speed_multiplier = speed;
            power.insert(POS, status);
            world.tiles.get_mut(&POS).unwrap().enabled = enabled;
            let drop = if step == 1292 {
                (scenario % 4) as i32
            } else {
                -1
            };
            if drop >= 0 {
                let ids = world.assembler_drone_ids(POS);
                assert_eq!(ids.len(), 4);
                let id = ids[drop as usize];
                world.enemies.remove(&id);
                world.unregister_unit_group(id);
            }
            let impulse = match step {
                425 => 1.25,
                998 => -1.6,
                1731 => 2.1,
                _ => 0.,
            };
            if impulse != 0. {
                let id = world.assembler_drone_ids(POS)[0];
                let mut u = world.enemies.get_mut(&id).unwrap();
                u.velocity_x += impulse;
                u.velocity_y -= 2. * impulse;
            }
            for v in [dt, speed, status] {
                data.write_f(v).unwrap();
            }
            data.write_bool(enabled).unwrap();
            data.write_b(drop as u8).unwrap();
            data.write_f(impulse).unwrap();
            assert!(!tether::prune(&world, &NOOP));
            // Use the live entity cursor and production pass. A drone
            // born in this building pass must not move until the next one.
            crate::network::combat::update_unit_group(&world, &NOOP, dt, |id| {
                fly_assembler_drone(&world, &NOOP, id, dt);
            });
            crate::network::buildings::activity::simulate_active_buildings(
                &world, &NOOP, dt, &power,
            );
            let tile = world.tiles.get(&POS).unwrap().clone();
            let ids = world.assembler_drone_ids(POS);
            let fraction = assembler_positioned_drone_fraction(&world, &tile);
            let progress = world.game_state.extras.assembler_drones.lock()[&POS].progress;
            assert_eq!(ids.len(), world.enemies.len());
            data.write_b(ids.len() as u8).unwrap();
            data.write_f(progress).unwrap();
            data.write_f(fraction).unwrap();
            placed += (fraction * 4.) as usize;
            let mut calls = world.game_state.extras.take_calls();
            let packet = calls.pop().map(|frame| read_packet(&frame[2..]).unwrap());
            assert!(calls.is_empty());
            let created = if let Some(ref bytes) = packet {
                spawned += 1;
                assert_eq!(bytes[0], 9);
                assert_eq!(bytes[1..5], POS.to_be_bytes());
                let id = i32::from_be_bytes(bytes[5..].try_into().unwrap());
                assert_eq!(ids.last(), Some(&id));
                id
            } else {
                -1
            };
            data.write_i(created).unwrap();
            for id in &ids {
                let u = world.enemies.get(id).unwrap();
                assert_eq!(tether::position(None, &u), POS);
                data.write_i(*id).unwrap();
                for value in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    u.elevation,
                ] {
                    data.write_f(value).unwrap();
                }
            }
            if let Some(bytes) = packet {
                blob(&mut data, &bytes);
            }
            let snapshot = step % 37 == 0 || created >= 0 || drop >= 0;
            data.write_bool(snapshot).unwrap();
            if snapshot {
                snapshots += 1;
                let mut body = Vec::new();
                encode_unit_assembler_sync(&mut body, &tile, Some(&world), &power).unwrap();
                blob(&mut data, &body);
                for id in &ids {
                    let u = world.enemies.get(id).unwrap().clone();
                    let mut sync = Vec::new();
                    write_unit_sync(&mut sync, Some(&world), &u, 0., 0., None, None).unwrap();
                    blob(&mut data, &sync);
                    let save = write_unit_entity_body(&u, 36, Some(&world)).unwrap();
                    let copy = read_unit_write(&mut Cursor::new(&save), 36).unwrap();
                    assert_eq!(tether::position(None, &copy), POS);
                    assert_eq!(write_unit_entity_body(&copy, 36, None).unwrap(), save);
                    blob(&mut data, &save);
                }
            }
        }
        world.tiles.get_mut(&POS).unwrap().generation += 1;
        assert!(tether::prune(&world, &NOOP));
        assert!(world.enemies.is_empty());
    }
    if let Some(dir) = std::env::var_os("OXIDE_ASSEMBLY_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("assembly-flight.bin"), data).unwrap();
    }
    assert_eq!(spawned, 60);
    assert!(
        snapshots > 500 && placed > 30000,
        "snapshots={snapshots} positioned={placed}"
    );
}
