use super::*;
use crate::game::content::block_health;
use crate::logic::LogicContainer;
use crate::network::buildings::construction::rebuild_footprints;
use crate::network::codec::Writes;
use crate::network::world::stamp_new_building;

mod mining;

#[test]
fn live_processors_observe_the_players_build_turn_and_its_cost() {
    let source = concat!(
        "getblock building site 44 104\n",
        "sensor tearing site @breaking\n",
        "sensor fraction site @progress\n",
        "getblock building vault 40 100\n",
        "sensor glass vault @metaglass\n",
        "sensor plastic vault @plastanium\nend"
    );
    let config = LogicContainer {
        source: source.into(),
        ..Default::default()
    }
    .compress()
    .unwrap();
    let mut trace = Vec::new();
    trace.write_utf(source).unwrap();
    let (world, mut owner, place, remove) = setup();
    let out = Events::default();
    let admin = test_admin();
    world.wave_rules.write().can_game_over = false;
    super::super::checkpoint_topology::seed_topology_building(&world, world.core_position, 339, 1);
    rebuild_footprints(&world);
    owner.x = 40. * 8.;
    owner.y = 100. * 8.;
    register_building_pilot(&world, &owner);
    let sensor = (39 << 16) | 104;
    let mut processor = DynamicTile {
        position: sensor,
        block: 443,
        health: block_health(443),
        team: 1,
        enabled: true,
        occupied: vec![sensor],
        config,
        ..Default::default()
    };
    stamp_new_building(&world, &mut processor);
    world.tile_footprint.insert(sensor, sensor);
    world.tiles.insert(sensor, processor);
    let mut samples = [0; 3];
    for tick in 0..=540 {
        match tick {
            0 => apply_build_plans(&mut owner, &[], &world, &out, &admin, true).unwrap(),
            1 | 161 | 321 => apply_build_plans(
                &mut owner,
                std::slice::from_ref(&place),
                &world,
                &out,
                &admin,
                true,
            )
            .unwrap(),
            121 | 281 | 501 => apply_build_plans(
                &mut owner,
                std::slice::from_ref(&remove),
                &world,
                &out,
                &admin,
                true,
            )
            .unwrap(),
            _ => {}
        }
        let dt = world.game_state.simulation_time.advance(1.);
        crate::network::simulation::frame::update(&world, &out, dt);
        if tick == 0 {
            continue;
        }
        let state = world.logic_executors.get(&sensor).unwrap();
        let value = |name| state.vars[state.program.var_index(name).unwrap()].num() as f32;
        let stock = world.game_state.core_items.read();
        let breaking = value("tearing");
        let progress = value("fraction");
        let glass = value("glass");
        let plastic = value("plastic");
        samples[0] += i32::from(breaking > 0.);
        samples[1] += i32::from(progress > 0.);
        samples[2] += i32::from(glass == stock[2] as f32 && plastic == stock[10] as f32);
        for f in [
            breaking,
            progress,
            glass,
            plastic,
            stock[2] as f32,
            stock[10] as f32,
        ] {
            trace.write_f(f).unwrap();
        }
    }
    compare_contending_wall_plans(&mut trace);
    compare_piloted_tower_turns(&mut trace, source);
    fixture("builder-turns.bin", &trace);
    assert_eq!(samples, [120, 540, 540]);
}

fn register_building_pilot(world: &DynamicWorld, owner: &SessionPlayer) {
    let mut avatar = super::super::client_chat::profile(owner, 1);
    avatar.x = owner.x;
    avatar.y = owner.y;
    world.players.insert(owner.unit_id, avatar);
    world.register_unit_group(owner.unit_id);
    world.player_sessions.insert(owner.unit_id, owner.clone());
}

