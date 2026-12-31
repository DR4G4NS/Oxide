//! Turret mechanics after content initialization. The ammo table includes
//! per-type range, reload and targeting overrides. Barrel phases advance
//! once per volley, including alternate, delayed and helical rounds.

#[derive(Clone, Copy, Debug)]
pub struct TurretStats {
    pub block: i16,
    pub reload: f32,
    pub rotate_speed: f32,
    pub range: f32,
    pub tracking_range: f32,
    pub min_range: f32,
    pub max_ammo: i16,
    pub ammo_per_shot: i16,
    pub consume_once: bool,
    pub air: bool,
    pub ground: bool,
    pub blocks: bool,
    pub under_blocks: bool,
    pub target_interval: f32,
    pub switch_interval: f32,
    pub priority: u8,
    pub predict: bool,
    pub accurate_delay: bool,
    pub turn_charging: bool,
    pub reload_charging: bool,
    pub inaccuracy: f32,
    pub velocity_rand: f32,
    pub extra_velocity: f32,
    pub life_rand: f32,
    pub extra_life: f32,
    pub life_offset: f32,
    pub cone: f32,
    pub shoot_x: f32,
    pub shoot_y: f32,
    pub x_rand: f32,
    pub min_warmup: f32,
    pub warmup_speed: f32,
    pub linear_warmup: bool,
    pub warmup_hold: f32,
    pub heat: f32,
    pub max_heat: f32,
    pub power: f32,
    pub coolant: f32,
    pub coolant_multiplier: f32,
    pub fuel: i16,
    pub fuel_amount: f32,
    pub liquid_cost: f32,
    pub extinguish: bool,
    pub duration: f32,
    pub firing_speed: f32,
    pub continuous: bool,
    pub aim_speed: f32,
    pub scale_damage: bool,
    pub summon_radius: f32,
    pub summon_spread: f32,
    pub helix_scale: f32,
    pub helix_magnitude: f32,
    pub helix_offset: f32,
    pub charge: f32,
    pub start: usize,
    pub shots: usize,
    pub phases: usize,
}

pub static TURRETS: &[TurretStats] = &include!(concat!(env!("OUT_DIR"), "/turret_stats.rs"));

#[derive(Clone, Copy, Debug)]
pub struct OrdnanceStats {
    pub block: i16,
    pub item: i16,
    pub liquid: i16,
    pub bullet: i16,
    pub multiplier: f32,
    pub reload_multiplier: f32,
    pub range_change: f32,
    pub min_range_change: f32,
    pub missiles: bool,
    pub blocks: bool,
    pub priority: u8,
    pub optimal_life: f32,
    pub pattern_shots: u16,
    pub dps_estimate: f32,
}

pub static ORDNANCE: &[OrdnanceStats] = &include!(concat!(env!("OUT_DIR"), "/ordnance_stats.rs"));

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct BarrelStats {
    pub block: i16,
    pub phase: usize,
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    pub delay: f32,
    pub helix: i8,
}

pub static BARRELS: &[BarrelStats] = &include!(concat!(env!("OUT_DIR"), "/barrel_stats.rs"));

#[derive(Clone, Copy, Debug)]
pub struct SupportStats {
    pub block: i16,
    pub point_defense: bool,
    pub range: f32,
    pub turn: f32,
    pub cone: f32,
    pub retarget: f32,
    pub reload: f32,
    pub damage: f32,
    pub force: f32,
    pub scaled_force: f32,
    pub air: bool,
    pub ground: bool,
}

pub static SUPPORT: &[SupportStats] = &include!(concat!(env!("OUT_DIR"), "/support_stats.rs"));

pub fn support(block: i16) -> Option<&'static SupportStats> {
    SUPPORT.iter().find(|s| s.block == block)
}

pub fn combat_turret(block: i16) -> bool {
    turret(block).is_some() || support(block).is_some()
}

pub fn turret(block: i16) -> Option<&'static TurretStats> {
    TURRETS
        .binary_search_by_key(&block, |t| t.block)
        .ok()
        .map(|i| &TURRETS[i])
}

pub fn ammunition(block: i16) -> &'static [OrdnanceStats] {
    let i = ORDNANCE.partition_point(|a| a.block < block);
    let len = ORDNANCE[i..].partition_point(|a| a.block == block);
    &ORDNANCE[i..i + len]
}

/// Persist the content reference only. Damage, reload multipliers and
/// targeting flags always come from the initialized profile.
pub(crate) mod ammo_id {
    use super::{ammunition, OrdnanceStats};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(ammo: &OrdnanceStats, s: S) -> Result<S::Ok, S::Error> {
        (ammo.block, ammo.item, ammo.liquid, ammo.bullet).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<&'static OrdnanceStats, D::Error> {
        let (block, item, liquid, bullet) = <(i16, i16, i16, i16)>::deserialize(d)?;
        ammunition(block)
            .iter()
            .find(|a| (a.item, a.liquid, a.bullet) == (item, liquid, bullet))
            .ok_or_else(|| serde::de::Error::custom("unknown turret ammunition"))
    }
}

impl TurretStats {
    pub fn volley(&self, phase: usize) -> &'static [BarrelStats] {
        let start = self.start + phase % self.phases * self.shots;
        &BARRELS[start..start + self.shots]
    }
    pub fn item_turret(&self) -> bool {
        ammunition(self.block)[0].item >= 0
    }
    pub fn liquid_turret(&self) -> bool {
        ammunition(self.block)[0].liquid >= 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::bullet_catalog::bullet_stats;

    #[test]
    fn initialized_barrel_cycles_cover_all_turret_ammunition() {
        assert_eq!((TURRETS.len(), ORDNANCE.len(), BARRELS.len()), (26, 67, 77));
        for t in TURRETS {
            assert!(!ammunition(t.block).is_empty());
            for a in ammunition(t.block) {
                assert!(bullet_stats(a.bullet).is_some());
                assert!(a.multiplier > 0.0 && a.reload_multiplier > 0.0);
            }
            for phase in 0..t.phases {
                assert!(!t.volley(phase).is_empty());
                for b in t.volley(phase) {
                    assert_eq!((b.block, b.phase), (t.block, phase));
                }
            }
        }
        assert_eq!(turret(357).unwrap().volley(1)[0].x, 0.0);
        assert_eq!(turret(375).unwrap().shots, 10);
    }
}
