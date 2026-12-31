//! Observe overlapping effects just before a unit enters or leaves the
//! affected rectangle. The expiring puddle moves the last actor forward.
use super::*;
use crate::network::{
    buildings::puddles::PuddleSystem, outbound::NOOP, simulation::frame, units::spawn_unit_world,
};

const SITE: i32 = (16 << 16) | 16;
const ORDERS: [&[u8]; 10] = [
    b"w", b"f", b"wf", b"fw", b"rf", b"fr", b"xwf", b"xfw", b"wfr", b"rxfw",
];

fn setup(w: &DynamicWorld, order: &[u8]) {
    for actor in order {
        match actor {
            b'w' => {
                assert!(w.puddles.deposit(SITE, 0, 45.));
            }
            b'x' => {
                assert!(w.puddles.deposit(SITE + 5, 0, 0.001));
            }
            b'f' => {
                w.puddles.create_fire(SITE);
                w.puddles.fires.get_mut(&SITE).unwrap().damage_timer = 39.;
            }
            b'r' => set(w, 1, true),
            _ => unreachable!(),
        }
    }
}

#[test]
fn contact_with_fires_and_puddles_uses_the_live_entity_order_before_velocity() {
    let mut trace = vec![];
    let mut totals = [0; 4];
    for order in ORDERS {
        for kind in [0, 11, 15, 49] {
            for motion in 0..3 {
                let mut w = erekir_test_world();
                w.puddles = PuddleSystem::in_group(&w.strategy.synced, &w.next_enemy_id);
                w.core_position = -1;
                w.floors.fill(33);
                {
                    let mut rules = w.wave_rules.write();
                    rules.pvp = true;
                    rules.waves_enabled = false;
                    rules.can_game_over = false;
                }
                let id = spawn_unit_world(&w, kind, 1, 128., 128., 0.).unwrap();
                w.enemies.get_mut(&id).unwrap().shield = 6.;
                trace
                    .write_utf(std::str::from_utf8(order).unwrap())
                    .unwrap();
                trace.write_s(kind).unwrap();
                trace.write_i(id).unwrap();
                setup(&w, order);
                for tick in 0..48 {
                    let reverse = (motion + (tick / 40)) % 3;
                    let x = if reverse == 1 { 144. } else { 128. };
                    let v = [0., -16., 16.][reverse];
                    {
                        let mut u = w.enemies.get_mut(&id).unwrap();
                        u.x = x;
                        u.y = 128.;
                        u.velocity_x = v;
                        u.velocity_y = 0.;
                    }
                    trace.write_f(x).unwrap();
                    trace.write_f(v).unwrap();
                    *w.game_state.simulation_time.write() = 241. + tick as f32;
                    frame::update(&w, &NOOP, 1.);
                    let u = w.enemies.get(&id).unwrap();
                    let duration = |effect: i16| {
                        u.statuses
                            .iter()
                            .find(|s| s.effect == effect)
                            .map_or(0., |s| s.time)
                    };
                    let (wet, fire) = (duration(6), duration(1));
                    let factor = u.status_aggregate();
                    let (health, shield, speed) = (u.health, u.shield, factor.speed);
                    drop(u);
                    let time = w.puddles.fires.get(&SITE).map_or(-1., |f| f.time);
                    let water = w.puddles.puddles.get(&SITE).map_or(-1., |p| p.amount);
                    for f in [health, shield, wet, fire, speed, time, water] {
                        trace.write_f(f).unwrap();
                    }
                    trace.write_b(actor_order(&w)).unwrap();
                    totals[0] += i32::from(wet > 0.);
                    totals[1] += i32::from(fire > 0.);
                    totals[2] += i32::from(shield < 6.);
                    totals[3] += i32::from(time > 0.);
                }
            }
        }
    }
    assert_eq!(totals, [1576, 1872, 1872, 5184]);
    if let Some(dir) = std::env::var_os("OXIDE_WEATHER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("surface-turns.bin"), trace).unwrap();
    }
}

fn actor_order(w: &DynamicWorld) -> u8 {
    use crate::state::strategy::sync::Member;
    let mut actors = Vec::new();
    actors.extend(
        w.puddles
            .puddles
            .iter()
            .map(|p| (Member::Puddle(p.entity_id), 1)),
    );
    actors.extend(
        w.puddles
            .fires
            .iter()
            .map(|p| (Member::Fire(p.entity_id), 2)),
    );
    actors.extend(
        w.game_state
            .extras
            .weather
            .read()
            .entries
            .iter()
            .map(|p| (Member::Weather(p.entity_id), 3)),
    );
    w.strategy.synced.order_world(&mut actors, |a| a.0);
    actors.iter().fold(0, |n, (_, tag)| 4 * n + tag)
}
