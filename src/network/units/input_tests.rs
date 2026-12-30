//! Feed the same builder queue and manual trigger through ordinary
//! authoritative input, construction and weapon paths.
mod landing;
mod lift;
use super::{authority_tests::session, builder_tests::builder_world, wave_tests::place};
use crate::{
    game::{content::unit_movement, mounts::weapon_mounts, unit_types::RULES_ENV_DEFAULT},
    network::{
        buildings::construction::{
            apply_build_plans, is_construct_block, simulate_breaks, simulate_constructions,
        },
        codec::Writes,
        combat::mounts,
        decoders::{BuildPlan, ClientSnapshot},
        outbound::NOOP,
        simulation::simulate_controlled_unit_weapons,
        wire::{
            apply_controlled_client_snapshot,
            client_snapshot::client_snapshot_is_current,
            encode::{encode_initial_entity_snapshot_in, write_unit_mounts},
        },
        world::{ControlledUnit, EnemyUnit, PlayerSelection, UnitAuthority},
    },
    state::administration::Administration,
};
use std::sync::Arc;
const SITE: i32 = (72 << 16) | 59;
const CORE: i32 = (20 << 16) | 20;
const UNIT: i32 = 810;

fn input(tick: i32, block: i16, breaking: bool) -> ClientSnapshot {
    let stage = tick % 37;
    let stale = stage == 12;
    let equal = stage == 14;
    let absent = stage == 17;
    let mismatch = stage == 19;
    let dead = stage == 21;
    let ignored = stale || absent || mismatch || dead;
    ClientSnapshot {
        viewport: [
            450.25 + tick as f32,
            480.5 - tick as f32,
            512. + stage as f32,
            384. - stage as f32,
        ],
        snapshot_id: if stale {
            tick - 4
        } else if equal {
            tick - 1
        } else {
            tick
        },
        unit_id: if absent {
            -1
        } else if mismatch {
            42
        } else {
            UNIT
        },
        dead,
        x: if ignored {
            952.
        } else {
            480. + (tick % 4) as f32 * 0.5
        },
        y: 445.,
        velocity_x: 0.125 * (tick % 5) as f32,
        velocity_y: 0.,
        mouse_x: 551. + (tick % 7) as f32,
        mouse_y: 445. + (tick % 11) as f32,
        rotation: (tick % 13) as f32,
        base_rotation: (tick % 23) as f32,
        boosting: tick % 29 == 0,
        shooting: stage % 7 != 2 && !(256..=287).contains(&tick),
        building: !(25..=45).contains(&(tick % 130)) && stage != 20,
        selection: PlayerSelection {
            block: (tick % 13 != 0).then_some(block),
            rotation: tick % 4,
            typing: tick % 17 == 0,
        },
        plans: vec![BuildPlan {
            position: SITE,
            block: if breaking { -1 } else { block },
            rotation: 0,
            breaking,
            config: vec![0],
        }],
        mining_position: None,
    }
}

fn write_input(data: &mut Vec<u8>, s: &ClientSnapshot) {
    data.write_i(s.snapshot_id).unwrap();
    data.write_i(s.unit_id).unwrap();
    data.write_bool(s.dead).unwrap();
    for f in [
        s.x,
        s.y,
        s.mouse_x,
        s.mouse_y,
        s.rotation,
        s.base_rotation,
        s.velocity_x,
        s.velocity_y,
    ] {
        data.write_f(f).unwrap();
    }
    for b in [s.boosting, s.shooting, s.selection.typing, s.building] {
        data.write_bool(b).unwrap();
    }
    data.write_s(s.selection.block.unwrap_or(-1)).unwrap();
    data.write_i(s.selection.rotation).unwrap();
    for value in s.viewport {
        data.write_f(value).unwrap();
    }
}

