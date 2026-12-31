//! A ring can stay connected after the first cut. Each further cut
//! reflows both sides and can move charge before the next building turn.
use super::{
    battery_status, erekir_test_world, place, read_battery, snapshot, update_power_network,
    DynamicWorld, Writes,
};
use crate::network::{
    buildings::power,
    economy::{grid_order, power_graph_components, power_role_vertices},
};

fn toggle(w: &DynamicWorld, a: i32, b: i32, data: &mut Vec<u8>) {
    let mut command = vec![1];
    command.write_i(b).unwrap();
    assert!(power::apply_configuration(w, a, &command));
    data.write_i(a).unwrap();
    data.write_i(b).unwrap();
}

fn replace(w: &DynamicWorld, position: i32, data: &mut Vec<u8>) {
    let mut tile = w.tiles.get(&position).unwrap().clone();
    data.write_i(position).unwrap();
    data.write_i(tile.power_links.len() as i32).unwrap();
    for &p in &tile.power_links {
        data.write_i(p).unwrap();
    }
    tile.power_links.reverse();
    let request = power::node_config(&tile);
    assert!(power::apply_configuration(w, position, &request));
    assert_eq!(
        w.tiles.get(&position).unwrap().power_links,
        tile.power_links
    );
}

fn levels(w: &DynamicWorld, banks: &[i32], data: &mut Vec<u8>) {
    for p in banks {
        data.write_f(battery_status(&w.tiles.get(p).unwrap()))
            .unwrap();
    }
}

fn graphs(w: &DynamicWorld, data: &mut Vec<u8>) {
    let tiles = power_role_vertices(w);
    let groups = power_graph_components(w, &tiles);
    assert_eq!(tiles.len(), 17);
    let n = groups.iter().max().unwrap() + 1;
    data.write_i(n as i32).unwrap();
    for group in 0..n {
        let peers = tiles
            .iter()
            .zip(&groups)
            .filter_map(|((tile, _), &g)| (g == group).then_some(tile.position))
            .collect::<Vec<_>>();
        data.write_i(peers.len() as i32).unwrap();
        for p in peers {
            data.write_i(p).unwrap();
        }
    }
}

#[test]
fn live_cable_changes_keep_the_first_graph_and_reflow_both_sides() {
    let mut data = vec![];
    for case in 0..8usize {
        let w = erekir_test_world();
        let pack = |x: i32, y: i32| (x << 16) | y;
        let mut nodes = Vec::new();
        let mut banks = Vec::new();
        let mut sites = Vec::new();
        let corners = [(10, 10), (21, 10), (21, 21), (10, 21)];
        for (x, y) in corners {
            let node = pack(x, y);
            nodes.push(node);
            sites.push((node, 303));
            for (dx, dy, id) in [(4, 0, 306), (-4, 0, 306), (0, 4, 307)] {
                let p = pack(x + dx, y + dy);
                sites.push((p, id));
                banks.push(p);
            }
        }
        let (x, y) = corners[case % 4];
        let source = pack(if x == 10 { 3 } else { 29 }, if y == 10 { 3 } else { 29 });
        sites.push((source, 410));
        for (i, &(p, id)) in sites.iter().enumerate() {
            place(&w, p, id, 100 - i as u64);
            data.write_i(p).unwrap();
            data.write_s(id).unwrap();
        }
        grid_order::initialize(&w);
        for (i, &p) in banks.iter().enumerate() {
            toggle(&w, nodes[i / 3], p, &mut data);
        }
        toggle(&w, nodes[case % 4], source, &mut data);
        for step in 0..480usize {
            for (j, &p) in banks.iter().enumerate() {
                let level = ((step * 13 + j * 23 + case * 19) % 1013) as f32 / 1013.;
                read_battery(&mut w.tiles.get_mut(&p).unwrap(), level);
                data.write_f(level).unwrap();
            }
            if step % 15 == 0 {
                let edges = [
                    (0, 1),
                    (2, 3),
                    (1, 2),
                    (0, 3),
                    (1, 2),
                    (3, 0),
                    (0, 1),
                    (2, 3),
                ];
                let (mut a, mut b) = edges[step / 15 % 8];
                if case >= 4 {
                    std::mem::swap(&mut a, &mut b);
                }
                toggle(&w, nodes[a], nodes[b], &mut data);
                levels(&w, &banks, &mut data);
                graphs(&w, &mut data);
            }
            if step % 30 == 14 {
                // Replace exactly the same links in reverse order.
                let key = nodes[(case + step / 30) % nodes.len()];
                replace(&w, key, &mut data);
                levels(&w, &banks, &mut data);
                graphs(&w, &mut data);
            }
            let dt = [1., 0.25, 1.5, 0.5, 2., 0.75, 1.25][step % 7];
            data.write_f(dt).unwrap();
            let power = update_power_network(&w, dt);
            levels(&w, &banks, &mut data);
            if step % 120 == 119 {
                snapshot(&w, banks[0], &power, &mut data);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_GRID_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("grid-links.bin"), data).unwrap();
    }
}
