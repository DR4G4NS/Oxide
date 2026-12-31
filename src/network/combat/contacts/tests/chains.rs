use super::*;
use crate::network::{
    buildings::{conveyor::Belt, placement::after_placement},
    economy::{accept_plain_conveyor_item, inventory_count, is_plain_conveyor},
    world::next_building_generation,
};

const SITES: usize = 24;
const GUN: i16 = 349;
const TICKS: usize = 1080;

fn placement_order(layout: usize) -> [usize; SITES] {
    let mut order =
        std::array::from_fn(|i| (i * [1, 23, 5, 7, 11, 17][layout % 6] + layout * 7) % SITES);
    if layout >= 6 {
        // A router built between two existing neighbors enumerates a
        // JVM identity hash set. Build it before at least one neighbor
        // so placement fixes the same input order on both runtimes.
        for lane in 0..4 {
            let p = 6 * lane + [4, 2, 3][(lane + layout) % 3];
            let index = |j| order.iter().position(|&n| n == j).unwrap();
            let router = index(p);
            let last = index(p - 1).max(index(p + 1));
            if last < router {
                order.swap(router, last);
            }
        }
    }
    order
}

fn install_line(
    w: &DynamicWorld,
    data: &mut Vec<u8>,
    layout: usize,
) -> Vec<(i32, i16, u64, usize)> {
    let mut sites = Vec::new();
    // Four parallel feed lines, half facing west. Vary the insertion order
    // independently of both coordinates and flow direction.
    for j in placement_order(layout) {
        let (lane, offset) = (j / 6, j % 6);
        let belt = [257, 258, 260][(layout + lane + offset / 2) % 3];
        let kind = if layout < 6 {
            if offset == 5 {
                GUN
            } else {
                belt
            }
        } else {
            let parts = match (lane + layout) % 3 {
                0 => [belt, 261, 266],
                1 => [266, belt, 261],
                _ => [belt, 266, 261],
            };
            [345, 270, parts[0], parts[1], parts[2], GUN][offset]
        };
        let x = if lane % 2 == 0 {
            5 + offset - usize::from(kind == 345)
        } else {
            34 - offset
        };
        let key = ((x as i32) << 16) | (8 + lane as i32 * 8);
        let rotation = (lane as u8 % 2) * 2;
        insert_wall_at_team(w, key, kind, 1, 320.);
        let age = next_building_generation();
        let footprint = block_footprint(w, key, kind).unwrap();
        {
            let mut t = w.tiles.get_mut(&key).unwrap();
            t.rotation = rotation;
            t.generation = age;
            t.occupied = footprint;
        }
        after_placement(w, key, &[0]);
        if kind == 345 {
            w.tiles.get_mut(&key).unwrap().inventory.push((0, 120));
        }
        sites.push((key, kind, age, j));
        data.write_i(key).unwrap();
        data.write_s(kind).unwrap();
        data.write_b(rotation).unwrap();
    }
    sites
}

