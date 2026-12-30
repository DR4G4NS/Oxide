//! Native power links are tile positions. An explicit link may point at
//! any cell occupied by the other building, even on a different team.
use super::components;
use crate::{
    game::content::BLOCK_COUNT,
    network::{
        buildings::block_footprint,
        codec::Writes,
        economy::{
            power::{beam_node_spec, power_connected, prune_dead_power_links},
            power_role,
            tests::{erekir_test_world, erekir_tile},
        },
    },
};

#[test]
fn explicit_power_contacts_resolve_every_occupied_cell_and_keep_the_saved_link() {
    let world = erekir_test_world();
    let root = (4 << 16) | 12;
    let origin = (20 << 16) | 12;
    let mut bridge = erekir_tile(root, 263, 0);
    bridge.occupied.push(root);
    let mut bytes = Vec::new();
    let mut blocks = 0;
    let mut cells = 0;
    let mut connected = 0;
    let mut retained = 0;
    for block in 0..BLOCK_COUNT as i16 {
        let Some(role) = power_role(block) else {
            continue;
        };
        // Directional beam nodes perform their own scan on the building turn.
        if beam_node_spec(block).is_some() {
            continue;
        }
        blocks += 1;
        let mut peer = erekir_tile(origin, block, 0);
        peer.occupied = block_footprint(&world, origin, block).unwrap();
        bytes.write_s(block).unwrap();
        bytes.write_i(peer.occupied.len() as i32).unwrap();
        for &cell in &peer.occupied {
            world.tile_footprint.insert(cell, origin);
        }
        world.tiles.insert(origin, peer.clone());
        for &cell in &peer.occupied {
            cells += 1;
            bytes.write_i(cell).unwrap();
            bridge.power_links = vec![cell];
            let a = (bridge.clone(), power_role(bridge.block).unwrap());
            for team in [1, 2] {
                peer.team = team;
                let b = (peer.clone(), role);
                let edge = power_connected(&world, &a, &b);
                let ordered = [a.clone(), b];
                assert_eq!(components(&world, &ordered).len() == 1, edge);
                let [x, y] = ordered;
                assert_eq!(components(&world, &[y, x]).len() == 1, edge);
                connected += usize::from(edge);
                bytes.write_bool(edge).unwrap();
            }
            world.tiles.insert(root, bridge.clone());
            prune_dead_power_links(&world);
            let raw = world.tiles.get(&root).unwrap().power_links.clone();
            retained += usize::from(raw == [cell]);
            bytes.write_i(raw.first().copied().unwrap_or(-1)).unwrap();
        }
        world.tiles.remove(&origin);
        for cell in peer.occupied {
            world.tile_footprint.remove(&cell);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_GRID_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("power-contacts.bin"),
            bytes,
        )
        .unwrap();
    }
    assert_eq!(
        (blocks, cells, connected, retained),
        (127, 1245, 1245, 1245)
    );
}
