mod control;
mod flight;
mod march;
mod scathe;
mod skirmish;
use super::*;
use crate::compat_target::SimulationVersion;
use crate::game::turrets::{turret, ORDNANCE};
use crate::network::combat::tests::test_world;
use crate::network::{
    buildings::{construction::building_world_center, turret as store},
    outbound::NOOP,
};

pub(super) fn save(dir: &str, data: Vec<u8>) {
    if let Some(folder) = std::env::var_os("OXIDE_TURRET_FIXTURES") {
        std::fs::write(std::path::Path::new(&folder).join(dir), data).unwrap();
    }
}

#[test]
fn all_initialized_turrets_track_live_reload_barrels_consumption_and_launches() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        trace(version);
    }
}

fn trace(version: SimulationVersion) {
    let (mut world, _) = test_world();
    world.game_state.simulation_version = version;
    world.core_position = (3 << 16) | 3;
    let position = (16 << 16) | 16;
    let mut data = Vec::new();
    let mut shots = 0;
    let mut launches = 0;
    let mut pending_patterns = 0;
    let mut sustained = 0;
    for a in ORDNANCE {
        let mut burst_checked = false;
        let mut beam_checked = false;
        let s = turret(a.block).unwrap();
        world.tiles.clear();
        world.game_state.extras.rounds.lock().clear();
        world.enemies.clear();
        world.projectiles.clear();
        world.game_state.extras.projectile_order.lock().clear();
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        let mut tile = DynamicTile {
            position,
            block: s.block,
            team: 1,
            health: 320.0,
            occupied: vec![position],
            ..Default::default()
        };
        if s.duration > 0.0 {
            tile.production_progress = s.reload;
        }
        store::ensure(&mut tile, s);
        world.tiles.insert(position, tile);
        let (x, y) = building_world_center(position, s.block);
        data.write_s(s.block).unwrap();
        data.write_s(a.item).unwrap();
        data.write_s(a.liquid).unwrap();
        data.write_s(a.bullet).unwrap();
        for tick in 1..=840 {
            *world.game_state.simulation_time.write() = (240 + tick) as f32;
            crate::network::combat::mounts::advance_scheduled(&world, &NOOP, 1.0);
            let aim = match tick {
                90..=160 => (x + 101.0, y + 43.0),
                161..=218 => (x - 121.0, y + 46.0),
                348..=380 => (x + 95.0, y - 10.0),
                _ => (x + 108.0, y),
            };
            let shooting = !(101..=110).contains(&tick) && !(226..=281).contains(&tick);
            let power = if (301..=320).contains(&tick) {
                0.5
            } else {
                1.0
            };
            let coolant = if s.block >= 367 || (361..=600).contains(&tick) {
                0
            } else {
                3
            };
            let mut tile = world.tiles.get(&position).unwrap().clone();
            if a.item >= 0 {
                while store::insert(&mut tile, a.item) {}
            }
            if a.liquid >= 0 {
                store::deliver_liquid(&mut tile, s, a.liquid, 1000.0);
            }
            if s.fuel >= 0 {
                store::deliver_liquid(&mut tile, s, s.fuel, 1000.0);
            }
            let cool =
                s.coolant > 0.0 && (tick < 66 || (361..=499).contains(&tick) || s.duration > 0.0);
            if cool {
                store::deliver_liquid(&mut tile, s, coolant, 1000.0);
            }
            tile.logic_control = Some((aim.0, aim.1, f32::from(shooting), -1));
            let control = &mut tile.turret.as_mut().unwrap().control;
            control.logic_time = 120.0;
            control.heat = s.heat.max(0.0);
            data.write_f(aim.0).unwrap();
            data.write_f(aim.1).unwrap();
            data.write_bool(shooting).unwrap();
            data.write_f(power).unwrap();
            data.write_s(if cool { coolant } else { -1 }).unwrap();
            driver::step(&world, &NOOP, tile, 1.0, driver::Phase::Building(power));
            let mut tile = world.tiles.get(&position).unwrap().clone();
            let c = &tile.turret.as_ref().unwrap().control;
            let burst = !burst_checked && c.pending > 0;
            let beam = !beam_checked && c.beam.is_some();
            if tick % 97 == 0 || burst || beam {
                burst_checked |= burst;
                beam_checked |= beam;
                pending_patterns += usize::from(burst);
                sustained += usize::from(beam);
                let outstanding = c.pending;
                let raw = serde_json::to_vec(&tile).unwrap();
                let mut read: DynamicTile = serde_json::from_slice(&raw).unwrap();
                assert!(store::restore(&mut read), "block={} tick={tick}", s.block);
                world.tiles.insert(position, read);
                crate::network::combat::checkpoint::replay::interrupt(&world);
                tile = world.tiles.get(&position).unwrap().clone();
                assert_eq!(tile.turret.as_ref().unwrap().control.pending, outstanding);
            }
            let state = tile.turret.as_ref().unwrap();
            let c = &state.control;
            for f in [
                state.rotation,
                state.last_length,
                tile.production_progress,
                c.warmup,
                c.charge,
            ] {
                data.write_f(f).unwrap();
            }
            data.write_bool(c.shooting).unwrap();
            data.write_bool(c.fired).unwrap();
            data.write_i(c.shots).unwrap();
            data.write_i(c.pending as i32).unwrap();
            data.write_s(tile.ammo_units as i16).unwrap();
            for l in 0..11 {
                data.write_f(stored_liquid_amount(&tile, l)).unwrap();
            }
            let mut bodies: Vec<_> = world
                .projectiles
                .iter()
                .map(|p| (*p.key(), p.clone()))
                .collect();
            bodies.sort_by_key(|p| p.0);
            data.write_s(bodies.len() as i16).unwrap();
            for (_, p) in bodies {
                data.write_s(p.bullet_id).unwrap();
                let m = p.motion.unwrap();
                for f in [
                    m.x,
                    m.y,
                    m.vx,
                    m.vy,
                    m.age,
                    p.total_ticks,
                    p.damage,
                    p.aim_x,
                    p.aim_y,
                ] {
                    data.write_f(f).unwrap();
                }
            }
            let children: Vec<_> = world.enemies.iter().map(|u| u.clone()).collect();
            data.write_b(children.len() as u8).unwrap();
            launches += children.len();
            for u in children {
                data.write_s(u.unit_type).unwrap();
                for f in [u.x, u.y, u.rotation, u.velocity_x, u.velocity_y] {
                    data.write_f(f).unwrap();
                }
            }
            if tick == 840 {
                shots += c.shots;
                assert!(c.shots > 0, "no shots block={} ammo={}", s.block, a.bullet);
            }
            world.enemies.clear();
            if s.duration > 0.0 || s.continuous {
                simulate_projectiles(&world, &NOOP, 1.0);
            } else {
                world.projectiles.clear();
            }
            let mut rng = world.game_state.extras.destruction.lock().rand.clone();
            data.write_l(rng.next_long()).unwrap();
        }
    }
    assert!(pending_patterns > 0 && sustained > 0);
    eprintln!(
        "turret rounds={shots} missiles={launches} bursts={pending_patterns} beams={sustained}"
    );
    save(&format!("firing-{}.bin", version.name()), data);
}

