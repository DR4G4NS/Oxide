use super::{authority_tests::authority_world, *};
use crate::{
    compat_target::SimulationVersion,
    network::{
        buildings::{
            conveyor::{self, Belt},
            placement::after_placement,
        },
        codec::Writes,
        combat::terrain_drag,
        economy::offset_position,
        outbound::NOOP,
        world::{next_building_generation, DynamicTile},
    },
};
use std::collections::HashMap;

const START: i32 = (20 << 16) | 20;
const LOAD: i32 = (5 << 16) | 5;
const TICKS: usize = 420;

fn trace(version: SimulationVersion) {
    let mut data = Vec::new();
    let mut counts = [0; 3];
    for block in [257, 258, 260] {
        for dir in 0..4 {
            for (index, kind) in [0i16, 1, 2, 5, 11, 15].into_iter().enumerate() {
                let mut w = authority_world();
                w.floors.fill(33);
                w.core_position = (2 << 16) | 2;
                w.game_state.simulation_version = version;
                data.write_s(block).unwrap();
                data.write_b(dir).unwrap();
                data.write_s(kind).unwrap();
                let mut keys = Vec::new();
                let mut pos = START;
                for i in 0..10 {
                    if i == 9 {
                        pos = LOAD;
                    }
                    let generation = next_building_generation();
                    let t = DynamicTile {
                        position: pos,
                        block,
                        team: 1,
                        rotation: dir,
                        health: 100.,
                        generation,
                        occupied: vec![pos],
                        ..Default::default()
                    };
                    w.tiles.insert(pos, t);
                    after_placement(&w, pos, &[0]);
                    keys.push((pos, generation));
                    data.write_i(pos).unwrap();
                    pos = offset_position(pos, dir);
                }
                let side = [-3.25, 0.999, 1., 2.25, -3., 0.][(index + dir as usize) % 6];
                let (ox, oy) = if dir % 2 == 0 { (0., side) } else { (side, 0.) };
                let id = spawn_unit_world(&w, kind, 2, 160. + ox, 160. + oy, 0.).unwrap();
                let mut u = w.enemies.get(&id).unwrap().clone();
                for v in [ox, oy] {
                    data.write_f(v).unwrap();
                }
                let power = HashMap::new();
                let mut time = 240.;
                for tick in 0..TICKS {
                    let dt = [1., 0.75, 1.25, 0.5][tick % 4];
                    time += dt;
                    *w.game_state.simulation_time.write() = time;
                    data.write_f(dt).unwrap();
                    if tick == 210 || tick == 290 {
                        u.x = 40. + ox;
                        u.y = 40. + oy;
                        u.velocity_x = 0.;
                        u.velocity_y = 0.;
                        w.enemies.insert(id, u.clone());
                    }
                    if tick == 210 {
                        Belt::default().store(
                            &mut w.tiles.get_mut(&LOAD).unwrap(),
                            vec![(0, 0.8), (0, 0.4), (0, 0.)],
                        );
                    }
                    if tick == 286 {
                        assert_eq!(
                            conveyor::withdraw(&mut w.tiles.get_mut(&LOAD).unwrap(), 0, 2),
                            2
                        );
                    }
                    let enabled = !(94..125).contains(&tick);
                    for &(key, _) in &keys {
                        let mut t = w.tiles.get_mut(&key).unwrap();
                        t.enabled = enabled;
                        // Keep the boost through Building.update's duration
                        // check, just as the live Java fixture does.
                        if (41..80).contains(&tick) {
                            t.modifiers.apply_boost(1.5, dt + 0.001);
                        } else {
                            t.modifiers.apply_slowdown(1., 0.);
                        }
                    }
                    collision::sample_motion(&w, dt);
                    let drag = terrain_drag(&w, &u);
                    integrate_world_velocity(&w, &NOOP, &mut u, dt, drag);
                    u.tick_statuses(dt);
                    w.enemies.insert(id, u.clone());
                    crate::network::buildings::activity::simulate_active_buildings(
                        &w, &NOOP, dt, &power,
                    );
                    let heat = Belt::live(&w.tiles.get(&LOAD).unwrap()).map_or(0., |b| b.clog_heat);
                    for value in [u.x, u.y, u.velocity_x, u.velocity_y, heat] {
                        data.write_f(value).unwrap();
                    }
                    counts[0] += usize::from(u.velocity_x != 0. || u.velocity_y != 0.);
                    counts[1] += usize::from(heat > 0.5);
                    let group = w.game_state.extras.buildings.lock();
                    for &(key, age) in &keys {
                        let slot = group.slot(key, age);
                        counts[2] += usize::from(slot.is_none());
                        data.write_i(slot.map_or(-1, |n| n as i32)).unwrap();
                    }
                }
            }
        }
    }
    assert_eq!(counts, [11560, 3024, 170248]);
    if let Some(dir) = std::env::var_os("OXIDE_BELTS_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("belt-motion-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}

#[test]
fn conveyor_push_tracks_mass_drag_lateral_offsets_clogs_and_waking() {
    trace(SimulationVersion::Current);
    trace(SimulationVersion::Previous);
}
