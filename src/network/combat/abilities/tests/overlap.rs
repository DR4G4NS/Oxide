//! Several emitters share targets while their ranges, clocks and group
//! order change. Observe actual health, shield, status and reload together.
use super::*;
use crate::{compat_target::SimulationVersion, network::simulation::simulate_all_unit_statuses};
const N: usize = 22;
const KINDS: [i16; N] = [
    5, 0, 3, 21, 5, 31, 27, 6, 0, 24, 31, 1, 6, 20, 27, 1, 21, 3, 5, 0, 31, 0,
];

impl Runtime {
    pub(in crate::network::combat) fn repair_clocks(&self) -> [f32; 3] {
        [self.unchanged, self.missing, self.previous]
    }
}

fn shift(tick: i32, cycle: i32) -> f32 {
    ((tick.rem_euclid(4 * cycle) - 2 * cycle).abs() - cycle) as f32
}

#[test]
fn overlapping_fields_apply_in_unit_order_while_injured_targets_cross_ranges() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = vec![];
        let mut counts = [0usize; 7];
        for layout in 0..4 {
            let (mut w, _) = test_world();
            w.game_state.simulation_version = version;
            w.floors = vec![26; 1600];
            let order: Vec<_> = (0..N)
                .map(|i| match layout {
                    0 => i,
                    1 => N - 1 - i,
                    2 => (i * 7) % N,
                    _ => (i * 9 + 11) % N,
                })
                .collect();
            data.write_b(N as u8).unwrap();
            for &i in &order {
                let id = 700 + i as i32;
                let kind = KINDS[i];
                let team = if i == N - 1 { 2 } else { 1 };
                let mut u = unit(id, kind, team, 160., 160.);
                u.elevation = f32::from(crate::game::content::unit_movement(kind).flying);
                w.enemies.insert(id, u);
                w.register_unit_group(id);
                data.write_i(id).unwrap();
                data.write_s(kind).unwrap();
                data.write_b(team).unwrap();
                data.write_s(fields(kind).first().map_or(-1, |s| i16::from(s.slot)))
                    .unwrap();
            }
            for tick in 1..=1440 {
                let dt = match layout {
                    0 => 1.,
                    1 => 0.75,
                    2 => 1.25,
                    _ => [0.5, 1.5, 2., 0.25, 0.75][tick as usize % 5],
                };
                *w.game_state.simulation_time.write() += dt;
                data.write_f(dt).unwrap();
                let mut previous = Vec::new();
                for &i in &order {
                    let i = i as i32;
                    let mut u = w.enemies.get_mut(&(700 + i)).unwrap();
                    u.x = 160.
                        + shift(
                            tick * (1 + i % 3) + i * 41,
                            if i % 4 == 1 { 122 } else { 54 },
                        );
                    u.y = 160.
                        + shift(
                            tick * (1 + i % 2) - i * 33,
                            if i % 3 == 1 { 99 } else { 51 },
                        );
                    let damage = if (tick + i * 17) % 103 == 0 || tick == 1 {
                        (i * 11 % 64 + 1) as f32
                    } else {
                        0.
                    };
                    u.health = (u.health - damage).max(1.);
                    let shield = if (tick + i * 3) % 157 == 0 || tick == 1 {
                        ((i * 7) % 43) as f32
                    } else {
                        -1.
                    };
                    if shield >= 0. {
                        u.shield = shield;
                    }
                    for v in [u.x, u.y, damage, shield] {
                        data.write_f(v).unwrap();
                    }
                    previous.push((u.health, u.shield));
                }
                simulate_all_unit_statuses(&w, &NOOP, dt);
                after_statuses(&w, &NOOP, dt);
                for (&i, (hp, shield)) in order.iter().zip(previous) {
                    let u = w.enemies.get(&(700 + i as i32)).unwrap();
                    let state = u.status_aggregate();
                    let over = u
                        .statuses
                        .iter()
                        .find(|e| e.effect == 14)
                        .map_or(0., |e| e.time);
                    for n in [
                        u.health,
                        u.shield,
                        over,
                        state.speed,
                        state.reload,
                        state.damage,
                    ] {
                        data.write_f(n).unwrap();
                    }
                    counts[0] += 1;
                    counts[1] += usize::from(u.health > hp);
                    counts[2] += usize::from(u.shield > shield);
                    counts[3] += usize::from(over > 0.);
                    counts[4] += usize::from(state.reload != 1.);
                    if let Some(field) = fields(u.unit_type).first() {
                        let clock = u.ability_runtime.as_ref().unwrap();
                        data.write_f(clock.timer).unwrap();
                        counts[5] += 1;
                        if field.kind == REPAIR {
                            for f in clock.repair_clocks() {
                                data.write_f(f).unwrap();
                            }
                            counts[6] += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(
            counts,
            [126720, 1044, 7182, 72482, 72388, 86400, 34560],
            "bodies, heal, shield, duration, reload, timers and repairs for {version:?}"
        );
        if let Some(dir) = std::env::var_os("OXIDE_OVERLAP_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("overlap-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