#[test]
fn autonomous_turrets_match_damage_coolant_and_power_across_live_hits() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let large = hits(version, 128, false, None);
        let small = hits(version, 40, false, None);
        assert_eq!(large.len(), 3);
        assert_eq!(small.len(), 3);
        for (inside, outside) in large.into_iter().zip(small) {
            assert!(
                inside > outside,
                "a queued Swarmer shot should turn towards the indexed target"
            );
        }
    }
}

#[test]
fn disabled_turrets_track_live_targets_and_finish_beams_between_restarts() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        hits(version, 128, true, None);
        charged_lancer(version);
    }
}

// The --dock clients also see a charged, aligned Lancer when the wall
// appears. Here the time and building turn are fixed to check every tick.
fn charged_lancer(version: SimulationVersion) {
    use crate::network::buildings::construction::{self, replacement};
    let (mut world, _) = test_world();
    world.game_state.simulation_version = version;
    world.core_position = -1;
    world.floors.fill(33);
    construction::index_world(&mut world);
    construction::initialize_proximity(&world);
    let position = (16 << 16) | 10;
    let wall = (16 << 16) | 25;
    replacement::set_network_block(&world, position, 354, 1);
    {
        let mut tile = world.tiles.get_mut(&position).unwrap();
        tile.enabled = false;
        tile.production_progress = 80.;
        store::ensure(&mut tile, turret(354).unwrap()).rotation = 90.;
    }
    let mut data = Vec::new();
    for tick in 1..=480 {
        *world.game_state.simulation_time.write() = (240 + tick) as f32;
        crate::network::combat::mounts::advance_scheduled(&world, &NOOP, 1.);
        if tick == 90 {
            replacement::set_network_block(&world, wall, 223, 2);
        }
        simulate_turrets(&world, &NOOP, 1., &Default::default());
        simulate_projectiles(&world, &NOOP, 1.);
        let hp = world.tiles.get(&wall).map_or(0., |t| t.health);
        let tile = world.tiles.get(&position).unwrap();
        let gun = tile.turret.as_ref().unwrap();
        let control = &gun.control;
        assert!(!tile.enabled);
        assert_eq!(control.target.is_some(), tick >= 101, "lock at {tick}");
        assert_eq!(
            control.pending > 0,
            (101..141).contains(&tick),
            "charge at {tick}"
        );
        assert_eq!(
            control.shots,
            if tick < 141 { 0 } else { 1 },
            "shot at {tick}"
        );
        assert_eq!(
            hp,
            match tick {
                1..90 => 0.,
                90..141 => 3200.,
                _ => 3165.,
            },
            "wall at {tick}"
        );
        data.write_bool(control.target.is_some()).unwrap();
        data.write_i(control.pending as i32).unwrap();
        data.write_i(control.shots).unwrap();
        for value in [
            tile.production_progress,
            control.efficiency,
            control.charge,
            gun.rotation,
            hp,
        ] {
            data.write_f(value).unwrap();
        }
    }
    save(&format!("disabled-lancer-{}.bin", version.name()), data);
}

