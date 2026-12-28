use super::*;
use std::io::{BufWriter, Write};

fn put(out: &mut impl Write, n: i32) {
    out.write_all(&n.to_be_bytes()).unwrap();
}

#[test]
fn numbered_sector_geography_matches_projection_darkness_and_terrain_passes() {
    assert_eq!(REGIONS.iter().flatten().count(), 194);
    let root = std::env::var_os("OXIDE_GEOGRAPHY_FIXTURES");
    let mut data = Vec::new();
    for area in REGIONS.iter().flatten() {
        let landscape = Landscape::new(area, 0);
        assert!((334..=440).contains(&area.size));
        assert!(matches!(area.sides, 5 | 6));
        assert_eq!(area.rim(area.size / 2, area.size / 2), 0);
        assert!(crate::game::campaign::preset(&format!("serpulo-{}", area.id)).is_none());
        put(&mut data, area.id.into());
        put(&mut data, area.size);
        put(&mut data, area.threat.to_bits() as i32);
        for j in 0..13 {
            for i in 0..13 {
                let (x, y) = ((area.size - 1) * i / 12, (area.size - 1) * j / 12);
                let p = area.project(x as f32 / area.size as f32, y as f32 / area.size as f32);
                let tile = landscape.surface_tile(p);
                for u in p {
                    put(&mut data, u.to_bits() as i32);
                }
                put(&mut data, area.darkness(x, y));
                put(
                    &mut data,
                    i32::from(tile.floor) << 16 | i32::from(tile.block),
                );
                put(
                    &mut data,
                    landscape.noise(x as f32, y as f32, 3, 0.56, 11.).to_bits() as i32,
                );
            }
        }
    }
    if let Some(dir) = root {
        let path = std::path::Path::new(&dir);
        let mut out = BufWriter::new(std::fs::File::create(path.join("geography.bin")).unwrap());
        out.write_all(&data).unwrap();
        for id in [1, 12, 32, 93, 152, 153] {
            let mut field = Landscape::new(region(id).unwrap(), 0);
            let mut snapshot = |world: &Landscape| {
                for (i, t) in world.tiles.iter().enumerate() {
                    let (x, y) = world.point(i);
                    put(&mut out, (i32::from(t.floor) << 16) | i32::from(t.block));
                    if t.floor < 0 {
                        panic!("missing floor at {x},{y}");
                    }
                }
            };
            field.initial();
            snapshot(&field);
            field.smooth(4);
            snapshot(&field);
            field.distort(10., 12.);
            snapshot(&field);
            for i in 0..field.tiles.len() {
                let (x, y) = field.point(i);
                put(&mut out, field.area.darkness(x, y));
            }
        }
        out.flush().unwrap();
    }
}

fn snapshot(out: &mut impl Write, field: &Landscape) {
    let (lo, hi) = field.random.state();
    out.write_all(&lo.to_be_bytes()).unwrap();
    out.write_all(&hi.to_be_bytes()).unwrap();
    for t in &field.tiles {
        put(
            out,
            i32::from(t.floor) << 20 | i32::from(t.block) << 10 | i32::from(t.ore),
        );
    }
}

#[test]
fn room_layouts_and_resources_follow_the_sector_seed() {
    // Pin the carve/fill direction and sector 218's thorium exclusion even
    // in the short suite that doesn't need the full landscape archives.
    let mut caves = Landscape::new(region(218).unwrap(), 0);
    assert!(!caves.composition().iter().any(|(id, _)| *id == 172));
    caves.tiles.fill(Tile {
        floor: 33,
        block: 80,
        ore: 0,
    });
    for (x, y) in [(4, 5), (5, 5), (5, 6), (6, 7)] {
        let i = caves.index(x, y);
        caves.tiles[i].block = 0;
    }
    caves.close_caves((4, 5));
    assert_eq!(caves.at(5, 6).block, 0);
    assert_eq!(caves.at(6, 7).block, 80);
    let Some(dir) = std::env::var_os("OXIDE_LANDSCAPE_FIXTURES") else {
        return;
    };
    let mut out = BufWriter::new(
        std::fs::File::create(std::path::Path::new(&dir).join("landscape.bin")).unwrap(),
    );
    for id in [1, 12, 32, 93, 152, 153, 218] {
        let mut field = Landscape::new(region(id).unwrap(), 0);
        let (layout, _) = field.shape(|landscape| snapshot(&mut out, landscape));
        assert!(!layout.enemies.is_empty());
        assert_eq!(layout.naval, matches!(id, 1 | 32));
        assert!(field.tiles.iter().any(|t| t.ore == 167));
        if id == 218 {
            assert!(field.tiles.iter().all(|t| t.ore != 172));
        }
    }
    out.flush().unwrap();
}
