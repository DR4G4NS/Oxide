use super::{erekir_test_world, erekir_tile};
use crate::{
    engine::save_io::{read_unit_write, write_unit_entity_body},
    network::{
        buildings::{base::set_liquid, snapshot::encode_dynamic_tile_sync},
        codec::{read_packet, Writes},
        economy::{liquids::accept_liquid_from, loader, should_consume_power},
        outbound::FrameEmit,
        protocol::{UNIT_DESPAWN_PACKET_ID, UNIT_TETHER_BLOCK_SPAWNED_PACKET_ID},
        units::tether,
        wire::encode::write_unit_sync,
    },
};
use std::{cell::RefCell, collections::HashMap, io::Cursor};

const POS: i32 = (12 << 16) | 12;
#[derive(Default)]
struct Frames(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Frames {
    fn broadcast(&self, bytes: Vec<u8>) {
        self.0.borrow_mut().push(read_packet(&bytes[2..]).unwrap());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn blob(out: &mut Vec<u8>, data: &[u8]) {
    out.write_us(u16::try_from(data.len()).unwrap()).unwrap();
    out.extend_from_slice(data);
}

#[test]
fn cargo_tether_consumption_and_spawn_records() {
    let mut out = Vec::new();
    let mut creations = 0;
    for case in 0..10 {
        let w = erekir_test_world();
        let team = if case % 2 == 0 { 1 } else { 5 };
        let cheat = case == 9;
        let boosted = case == 2 || case == 7;
        let mut tile = erekir_tile(POS, 281, 0);
        tile.team = team;
        tile.health = crate::game::content::block_health(281);
        tile.stored_amount = -1;
        if boosted {
            tile.modifiers.time_scale = 1.625;
            tile.modifiers.remaining_ticks = 3000.;
        }
        w.wave_rules
            .write()
            .team_rules
            .entry(team)
            .or_default()
            .cheat = cheat;
        w.tiles.insert(POS, tile);
        let frames = Frames::default();
        let mut last = -1;
        out.write_b(team).unwrap();
        out.write_bool(cheat).unwrap();
        out.write_bool(boosted).unwrap();
        for step in 0..1200 {
            let dt = match case {
                2 | 3 | 5 | 6 | 8 => [0.5, 1., 1.25, 2.][step % 4],
                _ => 1.,
            };
            let status = match case {
                1 => 0.5,
                3 | 4 | 7 => [0., 0.37, 0.75, 1.][step % 4],
                9 => 0.,
                _ => 1.,
            };
            let enabled = case < 4 || !(210..325).contains(&step);
            let banned = case == 6 && step < 75;
            let cap = if case == 8 && step < 90 { 0 } else { 8 };
            let destroy = step == 610 && last > 0;
            if destroy {
                w.enemies.remove(&last);
                w.unregister_unit_group(last);
            }
            {
                let mut r = w.wave_rules.write();
                r.unit_cap = cap;
                r.banned_units = if banned { vec![62] } else { vec![] };
            }
            let offer = match (case, step) {
                (9, _) => 0.,
                (5, 0) => 0.073,
                (5, 1..=33) => 0.,
                (5, 34) => 100.,
                (4, 0) => 0.,
                (4, 150) => 100.,
                (_, 0 | 630) => 100.,
                _ => 0.,
            };
            if offer > 0. {
                accept_liquid_from(&w, None, POS, 9, offer);
            }
            {
                let mut t = w.tiles.get_mut(&POS).unwrap();
                t.enabled = enabled;
                if boosted {
                    t.modifiers.remaining_ticks -= dt;
                }
            }
            let power = HashMap::from([(POS, status)]);
            loader::advance(&w, &frames, dt, &power);
            let t = w.tiles.get(&POS).unwrap().clone();
            let id = t.stored_amount;
            let new = id > 0 && id != last;
            for n in [dt, status, offer] {
                out.write_f(n).unwrap();
            }
            for b in [enabled, banned, cap > 0, destroy] {
                out.write_bool(b).unwrap();
            }
            for n in [t.production_progress, t.liquid_amount] {
                out.write_f(n).unwrap();
            }
            out.write_i(id).unwrap();
            if new || destroy || step % 31 == 0 {
                let mut wire = Vec::new();
                encode_dynamic_tile_sync(&mut wire, &t, &power, Some(&w)).unwrap();
                blob(&mut out, &wire);
            } else {
                blob(&mut out, &[]);
            }
            if new {
                creations += 1;
                let msg = frames.0.borrow_mut().pop().expect("spawn broadcast");
                assert_eq!(msg[0], UNIT_TETHER_BLOCK_SPAWNED_PACKET_ID);
                assert_eq!(msg[1..5], POS.to_be_bytes());
                assert_eq!(msg[5..], id.to_be_bytes());
                blob(&mut out, &msg);
                let u = w.enemies.get(&id).unwrap().clone();
                assert_eq!(u.entity_class, 36);
                assert_eq!((u.x, u.y), (96., 96.));
                let mut wire = Vec::new();
                write_unit_sync(&mut wire, Some(&w), &u, 0., 0., None, None).unwrap();
                blob(&mut out, &wire);
                let bytes = write_unit_entity_body(&u, 36, Some(&w)).unwrap();
                let copy = read_unit_write(&mut Cursor::new(&bytes), 36).unwrap();
                assert_eq!(tether::position(None, &copy), POS);
                assert_eq!(write_unit_entity_body(&copy, 36, None).unwrap(), bytes);
                blob(&mut out, &bytes);
            }
            assert!(frames.0.borrow().is_empty());
            if case == 0 && step == 479 {
                assert!(new);
            }
            last = id;
        }
        assert!(last > 0, "case {case}");
    }
    assert!(creations >= 12);
    if let Some(dir) = std::env::var_os("OXIDE_TETHER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cargo-tethers.bin"), out).unwrap();
    }
}

#[test]
fn cargo_tether_needs_nitrogen_and_rejects_replaced_owners() {
    let w = erekir_test_world();
    let frames = Frames::default();
    let mut t = erekir_tile(POS, 281, 0);
    t.stored_amount = -1;
    w.tiles.insert(POS, t);
    let power = HashMap::from([(POS, 1.)]);
    assert_eq!(accept_liquid_from(&w, None, POS, 0, 125.), 0.);
    loader::advance(&w, &frames, 500., &power);
    let t = w.tiles.get(&POS).unwrap().clone();
    assert!(!should_consume_power(&w, &t));
    assert_eq!(t.production_progress, 0.);
    assert!(w.enemies.is_empty());
    assert_eq!(accept_liquid_from(&w, None, POS, 9, 125.), 100.);
    let t = w.tiles.get(&POS).unwrap().clone();
    assert!(should_consume_power(&w, &t));
    loader::advance(&w, &frames, 480., &power);
    let mut t = w.tiles.get(&POS).unwrap().clone();
    let id = t.stored_amount;
    assert!(id > 0);
    assert!(!should_consume_power(&w, &t));
    assert!(!tether::prune(&w, &frames));
    t.generation += 1;
    set_liquid(&mut t, 9, 50.);
    w.tiles.insert(POS, t);
    assert!(tether::prune(&w, &frames));
    assert!(!w.enemies.contains_key(&id));
    let packet = frames.0.borrow_mut().pop().unwrap();
    assert_eq!(packet[..2], [UNIT_DESPAWN_PACKET_ID, 2]);
    assert_eq!(packet[2..], id.to_be_bytes());
    loader::advance(&w, &frames, 1., &power);
    let t = w.tiles.get(&POS).unwrap();
    assert_eq!(t.stored_amount, -1);
    assert_eq!(t.liquid_amount, 50.);
}
