use super::{damage::damage_armored_unit, enemy::damage_building, tests::test_world};
use crate::{
    engine::save_io::{
        apply_msav_building_tail, read_unit_write, write_building_all_body, write_unit_entity_body,
    },
    network::{
        buildings::{
            dummy::{self, Dummy},
            placement::after_placement,
            snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_packet, Writes},
        outbound::FrameEmit,
        protocol::{UNIT_DESPAWN_PACKET_ID, UNIT_TETHER_BLOCK_SPAWNED_PACKET_ID},
        units::tether,
        wire::{
            encode::write_unit_sync,
            tile_config::{apply_authorized_config, valid_tile_config},
        },
        world::{DynamicTile, DynamicWorld},
    },
};
use std::{cell::RefCell, io::Cursor};

const POS: i32 = (20 << 16) | 24;
#[derive(Default)]
struct Sink(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Sink {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().push(read_packet(&frame[2..]).unwrap());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn config(enemy: i32, boost: i32, armor: i32, reset: i32, size: f32) -> Vec<u8> {
    let mut out = vec![21, 0, 5];
    for value in [enemy, boost, armor, reset, size.to_bits() as i32] {
        out.write_i(value).unwrap();
    }
    out
}

fn setup(team: u8, wave: u8, raw: &[u8]) -> DynamicWorld {
    let (mut w, _) = test_world();
    w.wave_rules.write().wave_team = wave;
    w.floors = vec![33; 1600];
    w.tiles.insert(
        POS,
        DynamicTile {
            position: POS,
            block: 419,
            generation: 841,
            team,
            enabled: true,
            health: crate::game::content::block_health(419),
            ..Default::default()
        },
    );
    after_placement(&w, POS, raw);
    w
}

fn blob(out: &mut Vec<u8>, bytes: &[u8]) {
    out.write_us(u16::try_from(bytes.len()).unwrap()).unwrap();
    out.extend_from_slice(bytes);
}

#[test]
fn target_dummy_tracks_tethered_unit_hits_boosts_and_resets() {
    let mut data = Vec::new();
    let mut hits = 0;
    let mut boosted = 0;
    let mut facing = 0;
    for case in 0..12 {
        let team = [1, 2, 5, 255][case % 4];
        let wave = if case >= 8 { 5 } else { 2 };
        let raw = match case {
            0 => vec![],
            1 => config(1, 1, 6, 22, 18.25),
            2 => config(1, 0, 750000, 24, f32::NAN),
            3 => config(1, 1, -23, 400, -2.),
            4 => config(0, 0, 53, 91, 265.),
            5 => config(1, 1, 25, 0, 24.),
            6 => config(0, 1, 58, -8, 3.5),
            7 => config(3, 5, 21, 73, 5.25),
            _ => config(1, 0, 0, 120, 14.125),
        };
        data.write_b(team).unwrap();
        data.write_b(wave).unwrap();
        blob(&mut data, &raw);
        let w = setup(team, wave, &raw);
        let sink = Sink::default();
        *w.game_state.simulation_time.write() = 0.;
        let mut last = -1;
        for step in 0..720 {
            let dt = if case % 2 == 0 {
                1.
            } else {
                [1., 1.25, 0.5, 2.][step % 4]
            };
            *w.game_state.simulation_time.write() += dt;
            let change = match step {
                113 => config(0, 1, 0, 24, 25.5),
                224 => config(1, 0, 21, 19, 8.),
                412 => config(1, 1, 48, 130, 13.),
                572 => config(0, 0, 2, 7, 12.),
                _ => vec![],
            };
            if !change.is_empty() {
                let t = w.tiles.get(&POS).unwrap().clone();
                apply_authorized_config(&w, &t, &change);
            }
            let removed = step == 370 && case % 3 == 0;
            if removed {
                w.enemies.remove(&last);
                w.unregister_unit_group(last);
            }
            assert!(!tether::prune(&w, &sink));
            data.write_f(dt).unwrap();
            data.write_bool(removed).unwrap();
            blob(&mut data, &change);
            let existing = w.enemies.get(&last).map(|u| u.clone());
            if let Some(u) = existing {
                dummy::motion(&w, &sink, u, dt);
                let moved = w.enemies.get(&last).unwrap();
                for value in [moved.x, moved.y, moved.velocity_x, moved.velocity_y] {
                    data.write_f(value).unwrap();
                }
            }
            assert!(dummy::advance(&w, &sink, dt));
            let t = w.tiles.get(&POS).unwrap().clone();
            let id = Dummy::get(&t).id;
            assert!(id > 0);
            let (x, y) = match step {
                0 if case >= 1 => (1.25, -2.),
                52 | 215 | 318 | 431 => (-1.2, 2.5),
                114 | 430 => (4., -4.),
                _ => (0., 0.),
            };
            if x != 0. || y != 0. {
                let mut unit = w.enemies.get_mut(&id).unwrap();
                unit.velocity_x += x;
                unit.velocity_y += y;
            }
            let damage = match step % 93 {
                0 => 23.4,
                3 => 3.,
                20 | 21 => 220.,
                45 => 13.,
                _ => 0.,
            };
            if damage > 0. {
                damage_armored_unit(&w, &sink, id, damage, 1., -1, 0.);
                assert_eq!(damage_building(&w, POS, damage), Some((false, t.health)));
                hits += 1;
            }
            for f in [x, y, damage] {
                data.write_f(f).unwrap();
            }
            let unit = w.enemies.get(&id).unwrap().clone();
            assert_eq!(unit.health, 200.);
            let meter = unit.dummy().unwrap();
            boosted += usize::from(unit.elevation > 0.09);
            facing += usize::from(unit.rotation != 90.);
            data.write_i(id).unwrap();
            data.write_b(unit.team).unwrap();
            data.write_i(meter.hits).unwrap();
            data.write_i(meter.displayed_hits).unwrap();
            for f in [
                unit.x,
                unit.y,
                unit.velocity_x,
                unit.velocity_y,
                unit.elevation,
                unit.rotation,
                unit.health,
                unit.hit_size(),
                super::unit_effective_armor(&unit),
                meter.total,
                meter.reset,
                meter.time,
                meter.dps,
                meter.displayed_damage,
                meter.displayed_time,
            ] {
                data.write_f(f).unwrap();
            }
            if last != id {
                let packet = sink.0.borrow_mut().pop().unwrap();
                assert_eq!(packet[0], UNIT_TETHER_BLOCK_SPAWNED_PACKET_ID);
                assert_eq!(packet[1..5], POS.to_be_bytes());
                assert_eq!(packet[5..], id.to_be_bytes());
                blob(&mut data, &packet);
            }
            assert!(sink.0.borrow().is_empty());
            let snapshots = step % 31 == 0 || last != id || !change.is_empty();
            data.write_bool(snapshots).unwrap();
            if snapshots {
                let mut record = Vec::new();
                encode_dynamic_tile_sync(&mut record, &t, &Default::default(), Some(&w)).unwrap();
                assert_eq!(write_building_all_body(&t).unwrap(), record);
                let mut restored = DynamicTile {
                    block: 419,
                    team,
                    ..Default::default()
                };
                apply_msav_building_tail(&mut restored, &record[record.len() - 21..]).unwrap();
                assert_eq!(Dummy::get(&restored), Dummy::get(&t));
                assert_eq!(restored.config, t.config);
                blob(&mut data, &t.config);
                blob(&mut data, &record);
                let mut sync = Vec::new();
                write_unit_sync(&mut sync, Some(&w), &unit, 0., 0., None, None).unwrap();
                blob(&mut data, &sync);
                let body = write_unit_entity_body(&unit, 49, Some(&w)).unwrap();
                let copy = read_unit_write(&mut Cursor::new(&body), 49).unwrap();
                assert_eq!(tether::position(None, &copy), POS);
                assert_eq!(write_unit_entity_body(&copy, 49, None).unwrap(), body);
                blob(&mut data, &body);
            }
            last = id;
        }
        w.tiles.remove(&POS);
        assert!(tether::prune(&w, &sink));
        let msg = sink.0.borrow_mut().pop().unwrap();
        assert_eq!(msg[..2], [UNIT_DESPAWN_PACKET_ID, 2]);
        assert_eq!(msg[2..], last.to_be_bytes());
        assert!(w.enemies.is_empty());
    }
    assert!(hits >= 400 && boosted > 2700 && facing > 4000);
    if let Some(dir) = std::env::var_os("OXIDE_DUMMY_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("dummies.bin"), data).unwrap();
    }
}

#[test]
fn target_dummy_configuration_validates_array_and_native_tail_before_mutation() {
    let raw = config(1, 0, 4, 120, 20.);
    assert!(valid_tile_config(419, &raw));
    let w = setup(1, 2, &raw);
    let original = w.tiles.get(&POS).unwrap().clone();
    for n in 0..raw.len() {
        assert!(!apply_authorized_config(&w, &original, &raw[..n]));
    }
    let mut bad = raw.clone();
    bad[2] = 6;
    assert!(!apply_authorized_config(&w, &original, &bad));
    assert_eq!(w.tiles.get(&POS).unwrap().config, raw);
    let mut t = original.clone();
    let mut tail = Vec::new();
    dummy::write(&mut tail, &t).unwrap();
    for n in 0..tail.len() {
        assert!(dummy::read(&mut t, &tail[..n]).is_err());
    }
    tail[5..9].copy_from_slice(&f32::NAN.to_be_bytes());
    assert!(dummy::read(&mut t, &tail).is_err());
    assert_eq!(Dummy::get(&t), Dummy::get(&original));
}

#[test]
fn target_dummy_projectiles_pass_through_pedestal_and_hit_configured_radius() {
    use super::{enemy_projectile_volley, simulate_projectiles, spawn_allied_unit_projectile};
    let mut data = Vec::new();
    let mut hits = 0;
    let mut misses = 0;
    for size in [0.1, 4., 12., 16., 25.5, 40.] {
        for boost in [false, true] {
            for offset in [
                0., 1., 2., 2.26, 3.25, 4., 5., 6.5, 7.9, 8.1, 10., 12.25, 13.5, 16., 20., 22.25,
                24.,
            ] {
                let w = setup(2, 2, &config(0, i32::from(boost), 6, 120, size));
                let sink = Sink::default();
                for _ in 0..16 {
                    *w.game_state.simulation_time.write() += 1.;
                    dummy::advance(&w, &sink, 1.);
                }
                let id = Dummy::get(&w.tiles.get(&POS).unwrap()).id;
                let mut volley = enemy_projectile_volley(0).unwrap();
                volley.direct_damage = 26.;
                let y = 196. + offset;
                let shot = spawn_allied_unit_projectile(
                    &w,
                    &sink,
                    0,
                    -1,
                    Some(POS),
                    volley,
                    96.,
                    y,
                    164.,
                    y,
                    0,
                );
                let mut ticks = 0;
                while w.projectiles.contains_key(&shot) {
                    ticks += 1;
                    simulate_projectiles(&w, &sink, 1.);
                    assert!(ticks <= 64);
                }
                let t = w.tiles.get(&POS).unwrap().clone();
                assert_eq!(t.health, 160.);
                let u = w.enemies.get(&id).unwrap();
                let meter = u.dummy().unwrap();
                if meter.hits == 1 {
                    hits += 1;
                } else {
                    misses += 1;
                }
                data.write_f(size).unwrap();
                data.write_bool(boost).unwrap();
                data.write_f(y).unwrap();
                data.write_i(ticks).unwrap();
                data.write_i(meter.hits).unwrap();
                for n in [meter.total, t.health, u.health, u.velocity_x, u.velocity_y] {
                    data.write_f(n).unwrap();
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_DUMMY_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("dummy-hits.bin"), data).unwrap();
    }
    assert!(hits > 30 && misses > 30, "hits={hits} misses={misses}");
}

#[test]
fn target_dummy_reattaches_its_saved_counter_without_reusing_the_live_handle() {
    let w = setup(1, 2, &config(1, 0, 5, 120, 17.5));
    let sink = Sink::default();
    dummy::advance(&w, &sink, 1.);
    let id = Dummy::get(&w.tiles.get(&POS).unwrap()).id;
    damage_armored_unit(&w, &sink, id, 25., 1., -1, 0.);
    let pad = w.tiles.get(&POS).unwrap().clone();
    let unit = w.enemies.get(&id).unwrap().clone();
    assert_eq!(unit.dummy().unwrap().total, 20.);
    let save = serde_json::to_vec(&(pad, &unit)).unwrap();
    let (tile, restored): (DynamicTile, crate::network::world::EnemyUnit) =
        serde_json::from_slice(&save).unwrap();
    assert!(restored.dummy().is_none());
    w.tiles.insert(POS, tile);
    w.enemies.insert(id, restored);
    assert!(!tether::prune(&w, &sink));
    dummy::advance(&w, &sink, 1.);
    damage_armored_unit(&w, &sink, id, 17., 1., -1, 0.);
    let meter = w.enemies.get(&id).unwrap().dummy().unwrap();
    assert_eq!((meter.hits, meter.total), (2, 32.));
    assert_eq!(unit.dummy().unwrap().hits, 1);
    assert_eq!(w.enemies.len(), 1);
    assert_eq!(
        sink.0
            .borrow()
            .iter()
            .filter(|frame| frame[0] == UNIT_TETHER_BLOCK_SPAWNED_PACKET_ID)
            .count(),
        1
    );
}
