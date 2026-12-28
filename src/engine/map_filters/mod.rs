//! Apply the map's ordered editor filters on fresh generation. Decoding
//! a native save or a network template alone must not roll a new map.
mod area;
pub(crate) mod noise;
mod recipe;
#[cfg(test)]
mod tests;

use super::{arc_rand::ArcRand, world_stream::NetworkMap};
use crate::game::content::{block_pathing, block_placement, is_core};
use recipe::Filter;
use std::sync::LazyLock;

#[derive(Clone, Copy, Default)]
struct TileKind {
    floor: bool,
    overlay: bool,
    ore: bool,
    surface: bool,
    needs_surface: bool,
    deep: bool,
    solid: bool,
    decoration: i16,
    default_ore: bool,
    threshold: f32,
    scale: f32,
}

static TERRAIN: LazyLock<Vec<TileKind>> = LazyLock::new(|| {
    include_str!("terrain.tsv")
        .lines()
        .skip(1)
        .enumerate()
        .map(|(i, line)| {
            let fields: Vec<_> = line.split_ascii_whitespace().collect();
            assert_eq!(fields[0].parse::<usize>().unwrap(), i);
            TileKind {
                floor: fields[1] == "true",
                overlay: fields[2] == "true",
                ore: fields[3] == "true",
                surface: fields[4] == "true",
                needs_surface: fields[5] == "true",
                deep: fields[6] == "true",
                solid: fields[7] == "true",
                decoration: fields[8].parse().unwrap(),
                default_ore: fields[9] == "true",
                threshold: fields[10].parse().unwrap(),
                scale: fields[11].parse().unwrap(),
            }
        })
        .collect()
});

fn kind(id: i16) -> TileKind {
    TERRAIN.get(id as usize).copied().unwrap_or_default()
}

pub(super) fn chance(seed: i32, x: i32, y: i32) -> f32 {
    let packed = (i64::from(x) << 32) | i64::from(y.wrapping_add(seed) as u32);
    ArcRand::new(packed.wrapping_mul(99_999)).next_float()
}

fn clamp_index(map: &NetworkMap, x: i32, y: i32) -> usize {
    let x = x.clamp(0, i32::from(map.width) - 1);
    let y = y.clamp(0, i32::from(map.height) - 1);
    y as usize * usize::from(map.width) + x as usize
}

#[derive(Clone, Copy)]
struct Layers {
    floor: i16,
    overlay: i16,
    block: i16,
}

impl Layers {
    fn read(map: &NetworkMap, i: usize) -> Self {
        Self {
            floor: map.floors[i],
            overlay: map.overlays[i],
            block: map.blocks[i],
        }
    }

    fn has(self, block: i16) -> bool {
        self.floor == block || self.overlay == block || self.block == block
    }

    fn write(self, map: &mut NetworkMap, i: usize) {
        let floor = kind(self.floor);
        if floor.floor {
            map.floors[i] = self.floor;
            let ore = kind(self.overlay);
            map.overlays[i] = if !floor.surface && ore.ore && ore.needs_surface {
                0
            } else {
                self.overlay
            };
        }
        if self.block != map.blocks[i]
            && !block_pathing(map.blocks[i]).synthetic
            && !block_pathing(self.block).synthetic
        {
            map.blocks[i] = self.block;
        }
    }
}

fn clean_ores(map: &mut NetworkMap) {
    for (floor, overlay) in map.floors.iter().zip(&mut map.overlays) {
        if *overlay != 0 && !kind(*floor).surface {
            let ore = kind(*overlay);
            if ore.ore && ore.needs_surface {
                *overlay = 0;
            }
        }
    }
}

