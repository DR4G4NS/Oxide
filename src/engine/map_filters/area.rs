//! Neighbourhood filters read a frozen layer except for mirrors and
//! paths, which observe earlier changes in tile iteration order.
use super::{block_pathing, clamp_index, is_core, kind, noise::Noise, Filter, Layers, NetworkMap};

pub(super) fn mirror(map: &mut NetworkMap, angle: i32, rotate: bool, axes: [f32; 2], layers: bool) {
    let w = usize::from(map.width);
    let width = f32::from(map.width) - 1.;
    let height = f32::from(map.height) - 1.;
    let pivot = [
        axes[0].clamp(0., 1.) * width,
        axes[1].clamp(0., 1.) * height,
    ];
    let theta = f64::from((angle.wrapping_sub(90) as f32) * (std::f32::consts::PI / 180.));
    let (sin, cos) = theta.sin_cos();
    let x0 = pivot[0] + cos as f32;
    let y0 = pivot[1] + sin as f32;
    let dx = (pivot[0] - cos as f32) - x0;
    let dy = (pivot[1] - sin as f32) - y0;
    let norm = dx * dx + dy * dy;
    let a = (dx * dx - dy * dy) / norm;
    let b = 2. * dx * dy / norm;
    let mut extra = vec![[0; 6]; map.blocks.len()];
    for &(i, v) in &map.tile_extras {
        extra[i] = v;
    }
    for i in 0..map.blocks.len() {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let mut cell = Layers::read(map, i);
        if dx * (y - y0) <= dy * (x - x0) {
            let (u, v) = if rotate || (width != height && angle % 90 != 0) {
                (width - x, height - y)
            } else {
                (
                    a * (x - x0) + b * (y - y0) + x0,
                    b * (x - x0) - a * (y - y0) + y0,
                )
            };
            let j = clamp_index(map, u as i32, v as i32);
            cell = Layers::read(map, j);
            map.tile_data[i] = map.tile_data[j];
            extra[i] = extra[j];
        }
        if layers {
            cell.write(map, i);
        }
    }
    map.tile_extras = extra
        .into_iter()
        .enumerate()
        .filter(|(_, v)| *v != [0; 6])
        .collect();
}

fn disc(radius: i32) -> Vec<(i32, i32)> {
    (-radius..=radius)
        .flat_map(|x| {
            (-radius..=radius)
                .filter(move |&y| x * x + y * y <= radius * radius)
                .map(move |y| (x, y))
        })
        .collect()
}

fn quantile(samples: &mut [i16], p: f32) -> i16 {
    let rank = ((samples.len() as f32 * p) as usize).min(samples.len() - 1);
    *samples.select_nth_unstable(rank).1
}

pub(super) fn buffered(map: &mut NetworkMap, filter: &Filter, seed: i32) {
    let w = usize::from(map.width);
    let offsets = disc(match *filter {
        Filter::Blend { radius, .. } | Filter::Median { radius, .. } => radius,
        _ => 0,
    });
    let mut result = Vec::with_capacity(map.blocks.len());
    let mut first = Vec::with_capacity(offsets.len());
    let mut second = Vec::with_capacity(offsets.len());
    for i in 0..map.blocks.len() {
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        let mut cell = Layers::read(map, i);
        let mut nearby = offsets
            .iter()
            .map(|&(a, b)| Layers::read(map, clamp_index(map, x + a, y + b)));
        match *filter {
            Filter::Blend {
                block,
                floor,
                ignore,
                ..
            } => {
                let surface = kind(floor).floor;
                if block != 0
                    && cell.floor != block
                    && cell.floor != ignore
                    && (surface || (cell.block != block && cell.block != ignore))
                    && nearby.any(|n| n.has(block))
                {
                    if surface {
                        cell.floor = floor;
                    } else {
                        cell.block = floor;
                    }
                }
            }
            Filter::Median {
                ores, percentile, ..
            } => {
                if !ores || cell.overlay != 1 {
                    first.clear();
                    second.clear();
                    for n in nearby {
                        if ores {
                            if n.overlay != 1 {
                                first.push(n.overlay);
                            }
                        } else {
                            first.push(n.floor);
                            second.push(n.block);
                        }
                    }
                    if ores {
                        cell.overlay = quantile(&mut first, percentile);
                    } else {
                        cell.floor = quantile(&mut first, percentile);
                        cell.block = quantile(&mut second, percentile);
                    }
                }
            }
            Filter::Distort { scale, magnitude } => {
                let noise = Noise {
                    scale,
                    octaves: 1.,
                    falloff: 0.,
                    threshold: 0.,
                    tilt: 0.,
                };
                let offset = |axis: i32, band| {
                    (axis as f32 + noise.sample(seed + band, x as f32, y as f32) * magnitude
                        - magnitude / 2.) as i32
                };
                cell = Layers::read(map, clamp_index(map, offset(x, 0), offset(y, 1)));
            }
            _ => unreachable!(),
        }
        result.push(cell);
    }
    for (i, cell) in result.into_iter().enumerate() {
        cell.write(map, i);
    }
}

pub(super) fn paths(map: &mut NetworkMap, opponent: u8, radius: i32, block: i16) {
    use crate::game::{astar::route, content::building_check_solid};
    let w = usize::from(map.width);
    let h = usize::from(map.height);
    let mut starts = vec![];
    for b in map
        .buildings
        .iter()
        .filter(|b| b.team != opponent && is_core(b.block))
    {
        let size = i32::from(super::block_placement(b.block).size);
        let first = -(size - 1) / 2;
        for y in first..first + size {
            for x in first..first + size {
                starts.push(clamp_index(
                    map,
                    (b.position >> 16) + x,
                    i32::from(b.position as u16) + y,
                ));
            }
        }
    }
    starts.sort_unstable();
    starts.dedup();
    let exits: Vec<_> = map
        .overlays
        .iter()
        .enumerate()
        .filter_map(|(i, &id)| (id == 1).then_some(i))
        .collect();
    let offsets = disc(radius);
    for origin in starts {
        for &exit in &exits {
            let path = route(w, h, origin, exit, |i| {
                let ground = kind(map.floors[i]);
                let solid = ground.solid
                    || kind(map.blocks[i]).solid
                    || building_check_solid(map.blocks[i], false);
                (!ground.deep).then_some(if solid { 100. } else { 1. })
            });
            for i in path {
                for &(a, b) in &offsets {
                    if a * a + b * b >= radius * radius {
                        continue;
                    }
                    let j = clamp_index(map, (i % w) as i32 + a, (i / w) as i32 + b);
                    if !block_pathing(map.blocks[j]).synthetic && !block_pathing(block).synthetic {
                        map.blocks[j] = block;
                    }
                }
            }
        }
    }
}
