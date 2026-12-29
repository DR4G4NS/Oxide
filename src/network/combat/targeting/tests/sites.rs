//! Only placement mutates this tree. Unlike the unit tree, it does not
//! start again from the current membership at the beginning of each tick.
use super::{find_building, test_world, RING};
use crate::network::{
    buildings::{
        construction::{self, replacement},
        placement::change_building_team,
    },
    codec::Writes,
};

#[test]
fn spatial_targets_after_demolitions_replacements_and_team_changes() {
    let mut data = Vec::new();
    let mut cases = 0;
    let mut edits = 0;
    for (tx, ty) in [(20, 20), (10, 10), (26, 25)] {
        let at = ((tx * 8) as f32, (ty * 8) as f32);
        for n in [4, 6, 8, 12] {
            for shift in 0..12 {
                for mode in 0..3 {
                    let (mut w, _) = test_world();
                    w.core_position = -1;
                    w.floors.fill(33);
                    construction::index_world(&mut w);
                    construction::initialize_proximity(&w);
                    data.write_f(at.0).unwrap();
                    data.write_f(at.1).unwrap();
                    data.write_b((2 * n + 4) as u8).unwrap();
                    let mut change = |i: usize, block: i16, team: u8| {
                        let (dx, dy) = RING[(shift + i * 5) % 12];
                        let position = ((tx + dx) << 16) | (ty + dy);
                        if block < 0 {
                            assert!(change_building_team(&w, position, team));
                        } else {
                            replacement::set_network_block(&w, position, block, team);
                        }
                        if i == 0 && block == 0 {
                            let saved = w.strategy.target_sites.read().as_ref().unwrap().snapshot();
                            let json = serde_json::to_vec(&saved).unwrap();
                            let mut rebuilt = w.strategy.target_sites.write();
                            let sites = rebuilt.as_mut().unwrap();
                            sites
                                .resume(&serde_json::from_slice::<Vec<_>>(&json).unwrap())
                                .unwrap();
                            assert_eq!(sites.snapshot(), saved);
                        }
                        let target = find_building(&w, 1, at, 48., false, true).unwrap().pos;
                        data.write_i(position).unwrap();
                        data.write_s(block).unwrap();
                        data.write_b(team).unwrap();
                        data.write_i(target).unwrap();
                        let mut projectile =
                            crate::network::combat::tests::lightning_test_projectile(0, 67, 0.);
                        projectile.aim_x = at.0;
                        projectile.aim_y = at.1;
                        projectile.homing_range = 48.;
                        projectile.homing_power = 9.;
                        let view = crate::network::combat::flight_index::FlightIndex::default();
                        for repair in [false, true] {
                            projectile.heals = repair;
                            let (x, y) =
                                crate::network::combat::homing::aim(&w, &view, &projectile, 1.)
                                    .unwrap();
                            assert_eq!(
                                (x, y),
                                (((target >> 16) * 8) as f32, ((target & 65535) * 8) as f32)
                            );
                            data.write_f(x).unwrap();
                            data.write_f(y).unwrap();
                        }
                        edits += 1;
                        target
                    };
                    let team = |i: usize| if mode == 1 && i % 2 == 1 { 3 } else { 2 };
                    for i in 0..n {
                        change(i, 216, team(i));
                    }
                    for i in 0..n / 2 {
                        let next = change(i, 0, 0);
                        if n == 4 && i == 0 && mode == 0 {
                            let (dx, dy) = RING[(shift + 15) % 12];
                            assert_eq!(next, ((tx + dx) << 16) | (ty + dy));
                        }
                    }
                    for i in 0..n / 2 {
                        change(i, 216, team(i));
                    }
                    change(0, if mode == 2 { 349 } else { 216 }, 2);
                    change(0, -1, 3);
                    change(n - 1, -1, 4);
                    change(0, -1, 2);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!((cases, edits), (432, 8208));
    if let Some(folder) = std::env::var_os("OXIDE_SQUAD_FIXTURES") {
        std::fs::write(std::path::Path::new(&folder).join("site-order.bin"), data).unwrap();
    }
}
