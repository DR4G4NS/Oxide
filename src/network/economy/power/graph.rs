//! Construct the sparse power graph from occupied cells and laser links.
//! Preserve vertex order when visiting neighbors. The order affects the
//! floating-point sum of each bank and the power available on the next tick.
use super::{economy_is_power_node, power_connected, DynamicTile, DynamicWorld, PowerRole};
use std::collections::HashMap;

type Vertex = (DynamicTile, PowerRole);

pub(super) fn components(world: &DynamicWorld, vertices: &[Vertex]) -> Vec<Vec<usize>> {
    let mut origins = HashMap::with_capacity(vertices.len());
    let mut cells = HashMap::<i32, Vec<usize>>::with_capacity(vertices.len());
    for (i, (tile, _)) in vertices.iter().enumerate() {
        origins.insert(tile.position, i);
        for &cell in &tile.occupied {
            cells.entry(cell).or_default().push(i);
        }
    }
    let mut edges = vec![Vec::new(); vertices.len()];
    for (i, (tile, role)) in vertices.iter().enumerate() {
        let mut connect = |j: usize| {
            if i != j {
                edges[i].push(j);
                edges[j].push(i);
            }
        };
        // A full node may only be listed by the consumer. Follow links in
        // both directions, leaving stale beam links to power_connected.
        for target in &tile.power_links {
            if let Some(&other) = origins.get(target) {
                connect(other);
            }
        }
        // Every touching pair of cells has one east or north edge. Keep
        // signed-coordinate extremes separate, including negative cells.
        for &cell in &tile.occupied {
            let x = (cell >> 16) as i16;
            let y = cell as i16;
            let east = x
                .checked_add(1)
                .map(|x| (i32::from(x) << 16) | (cell & 0xffff));
            let north = y
                .checked_add(1)
                .map(|y| (cell & !0xffff) | i32::from(y as u16));
            for offset in [east, north].into_iter().flatten() {
                if let Some(adjacent) = cells.get(&offset) {
                    for &j in adjacent {
                        connect(j);
                    }
                }
            }
        }
        // PowerNode laser range is only used at placement. Preserve the
        // generic range rule for roles with a live radius.
        if role.node_range > 0. && !economy_is_power_node(tile.block) {
            for j in 0..vertices.len() {
                connect(j);
            }
        }
    }
    for neighbors in &mut edges {
        neighbors.sort_unstable();
        neighbors.dedup();
    }
    let mut visited = vec![false; vertices.len()];
    let mut result = Vec::new();
    let mut stack = Vec::new();
    for start in 0..vertices.len() {
        if visited[start] {
            continue;
        }
        let mut component = Vec::new();
        visited[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            component.push(i);
            for &j in &edges[i] {
                if !visited[j] && power_connected(world, &vertices[i], &vertices[j]) {
                    visited[j] = true;
                    stack.push(j);
                }
            }
        }
        result.push(component);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::economy::{
        power_role,
        tests::{erekir_test_world, erekir_tile},
    };
    fn exhaustive(world: &DynamicWorld, vertices: &[Vertex]) -> Vec<Vec<usize>> {
        let mut seen = vec![false; vertices.len()];
        let mut result = Vec::new();
        for (start, _) in vertices.iter().enumerate() {
            if seen[start] {
                continue;
            }
            let mut component = Vec::new();
            let mut stack = vec![start];
            seen[start] = true;
            while let Some(i) = stack.pop() {
                component.push(i);
                for (j, v) in vertices.iter().enumerate() {
                    if !seen[j] && power_connected(world, &vertices[i], v) {
                        stack.push(j);
                        seen[j] = true;
                    }
                }
            }
            result.push(component);
        }
        result
    }

    #[test]
    fn indexed_components_preserve_exhaustive_traversal_with_asymmetric_links_and_multiblocks() {
        let world = erekir_test_world();
        let mut seed = 0x7a5031_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 8
        };
        let all: Vec<_> = (0..crate::game::content::BLOCK_COUNT as i16)
            .filter_map(|id| power_role(id).map(|role| (id, role)))
            .collect();
        let pos = |x: i32, y: i32| (x << 16) | (y & 0xffff);
        for n in 0..96 {
            let mut vertices = Vec::new();
            for row in 0..6 {
                for col in 0..12 {
                    let x = col * 2 - 12;
                    let y = row * 2 - 6;
                    let (block, mut role) = all[next() as usize % all.len()];
                    if next() % 60 == 0 {
                        role.node_range = 80.;
                    }
                    let mut t = erekir_tile(pos(x, y), block, 0);
                    t.team = (next() % 3) as u8;
                    for dx in 0..=(next() % 2) as i32 {
                        for dy in 0..=(next() % 2) as i32 {
                            t.occupied.push(pos(x + dx, y + dy));
                        }
                    }
                    vertices.push((t, role));
                }
            }
            for k in 0..vertices.len() {
                let j = next() as usize % vertices.len();
                if next() % 4 != 0 {
                    let linked = vertices[j].0.position;
                    vertices[k].0.power_links.extend([linked, linked, 1234567]);
                }
                vertices.swap(j, k);
            }
            assert_eq!(
                components(&world, &vertices),
                exhaustive(&world, &vertices),
                "layout {n}"
            );
        }
    }

    #[test]
    fn power_connections_for_every_initialized_pair_include_idle_consumers() {
        use crate::network::codec::Writes;
        let world = erekir_test_world();
        let mut types = Vec::new();
        for block in 0..crate::game::content::BLOCK_COUNT as i16 {
            let role = power_role(block);
            assert_eq!(
                role.is_some(),
                crate::game::content::block_stats(block).has_power,
                "block {block}"
            );
            if let Some(role) = role {
                types.push((block, role));
            }
        }
        assert_eq!(types.len(), 129);
        let mut bytes = Vec::new();
        bytes.write_i(types.len() as i32).unwrap();
        for &(block, _) in &types {
            bytes.write_s(block).unwrap();
        }
        let mut connected = 0;
        for &(left, base_l) in &types {
            for &(right, base_r) in &types {
                for mode in 0..5 {
                    let mut a = erekir_tile(12 << 16 | 12, left, 0);
                    let mut b = erekir_tile(13 << 16 | 12, right, 0);
                    a.occupied.push(a.position);
                    b.occupied.push(b.position);
                    if mode == 2 {
                        b.position = 16 << 16 | 12;
                        b.occupied[0] = b.position;
                    }
                    if mode == 4 {
                        b.team = 2;
                    }
                    if mode >= 3 {
                        a.power_links.push(b.position);
                        b.power_links.push(a.position);
                    }
                    let (mut l, mut r) = (base_l, base_r);
                    if mode == 1 {
                        a.enabled = false;
                        b.enabled = false;
                        l.demand = 0.;
                        r.demand = 0.;
                    }
                    let link = power_connected(&world, &(a, l), &(b, r));
                    connected += usize::from(link);
                    bytes.write_bool(link).unwrap();
                }
            }
        }
        assert_eq!(bytes.len(), 4 + 258 + 83205);
        assert_eq!(connected, 29115);
        if let Ok(dir) = std::env::var("OXIDE_GRID_FIXTURES") {
            std::fs::write(format!("{dir}/power-grid.bin"), bytes).unwrap();
        }
    }
}
