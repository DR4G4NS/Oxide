use super::authority_tests::authority_world;
use crate::game::unit_types::unit_stats;
use crate::network::codec::Writes;
use crate::network::combat::{advance_destruction, kill_enemy, simulate_projectiles};
use crate::network::outbound::NOOP;
use crate::network::world::{
    CarriedBuildPayload, CarriedPayload, DynamicTile, DynamicWorld, EnemyUnit,
};

const WALL: i32 = (16 << 16) | 18;

fn unit(kind: i16, id: i32, team: u8) -> EnemyUnit {
    let stats = unit_stats(kind).unwrap();
    EnemyUnit {
        unit_type: kind,
        entity_class: stats.entity_class,
        id,
        team,
        health: stats.health,
        x: 128.0,
        y: 128.0,
        move_speed: stats.speed,
        status_effect: -1,
        ..Default::default()
    }
}

fn save(name: &str, bytes: Vec<u8>) {
    if let Some(dir) = std::env::var_os("OXIDE_DEATH_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}

fn setup(world: &DynamicWorld, source: EnemyUnit) {
    world.projectiles.clear();
    world.puddles.fires.clear();
    {
        let mut queue = world.game_state.extras.destruction.lock();
        assert!(queue.effects.is_empty() && queue.wrecks.is_empty());
        queue.rand.set_seed(1111);
    }
    let mut victim = unit(0, 2, 2);
    victim.x = 140.0;
    victim.health = 2500.0;
    world.enemies.insert(2, victim);
    world.tiles.insert(
        WALL,
        DynamicTile {
            position: WALL,
            block: 216,
            team: 2,
            health: 320.0,
            ..Default::default()
        },
    );
    world.enemies.insert(1, source);
    kill_enemy(world, &NOOP, 1);
    assert!(!world.enemies.contains_key(&1));
}

fn sample(world: &DynamicWorld, data: &mut Vec<u8>, seen: &mut usize) {
    let victim = world.enemies.get(&2).unwrap();
    data.write_f(victim.health).unwrap();
    data.write_f(victim.velocity_x).unwrap();
    data.write_f(victim.velocity_y).unwrap();
    drop(victim);
    let wall = world.tiles.get(&WALL).unwrap();
    data.write_f(if wall.block == 0 { 0.0 } else { wall.health })
        .unwrap();
    drop(wall);
    let mut shots: Vec<_> = world.projectiles.iter().map(|p| *p.key()).collect();
    shots.sort_unstable();
    data.write_i(shots.len() as i32).unwrap();
    for id in shots.iter().skip(*seen) {
        let p = world.projectiles.get(id).unwrap();
        data.write_s(p.bullet_id).unwrap();
        for v in [
            p.damage,
            p.total_ticks,
            p.source_x,
            p.source_y,
            (p.target_x - p.source_x) / p.total_ticks,
            (p.target_y - p.source_y) / p.total_ticks,
        ] {
            data.write_f(v).unwrap();
        }
    }
    *seen = shots.len();
}

#[test]
fn unit_inventory_destruction_matches_every_item_and_damage_rules() {
    let world = authority_world();
    let mut data = vec![];
    let mut cases = 0;
    for mode in 0..3 {
        {
            let mut rules = world.wave_rules.write();
            rules.damage_explosions = mode != 1;
            rules.unit_crash_damage_multiplier = if mode == 2 { 0.0 } else { 1.0 };
        }
        for item in 0..22 {
            for amount in [1, 5, 30, 60] {
                let mut source = unit(0, 1, 1);
                source.items.push((item, amount));
                setup(&world, source);
                let mut count = 0;
                for tick in 1..=24 {
                    if matches!(tick, 1 | 4) {
                        crate::network::combat::checkpoint::replay::interrupt(&world);
                    }
                    advance_destruction(&world, &NOOP, 1.0);
                    sample(&world, &mut data, &mut count);
                    if mode == 0 && item == 14 && amount == 30 && tick == 2 {
                        assert!((world.enemies.get(&2).unwrap().health - 2481.7344).abs() < 0.001);
                    }
                }
                if mode != 0 {
                    assert_eq!(count, 0);
                    assert_eq!(world.enemies.get(&2).unwrap().health, 2500.0);
                    assert_eq!(world.tiles.get(&WALL).unwrap().health, 320.0);
                }
                if mode == 0 && amount == 30 {
                    match item {
                        12 => assert!(count > 0),
                        13 => assert_eq!(count, 5),
                        15 => assert_eq!(count, 6),
                        _ => {}
                    }
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 264);
    save("unit-death.bin", data);
}

#[test]
fn aircraft_fall_before_impact_and_only_carried_buildings_detonate() {
    let world = authority_world();
    let mut data = vec![];
    for mode in 0..8 {
        {
            let mut rules = world.wave_rules.write();
            rules.unit_payload_explode = mode >= 4;
            rules.damage_explosions = mode != 6;
            rules.unit_crash_damage_multiplier = if mode == 7 { 0.0 } else { 1.0 };
        }
        let mut source = unit(if mode <= 1 { 15 } else { 24 }, 1, 1);
        source.elevation = 1.0;
        if mode == 1 {
            source.velocity_x = 0.25;
        }
        if mode >= 2 {
            let cargo = if mode == 2 || mode == 4 {
                let mut passenger = unit(0, 3, 1);
                passenger.items.push((14, 10));
                CarriedPayload::Unit(passenger)
            } else {
                CarriedPayload::Build(CarriedBuildPayload {
                    tile: DynamicTile {
                        block: 345,
                        team: 1,
                        inventory: vec![(14, 10)],
                        ..Default::default()
                    },
                    version: 0,
                    sync: vec![],
                })
            };
            source.payloads.push(cargo);
        }
        setup(&world, source);
        let mut count = 0;
        for tick in 1..=80 {
            if matches!(tick, 1 | 57 | 58 | 61) {
                crate::network::combat::checkpoint::replay::interrupt(&world);
            }
            advance_destruction(&world, &NOOP, 1.0);
            let state = world.game_state.extras.destruction.lock();
            data.write_bool(!state.wrecks.is_empty()).unwrap();
            if let Some(fall) = state.wrecks.first() {
                data.write_f(fall.elevation).unwrap();
                data.write_f(fall.unit.x).unwrap();
            }
            assert_eq!(state.wrecks.is_empty(), tick >= 56);
            drop(state);
            sample(&world, &mut data, &mut count);
        }
        let hp = world.enemies.get(&2).unwrap().health;
        if mode == 5 {
            assert!(hp < 2440.0);
        } else if mode == 7 {
            assert!(hp < 2460.0);
        } else {
            assert!(hp > 2440.0);
        }
    }
    save("unit-impact.bin", data);
}

#[test]
fn fireball_uses_drag_and_expires_without_direct_damage() {
    let world = authority_world();
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    crate::network::combat::fireball(&world, &NOOP, 128.0, 128.0);
    let mut data = vec![];
    for tick in 1..=40 {
        simulate_projectiles(&world, &NOOP, 1.0);
        assert_eq!(world.projectiles.is_empty(), tick == 40);
        if let Some(p) = world.projectiles.iter().next() {
            let (x, y) = crate::network::economy::projectile_position(&p);
            data.write_f(x).unwrap();
            data.write_f(y).unwrap();
        }
        let mut positions: Vec<_> = world.puddles.fires.iter().map(|p| *p.key()).collect();
        positions.sort_unstable();
        data.write_i(positions.len() as i32).unwrap();
        for pos in positions {
            data.write_i(pos).unwrap();
        }
    }
    save("fireball.bin", data);
}

#[test]
fn building_death_spills_liquids_and_schedules_inventory_and_power_discharge() {
    use crate::network::buildings::block_footprint;
    use crate::network::combat::damage_building;
    let pos = (16 << 16) | 16;
    let mut world = authority_world();
    world.floors.fill(33);
    let mut data = vec![];
    for enabled in [true, false] {
        world.wave_rules.write().damage_explosions = enabled;
        for mode in 0..12 {
            world.puddles.clear();
            setup(&world, unit(0, 1, 1));
            let block = match mode {
                0..=5 => 345,
                6..=9 => 290,
                _ => 306,
            };
            let mut t = DynamicTile {
                position: pos,
                block,
                team: 1,
                health: crate::game::content::block_health(block),
                occupied: block_footprint(&world, pos, block).unwrap(),
                ..Default::default()
            };
            match mode {
                1 => t.inventory = vec![(14, 10)],
                2 => t.inventory = vec![(13, 25)],
                3 => t.inventory = vec![(15, 20)],
                4 => t.inventory = vec![(12, 20)],
                5 => t.inventory = vec![(5, 5), (12, 4), (14, 10), (15, 8)],
                6..=9 => {
                    t.stored_liquid = [0, 2, 3, 8][mode - 6];
                    t.liquid_amount = 30.0;
                }
                10 => t.power_stored = 1600.0,
                11 => t.power_stored = 4000.0,
                _ => {}
            }
            world.tiles.insert(pos, t);
            assert!(damage_building(&world, pos, 4000.0).unwrap().0);
            assert_eq!(world.tiles.get(&pos).unwrap().block, 0);
            let mut seen = 0;
            for tick in 1..=24 {
                if matches!(tick, 1 | 2 | 5 | 11) {
                    crate::network::combat::checkpoint::replay::interrupt(&world);
                }
                advance_destruction(&world, &NOOP, 1.0);
                sample(&world, &mut data, &mut seen);
                let mut pools: Vec<_> = world
                    .puddles
                    .puddles
                    .iter()
                    .map(|p| (*p.key(), p.value().clone()))
                    .collect();
                pools.sort_unstable_by_key(|(pos, _)| *pos);
                data.write_i(pools.len() as i32).unwrap();
                for (pos, p) in pools {
                    data.write_i(pos).unwrap();
                    data.write_s(p.liquid).unwrap();
                    data.write_f(p.amount).unwrap();
                    data.write_f(p.accepting).unwrap();
                }
            }
            if !enabled {
                assert_eq!(world.enemies.get(&2).unwrap().health, 2500.0);
                assert_eq!(seen, 0);
                assert!(world.puddles.puddles.is_empty());
            } else {
                match mode {
                    1 | 5 | 7 => assert!(world.enemies.get(&2).unwrap().health < 2500.0),
                    6 | 8 => assert!(!world.puddles.puddles.is_empty()),
                    10 | 11 => assert!(seen > 0),
                    _ => {}
                }
            }
        }
    }
    save("build-death.bin", data);
}

mod traffic;
