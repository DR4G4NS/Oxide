//! Landing requests race in Groups.player order even if the units were
//! built in a different order. A departure fills its slot with the last player.
use super::*;
use crate::network::{
    simulation::{teams::assignment, units::pilot_elevation},
    units::{authority_tests::authority_world, spawn_unit_world},
};

fn run(data: &mut Vec<u8>, kind: i16, order: [usize; 3], leave: bool, mode: u8) -> [usize; 3] {
    let mut w = authority_world();
    w.floors.fill(33);
    let mut pilots = [session(44), session(7), session(32)];
    let mut ids = [0; 3];
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    data.write_bool(leave).unwrap();
    if leave {
        assignment::confirmed(&w, 80);
    }
    for (i, p) in pilots.iter_mut().enumerate() {
        let x = if mode == 1 && i == 2 { 216. } else { 192. };
        let id = spawn_unit_world(&w, kind, 1, x, 192., 0.).unwrap();
        let mut body = w.enemies.get_mut(&id).unwrap();
        body.authority = UnitAuthority::Player { player_id: p.id };
        body.elevation = 0.1;
        ids[i] = id;
        p.controlled_unit = ControlledUnit::Standard(id);
        p.x = x;
        p.y = 192.;
        data.write_i(p.id).unwrap();
        data.write_i(id).unwrap();
        data.write_f(x).unwrap();
    }
    for i in order {
        data.write_b(i as u8).unwrap();
        let p = &pilots[i];
        assignment::confirmed(&w, p.id);
        w.player_sessions.insert(p.unit_id, p.clone());
    }
    if leave {
        assignment::disconnected(&w, 80);
    }
    let mut counts = [0; 3];
    for t in 0..48 {
        let dt = if t == 0 && mode != 2 {
            6.
        } else {
            [0.5, 1., 1.5, 2.][t % 4]
        };
        data.write_f(dt).unwrap();
        for (i, p) in pilots.iter().enumerate() {
            let boost = match mode {
                3 => i == 0 && t < 8,
                4 => (9..18).contains(&t) && i != 2,
                5 => ((t + 12 * i) % 24) < 7,
                _ => false,
            };
            w.player_sessions.get_mut(&p.unit_id).unwrap().boosting = boost;
            data.write_bool(boost).unwrap();
        }
        pilot_elevation(&w, dt);
        let mut grounded = 0;
        for id in ids {
            let height = w.enemies.get(&id).unwrap().elevation;
            data.write_f(height).unwrap();
            grounded += usize::from(height < 0.001);
        }
        counts[0] += 1;
        counts[1] += usize::from(grounded > 1);
        counts[2] += usize::from(t == 0 && w.enemies.get(&ids[0]).unwrap().elevation == 0.);
    }
    counts
}

#[test]
fn pilots_compete_for_a_landing_in_player_order_after_a_departure() {
    let mut data = vec![];
    let mut counts = [0; 3];
    for kind in 5..=8 {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            for leave in [false, true] {
                for mode in 0..6 {
                    let c = run(&mut data, kind, order, leave, mode);
                    for (sum, n) in counts.iter_mut().zip(c) {
                        *sum += n;
                    }
                }
            }
        }
    }
    assert_eq!(counts, [13824, 4748, 56]);
    if let Some(dir) = std::env::var_os("OXIDE_INPUT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("pilot-land.bin"), data).unwrap();
    }
}
