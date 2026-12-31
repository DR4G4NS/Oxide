use super::tests::{enemy_unit, test_world};
use crate::game::{
    status::{ActiveStatus, DynamicStatus},
    unit_types::unit_stats,
};
use crate::network::{codec::Writes, units::StatusContainer};

#[test]
fn every_pair_of_status_effects_updates_shields_health_and_multipliers_in_order() {
    let (world, _out) = test_world();
    let mut data = Vec::new();
    let mut frames = 0;
    for kind in [0, 3, 35, 38, 49, 58] {
        let stats = unit_stats(kind).unwrap();
        let mut base = enemy_unit(100);
        base.unit_type = kind;
        base.health = stats.health - 10.;
        base.team = 1;
        for first in 1i16..=22 {
            for second in 1i16..=22 {
                let mut unit = base.clone();
                unit.shield = match (first + second) % 3 {
                    0 => 0.,
                    1 => 2.75,
                    _ => 14.0,
                };
                {
                    let mut rules = world.wave_rules.write();
                    rules.unit_health_multiplier = if first % 2 == 0 { 1.35 } else { 0.85 };
                    rules
                        .team_rules
                        .entry(1)
                        .or_default()
                        .unit_health_multiplier = if second % 2 == 0 { 1.25 } else { 1. };
                }
                crate::network::units::apply_status_in_world(&mut unit, &world, first, 32.5);
                for tick in 0..45 {
                    if tick == 5 {
                        crate::network::units::apply_status_in_world(
                            &mut unit, &world, second, 33.25,
                        );
                    }
                    if tick == 11 {
                        crate::network::units::apply_status_in_world(&mut unit, &world, first, 18.);
                    }
                    let rule = super::unit_health_rule(&world, 1);
                    unit.tick_statuses_scaled(1., kind, rule);
                    let agg = unit.status_aggregate();
                    for value in [
                        unit.health,
                        unit.shield,
                        agg.speed,
                        agg.health,
                        agg.damage,
                        agg.reload,
                        agg.build_speed,
                        agg.drag,
                        agg.armor_override.unwrap_or(-1.),
                    ] {
                        data.write_f(value).unwrap();
                    }
                    data.write_bool(agg.disarmed).unwrap();
                    let mut bits = 0;
                    for s in &unit.statuses {
                        bits |= 1 << s.effect;
                    }
                    data.write_i(bits).unwrap();
                    for id in [first, second] {
                        data.write_f(
                            unit.statuses
                                .iter()
                                .find(|e| e.effect == id)
                                .map_or(0., |e| e.time),
                        )
                        .unwrap();
                    }
                    assert!(unit.health.is_finite() && unit.shield >= 0.);
                    frames += 1;
                }
            }
        }
    }
    assert_eq!(frames, 130680);
    if let Some(dir) = std::env::var_os("OXIDE_STATUS_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("status-ticks.bin"), data).unwrap();
    }
}

#[test]
fn dynamic_armor_only_affects_the_periodic_hits_after_its_own_entry() {
    let mut unit = enemy_unit(101);
    unit.unit_type = 0;
    let mut corrosion = ActiveStatus::simple(19, 40.);
    corrosion.damage_time = 14.;
    let mut dynamic = ActiveStatus::simple(22, 0.);
    dynamic.dynamic = Some(DynamicStatus {
        armor_override: Some(15.),
        health: 2.,
        ..Default::default()
    });
    unit.statuses = vec![corrosion.clone(), dynamic.clone()];
    unit.shield = 3.;
    unit.tick_statuses_scaled(1., 0, 1.25);
    assert_eq!((unit.health, unit.shield), (87., 0.));
    unit.statuses = vec![dynamic, corrosion];
    unit.shield = 3.;
    unit.tick_statuses_scaled(1., 0, 1.25);
    assert_eq!((unit.health, unit.shield), (87., 1.));
}

#[test]
fn floor_effects_follow_the_actual_tile_at_the_end_of_velocity() {
    use crate::network::{outbound::NOOP, simulation::frame, units::spawn_unit_world};
    let mut data = Vec::new();
    for floor in [21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 42] {
        let (effect, lifetime) = crate::game::content::floor_status(floor);
        for kind in [0, 11, 38] {
            for wall in [false, true] {
                for reverse in [false, true] {
                    let (mut w, _) = test_world();
                    w.core_position = -1;
                    for y in 0..40 {
                        for x in 0..40 {
                            w.floors[y * 40 + x] = if x >= 16 { floor } else { 33 };
                            if wall && x == 15 {
                                w.base_blocks[y * 40 + x] = 80;
                            }
                        }
                    }
                    {
                        let mut rules = w.wave_rules.write();
                        rules.pvp = true;
                        rules.waves_enabled = false;
                    }
                    w.game_state.extras.destruction.lock().rand.set_seed(12345);
                    let id =
                        spawn_unit_world(&w, kind, 1, if reverse { 136. } else { 104. }, 128., 0.)
                            .unwrap();
                    w.enemies.get_mut(&id).unwrap().shield = 5.;
                    data.write_s(floor).unwrap();
                    data.write_s(kind).unwrap();
                    data.write_bool(wall).unwrap();
                    data.write_bool(reverse).unwrap();
                    data.write_i(id).unwrap();
                    let mut remaining = 0f32;
                    for (tick, v) in [8., 16., 0., -16., -8.].into_iter().enumerate() {
                        *w.game_state.simulation_time.write() = 241. + tick as f32;
                        w.enemies.get_mut(&id).unwrap().velocity_x = if reverse { -v } else { v };
                        frame::update(&w, &NOOP, 1.);
                        let u = w.enemies.get(&id).unwrap();
                        let duration = u
                            .statuses
                            .iter()
                            .find(|s| s.effect == effect)
                            .map_or(0., |s| s.time);
                        if kind != 11 && crate::network::combat::world_to_tile(u.x) >= 16 {
                            remaining = lifetime;
                        }
                        remaining = (remaining - 1.).max(0.);
                        assert_eq!(
                            duration, remaining,
                            "floor={floor} kind={kind} tick={tick} wall={wall} reverse={reverse}"
                        );
                        let a = u.status_aggregate();
                        for f in [
                            u.x,
                            u.y,
                            u.health,
                            u.shield,
                            duration,
                            a.speed,
                            a.reload,
                            a.drag,
                            u.velocity_x,
                        ] {
                            data.write_f(f).unwrap();
                        }
                    }
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_STATUS_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("floor-turns.bin"), data).unwrap();
    }
}

mod drowning;