fn limit(map: &mut NetworkMap, rng: &mut ArcRand, team: u8, cores: bool, count: usize) {
    let w = usize::from(map.width);
    let mut candidates: Vec<_> = if cores {
        map.buildings
            .iter()
            .filter(|b| b.team == team && is_core(b.block))
            .map(|b| (b.position as u16 as usize) * w + ((b.position as u32 >> 16) as usize))
            .collect()
    } else {
        map.overlays
            .iter()
            .enumerate()
            .filter_map(|(i, id)| (*id == 1).then_some(i))
            .collect()
    };
    // IntSeq.shuffle consumes a draw even for the final singleton.
    for i in (0..candidates.len()).rev() {
        candidates.swap(i, rng.below(i as u32 + 1) as usize);
    }
    for &i in candidates.iter().skip(count) {
        if !cores {
            map.overlays[i] = 0;
            continue;
        }
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        let size = i32::from(block_placement(map.blocks[i]).size);
        let start = -(size - 1) / 2;
        for dy in start..start + size {
            for dx in start..start + size {
                let j = clamp_index(map, x + dx, y + dy);
                map.blocks[j] = 0;
                map.block_centers[j] = true;
            }
        }
        map.buildings.retain(|b| b.position != ((x << 16) | y));
    }
}

fn paint(map: &mut NetworkMap, filter: &Filter, seed: i32) {
    let width = usize::from(map.width);
    for i in 0..map.blocks.len() {
        let (x, y) = ((i % width) as f32, (i / width) as f32);
        let mut cell = Layers::read(map, i);
        let target_matches = |id| id == 0 || id == cell.floor || id == cell.block;
        match *filter {
            Filter::Ore { target, ore, noise } => {
                if cell.overlay != 1
                    && (target == 0 || cell.floor == target || cell.overlay == target)
                    && kind(cell.floor).surface
                    && noise.sample(seed, x, y) > noise.threshold
                {
                    cell.overlay = ore;
                }
            }
            Filter::Paint {
                floor,
                block,
                target,
                noise,
            } => {
                if target_matches(target) && noise.sample(seed, x, y) > noise.threshold {
                    if floor != 0 {
                        cell.floor = floor;
                    }
                    if block != 0 && cell.block != 0 {
                        cell.block = block;
                    }
                }
            }
            Filter::River {
                floor,
                second,
                block,
                target,
                threshold,
                noise,
            } => {
                if target_matches(target) {
                    let height = noise::ridges(
                        seed + 1,
                        [x.into(), y.into(), 0.],
                        noise.octaves as u32,
                        noise.falloff.into(),
                        noise.scale.recip(),
                    );
                    if height >= noise.threshold {
                        if floor != 0 {
                            cell.floor = floor;
                        }
                        if height >= threshold && second != 0 {
                            cell.floor = second;
                        }
                        if block != 0 && kind(cell.block).solid {
                            cell.block = block;
                        }
                    }
                }
            }
            Filter::Terrain {
                floor,
                block,
                magnitude,
                circle,
                noise,
            } => {
                if floor != 0 {
                    cell.floor = floor;
                }
                let u = x / f32::from(map.width) - 0.5;
                let v = y / f32::from(map.height) - 0.5;
                if noise.sample(seed, x, y) * magnitude + (u * u + v * v).sqrt() * circle
                    >= noise.threshold
                {
                    cell.block = block;
                }
            }
            Filter::Clear {
                target,
                replace,
                ignore,
            } => {
                if (ignore == 0 || !cell.has(ignore))
                    && (cell.floor == target
                        || cell.block == target
                        || (kind(target).overlay && cell.overlay == target))
                {
                    if replace == 0 {
                        if cell.overlay == target {
                            cell.overlay = 0;
                        } else {
                            cell.block = 0;
                        }
                    } else if kind(replace).overlay {
                        cell.overlay = replace;
                    } else if kind(replace).floor {
                        cell.floor = replace;
                    } else {
                        cell.block = replace;
                    }
                }
            }
            _ => unreachable!(),
        }
        cell.write(map, i);
    }
}

