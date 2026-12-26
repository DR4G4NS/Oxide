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
