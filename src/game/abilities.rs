//! Initialized unit ability settings, keyed by type and source slot.
pub const REPAIR: u8 = 0;
pub const SHIELD: u8 = 1;
pub const STATUS: u8 = 2;
pub const REGEN: u8 = 3;
pub const LIQUID_REGEN: u8 = 4;
pub const SUPPRESSION: u8 = 5;
pub const ENERGY: u8 = 6;

#[derive(Debug)]
pub struct FieldStats {
    pub unit: i16,
    pub slot: u8,
    pub kind: u8,
    pub amount: f32,
    pub reload: f32,
    pub range: f32,
    pub maximum: f32,
    pub status: i16,
    pub duration: f32,
    pub percent: f32,
    pub same_type: f32,
    pub limit: i32,
    pub smart: bool,
    pub threshold: f32,
    pub strength: f32,
    pub downtime: f32,
    pub interval: f32,
    pub liquid: i16,
    pub drain: f32,
    pub x: f32,
    pub y: f32,
}

static FIELDS: &[FieldStats] = &include!(concat!(env!("OUT_DIR"), "/field_stats.rs"));

pub fn fields(unit: i16) -> &'static [FieldStats] {
    let start = FIELDS.partition_point(|f| f.unit < unit);
    let end = FIELDS[start..].partition_point(|f| f.unit == unit);
    &FIELDS[start..start + end]
}

pub fn field(unit: i16, kind: u8) -> Option<&'static FieldStats> {
    fields(unit).iter().find(|f| f.kind == kind)
}

#[derive(Debug)]
pub struct BarrierStats {
    pub unit: i16,
    pub slot: u8,
    pub radius: f32,
    pub regen: f32,
    pub maximum: f32,
    pub cooldown: f32,
    pub sides: u8,
    pub rotation: f32,
    pub angle: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub deflect: f32,
    pub reflect_building: f32,
    pub reflect_speed: f32,
    pub reflect_time: f32,
    pub missile_damage: f32,
}

static BARRIERS: &[BarrierStats] = &include!(concat!(env!("OUT_DIR"), "/barrier_stats.rs"));

pub fn barrier(unit: i16) -> Option<&'static BarrierStats> {
    BARRIERS.iter().find(|s| s.unit == unit)
}