#[test]
fn building_while_firing_respects_trigger_and_plans_when_motion_is_ignored() {
    let admin = Administration::with_file("target/test-builder-input/admin.json".into());
    let mut data = vec![];
    let mut counts = [0usize; 8];
    for kind in [35, 36, 37, 5, 6, 7, 8, 21, 22, 23, 24, 58, 59, 60, 30] {
        for breaking in [false, true] {
            let mut world = builder_world();
            // A naval pilot needs room to move on water. The construction
            // site and the core remain on the adjacent dry ground.
            if kind == 30 {
                for y in 53..=59 {
                    for x in 57..=63 {
                        world.floors[y * 144 + x] = 22;
                    }
                }
            }
            let w = Arc::new(world);
            let mut player = session(7);
            let erekir = matches!(kind, 58..=60);
            let core = if erekir { kind - 58 + 342 } else { 339 };
            let block = if erekir { 236 } else { 217 };
            {
                let mut r = w.wave_rules.write();
                r.waves_enabled = false;
                r.enemy_core_build_radius = 0.;
                r.planet = if erekir { "erekir" } else { "serpulo" }.to_owned();
                r.env = if erekir { 17 } else { RULES_ENV_DEFAULT };
            }
            *w.game_state.core_items.write() = vec![500; 22];
            w.game_state.extras.destruction.lock().rand.set_seed(1111);
            place(&w, CORE, core, 1);
            if breaking {
                place(&w, SITE, block, 1);
            }
            player.controlled_unit = ControlledUnit::Standard(UNIT);
            player.color = 0x20a5ccff;
            player.x = 480.;
            player.y = 445.;
            w.enemies.insert(
                UNIT,
                EnemyUnit {
                    id: UNIT,
                    unit_type: kind,
                    move_speed: super::enemy_spec(kind).unwrap().speed,
                    team: 1,
                    authority: UnitAuthority::Player {
                        player_id: player.id,
                    },
                    x: player.x,
                    y: player.y,
                    health: 100.,
                    elevation: f32::from(unit_movement(kind).flying),
                    ..Default::default()
                },
            );
            data.write_s(kind).unwrap();
            data.write_bool(breaking).unwrap();
            let controlled: Vec<_> = weapon_mounts(kind)
                .iter()
                .filter(|m| mounts::controlled(m))
                .collect();
            data.write_b(controlled.len() as u8).unwrap();
            for spec in &controlled {
                data.write_b(spec.index).unwrap();
            }
            let mut previous = 0;
            for tick in 1..=480 {
                *w.game_state.simulation_time.write() = tick as f32;
                mounts::advance_scheduled(&w, &NOOP, 1.);
                let sample = input(tick, block, breaking);
                let send = !(53..=96).contains(&(tick % 120));
                data.write_bool(send).unwrap();
                if send {
                    write_input(&mut data, &sample);
                    if client_snapshot_is_current(&player, &sample) {
                        counts[1] += 1;
                        counts[2] += usize::from(player.last_snapshot == sample.snapshot_id);
                        counts[3] += usize::from(sample.dead || sample.unit_id != UNIT);
                        apply_controlled_client_snapshot(&mut player, &sample, &w, false, 50, None);
                        w.player_sessions.insert(player.unit_id, player.clone());
                        apply_build_plans(
                            &mut player,
                            &sample.plans,
                            &w,
                            &NOOP,
                            &admin,
                            sample.building,
                        )
                        .unwrap();
                        w.player_sessions.insert(player.unit_id, player.clone());
                    }
                }
                crate::network::simulation::simulate_all_unit_statuses(&w, &NOOP, 1.);
                simulate_controlled_unit_weapons(&w, &NOOP, 1.);
                simulate_constructions(&w, &NOOP, 1.);
                simulate_breaks(&w, &NOOP, 1.);
                let site = w.tiles.get(&SITE).map(|t| t.clone());
                let active = site.as_ref().filter(|t| is_construct_block(t.block));
                data.write_i(player.last_snapshot).unwrap();
                {
                    use crate::logic::{LAccess, SensorValue, WorldView};
                    let view = WorldView {
                        world: &w,
                        processor_pos: 0,
                        out: &NOOP,
                    };
                    for item in [
                        LAccess::CameraX,
                        LAccess::CameraY,
                        LAccess::CameraWidth,
                        LAccess::CameraHeight,
                        LAccess::SelectedRotation,
                        LAccess::ShootX,
                        LAccess::ShootY,
                        LAccess::Shooting,
                        LAccess::BuildX,
                        LAccess::BuildY,
                        LAccess::Controlled,
                        LAccess::Boosting,
                        LAccess::Mining,
                    ] {
                        let SensorValue::Num(n) = view.unit_sensor(UNIT, item) else {
                            panic!("missing camera")
                        };
                        data.write_f(n as f32).unwrap();
                    }
                    for field in [LAccess::SelectedBlock, LAccess::Building, LAccess::Breaking] {
                        use crate::logic::LObject;
                        let key = match view.unit_sensor(UNIT, field) {
                            SensorValue::Obj(LObject::Block(block)) => i32::from(block),
                            SensorValue::Obj(LObject::Building(position)) => position,
                            SensorValue::Obj(LObject::Null) => -1,
                            value => panic!("unexpected {field:?} {value:?}"),
                        };
                        data.write_i(key).unwrap();
                    }
                }
                let u = w.enemies.get(&UNIT).unwrap().clone();
                let aim = w.weapon_aims.get(&(false, UNIT)).map_or((0., 0.), |c| *c);
                for f in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    aim.0,
                    aim.1,
                ] {
                    data.write_f(f).unwrap();
                }
                data.write_bool(u.update_building).unwrap();
                data.write_s(site.as_ref().map_or(0, |t| t.block)).unwrap();
                data.write_f(active.map_or(0., |t| t.production_progress))
                    .unwrap();
                let current = w.game_state.extras.weapons.get(&UNIT);
                let mut total = 0;
                for spec in &controlled {
                    let m = current.as_ref().unwrap().mounts[usize::from(spec.index)];
                    data.write_i(m.shots).unwrap();
                    data.write_f(m.reload).unwrap();
                    total += m.shots;
                }
                drop(current);
                let shots = (total - previous) as usize;
                previous = total;
                counts[0] += 1;
                counts[4] += shots;
                if active.is_some() && u.update_building {
                    counts[5] += shots;
                }
                if !send {
                    counts[6] += shots;
                }
                let mut wire = vec![];
                write_unit_mounts(&mut wire, Some(&w), UNIT, kind, aim, player.shooting).unwrap();
                data.write_s(wire.len() as i16).unwrap();
                data.extend_from_slice(&wire);
                let body = encode_initial_entity_snapshot_in(&player, None, Some(&w)).unwrap();
                assert_eq!(&body[..2], 1_i16.to_be_bytes());
                data.write_s((body.len() - 9) as i16).unwrap();
                data.extend_from_slice(&body[9..]);
            }
            // A close cursor exercises the minimum aim distance. The
            // sequence is current even while the body ID is out of date.
            for (step, (dx, dy)) in [(1., 1.), (-1., 0.), (0., 0.), (-4., 2.), (0., -0.5)]
                .into_iter()
                .enumerate()
            {
                use crate::logic::{LAccess, SensorValue, WorldView};
                let mut sample = input(481 + step as i32, block, breaking);
                sample.snapshot_id = 481 + step as i32;
                sample.unit_id = 42;
                sample.mouse_x = player.x + dx;
                sample.mouse_y = player.y + dy;
                write_input(&mut data, &sample);
                apply_controlled_client_snapshot(&mut player, &sample, &w, false, 50, None);
                w.player_sessions.insert(player.unit_id, player.clone());
                let view = WorldView {
                    world: &w,
                    processor_pos: 0,
                    out: &NOOP,
                };
                for item in [LAccess::ShootX, LAccess::ShootY] {
                    let SensorValue::Num(value) = view.unit_sensor(UNIT, item) else {
                        panic!("missing aim")
                    };
                    data.write_f(value as f32).unwrap();
                }
            }
            let actual = w.tiles.get(&SITE).map_or(0, |t| t.block);
            counts[7] += usize::from(actual == if breaking { 0 } else { block });
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_INPUT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("input.bin"), data).unwrap();
    }
    // Ticks, accepted inputs, duplicate IDs, ignored movement, shots,
    // shots during active work, shots with no new packet, completed orders.
    assert_eq!(counts, [14400, 8880, 270, 720, 550, 102, 130, 30]);
}
