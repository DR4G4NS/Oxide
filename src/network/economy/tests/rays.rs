//! Begin with a native map's power topology, before the first beam scan.
//! Proximity and explicit manual connections precede the first update.
use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    game::content::block_health,
    network::{
        buildings::{
            construction::{block_footprint, rebuild_footprints},
            power,
        },
        codec::Writes,
        economy::{power_component_at, refresh_beam_power_links},
        world::{stamp_new_building, DynamicTile, DynamicWorld},
    },
};

mod auto;
mod links;
mod turns;

const CENTER: i32 = 19 << 16 | 19;
const EAST: i32 = 1 << 16;
const DIR: [i32; 4] = [EAST, 1, -EAST, -1];
const NODE: i32 = 22 << 16 | 23;

fn place(w: &DynamicWorld, pos: i32, block: i16, team: u8) {
    let mut tile = erekir_tile(pos, block, 0);
    tile.health = block_health(block);
    tile.team = team;
    tile.occupied = block_footprint(w, pos, block).unwrap();
    stamp_new_building(w, &mut tile);
    w.tiles.insert(pos, tile);
}

fn layout(data: &mut Vec<u8>, block: i16, mode: u8) {
    let w = erekir_test_world();
    let mut devices = vec![(CENTER, block)];
    for (i, offset) in DIR.iter().enumerate() {
        let receiver = match (mode, i) {
            (2, 0) => 317,
            (3 | 4, _) => 198,
            _ => 306,
        };
        devices.push((CENTER + offset * 8, receiver));
    }
    if matches!(mode, 1 | 4) {
        devices.push((NODE, 303));
    }
    if mode == 2 {
        devices.push((CENTER + 15 * EAST, 306));
    }
    data.push(mode);
    data.push(devices.len() as u8);
    for &(pos, id) in &devices {
        data.write_i(pos).unwrap();
        data.write_s(id).unwrap();
        place(&w, pos, id, 1);
    }
    rebuild_footprints(&w);
    if matches!(mode, 1 | 4) {
        for target in [CENTER, CENTER + EAST * 8] {
            let mut config = vec![1];
            config.write_i(target).unwrap();
            assert!(power::apply_configuration(&w, NODE, &config));
        }
    }
    for tick in 1..=480 {
        let step = (tick - 1) / 15;
        if (tick - 1) % 15 == 0 {
            let pos = CENTER + 4 * DIR[step % 4];
            let (id, team) = [
                (220, 1),
                (0, 0),
                (216, 1),
                (0, 0),
                (313, 2),
                (0, 0),
                (306, 1),
                (0, 0),
            ][step / 4];
            w.tiles.remove(&pos);
            if id > 0 {
                place(&w, pos, id, team);
            }
            data.write_i(pos).unwrap();
            data.write_s(id).unwrap();
            data.push(team);
        }
        refresh_beam_power_links(&w);
        let graph = power_component_at(&w, CENTER).unwrap();
        for &(p, _) in &devices {
            let t = w.tiles.get(&p).unwrap();
            data.write_bool(graph.members.contains(&p)).unwrap();
            data.push(u8::try_from(t.power_links.len()).unwrap());
            for &link in &t.power_links {
                data.write_i(link).unwrap();
            }
        }
        if tick % 120 == 0 {
            record(data, &w, CENTER, tick as i32);
            let beam = w.tiles.get(&CENTER).unwrap().clone();
            let copy: DynamicTile =
                serde_json::from_slice(&serde_json::to_vec(&beam).unwrap()).unwrap();
            w.tiles.insert(CENTER, copy);
        }
    }
}

#[test]
fn power_rays_preserve_independent_links_when_an_obstacle_changes() {
    let mut data = Vec::new();
    for source in [317, 318] {
        for layout_id in 0..5 {
            layout(&mut data, source, layout_id);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("power-rays.bin"), data).unwrap();
    }
}
