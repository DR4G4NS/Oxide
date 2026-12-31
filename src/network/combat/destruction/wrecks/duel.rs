//! No paths or aim points are supplied after the aircraft is killed.
//! Both sides use ordinary pursue and ram stances.
use super::*;
use crate::network::{
    codec::read_packet,
    combat::{abilities, kill_enemy, mounts},
    simulation::{simulate_all_unit_statuses, simulate_allied_units},
    units::{collision::sample_motion, fresh_command_order},
    world::{CarriedBuildPayload, CarriedPayload, DynamicTile, ProjectileHit},
};
use std::sync::atomic::Ordering;
const DURATION: usize = 96;

#[derive(Default)]
struct AircraftEvents {
    death: RefCell<Vec<i32>>,
    impacts: RefCell<Vec<i32>>,
}

impl FrameEmit for AircraftEvents {
    fn broadcast(&self, frame: Vec<u8>) {
        let list = match frame[2] {
            UNIT_DEATH_PACKET_ID => &self.death,
            UNIT_DESTROY_PACKET_ID => &self.impacts,
            _ => return,
        };
        let body = read_packet(&frame[2..]).unwrap();
        list.borrow_mut()
            .push(i32::from_be_bytes(body[1..].try_into().unwrap()));
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn autonomous_pursuit_under_falling_cargo_retains_movement_and_weapon_targets() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0usize; 8];
        for layout in 0..32 {
            scenario(&mut data, version, layout, &mut counts, false);
        }
        assert_eq!(
            counts,
            [3072, 640, 9120, 5616, 18432, 18432, 672, 11647],
            "{}",
            version.name()
        );
        let mut paired = [0usize; 8];
        for layout in 32..96 {
            scenario(&mut data, version, layout, &mut paired, false);
        }
        assert_eq!(
            paired,
            [6144, 1696, 18240, 7805, 36864, 36864, 1344, 23545],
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

#[test]
fn falling_carriers_cross_active_drop_zones_before_impact() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0usize; 8];
        for layout in 96..128 {
            scenario(&mut data, version, layout, &mut counts, false);
        }
        assert_eq!(
            counts,
            [3072, 792, 9128, 3386, 18432, 18432, 672, 14224],
            "{}",
            version.name()
        );
        if let Some(dir) = std::env::var_os("OXIDE_DUEL_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("duel-zones-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn physical_contact_during_a_shared_descent_changes_targets_and_impact_positions() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0usize; 8];
        for layout in 32..128 {
            scenario(&mut data, version, layout, &mut counts, true);
        }
        assert_eq!(
            counts,
            [9216, 2488, 27368, 10465, 55296, 55296, 2016, 37635],
            "{}",
            version.name()
        );
        if let Some(dir) = std::env::var_os("OXIDE_DUEL_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("duel-contacts-{}.bin", version.name())),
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
    contacts: bool,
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
        r.waves_enabled = layout >= 96;
        if r.waves_enabled {
            // Keep either one or both falling units inside the initial
            // impulse. A wave-team carrier ignores every marker.
            r.wave_team = if layout & 4 == 0 { 3 } else { 5 };
            r.drop_zone_radius = 18.;
            let column = if layout & 8 == 0 { 16 } else { 25 };
            let mut markers = w.enemy_spawns.write();
            markers.push((column, 20));
            if layout & 2 != 0 {
                markers.push((column + 2, 21));
            }
        }
        r.unit_payload_explode = explode;
        r.damage_explosions = damage;
        r.unit_crash_damage_multiplier = 1.;
    }
    data.write_bool(explode).unwrap();
    data.write_bool(damage).unwrap();
    let mut planes = Vec::new();
    let delayed = (64..96).contains(&layout) || layout >= 112;
    let pair = layout >= 32;
    let simultaneous = pair && !delayed && layout & 16 == 0;
    data.write_bool(delayed).unwrap();
    data.write_b(if pair { 2 } else { 1 }).unwrap();
    let mut arrival = None;
    for i in 0..=usize::from(pair) {
        let (x, y, team) = if i == 0 {
            (x, y, 3)
        } else {
            (x + 12., y - 8., 4)
        };
        let plane = spawn_unit_world(&w, 23, team, x, y, 0.).unwrap();
        planes.push(plane);
        let block = if battery == (i == 0) { 306 } else { 345 };
        let level = if block == 306 { 0.375 } else { 0. };
        let mut tile = DynamicTile {
            block,
            team,
            ..Default::default()
        };
        if block == 306 {
            tile.power_stored = level * crate::game::content::block_stats(block).power_capacity;
        } else {
            tile.inventory = vec![(14, 20)];
        }
        let short = (layout & 8 == 0) == (i == 0 || simultaneous);
        let elevation = if short { 0.25 } else { 0.5 };
        let shield = if pair { 5.5 + i as f32 * 3. } else { 0. };
        {
            let mut u = w.enemies.get_mut(&plane).unwrap();
            u.elevation = elevation;
            u.shield = shield;
            u.items = vec![(14, 26)];
            u.payloads.push(CarriedPayload::Build(CarriedBuildPayload {
                tile,
                version: 0,
                sync: Vec::new(),
            }));
        }
        if delayed && i == 1 {
            arrival = Some(w.enemies.remove(&plane).unwrap().1);
            w.unregister_unit_group(plane);
        }
        data.write_i(plane).unwrap();
        data.write_b(team).unwrap();
        data.write_s(block).unwrap();
        values(data, &[x, y, level, elevation, shield]);
    }
    let mut ids = Vec::new();
    let lanes = [
        (1, 98., 149., 60.),
        (2, 222., 171., 120.),
        (1, 104., 112., 60.),
        (2, 224., 132., 120.),
    ];
    let count = if layout & 16 == 0 { 2 } else { 4 };
    data.write_b(count as u8).unwrap();
    for &(team, x, y, rot) in &lanes[..count] {
        let id = spawn_unit_world(&w, 0, team, x, y, rot).unwrap();
        let mut order = fresh_command_order(id, 0);
        order.stances = (1 << 2) | (1 << 4);
        w.unit_orders.insert(id, order);
        let shield = if pair { 30. } else { 0. };
        {
            let mut unit = w.enemies.get_mut(&id).unwrap();
            unit.health = 8000.;
            unit.shield = shield;
        }
        ids.push(id);
        data.write_i(id).unwrap();
        data.write_b(team).unwrap();
        values(data, &[x, y, rot, shield]);
    }
    let seed = 5353 + layout as i64;
    w.game_state.extras.destruction.lock().rand.set_seed(seed);
    data.write_l(seed).unwrap();
    let out = AircraftEvents::default();
    if contacts && layout & 4 != 0 {
        // Sample the contact while the initial bodies are still alive. The
        // pending displacement must survive the transition into descent.
        assert!(!crate::network::simulation::simulate_unit_collisions(&w));
    }
    // Same-frame kills deliberately reverse insertion order. A late arrival
    // joins the group after the moving attackers and dies in mid-descent.
    if pair && !delayed {
        kill_enemy(&w, &out, planes[1]);
    }
    kill_enemy(&w, &out, planes[0]);
    let mut impacted = Vec::new();
    for tick in 1..=DURATION {
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        w.game_state
            .world_ticks
            .store(tick as u64, Ordering::Relaxed);
        if tick == 6 {
            if let Some(next) = arrival.take() {
                assert_eq!(w.game_state.extras.destruction.lock().wrecks.len(), 1);
                w.register_unit_group(next.id);
                w.enemies.insert(next.id, next);
                kill_enemy(&w, &out, planes[1]);
            }
        }
        if contacts {
            crate::network::simulation::simulate_unit_collisions(&w);
        }
        if contacts && layout == 32 && tick == 2 {
            let flights = w.game_state.extras.destruction.lock();
            assert_eq!(flights.wrecks.len(), 2);
            for flight in &flights.wrecks {
                let point = if flight.unit.id == planes[0] {
                    (112.42217, 163.38522)
                } else {
                    (143.57784, 142.61478)
                };
                assert_eq!((flight.unit.x, flight.unit.y), point);
            }
        }
        sample_motion(&w, 1.);
        mounts::advance_scheduled(&w, &out, 1.);
        crate::network::combat::begin_unit_frame(&w, &out, 1.);
        simulate_all_unit_statuses(&w, &out, 1.);
        simulate_allied_units(&w, &out, 1.);
        abilities::after_statuses(&w, &out, 1.);
        simulate_projectiles(&w, &out, 1.);
        if matches!(tick, 5 | 18 | 48 | 84) {
            crate::network::combat::checkpoint::replay::interrupt(&w);
        }
        let falling = !w.game_state.extras.destruction.lock().wrecks.is_empty();
        let gone = out.impacts.take();
        data.write_b(gone.len() as u8).unwrap();
        for id in gone {
            assert!(!impacted.contains(&id));
            impacted.push(id);
            data.write_i(id).unwrap();
        }
        let group = w.unit_group_order.lock().snapshot();
        data.write_b(group.len() as u8).unwrap();
        for id in &group {
            data.write_i(*id).unwrap();
        }
        let queue = w.game_state.extras.destruction.lock();
        for &plane in &planes {
            let body = queue.wrecks.iter().find(|body| body.unit.id == plane);
            assert_eq!(body.is_some(), group.contains(&plane));
            assert!(!w.enemies.contains_key(&plane));
            assert!(!w.unit_orders.contains_key(&plane));
            data.write_bool(body.is_some()).unwrap();
            if let Some(b) = body {
                values(
                    data,
                    &[
                        b.unit.x,
                        b.unit.y,
                        b.vx,
                        b.vy,
                        b.elevation,
                        b.health,
                        b.shield,
                    ],
                );
            }
        }
        drop(queue);
        counts[0] += 1;
        counts[1] += usize::from(falling);
        for &id in &ids {
            let u = w.enemies.get(&id).unwrap().clone();
            values(
                data,
                &[
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.health,
                    u.shield,
                    u.rotation,
                ],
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
                assert!(!planes.contains(&lock));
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
    let mut deaths = out.death.take();
    if !delayed {
        deaths.reverse();
    }
    assert_eq!(deaths, planes);
    assert_eq!(impacted.len(), planes.len());
    if simultaneous {
        assert_eq!(impacted, planes, "impact order follows group slots");
    }
    assert!(w.game_state.extras.destruction.lock().wrecks.is_empty());
    assert_eq!(w.active_unit_ids().len(), ids.len());
}
