//! Scheduled shots run before the next building update. A transfer
//! between two holders must move the firing origin with the gun.
use super::*;
use crate::network::{
    combat::{checkpoint::replay, mounts::advance_scheduled, simulate_projectiles},
    world::DynamicTile,
};
const DEST: i32 = (17 << 16) | 25;

fn load(t: &mut DynamicTile, cargo: Box<CarriedPayload>, time: f32) {
    t.payload = Some(cargo);
    if t.block <= 401 {
        payload_conveyor::receive(t, None, time);
    } else {
        let (x, y) = building_center(t.position, t.block);
        initialize_received_unit_payload(t, x, y, 0.);
    }
}

fn barrel(data: &mut Vec<u8>, host: i16, block: i16, mode: u8) -> [i32; 4] {
    let mut w = erekir_test_world();
    w.floors.fill(33);
    w.core_position = -1;
    w.wave_rules.write().unit_payload_update = false;
    for (i, site) in [HOME, DEST].into_iter().enumerate() {
        let mut t = erekir_tile(site, host, 0);
        t.health = block_health(host);
        t.occupied = block_footprint(&w, site, host).unwrap();
        t.generation = i as u64 + 1;
        w.tiles.insert(site, t);
    }
    let mut p = fresh_build(&w, 1, block).unwrap();
    let CarriedPayload::Build(b) = &mut p else {
        unreachable!()
    };
    b.sync.clear();
    if block == 354 {
        b.tile.power_stored = 1.;
    }
    let mut site = HOME;
    load(&mut w.tiles.get_mut(&site).unwrap(), Box::new(p), 240.);
    let target =
        spawn_unit_world(&w, if block == 350 { 15 } else { 0 }, 2, 218., 154., 0.).unwrap();
    {
        let mut victim = w.enemies.get_mut(&target).unwrap();
        victim.health = 100000.;
        victim.shield = 9.;
    }
    w.game_state.extras.destruction.lock().rand.set_seed(1111);
    let power = HashMap::from([(HOME, 1.), (DEST, 1.)]);
    data.write_s(host).unwrap();
    data.write_s(block).unwrap();
    data.write_b(mode).unwrap();
    let mut interrupted = false;
    let mut sum = [0; 4];
    for tick in 1..=248 {
        let time = (240 + tick) as f32;
        *w.game_state.simulation_time.write() = time;
        advance_scheduled(&w, &NOOP, 1.);
        if block != 354 {
            let mut t = w.tiles.get_mut(&site).unwrap();
            let Some(CarriedPayload::Build(b)) = t.payload.as_deref_mut() else {
                unreachable!()
            };
            while turret::insert(&mut b.tile, if block == 350 { 1 } else { 0 }) {}
        }
        if host <= 401 {
            simulate_payload_conveyors(&w, &NOOP, 1.);
        } else {
            simulate_payload_mass_drivers(&w, &NOOP, 1., &power);
        }
        simulate_projectiles(&w, &NOOP, 1.);
        let t = w.tiles.get(&site).unwrap();
        let Some(CarriedPayload::Build(b)) = t.payload.as_deref() else {
            unreachable!()
        };
        let gun = b.tile.turret.as_ref().unwrap();
        data.write_f(gun.rotation).unwrap();
        data.write_f(b.tile.production_progress).unwrap();
        data.write_i(gun.control.shots).unwrap();
        data.write_i(gun.control.pending as i32).unwrap();
        let pending = gun.control.pending > 0;
        sum[0] = gun.control.shots;
        sum[1] += i32::from(pending);
        drop(t);
        data.write_i(w.projectiles.len() as i32).unwrap();
        let (hp, shield) = {
            let u = w.enemies.get(&target).unwrap();
            (u.health, u.shield)
        };
        data.write_f(hp).unwrap();
        data.write_f(shield).unwrap();
        sum[2] = i32::from(hp < 100000.);
        if !interrupted && pending {
            interrupted = true;
            if mode > 0 {
                let item = w.tiles.get_mut(&site).unwrap().payload.take().unwrap();
                site = DEST;
                load(&mut w.tiles.get_mut(&site).unwrap(), item, time);
                sum[3] = 1;
            }
            if mode == 2 {
                let bytes = serde_json::to_vec(w.tiles.get(&site).unwrap().value()).unwrap();
                w.tiles
                    .insert(site, serde_json::from_slice(&bytes).unwrap());
                replay::interrupt(&w);
            }
        }
    }
    sum
}

#[test]
fn line_turrets_keep_charged_barrels_through_handoff_and_json() {
    let mut data = Vec::new();
    let mut totals = [0; 4];
    for host in 398..=403 {
        for block in [350, 354, 358] {
            for mode in 0..3 {
                let values = barrel(&mut data, host, block, mode);
                for (sum, add) in totals.iter_mut().zip(values) {
                    *sum += add;
                }
            }
        }
    }
    assert_eq!(totals, [1080, 4068, 54, 36]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("line-barrels.bin"), data).unwrap();
    }
}
