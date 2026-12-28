//! Campaign lighting uses the planet's position at the start of the frame
//! and the surface rotation after the universe clock advances.
use super::grid::Cell;
use crate::game::offset_degrees;
use std::{collections::HashMap, sync::LazyLock};

struct Orbit {
    phase: f32,
    radius: f32,
    period: f32,
    day: f32,
    source: [f32; 2],
    output: [f32; 2],
    excluded: Vec<u16>,
}

static ORBITS: LazyLock<HashMap<&str, Orbit>> = LazyLock::new(|| {
    include_str!("../sunlight.tsv")
        .lines()
        .skip(1)
        .filter_map(|line| {
            let [name, enabled, phase, radius, period, day, low, high, min, max, except] =
                line.split('\t').collect::<Vec<_>>().try_into().unwrap();
            if !enabled.parse::<bool>().unwrap() {
                return None;
            }
            let number = |n: &str| n.parse::<f32>().unwrap();
            let orbit = Orbit {
                phase: number(phase),
                radius: number(radius),
                period: number(period),
                day: number(day),
                source: [number(low), number(high)],
                output: [number(min), number(max)],
                excluded: except
                    .split(',')
                    .filter(|x| *x != "-")
                    .map(|x| x.parse().unwrap())
                    .collect(),
            };
            Some((name, orbit))
        })
        .collect()
});

fn normal([x, y, z]: [f32; 3]) -> [f32; 3] {
    let len2 = x * x + y * y + z * z;
    if len2 == 0. || len2 == 1. {
        return [x, y, z];
    }
    let scale = len2.sqrt().recip();
    [x * scale, y * scale, z * scale]
}

/// Ambient alpha is the part of sunlight lost to darkness. None leaves
/// the map's own lighting settings intact, including on Ground Zero.
pub(crate) fn darkness(cell: &Cell, before: f32, after: f32) -> Option<f32> {
    let orbit = ORBITS.get(cell.planet)?;
    if orbit.excluded.contains(&cell.index) {
        return None;
    }
    let angle = |time: f32, period: f32| (orbit.phase + time / (period / 360.)) % 360.;
    let (px, pz) = offset_degrees(angle(before, orbit.period), orbit.radius);
    let [sx, _, sz] = normal([-px, 0., -pz]);
    let (c, s) = offset_degrees(-angle(after, orbit.day), 1.);
    let [x, y, z] = cell.position;
    // Keep the rounded diagonal of the rotation matrix. At some angles
    // it is one float below 1 and changes the subsequent normalization.
    let vertical = (1. - c) + c;
    let [nx, _, nz] = normal([x * c - z * s, y * vertical, x * s + z * c]);
    let light = (1. + (nx * sx + nz * sz)) * 0.5;
    let [a, b] = orbit.source;
    let [lo, hi] = orbit.output;
    Some(1. - (lo + (light - a) * (hi - lo) / (b - a)).clamp(0., 1.))
}
