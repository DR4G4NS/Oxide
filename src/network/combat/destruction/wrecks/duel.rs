//! No paths or aim points are supplied after the aircraft is killed.
//! Both sides use ordinary pursue and ram stances.
use super::*;
use crate::network::{
    combat::{abilities, kill_enemy, mounts},
    outbound::NOOP,
    simulation::{simulate_all_unit_statuses, simulate_allied_units},
    units::{collision::sample_motion, fresh_command_order},
    world::{CarriedBuildPayload, CarriedPayload, DynamicTile, ProjectileHit},
};
use std::sync::atomic::Ordering;
const DURATION: usize = 96;

#[test]
fn autonomous_pursuit_under_falling_cargo_retains_movement_and_weapon_targets() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0usize; 8];
        for layout in 0..32 {
            scenario(&mut data, version, layout, &mut counts);
        }
        assert_eq!(
            counts,
            [3072, 640, 9120, 5616, 18432, 18432, 672, 11647],
            "{}",
            version.name()
        );
        if let Some(dir) = std::env::var_os("OXIDE_DUEL_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("duel-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

fn scenario(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    layout: usize,
    counts: &mut [usize; 8],
) {
    let (mut w, _) = test_world();
    w.game_state.simulation_version = version;
    *w.game_state.core_health.write() = 0.;
    w.floors.fill(33);
    let explode = layout & 1 != 0;
    let damage = layout & 2 != 0;
    let battery = layout & 4 == 0;
    let (x, y) = if layout & 8 == 0 {
        (122., 157.)
    } else {
        (201., 165.)
    };
    {
        let mut r = w.wave_rules.write();
        r.pvp = true;
        r.waves_enabled = false;
        r.unit_payload_explode = explode;
        r.damage_explosions = damage;
        r.unit_crash_damage_multiplier = 1.;
    }
    data.write_bool(explode).unwrap();
    data.write_bool(damage).unwrap();
    let plane = spawn_unit_world(&w, 23, 3, x, y, 0.).unwrap();
    let block = if battery { 306 } else { 345 };
    let level = if battery { 0.375 } else { 0. };
    let mut tile = DynamicTile {
        block,
        team: 3,
        ..Default::default()
    };
    if battery {
        tile.power_stored = level * crate::game::content::block_stats(block).power_capacity;
    } else {
        tile.inventory = vec![(14, 20)];
    }
    let elevation = if layout & 8 == 0 { 0.25 } else { 0.5 };
    {
        let mut u = w.enemies.get_mut(&plane).unwrap();
        u.elevation = elevation;
        u.items = vec![(14, 26)];
        u.payloads.push(CarriedPayload::Build(CarriedBuildPayload {
            tile,
            version: 0,
            sync: Vec::new(),
        }));
    }
    data.write_i(plane).unwrap();
    data.write_s(block).unwrap();
    values(data, &[x, y, level, elevation]);
    let mut ids = Vec::new();
    let lanes = [
        (1, 98., 149., 60.),
        (2, 222., 171., 120.),
        (1, 104., 112., 60.),
        (2, 224., 132., 120.),
    ];
    let count = if layout < 16 { 2 } else { 4 };
    data.write_b(count as u8).unwrap();
    for &(team, x, y, rot) in &lanes[..count] {
        let id = spawn_unit_world(&w, 0, team, x, y, rot).unwrap();
        let mut order = fresh_command_order(id, 0);
        order.stances = (1 << 2) | (1 << 4);
        w.unit_orders.insert(id, order);
        w.enemies.get_mut(&id).unwrap().health = 8000.;
        ids.push(id);
        data.write_i(id).unwrap();
        data.write_b(team).unwrap();
        values(data, &[x, y, rot]);
    }
    let seed = 5353 + layout as i64;
    w.game_state.extras.destruction.lock().rand.set_seed(seed);
    data.write_l(seed).unwrap();
    kill_enemy(&w, &NOOP, plane);
    for tick in 1..=DURATION {
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        w.game_state
            .world_ticks
            .store(tick as u64, Ordering::Relaxed);
        sample_motion(&w, 1.);
        mounts::advance_scheduled(&w, &NOOP, 1.);
        advance_destruction(&w, &NOOP, 1.);
        let falling = !w.game_state.extras.destruction.lock().wrecks.is_empty();
        simulate_all_unit_statuses(&w, &NOOP, 1.);
        simulate_allied_units(&w, &NOOP, 1.);
        abilities::after_statuses(&w, &NOOP, 1.);
        simulate_projectiles(&w, &NOOP, 1.);
        data.write_bool(falling).unwrap();
        counts[0] += 1;
        counts[1] += usize::from(falling);
        for &id in &ids {
            let u = w.enemies.get(&id).unwrap().clone();
            values(
                data,
                &[u.x, u.y, u.velocity_x, u.velocity_y, u.health, u.rotation],
            );
            counts[2] += usize::from(u.velocity_x != 0. || u.velocity_y != 0.);
            counts[3] += usize::from(u.health < 8000.);
            let weapons = w
                .game_state
                .extras
                .weapons
                .get(&id)
                .map(|a| a.value().clone())
                .unwrap_or_else(|| crate::state::weapons::Armament::new(0));
            for m in weapons.mounts {
                let lock = match m.lock.map(|l| l.hit) {
                    Some(ProjectileHit::Unit(target)) => target,
                    _ => -1,
                };
                data.write_i(lock).unwrap();
                data.write_bool(m.command.shoot).unwrap();
                data.write_i(m.shots).unwrap();
                values(
                    data,
                    &[m.command.aim.0, m.command.aim.1, m.reload, m.rotation],
                );
                counts[4] += usize::from(lock != -1);
                counts[5] += usize::from(m.command.shoot);
                if tick == DURATION {
                    counts[6] += m.shots as usize;
                }
            }
        }
        counts[7] += w.projectiles.len();
        let order = w.game_state.extras.projectile_order.lock().clone();
        assert_eq!(order.len(), w.projectiles.len());
        data.write_i(order.len() as i32).unwrap();
        for id in order {
            let p = w.projectiles.get(&id).unwrap();
            data.write_s(p.bullet_id).unwrap();
            let m = p.motion.unwrap();
            values(data, &[m.x, m.y, m.age, m.vx, m.vy, p.damage]);
        }
        data.write_l(
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .clone()
                .next_long(),
        )
        .unwrap();
    }
}