/// Run consecutive scatter passes together. A pass that paints a floor
/// can change which subsequent passes match, in the original order.
fn scatter(map: &mut NetworkMap, filters: &[Filter], rng: &mut ArcRand) {
    let mut seeds = Vec::with_capacity(filters.len());
    for _ in filters {
        seeds.push(rng.below(1_000_000_000) as i32);
    }
    let mut by_floor = vec![Vec::new(); TERRAIN.len()];
    let mut dynamic = false;
    for (i, f) in filters.iter().enumerate() {
        let Filter::Scatter { on, floor, .. } = *f else {
            unreachable!()
        };
        for (j, indices) in by_floor.iter_mut().enumerate() {
            if dynamic || on == 0 || on as usize == j {
                indices.push(i);
            }
        }
        dynamic |= floor != 0;
    }
    let w = usize::from(map.width);
    for i in 0..map.blocks.len() {
        let mut cell = Layers::read(map, i);
        let Some(passes) = by_floor.get(cell.floor as usize) else {
            continue;
        };
        for &k in passes {
            let Filter::Scatter {
                on,
                floor,
                block,
                chance: probability,
            } = filters[k]
            else {
                unreachable!()
            };
            if on != 0 && on != cell.floor {
                continue;
            }
            if floor == 0 && (block == 0 || cell.block != 0) {
                continue;
            }
            if chance(seeds[k], (i % w) as i32, (i / w) as i32) > probability {
                continue;
            }
            if cell.block == 0 && block != 0 {
                if kind(block).overlay {
                    cell.overlay = block;
                } else if !block_pathing(block).synthetic {
                    cell.block = block;
                }
            }
            if floor != 0 && kind(floor).floor {
                cell.floor = floor;
            }
            cell.write(map, i);
            cell = Layers::read(map, i);
        }
    }
    clean_ores(map);
}

pub(crate) struct Stage {
    pub code: String,
    pub repeat: bool,
    following: Vec<Filter>,
}

impl Stage {
    pub(crate) fn has_filters(&self) -> bool {
        !self.following.is_empty()
    }

    pub(crate) fn advance(&self, map: &mut NetworkMap, teams: [u8; 2], rng: &mut ArcRand) {
        // Like ordinary filters a script receives a seed, even when its
        // source performs no random operations.
        rng.below(1_000_000_000);
        ordinary(map, &self.following, teams, rng);
    }

    pub(crate) fn restore_packed_data(&self, map: &mut NetworkMap) {
        // Scripts cannot write the packed tile data. Only mirrors move
        // it. The three mutable layers resume via checkpoint overrides.
        for filter in &self.following {
            if let Filter::Mirror {
                angle,
                rotate,
                axes,
            } = *filter
            {
                area::mirror(map, angle, rotate, axes, false);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Generated {
    pub filters: usize,
    pub scripts: Vec<Stage>,
    pub random: (u64, u64),
}

pub(crate) fn apply(
    map: &mut NetworkMap,
    tags: &[(String, String)],
    teams: [u8; 2],
    seed: i64,
) -> Generated {
    let mut rng = ArcRand::new(seed);
    let filters = recipe::filters(tags);
    let mut result = Generated {
        filters: filters.len(),
        ..Default::default()
    };
    let mut first = Vec::new();
    for filter in filters {
        match filter {
            Filter::Logic { code, repeat } => result.scripts.push(Stage {
                code,
                repeat,
                following: Vec::new(),
            }),
            filter => result
                .scripts
                .last_mut()
                .map_or(&mut first, |s| &mut s.following)
                .push(filter),
        }
    }
    ordinary(map, &first, teams, &mut rng);
    result.random = rng.state();
    result
}

fn ordinary(map: &mut NetworkMap, mut remaining: &[Filter], teams: [u8; 2], rng: &mut ArcRand) {
    while let Some((f, rest)) = remaining.split_first() {
        if matches!(f, Filter::Scatter { .. }) {
            let n = remaining
                .iter()
                .take_while(|f| matches!(f, Filter::Scatter { .. }))
                .count();
            scatter(map, &remaining[..n], rng);
            remaining = &remaining[n..];
            continue;
        }
        let seed = rng.below(1_000_000_000) as i32;
        match *f {
            Filter::Limit { cores, count } => limit(map, rng, teams[0], cores, count),
            Filter::Mirror {
                angle,
                rotate,
                axes,
            } => area::mirror(map, angle, rotate, axes, true),
            Filter::Distort { .. } | Filter::Blend { .. } | Filter::Median { .. } => {
                area::buffered(map, f, seed)
            }
            Filter::Path { radius, block } => area::paths(map, teams[1], radius, block),
            Filter::Logic { .. } => unreachable!(),
            _ => paint(map, f, seed),
        }
        remaining = rest;
    }
}
