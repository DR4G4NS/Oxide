use super::*;
use crate::game::content::{block_pathing, block_size, is_core};

const N: usize = 40;

fn scenario(data: &mut Vec<u8>, scenario: usize) -> (usize, usize) {
    let mut world = Field {
        width: N,
        height: N,
        cells: Vec::with_capacity(N * N),
        structures: vec![],
    };
    for y in 0..N {
        for x in 0..N {
            let barrier = scenario % 3 != 0 && x == 17 && (y + scenario) % 11 != 0;
            let floor = if scenario % 4 >= 2 && y == 20 && x < 30 {
                21
            } else {
                33
            };
            let spawn = (scenario != 0 && x == 2 && y == 2 + scenario % 9)
                || (scenario % 2 == 1 && x == 2 && y == 34);
            let block = if barrier { 80 } else { 0 };
            data.extend_from_slice(&[block as u8, floor as u8, u8::from(spawn)]);
            world
                .cells
                .push(Cell::from_tiles(block, floor, i16::from(spawn)));
        }
    }
    let mut positions = Vec::new();
    let mut place = |x: usize, y: usize, block: i16, team: u8, health: f32| {
        let id = world.structures.len();
        let size = block_size(block) as usize;
        let offset = (size - 1) / 2;
        let core = is_core(block);
        let p = ((x << 16) | y) as i32;
        positions.push(p);
        data.extend_from_slice(&p.to_be_bytes());
        data.extend_from_slice(&block.to_be_bytes());
        data.push(team);
        data.extend_from_slice(&health.to_be_bytes());
        world.structures.push(Structure {
            health,
            area: (size * size) as f32,
            allied: team == 1,
            core,
        });
        for v in y - offset..y - offset + size {
            for u in x - offset..x - offset + size {
                let cell = &mut world.cells[v * N + u];
                assert!(!cell.wall && cell.structure.is_none());
                cell.structure = Some(id);
                cell.source |= team == 2 && core;
            }
        }
    };
    place(35, 35, 339, 1, 1100.);
    if scenario % 4 == 3 {
        place(36, 3, 339, 2, 1100.);
    }
    for x in (5..33).step_by(3).filter(|x| *x != 17) {
        for y in (4..34).step_by(3) {
            let hash = (x * 17 + y * 13 + scenario * 23 + x * y * scenario) % 149;
            let block = [216, 217, 257, 266, 349][hash % 5];
            let team = if hash % 11 == 1 { 0 } else { 1 };
            let health = [2., 13., 20., 33., 100., 189., 240.][hash % 7];
            place(x, y, block, team, health);
        }
    }
    data.extend_from_slice(&(-1i32).to_be_bytes());
    let mut removed = world.defeat(35 * N + 35);
    assert!(removed.iter().any(|&id| world.structures[id].core));
    removed.retain(|&id| !world.structures[id].core);
    data.extend_from_slice(&(removed.len() as i32).to_be_bytes());
    for &id in removed.iter().rev() {
        data.extend_from_slice(&positions[id].to_be_bytes());
    }
    for b in &world.structures {
        data.extend_from_slice(&b.health.to_be_bytes());
    }
    (positions.len(), removed.len())
}

#[test]
fn sector_loss_tracks_defense_corridors_damage_and_blueprint_order() {
    let mut data = vec![];
    for id in 0..447 {
        data.push(u8::from(block_pathing(id).is_static));
    }
    let mut totals = (0, 0);
    for scenario_id in 0..32 {
        let (sites, removed) = scenario(&mut data, scenario_id);
        if scenario_id == 0 {
            assert_eq!(removed, 0);
        }
        totals.0 += sites;
        totals.1 += removed;
    }
    assert!(totals.1 > 500 && totals.1 < totals.0);
    eprintln!("ruins {totals:?}");
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("ruins.bin"), data).unwrap();
    }
}