// Resource contention depends on Groups.unit order, including a unit
// swapped into the first slot by a departure. Arrival IDs run backwards.
fn compare_contending_wall_plans(trace: &mut Vec<u8>) {
    for layout in 0..6 {
        let (world, owner, mut plan, _) = setup();
        let out = Events::default();
        let admin = test_admin();
        world.wave_rules.write().can_game_over = false;
        super::super::checkpoint_topology::seed_topology_building(
            &world,
            world.core_position,
            339,
            1,
        );
        rebuild_footprints(&world);
        world.game_state.core_items.write()[0] = 1;
        let targets = [
            ORIGIN,
            if layout >= 3 {
                ORIGIN
            } else {
                (48 << 16) | 104
            },
        ];
        let swapped = layout % 3 == 2;
        if swapped {
            world.register_unit_group(9000);
        }
        for index in [0, 1] {
            let i = if layout % 3 == 1 { 1 - index } else { index };
            let mut p = owner.clone();
            p.unit_id = [800, 100][i];
            p.id = p.unit_id + 1;
            p.uuid = format!("player-{}", p.unit_id);
            p.x = 320. + 16. * i as f32;
            p.y = 800.;
            register_building_pilot(&world, &p);
            plan.position = targets[i];
            plan.block = 216;
            apply_build_plans(
                &mut p,
                std::slice::from_ref(&plan),
                &world,
                &out,
                &admin,
                true,
            )
            .unwrap();
        }
        if swapped {
            world.unregister_unit_group(9000);
        }
        for tick in 1..=192 {
            if matches!(tick, 65 | 129) {
                world.game_state.core_items.write()[0] += 6;
            }
            let delta = world.game_state.simulation_time.advance(1.);
            crate::network::simulation::frame::update(&world, &out, delta);
            trace
                .write_i(world.game_state.core_items.read()[0])
                .unwrap();
            if tick == 64 && layout < 3 {
                let progress =
                    targets.map(|pos| world.tiles.get(&pos).unwrap().production_progress);
                assert_ne!(progress[0], progress[1]);
                assert_eq!(progress[0] > progress[1], layout == 0);
            }
            if tick == 192 {
                assert_eq!(
                    world.game_state.core_items.read()[0],
                    if layout < 3 { 1 } else { 7 }
                );
            }
            for pos in targets {
                let site = world.tiles.get(&pos);
                let (kind, fraction) = site.as_ref().map_or((0, 0.), |t| {
                    (
                        t.block,
                        if t.block == 216 {
                            1.
                        } else {
                            t.production_progress
                        },
                    )
                });
                trace.write_i(i32::from(kind)).unwrap();
                trace.write_f(fraction).unwrap();
            }
        }
    }
}

// A controlled tower is a building, so a processor placed before it
// sees last turn's work. A later one sees this turn's debit.
fn compare_piloted_tower_turns(trace: &mut Vec<u8>, source: &str) {
    use crate::network::buildings::{activity, base, placement::after_placement};
    use std::collections::HashMap;

    let (world, mut owner, plan, _) = setup();
    let events = Events::default();
    let admin = test_admin();
    super::super::checkpoint_topology::seed_topology_building(&world, world.core_position, 339, 1);
    let pos = (51 << 16) | 100;
    let first = (39 << 16) | 104;
    let last = (55 << 16) | 104;
    for position in [first, pos, last] {
        let block = if position == pos { 252 } else { 443 };
        let config = if position == pos {
            vec![0]
        } else {
            LogicContainer {
                source: source.into(),
                ..Default::default()
            }
            .compress()
            .unwrap()
        };
        let mut tile = DynamicTile {
            block,
            position,
            team: 1,
            enabled: true,
            health: block_health(block),
            config: config.clone(),
            occupied: crate::network::buildings::block_footprint(&world, position, block).unwrap(),
            ..Default::default()
        };
        stamp_new_building(&world, &mut tile);
        world.tiles.insert(position, tile);
        after_placement(&world, position, &config);
    }
    rebuild_footprints(&world);
    owner.controlled_unit = ControlledUnit::Building(pos);
    world.player_sessions.insert(owner.unit_id, owner.clone());
    apply_build_plans(&mut owner, &[plan], &world, &events, &admin, true).unwrap();
    let mut apart = 0;
    for tick in 0..=160 {
        let power = match tick % 48 {
            0..=8 => 0.,
            9..=22 => 0.5,
            _ => 1.,
        };
        {
            let mut t = world.tiles.get_mut(&pos).unwrap();
            base::set_liquid(&mut t, 9, 10.);
            t.power_stored = power;
        }
        let dt = world.game_state.simulation_time.advance(1.);
        activity::simulate_active_buildings(&world, &events, dt, &HashMap::from([(pos, power)]));
        if tick == 0 {
            continue;
        }
        let mut before = 0.;
        for sensor in [first, last] {
            let state = world.logic_executors.get(&sensor).unwrap();
            let value = |name| state.vars[state.program.var_index(name).unwrap()].num() as f32;
            let progress = value("fraction");
            if sensor == first {
                before = progress;
            } else {
                apart += i32::from(before != progress);
            }
            for f in [progress, value("glass"), value("plastic")] {
                trace.write_f(f).unwrap();
            }
        }
    }
    assert_eq!(apart, 124);
}