#[test]
fn turret_locks_follow_the_payload_of_each_erekir_core_unit() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        for kind in 58..=60 {
            hits(version, 128, false, Some(kind));
        }
    }
}

fn hits(
    version: SimulationVersion,
    side: i32,
    interrupted: bool,
    carrier: Option<i16>,
) -> Vec<f32> {
    let mut cargo_counts = [0usize; 6];
    let payload = crate::network::world::CarriedPayload::test_wall(2);
    let (mut world, _) = test_world();
    // At tick 351 the target moves to x=772, outside the padded team
    // index on the small map but reachable by a new shot on the large one.
    world.width = side;
    world.height = side;
    let area = (side * side) as usize;
    world.base_blocks.resize(area, 0);
    world.base_centers.resize(area, false);
    world.floors.resize(area, 0);
    world.overlays.resize(area, 0);
    let mut queued = Vec::new();
    let (mut locks, mut pending, mut shooting) = (0usize, 0usize, 0usize);
    world.game_state.simulation_version = version;
    world.core_position = (3 << 16) | 3;
    let position = (16 << 16) | 16;
    let mut data = Vec::new();
    let mut cases = 0;
    for a in ORDNANCE
        .iter()
        .filter(|a| a.block != 374 && (side == 128 || a.block == 357))
    {
        let bullet = a.bullet;
        let s = turret(a.block).unwrap();
        let (x, y) = building_world_center(position, s.block);
        world.tiles.clear();
        world.game_state.extras.rounds.lock().clear();
        world.enemies.clear();
        world.projectiles.clear();
        world.puddles.clear();
        world.game_state.extras.projectile_order.lock().clear();
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        world.game_state.extras.destruction.lock().next_lightning = 0;
        let mut tile = DynamicTile {
            position,
            block: s.block,
            team: 1,
            health: 320.0,
            occupied: vec![position],
            ..Default::default()
        };
        if s.duration > 0.0 {
            tile.production_progress = s.reload;
        }
        store::ensure(&mut tile, s);
        world.tiles.insert(position, tile);
        let mut victim = crate::network::combat::tests::enemy_unit(43);
        if let Some(kind) = carrier {
            victim.unit_type = kind;
            victim.elevation = 1.;
        } else if !s.ground {
            victim.unit_type = 15;
            victim.elevation = 1.0;
        }
        // Bullet-only updates leave the unit's status multipliers fixed.
        crate::network::units::StatusContainer::refresh_status_aggregate(&mut victim);
        victim.health = 100000.0;
        victim.shield = 9.0;
        victim.x = x + 40.0;
        victim.y = y;
        world.enemies.insert(victim.id, victim);
        data.write_s(s.block).unwrap();
        data.write_s(a.item).unwrap();
        data.write_s(a.liquid).unwrap();
        data.write_s(bullet).unwrap();
        data.write_s(s.fuel).unwrap();
        let mut shots = 0;
        let mut paused = 0;
        for tick in 1..=if carrier.is_some() { 180 } else { 540 } {
            *world.game_state.simulation_time.write() = (240 + tick) as f32;
            crate::network::combat::mounts::advance_scheduled(&world, &NOOP, 1.0);
            let mut tile = world.tiles.get(&position).unwrap().clone();
            if a.item >= 0 {
                while store::insert(&mut tile, a.item) {}
            }
            if a.liquid >= 0 {
                store::deliver_liquid(&mut tile, s, a.liquid, 1000.0);
            }
            if s.fuel >= 0 {
                store::deliver_liquid(&mut tile, s, s.fuel, 1000.0);
            }
            if s.duration > 0.0 {
                store::deliver_liquid(&mut tile, s, 3, 1000.0);
            }
            tile.turret.as_mut().unwrap().control.heat = s.heat.max(0.0);
            // Disable before the first search, with partial power, while
            // tracking, mid-salvo and as the target moves out of range.
            if interrupted {
                tile.enabled = !matches!(tick, 1..=28 | 77..=101 | 188..=217 | 252..=290 | 349..=372 | 416..=443);
                // The gun commits its own fields to the existing building.
                // Enabled belongs to the controller issuing the change.
                world.tiles.get_mut(&position).unwrap().enabled = tile.enabled;
                paused += usize::from(!tile.enabled);
            }
            let power = if tick <= 30 {
                0.0
            } else if tick <= 110 {
                1.6 / 3.3
            } else {
                1.0
            };
            let present = !(351..=400).contains(&tick);
            let tx = x + if present { 40.0 } else { 640.0 };
            let ty = y + if (191..=250).contains(&tick) {
                19.0
            } else {
                0.0
            };
            let loaded = !matches!(tick, 2|13..=22|31|46..=51|68..=85|112|128..=131|158..=163);
            {
                let mut u = world.enemies.get_mut(&43).unwrap();
                if carrier.is_some() {
                    u.payloads.clear();
                    if loaded {
                        u.payloads.push(payload.clone());
                    }
                    data.write_bool(loaded).unwrap();
                }
                u.x = tx;
                u.y = ty;
                u.velocity_x = 0.0;
                u.velocity_y = 0.0;
            }
            data.write_f(power).unwrap();
            data.write_f(tx).unwrap();
            data.write_f(ty).unwrap();
            driver::step(&world, &NOOP, tile, 1.0, driver::Phase::Building(power));
            simulate_projectiles(&world, &NOOP, 1.0);
            let tile = world.tiles.get(&position).unwrap().clone();
            let state = tile.turret.as_ref().unwrap();
            let c = &state.control;
            let u = world.enemies.get(&43).unwrap();
            data.write_bool(c.target.is_some()).unwrap();
            if carrier.is_some() {
                cargo_counts[0] += 1;
                cargo_counts[1] += usize::from(loaded);
                cargo_counts[2] += usize::from(c.target.is_some());
                cargo_counts[3] += usize::from(c.target.is_some() && !loaded);
                cargo_counts[4] += usize::from(c.shooting);
                cargo_counts[5] += usize::from(c.shots > shots);
            }
            if interrupted || carrier.is_some() {
                if !tile.enabled {
                    locks += usize::from(c.target.is_some());
                    pending += usize::from(c.pending > 0);
                    shooting += usize::from(c.shooting);
                }
                if interrupted && tick == 77 && bullet == 113 {
                    assert!((c.warmup - 0.8936373).abs() < 0.00001);
                }
                data.write_bool(c.shooting).unwrap();
                data.write_i(c.pending as i32).unwrap();
                data.write_f(c.charge).unwrap();
                data.write_f(c.optional_efficiency).unwrap();
            }
            for f in [
                state.rotation,
                state.last_length,
                tile.production_progress,
                c.warmup,
                c.efficiency,
                c.potential,
                c.aim.0,
                c.aim.1,
                u.health,
                u.shield,
                tile.liquid_amount,
            ] {
                data.write_f(f).unwrap();
            }
            data.write_i(c.shots).unwrap();
            let order = world.game_state.extras.projectile_order.lock().clone();
            assert_eq!(order.len(), world.projectiles.len());
            data.write_i(order.len() as i32).unwrap();
            for id in order {
                let body = world.projectiles.get(&id).unwrap();
                let m = body.motion.unwrap();
                if s.block == 357 && tick == 353 && m.age == 1. && body.bullet_id == bullet {
                    assert_eq!(body.aim_x, tx);
                    queued.push(m.vy);
                }
                data.write_s(body.bullet_id).unwrap();
                for value in [m.x, m.y, m.age, m.vx, m.vy] {
                    data.write_f(value).unwrap();
                }
            }
            data.write_l(
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .clone()
                    .next_long(),
            )
            .unwrap();
            if tick == 1 || tick % 90 == 0 {
                let mut sync = Vec::new();
                crate::network::buildings::snapshot::encode_turret_sync(
                    &mut sync,
                    &tile,
                    &std::collections::HashMap::from([(position, power)]),
                    Some(&world),
                )
                .unwrap();
                assert_eq!(
                    sync,
                    crate::engine::save_io::write_building_all_body(&tile).unwrap()
                );
                data.write_i(sync.len() as i32).unwrap();
                data.extend_from_slice(&sync);
            }
            shots = c.shots;
        }
        assert_eq!(paused, if interrupted { 174 } else { 0 });
        // A ground-only turret cannot acquire the airborne carriers.
        if carrier.is_none() {
            assert!(
                shots > 0,
                "no firing for block {} ammunition {bullet}",
                s.block
            );
        } else if !s.air {
            assert_eq!(shots, 0, "ground only {}", s.block);
        }
        cases += 1;
    }
    assert_eq!(cases, if side == 128 { 64 } else { 3 });
    if interrupted {
        assert_eq!((locks, pending, shooting), (9584, 99, 9584));
    }
    let scenario = if let Some(kind) = carrier {
        // All turns, loaded turns, locks, empty locks, shooting and
        // turns in which at least one shot actually left the barrel.
        assert_eq!(
            cargo_counts,
            [11520, 8512, 2454, 0, 2162, 315],
            "{version:?} carrier {kind}"
        );
        format!("cargo-{kind}")
    } else if interrupted {
        "interrupted".to_owned()
    } else {
        side.to_string()
    };
    save(
        &format!("turret-hits-{scenario}-{}.bin", version.name()),
        data,
    );
    queued
}
