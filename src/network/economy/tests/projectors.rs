use super::erekir_test_world;
use crate::game::{building::PROJECTORS, content::block_health};
use crate::network::{
    buildings::{
        construction::building_world_center,
        projector::{initialize, Projector},
        snapshot::encode_dynamic_tile_sync,
    },
    codec::Writes,
    economy::{inventory_add, inventory_count, simulate_menders, simulate_overdrives},
    world::DynamicTile,
};
use std::collections::HashMap;

#[test]
fn mend_and_overdrive_heat_charge_and_targets_follow_960_power_and_booster_updates() {
    let mut data = Vec::new();
    for s in PROJECTORS {
        let mut world = erekir_test_world();
        world.width = 128;
        world.height = 128;
        world.base_blocks.resize(128 * 128, 0);
        world.base_centers.resize(128 * 128, false);
        world.floors.resize(128 * 128, 33);
        world.overlays.resize(128 * 128, 0);
        let pos = (48 << 16) | 48;
        let mut tile = DynamicTile {
            position: pos,
            block: s.block,
            team: 1,
            health: block_health(s.block),
            ..Default::default()
        };
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
        initialize(&mut tile, &world.game_state);
        world.tiles.insert(pos, tile);
        data.write_s(s.block).unwrap();
        let edge = (s.range / 8.) as i32;
        let targets = [
            (349, 1, 3, 0),
            (349, 1, edge + 1, 0),
            (216, 1, -3, 0),
            (349, 2, 0, 3),
            (349, 1, 0, 35),
        ];
        let mut positions = Vec::new();
        for (block, team, dx, dy) in targets {
            let position = ((48 + dx) << 16) | (48 + dy);
            positions.push(position);
            let health = block_health(block);
            world
                .base_building_templates
                .push(crate::network::world::BaseBuildingState {
                    position,
                    block,
                    team,
                    health,
                    occupied: vec![position],
                    inventory: vec![],
                });
            world.tiles.insert(
                position,
                DynamicTile {
                    position,
                    block,
                    team,
                    health,
                    occupied: vec![position],
                    ..Default::default()
                },
            );
            let center = building_world_center(position, block);
            data.write_s(block).unwrap();
            data.write_b(team).unwrap();
            data.write_f(center.0).unwrap();
            data.write_f(center.1).unwrap();
        }
        // Recover only the damage overlay of a pre-topology save.
        let damage: Vec<_> = positions.iter().map(|&p| (p, 70.)).collect();
        let old = crate::network::wire::persistence::tile_tests::base_overlay(
            14,
            (world.width, world.height),
            &damage,
            &[],
        )
        .unwrap();
        crate::network::wire::persistence::apply_loaded_tiles(&world, &old);
        for p in &positions {
            assert_eq!(world.tiles.get(p).unwrap().health, 70.);
        }
        crate::network::combat::initialize_targets(&world);
        let mut pulses = 0;
        for tick in 1..=960 {
            let now = 240. + tick as f32;
            *world.game_state.simulation_time.write() = now;
            let power = match tick {
                10..=53 | 352..=406 => 0.,
                115..=182 => 0.40,
                430..=486 => 0.75,
                _ => 1.,
            };
            let enabled = !(250..=265).contains(&tick);
            let suppressed = s.mender && (87..=138).contains(&tick);
            let boost = s.mender && (520..=690).contains(&tick);
            {
                let mut source = world.tiles.get_mut(&pos).unwrap();
                source.enabled = enabled;
                if boost {
                    source.modifiers.apply_boost(1.5, 1.5);
                }
                if matches!(tick, 71 | 401 | 750) {
                    for item in s.items() {
                        inventory_add(&mut source.inventory, item, 1);
                    }
                }
            }
            if suppressed {
                world.heal_suppression.insert(pos, 1.);
            } else {
                world.heal_suppression.remove(&pos);
            }
            let supply = HashMap::from([(pos, power)]);
            simulate_overdrives(&world, 1., &supply);
            simulate_menders(&world, 1., &supply);
            let source = world.tiles.get(&pos).unwrap().clone();
            let state = Projector::of(&source);
            let (eff, optional) = state.consumption.unwrap();
            if state.charge == Some(0.) && state.heat > 0. {
                pulses += 1;
            }
            data.write_f(power).unwrap();
            for b in [enabled, suppressed, boost] {
                data.write_bool(b).unwrap();
            }
            for v in [
                state.heat,
                state.phase_heat,
                state.charge.unwrap(),
                eff,
                optional,
            ] {
                data.write_f(v).unwrap();
            }
            if !s.mender {
                data.write_f(state.item_time).unwrap();
            }
            for item in [9, 11] {
                data.write_i(inventory_count(&source.inventory, item))
                    .unwrap();
            }
            for p in &positions {
                let t = world.tiles.get(p).unwrap();
                for v in [
                    t.health,
                    t.modifiers.time_scale,
                    t.modifiers.remaining_ticks,
                ] {
                    data.write_f(v).unwrap();
                }
            }
            let mut rng = world.game_state.extras.destruction.lock().rand.clone();
            data.write_l(rng.next_long()).unwrap();
            if tick == 1 || tick % 80 == 0 {
                let mut body = Vec::new();
                encode_dynamic_tile_sync(&mut body, &source, &supply, Some(&world)).unwrap();
                let chunk =
                    crate::engine::save_io::write_msav_building_chunk_for_version(&source, 13)
                        .unwrap();
                assert_eq!(&chunk[5..], body);
                let mut restored = DynamicTile {
                    block: s.block,
                    ..Default::default()
                };
                crate::engine::save_io::apply_msav_building_tail(
                    &mut restored,
                    &body[body.len() - 8..],
                )
                .unwrap();
                let saved = Projector::of(&restored);
                assert_eq!(
                    (saved.heat, saved.phase_heat),
                    (state.heat, state.phase_heat)
                );
                assert_eq!(saved.charge, None);
                let persisted: DynamicTile =
                    serde_json::from_slice(&serde_json::to_vec(&source).unwrap()).unwrap();
                assert_eq!(Projector::of(&persisted).charge, state.charge);
                data.write_i(body.len() as i32).unwrap();
                data.extend_from_slice(&body);
            }
        }
        assert!(pulses > 2, "no pulses from {}", s.block);
        if s.mender {
            assert!(world.tiles.get(&positions[0]).unwrap().health > 70.);
        }
        for pos in &positions[3..] {
            let target = world.tiles.get(pos).unwrap();
            assert_eq!((target.health, target.modifiers.time_scale), (70., 1.));
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("projectors.bin"), data).unwrap();
    }
}
