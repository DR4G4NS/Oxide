//! Match the effects of portable defenses on nearby bodies, bullets,
//! world tiles and the launch group at the moving carrier's coordinates.
use super::*;
use crate::game::{
    building::{pad, projector},
    content::block_stats,
};
use crate::network::{
    buildings::{base::set_liquid, payload_production::fresh_build, projector::Projector},
    combat::{force, tests::insert_wall_at_team},
    economy::payload::flight,
    world::CarriedPayload,
};

const TARGET: i32 = (19 << 16) | 15;

fn block(b: &mut CarriedPayload) -> &mut DynamicTile {
    let CarriedPayload::Build(b) = b else {
        unreachable!()
    };
    &mut b.tile
}

#[test]
fn carried_support_and_launchers_use_their_live_position_and_grid() {
    let mut data = Vec::new();
    let mut activity = [0; 7];
    for id in [
        245, 246, 247, 248, 249, 252, 253, 254, 356, 359, 384, 385, 397, 426, 427,
    ] {
        let modes = if id == 253 { 4 } else { 3 };
        for mode in 0..modes {
            let (mut w, _) = test_world();
            w.floors.fill(33);
            insert_wall_at_team(&w, TARGET, 349, 1, 10.);
            // A placed Regen Projector runs after the hold. Only the first
            // projector commits repairs, subsequent requests wait a tick.
            let placed = (25 << 16) | 12;
            if mode == 3 {
                insert_wall_at_team(&w, placed, id, 1, crate::game::content::block_health(id));
                set_liquid(&mut w.tiles.get_mut(&placed).unwrap(), 8, 10.);
            }
            let mut patient = enemy_unit(43);
            patient.team = 1;
            patient.health = 1.;
            patient.x = 152.;
            patient.y = 104.;
            w.enemies.insert(patient.id, patient);
            let mut opponent = enemy_unit(44);
            opponent.unit_type = 15;
            opponent.health = 10000.;
            opponent.elevation = 1.;
            opponent.x = 184.;
            opponent.y = 96.;
            w.enemies.insert(opponent.id, opponent);
            w.game_state.extras.destruction.lock().rand.set_seed(1111);
            let mut hold = vec![
                fresh_build(&w, 1, id).unwrap(),
                fresh_build(&w, 1, 410).unwrap(),
            ];
            let t = block(&mut hold[0]);
            if let Some(s) = projector(id) {
                t.inventory = s.items().map(|i| (i, 5)).collect();
                crate::network::buildings::projector::initialize(t, &w.game_state);
            }
            if id == 252 {
                set_liquid(t, 9, 30.);
            }
            if id == 253 {
                set_liquid(t, 8, 10.);
                t.inventory = vec![(11, 2)];
            }
            if id == 254 {
                set_liquid(t, 10, 15.);
                crate::network::combat::shockwave::initialize(t, &w.game_state);
            }
            if id == 397 {
                set_liquid(t, 7, 50.);
            }
            data.write_s(id).unwrap();
            data.write_b(mode).unwrap();
            let mut shot = None;
            for tick in 1..=480 {
                *w.game_state.simulation_time.write() = (240 + tick) as f32;
                // The cached RegenProjector list changes only after a map edit.
                // Cross both range edges, then rescan at the new position.
                if matches!(tick, 145 | 255) {
                    w.navigation_revision
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let x = if id == 253 {
                    16. + (tick % 300 - 150i32).abs() as f32
                } else {
                    80. + (tick % 168 - 84i32).abs() as f32
                };
                let y = 104. + (tick % 64 - 32i32).abs() as f32;
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
                let t = block(&mut hold[0]);
                let pause = (65..=170).contains(&tick);
                t.enabled = mode != 1 || !pause;
                w.wave_rules.write().unit_payload_update = mode != 2 || !pause;
                if let Some(s) = pad(id) {
                    if tick % 100 == 1 {
                        t.production_progress = s.duration - 12.;
                        t.inventory = vec![(0, block_stats(id).item_capacity)];
                        if id == 427 {
                            set_liquid(t, 2, 40.);
                        }
                    }
                }
                w.tiles.get_mut(&TARGET).unwrap().modifiers.update(1.);
                if tick % 60 == 1 {
                    if let Some(i) = shot.take() {
                        w.projectiles.remove(&i);
                    }
                    shot = Shot {
                        owner: Owner::team(2),
                        kind: 6,
                        at: (150., 120.),
                        angle: 0.,
                        speed: 1.,
                        life: 1.,
                        damage: Some(45.),
                    }
                    .create(&w, &NOOP);
                }
                crate::network::economy::regen::begin(&w);
                crate::network::combat::contacts::begin(&w);
                flight::advance_hold(&w, &mut hold, (x, y, 90.), 1.);
                if mode == 3 {
                    crate::network::economy::regen::advance(&w, 1., &HashMap::from([(placed, 1.)]));
                }
                let t = block(&mut hold[0]);
                let sample = t.modifiers.carried.unwrap_or_default();
                data.write_b(sample.efficiency[0]).unwrap();
                data.write_b(sample.efficiency[1]).unwrap();
                let (hp, scale) = {
                    let b = w.tiles.get(&TARGET).unwrap();
                    (b.health, b.modifiers.time_scale)
                };
                let patient = w.enemies.get(&43).unwrap().health;
                let (foe, vx, vy) = {
                    let u = w.enemies.get(&44).unwrap();
                    (u.health, u.velocity_x, u.velocity_y)
                };
                let damage = shot
                    .and_then(|i| w.projectiles.get(&i).map(|p| p.damage))
                    .unwrap_or(-1.);
                let mut stats = vec![hp, scale, patient, foe, vx, vy, damage];
                if projector(id).is_some() {
                    let p = Projector::of(t);
                    stats.extend([p.heat, p.phase_heat, p.charge.unwrap()]);
                }
                match id {
                    249 => stats.extend([force::radius(t), t.production_progress]),
                    252 => stats.push(t.liquid_amount),
                    253 => {
                        stats.extend([t.transport_progress, t.production_progress, t.liquid_amount])
                    }
                    254 => {
                        stats.extend([t.transport_progress, t.production_progress, t.liquid_amount])
                    }
                    356 | 359 => stats.extend([
                        t.turret.as_ref().map_or(90., |s| s.rotation),
                        t.production_progress,
                    ]),
                    384 | 385 => stats.push(t.mass_driver_rotation),
                    426 | 427 => {
                        let flights = w.game_state.extras.launches.lock();
                        let last = flights.last().map_or((0., 0.), |p| p.at);
                        stats.extend([t.production_progress, flights.len() as f32, last.0, last.1]);
                    }
                    _ => {}
                }
                for f in stats {
                    data.write_f(f).unwrap();
                }
                for (slot, active) in activity.iter_mut().zip([
                    hp > 10.,
                    scale > 1.,
                    patient > 1.,
                    foe < 10000.,
                    damage < 0. && id == 359,
                    damage < 0. && id == 249,
                    pad(id).is_some() && t.inventory.is_empty(),
                ]) {
                    *slot += usize::from(active);
                }
            }
        }
    }
    assert_eq!(activity, [3703, 2236, 4281, 1407, 877, 1311, 2270]);
    save("support-flight.bin", data);
}