fn trace(data: &mut Vec<u8>, version: SimulationVersion, layout: usize, counts: &mut [usize; 7]) {
    let (mut w, _) = test_world();
    w.game_state.simulation_version = version;
    let extra = &w.game_state.extras;
    let sites = install_line(&w, data, layout);
    extra.destruction.lock().rand.set_seed(123456);
    let mut active: [bool; SITES] =
        std::array::from_fn(|i| crate::game::content::block_stats(sites[i].1).update);
    let mut time = 240.;
    let mut deposits = if layout < 6 { 0 } else { 4 * 120 };
    let mut fired = 0;
    for tick in 0..TICKS {
        if matches!(
            tick,
            1 | 59 | 60 | 84 | 112 | 192 | 271 | 442 | 527 | 606 | 701
        ) {
            crate::network::buildings::activity::checkpoint::interrupt(&w);
        }
        let dt = [1., 0.5, 1.25, 1., 0.75][(tick / 127 + layout) % 5];
        data.write_f(dt).unwrap();
        time += dt;
        *w.game_state.simulation_time.write() = time;
        for &(key, kind, _, j) in &sites {
            let mut t = w.tiles.get_mut(&key).unwrap();
            if kind == GUN {
                t.logic_control = Some((163., 160., 1., -1));
                store::ensure(&mut t, turret(GUN).unwrap())
                    .control
                    .logic_time = 120.;
                continue;
            }
            if !is_plain_conveyor(kind) {
                continue;
            }
            t.enabled = !(435..485).contains(&tick) || j % 6 != 2;
            data.write_bool(t.enabled).unwrap();
            drop(t);
            let n = (tick + j * 2 + layout * 13) % 360;
            let feed = j % 6 == 0 && (n == 84 || (152..310).contains(&n) && n % 7 == 0);
            data.write_bool(feed).unwrap();
            if feed {
                let accepted = accept_plain_conveyor_item(&w, key, 0, None);
                deposits += usize::from(accepted);
                counts[0] += usize::from(accepted);
                data.write_bool(accepted).unwrap();
            }
        }
        crate::network::buildings::activity::simulate_active_buildings(
            &w,
            &NOOP,
            dt,
            &HashMap::new(),
        );
        let mut rounds = 0;
        for (i, &(key, kind, age, _)) in sites.iter().enumerate() {
            let slot = extra.buildings.lock().slot(key, age);
            data.write_i(slot.map_or(-1, |n| n as i32)).unwrap();
            counts[1] += usize::from(active[i] && slot.is_none());
            counts[2] += usize::from(!active[i] && slot.is_some());
            active[i] = slot.is_some();
            let t = w.tiles.get(&key).unwrap();
            if kind == GUN {
                data.write_f(t.ammo_units).unwrap();
                rounds += t.ammo_units as usize;
            } else if kind == 270 {
                data.write_f(t.transport_progress).unwrap();
            } else if !is_plain_conveyor(kind) {
                let amount = match kind {
                    345 => {
                        let left = inventory_count(&t.inventory, 0);
                        if tick + 1 == TICKS {
                            counts[0] += (120 - left) as usize;
                        }
                        left
                    }
                    261 => t.junction_items.len() as i32,
                    266 => t.stored_amount,
                    _ => unreachable!(),
                };
                data.write_i(amount).unwrap();
                rounds += amount as usize * 2;
            } else {
                let b = Belt::of(&t, &t.conveyor_items);
                floats(data, &[b.minimum, b.clog_heat]);
                data.write_b(t.conveyor_items.len() as u8).unwrap();
                for &(item, y) in t.conveyor_items.iter().rev() {
                    assert_eq!(item, 0);
                    data.write_f(y).unwrap();
                    counts[3] += 1;
                    rounds += 2;
                }
                counts[4] += usize::from(b.clog_heat > 0.5);
            }
        }
        let order = Group::ordered(&w, std::mem::take(&mut *extra.projectile_order.lock()));
        data.write_i(order.len() as i32).unwrap();
        counts[5] += order.len();
        counts[6] += usize::from(order.len() > 1);
        fired += order.len();
        assert_eq!(rounds + fired, deposits * 2, "layout={layout} tick={tick}");
        for id in order {
            let (_, shot) = w.projectiles.remove(&id).unwrap();
            let b = shot.motion.unwrap();
            floats(data, &[b.x, b.y, b.vx, b.vy]);
        }
        data.write_l(extra.destruction.lock().rand.clone().next_long())
            .unwrap();
    }
}

#[test]
fn conveyor_chains_wake_in_the_same_building_pass_that_loads_and_fires_duos() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 7];
        for layout in 0..6 {
            trace(&mut data, version, layout, &mut counts);
        }
        let previous = usize::from(version == SimulationVersion::Previous);
        assert_eq!(
            counts,
            [977, 311, 299, 150813 + previous, 4030 + previous, 981, 58]
        );
        let mut multi = [0; 7];
        for layout in 6..12 {
            trace(&mut data, version, layout, &mut multi);
        }
        assert_eq!(
            multi,
            [
                1188,
                0,
                0,
                70542 - 296 * previous,
                4708 + previous,
                1094,
                246
            ]
        );
        if let Some(dir) = std::env::var_os("OXIDE_SLEEPING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("chains-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
