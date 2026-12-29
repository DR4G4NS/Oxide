//! A factory in an Oct has no world tile. Its power graph, product and the
//! actual unit group can all change before the next building tick.
use super::*;
use crate::network::{
    buildings::base::set_liquid,
    codec::read_packet,
    economy::{
        inventory_total, payload::unit_block_pay_vector, reconstructor_recipe,
        reconstructor_upgrade, stored_liquid_amount, unit_factory_recipe,
    },
    outbound::FrameEmit,
    protocol::{UNIT_BLOCK_SPAWN_PACKET_ID, UNIT_SPAWN_PACKET_ID},
    units::passenger_body,
    wire::tile_config::factory_plan_config,
};
use std::cell::RefCell;

#[derive(Default)]
struct Events(RefCell<Vec<(u8, i32)>>);
impl FrameEmit for Events {
    fn broadcast(&self, bytes: Vec<u8>) {
        let packet = read_packet(&bytes[2..]).unwrap();
        self.0.borrow_mut().push((
            packet[0],
            i32::from_be_bytes(packet[1..5].try_into().unwrap()),
        ));
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        true
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn carried_unit_blocks_retain_the_live_output_without_repeating_the_body() {
    let mut layouts = vec![];
    for block in (377..=381).chain(386..=392) {
        if reconstructor_recipe(block).is_some() {
            for kind in 0..70 {
                if reconstructor_upgrade(block, kind).is_some() {
                    layouts.push((block, -1, kind));
                }
            }
        } else {
            for plan in 0..if block >= 386 { 1 } else { 3 } {
                if unit_factory_recipe(block, &factory_plan_config(plan)).is_some() {
                    layouts.push((block, plan, -1));
                }
            }
        }
    }
    let mut data = vec![];
    let mut counts = [0_usize; 5];
    for (block, plan, input) in layouts {
        for mode in 0..4 {
            let mut w = erekir_test_world();
            w.floors.fill(33);
            let mut machine = build(block, 0, 0);
            let CarriedPayload::Build(holder) = &mut machine else {
                unreachable!()
            };
            let t = &mut holder.tile;
            t.rotation = mode;
            t.config = factory_plan_config(plan);
            let (duration, items, liquid, rate) = if input < 0 {
                let p = unit_factory_recipe(block, &t.config).unwrap();
                (p.build_time, p.requirements, -1, 0.)
            } else {
                let p = reconstructor_recipe(block).unwrap();
                let u = passenger_body(&w, input, 1, w.next_entity_id(), 0.).unwrap();
                t.payload = Some(Box::new(CarriedPayload::Unit(u)));
                t.payload_accum = vec![3., 4.];
                t.payload_rotation = 27.;
                (p.build_time, p.items, p.liquid_id, p.liquid_rate)
            };
            t.production_progress = duration - 4.25;
            let supply = rate * if mode == 3 { 1.75 } else { 12. };
            if liquid >= 0 {
                set_liquid(t, liquid, supply);
            }
            data.write_s(block).unwrap();
            data.write_s(plan).unwrap();
            data.write_s(input).unwrap();
            data.write_b(mode).unwrap();
            data.write_f(t.production_progress).unwrap();
            data.write_s(liquid).unwrap();
            data.write_f(supply).unwrap();
            data.write_i(items.len() as i32).unwrap();
            for &(id, n) in items {
                data.write_s(id).unwrap();
                data.write_i(n).unwrap();
                t.inventory.push((id, n));
            }
            let mut hold = vec![machine, build(410, 0, 0)];
            let out = Events::default();
            for tick in 0..80 {
                {
                    let mut r = w.wave_rules.write();
                    r.unit_payload_update =
                        mode != 2 || !(3..14).contains(&tick) && !(60..68).contains(&tick);
                    r.unit_cap_variable = false;
                    r.unit_cap = if mode == 1 && tick < 53 { 0 } else { 8 };
                }
                let CarriedPayload::Build(m) = &mut hold[0] else {
                    unreachable!()
                };
                m.tile.enabled = mode != 3 || tick > 12;
                let center = (100. + (tick % 40) as f32 * 0.25, 100., 0.);
                let dt = if mode == 0 {
                    1.
                } else {
                    [1., 0.5, 1.5, 0.75, 1.25][tick % 5]
                };
                flight::update(&w, &out, &mut hold, center, dt);
                let CarriedPayload::Build(m) = &hold[0] else {
                    unreachable!()
                };
                let t = &m.tile;
                let (x, y) = unit_block_pay_vector(t);
                let c = t.modifiers.carried.unwrap();
                for f in [
                    x,
                    y,
                    t.payload_rotation,
                    t.production_progress,
                    t.power_stored,
                    stored_liquid_amount(t, liquid),
                ] {
                    data.write_f(f).unwrap();
                }
                data.write_i(inventory_total(&t.inventory)).unwrap();
                data.write_b(c.efficiency[0]).unwrap();
                data.write_bool(c.power_ready).unwrap();
                counts[0] += 1;
                counts[1] += usize::from(c.efficiency[0] > 0);
                let mut events = out.0.take();
                let passenger = match t.payload.as_deref() {
                    Some(CarriedPayload::Unit(u)) => Some(u),
                    _ => None,
                };
                data.write_s(passenger.map_or(-1, |u| u.unit_type)).unwrap();
                for f in passenger.map_or([0.; 3], |u| [u.x, u.y, u.rotation]) {
                    data.write_f(f).unwrap();
                }
                assert!(w.enemies.len() <= 1);
                if !w.enemies.is_empty() {
                    let u = passenger.unwrap();
                    assert!(w.enemies.contains_key(&u.id));
                    counts[2] += 1;
                }
                data.write_b(w.enemies.len() as u8).unwrap();
                if !events.is_empty() {
                    assert_eq!(
                        events.remove(0),
                        (UNIT_SPAWN_PACKET_ID, passenger.unwrap().id)
                    );
                    assert_eq!(
                        events.as_slice(),
                        &[(UNIT_BLOCK_SPAWN_PACKET_ID, (32747 << 16) | 32747)]
                    );
                    counts[3] += 1;
                }
                data.write_bool(!events.is_empty()).unwrap();
                if tick % 10 == 9 {
                    let mut bytes = vec![];
                    write_carried_payload(&mut bytes, &hold[0]).unwrap();
                    data.write_i(bytes.len() as i32).unwrap();
                    data.extend(bytes);
                    counts[4] += 1;
                }
            }
        }
    }
    assert_eq!(counts, [9600, 1202, 3558, 1162, 960]);
    if let Some(dir) = std::env::var_os("OXIDE_AIR_POWER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("air-making.bin"), data).unwrap();
    }
}
