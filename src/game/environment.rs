//! Initialized terrain attributes and production coefficients. The versions
//! supported by this server share their values for all vanilla blocks.
#[derive(Clone, Copy, Debug, Default)]
pub struct EnvironmentStats {
    pub heat: f32,
    pub spores: f32,
    pub water: f32,
    pub oil: f32,
    pub light: f32,
    pub sand: f32,
    pub steam: f32,
    pub attribute: i8,
    pub base: f32,
    pub minimum: f32,
    pub boost: f32,
    pub output: f32,
    pub maximum: f32,
    pub scale_consumption: bool,
    pub thermal: bool,
    pub pump_amount: f32,
    pub item_time: f32,
    pub tier: u8,
    pub blocked: u32,
    pub drill_time: f32,
    pub hardness_multiplier: f32,
    pub liquid_boost: f32,
    pub drill_warmup: f32,
    pub serpulo: bool,
    pub erekir: bool,
    pub visibility: u8,
    pub ground: bool,
    pub core_zone: bool,
    pub needs_zone: bool,
    pub ignore_darkness: bool,
    pub wall_attribute: i8,
    pub assembly_size: u8,
    pub cargo_unit: i16,
    pub static_wall: bool,
}

pub fn environment(block: i16) -> &'static EnvironmentStats {
    static DATA: &[EnvironmentStats] = &include!(concat!(env!("OUT_DIR"), "/environment_stats.rs"));
    DATA.get(block as usize).unwrap_or(&DATA[0])
}

impl EnvironmentStats {
    pub fn value(&self, id: i8) -> f32 {
        match id {
            0 => self.heat,
            1 => self.spores,
            2 => self.water,
            3 => self.oil,
            4 => self.light,
            5 => self.sand,
            6 => self.steam,
            _ => 0.,
        }
    }

    pub fn drills(&self, item: i16, hardness: u8) -> bool {
        (0..32).contains(&item) && self.tier >= hardness && self.blocked & (1u32 << item) == 0
    }
}

/// Shared ground checks for ordinary placement and generated ruins.
/// Read the overlay and wall lazily. Live checks must release the previous
/// terrain read before taking another tile reference.
pub(crate) struct Ground {
    pub all_zone: bool,
    pub valid: bool,
}

pub(crate) fn ground_fit(
    block: i16,
    (sx, sy): (i32, i32),
    cells: impl Iterator<Item = (i32, i32)>,
    floor_at: impl Fn(i32, i32) -> Option<i16>,
    deposit: impl Fn(i32, i32) -> Option<i16>,
) -> Option<Ground> {
    use crate::game::content::{block_navigation, block_stats, floor_drop};
    let spec = environment(block);
    let b = block_stats(block);
    let size = i32::from(b.size);
    let mut shallow = false;
    let mut all_zone = true;
    let mut supported = 0.;
    let mut attributes = 0.;
    let mut liquid = None;
    let mut mineable = false;
    for (x, y) in cells {
        let id = floor_at(x, y)?;
        let f = block_stats(id);
        let deep = block_navigation(id).deep;
        if (!f.placeable_floor && !spec.ignore_darkness)
            || (b.requires_water && f.liquid_drop != 0)
            || (deep && !b.floating && !b.requires_water && !b.placeable_liquid)
        {
            return None;
        }
        if !deep && (x == sx || x == sx + size - 1 || y == sy || y == sy + size - 1) {
            shallow = true;
        }
        let props = environment(id);
        all_zone &= props.core_zone;
        let weight = props.value(spec.attribute);
        attributes += weight;
        if !f.is_liquid {
            supported += spec.base + weight;
        }
        if b.pump_liquid == -2 && f.liquid_drop >= 0 {
            if liquid.is_some_and(|v| v != f.liquid_drop) {
                return None;
            }
            liquid = Some(f.liquid_drop);
        }
        if b.drill && !mineable {
            mineable = deposit(x, y)
                .and_then(|ore| floor_drop(id, ore))
                .is_some_and(|(item, hardness)| spec.drills(item, hardness));
        }
    }
    if !b.requires_water && !b.placeable_liquid && !shallow {
        let dry = (0..size).any(|d| {
            [
                (sx - 1, sy + d),
                (sx + size, sy + d),
                (sx + d, sy - 1),
                (sx + d, sy + size),
            ]
            .into_iter()
            .any(|(x, y)| floor_at(x, y).is_some_and(|f| !block_navigation(f).deep))
        });
        if !dry {
            return None;
        }
    }
    if b.drill && !mineable {
        return None;
    }
    let valid = if b.pump_liquid == -2 {
        liquid.is_some()
    } else if b.pump_liquid >= 0 {
        supported > 0.00001
    } else if spec.thermal {
        attributes > spec.minimum
    } else if spec.attribute >= 0 {
        spec.base + attributes >= spec.minimum
    } else {
        true
    };
    Some(Ground { all_zone, valid })
}
