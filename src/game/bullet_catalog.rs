//! Fail-closed bullet inventory (audit C2).
//!
//! Unknown bullet ids must not silently degrade to plain direct damage. Rows
//! classified `IMPLEMENTED` *or* `DEVIATION` count as inventoried.

use std::sync::OnceLock;

static BULLETS: &[BulletStats] = &include!(concat!(env!("OUT_DIR"), "/bullet_stats.rs"));

/// Initialized BulletType properties, in network content order.
#[derive(Clone, Copy, Debug)]
pub struct BulletStats {
    pub speed: f32,
    pub lifetime: f32,
    pub damage: f32,
    pub range: f32,
    pub drag: f32,
    pub accel: f32,
    pub inaccuracy: f32,
    pub angle_offset: f32,
    pub random_angle_offset: f32,
    pub velocity_scale_rand_min: f32,
    pub velocity_scale_rand_max: f32,
    pub life_scale_rand_min: f32,
    pub life_scale_rand_max: f32,
    pub recoil: f32,
    pub homing_power: f32,
    pub homing_range: f32,
    pub homing_delay: f32,
    pub weave_scale: f32,
    pub weave_mag: f32,
    pub rotate_speed: f32,
    pub follow_aim_speed: f32,
    pub pierce_damage_factor: f32,
    pub max_damage_fraction: f32,
    pub knockback: f32,
    pub building_damage_multiplier: f32,
    pub shield_damage_multiplier: f32,
    pub armor_multiplier: f32,
    pub block_armor_multiplier: f32,
    pub splash_damage: f32,
    pub splash_damage_radius: f32,
    pub status_duration: f32,
    pub heal_percent: f32,
    pub heal_amount: f32,
    pub lifesteal: f32,
    pub lightning_damage: f32,
    pub lightning_cone: f32,
    pub lightning_angle: f32,
    pub create_chance: f32,
    pub keep_velocity: bool,
    pub scale_keep_velocity: bool,
    pub reflectable: bool,
    pub absorbable: bool,
    pub hittable: bool,
    pub pierce: bool,
    pub pierce_building: bool,
    pub pierce_armor: bool,
    pub remove_after_pierce: bool,
    pub impact: bool,
    pub splash_damage_pierce: bool,
    pub scaled_splash_damage: bool,
    pub weave_random: bool,
    pub instant_disappear: bool,
    pub hit_under: bool,
    pub make_fire: bool,
    pub sticky: bool,
    pub status_chance: f32,
    pub pierce_cap: i16,
    pub lightning: i16,
    pub lightning_length: i16,
    pub lightning_length_rand: i16,
    pub status: i16,
    pub emp_radius: f32,
    pub emp_unit_damage: f32,
    pub emp_power_damage: f32,
    pub emp_slowdown: f32,
    pub emp_boost: f32,
    pub emp_duration: f32,
    pub flak_range: f32,
    pub flak_delay: f32,
    pub flak_interval: f32,
    pub explode_delay: f32,
    pub frag_bullet: i16,
    pub frag_bullets: i16,
    pub frag_on_hit: bool,
    pub frag_on_despawn: bool,
    pub frag_on_absorb: bool,
    pub frag_offset_min: f32,
    pub frag_offset_max: f32,
    pub frag_velocity_min: f32,
    pub frag_velocity_max: f32,
    pub frag_life_min: f32,
    pub frag_life_max: f32,
    pub frag_random_spread: f32,
    pub frag_spread: f32,
    pub frag_angle: f32,
    pub pierce_frag_cap: i16,
    pub interval_bullet: i16,
    pub interval_bullets: i16,
    pub interval_delay: f32,
    pub bullet_interval: f32,
    pub interval_random_spread: f32,
    pub interval_angle: f32,
    pub interval_spread: f32,
    pub spawn_unit: i16,
    pub despawn_unit: i16,
    pub despawn_unit_count: i16,
    pub despawn_unit_radius: f32,
    pub despawn_unit_chance: f32,
    pub face_outwards: bool,
    pub delay_frags: bool,
    pub ignore_spawn_angle: bool,
    pub sticky_extra_lifetime: f32,
    pub lightning_type: i16,
    pub lightning_bullet: bool,
    pub puddle_liquid: i16,
    pub puddles: i16,
    pub puddle_range: f32,
    pub puddle_amount: f32,
    pub incend_amount: i16,
    pub incend_spread: f32,
    pub incend_chance: f32,
    pub laser_length: f32,
    pub continuous_length: f32,
    pub continuous_interval: f32,
    pub rail_length: f32,
    pub shrapnel_length: f32,
    pub large_hit: bool,
    pub lightning_spacing: f32,
    pub lightning_delay: f32,
    pub lightning_angle_rand: f32,
    pub spawn_first: i16,
    pub spawn_count: i16,
    pub spawn_spread: f32,
    pub sap_length: f32,
    pub sap_random: f32,
    pub sap_strength: f32,
    pub laser_absorb: bool,
    pub beam_fade: f32,
    pub beam_slope: bool,
    pub beam_timescale: bool,
    pub liquid: i16,
    pub liquid_amount: f32,
    pub boil_time: f32,
    pub trail_chance: f32,
    pub trail_interval: f32,
    pub trail_spread: f32,
    pub trail_min_velocity: f32,
    pub artillery_trail_multiplier: f32,
    pub point_effect_interval: f32,
}

pub fn bullet_stats(id: i16) -> Option<&'static BulletStats> {
    BULLETS.get(id as usize)
}

#[derive(Clone, Copy, Debug)]
pub struct BulletCollision {
    pub collides: bool,
    pub air: bool,
    pub ground: bool,
    pub tiles: bool,
    pub team: bool,
    pub hit_size: f32,
    pub scale_life: bool,
    pub despawn_hit: bool,
    pub collide_floor: bool,
    pub collide_terrain: bool,
}

pub fn bullet_collision(id: i16) -> BulletCollision {
    static COLLISION: OnceLock<Vec<BulletCollision>> = OnceLock::new();
    let rows = COLLISION.get_or_init(|| {
        include_str!("bullet_collision.tsv")
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .enumerate()
            .map(|(index, line)| {
                let mut fields = line.split('\t');
                assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), index);
                BulletCollision {
                    collides: fields.next().unwrap().parse().unwrap(),
                    air: fields.next().unwrap().parse().unwrap(),
                    ground: fields.next().unwrap().parse().unwrap(),
                    tiles: fields.next().unwrap().parse().unwrap(),
                    team: fields.next().unwrap().parse().unwrap(),
                    hit_size: fields.next().unwrap().parse().unwrap(),
                    scale_life: fields.next().unwrap().parse().unwrap(),
                    despawn_hit: fields.next().unwrap().parse().unwrap(),
                    collide_floor: fields.next().unwrap().parse().unwrap(),
                    collide_terrain: fields.next().unwrap().parse().unwrap(),
                }
            })
            .collect()
    });
    usize::try_from(id)
        .ok()
        .and_then(|i| rows.get(i))
        .copied()
        .unwrap_or(BulletCollision {
            collides: false,
            air: false,
            ground: false,
            tiles: false,
            team: false,
            hit_size: 0.0,
            scale_life: false,
            despawn_hit: false,
            collide_floor: false,
            collide_terrain: false,
        })
}

/// Direct indexing is safe for the two flight passes. Holes in the reviewed
/// inventory and unknown IDs must remain inert even when stats are present.
pub fn bullet_is_inventoried(bullet_id: i16) -> bool {
    static REVIEWED: OnceLock<[bool; BULLETS.len()]> = OnceLock::new();
    let reviewed = REVIEWED.get_or_init(|| {
        let mut flags = [false; BULLETS.len()];
        for line in include_str!("bullet_inventory.tsv").lines() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let id = line
                .split_once('\t')
                .and_then(|(id, _)| id.parse::<usize>().ok());
            if let Some(flag) = id.and_then(|i| flags.get_mut(i)) {
                *flag = true;
            }
        }
        flags
    });
    reviewed
        .get(bullet_id as usize)
        .copied()
        .unwrap_or_default()
}

/// Direct/splash damage applied for an unmodeled id is zero (fail-closed).
pub fn inventoried_damage(bullet_id: i16, damage: f32) -> f32 {
    if bullet_is_inventoried(bullet_id) {
        damage
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn each_authoritative_type_has_exactly_one_reviewed_inventory_row() {
        let mut seen = HashSet::new();
        for row in include_str!("bullet_inventory.tsv")
            .lines()
            .filter(|r| !r.starts_with('#') && !r.is_empty())
        {
            let mut fields = row.split('\t');
            let id = fields.next().unwrap().parse::<i16>().unwrap();
            assert!(
                bullet_stats(id).is_some() && seen.insert(id),
                "unexpected or duplicate bullet {id}"
            );
            assert!(!fields.next().unwrap().is_empty());
            let paths = fields.collect::<Vec<_>>();
            assert_eq!(paths.len(), 11, "bullet {id}");
            assert!(paths
                .iter()
                .all(|s| matches!(*s, "IMPLEMENTED" | "DEVIATION" | "—")));
        }
        for i in 0..=201 {
            assert_eq!(seen.contains(&i), !matches!(i, 0 | 5), "bullet {i}");
        }
        for id in i16::MIN..=i16::MAX {
            assert_eq!(bullet_is_inventoried(id), seen.contains(&id), "bullet {id}");
        }
        assert_eq!(inventoried_damage(0, 9.), 0.);
        assert_eq!(inventoried_damage(112, 60.), 60.);
    }

    #[test]
    fn inventoried_family_ranges_expand() {
        assert!(bullet_is_inventoried(6));
        assert!(bullet_is_inventoried(61));
        assert!(bullet_is_inventoried(64));
        assert!(bullet_is_inventoried(113));
        assert!(!bullet_is_inventoried(9999));
        assert_eq!(inventoried_damage(9999, 40.0), 0.0);
        assert!(inventoried_damage(6, 11.0) > 0.0);
    }

    #[test]
    fn unit_weapon_bullet_ids_are_inventoried() {
        for line in include_str!("unit_weapons.tsv").lines() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let id: i16 = line.split('\t').nth(5).unwrap().parse().unwrap();
            assert!(
                bullet_is_inventoried(id),
                "unit weapon bullet {id} is missing from bullet_inventory.tsv (C2 fail-closed)"
            );
        }
    }

    #[test]
    fn lightning_wire_ids_are_inventoried() {
        for id in 1..=3 {
            assert!(
                bullet_is_inventoried(id),
                "lightning wire id {id} is missing from bullet_inventory.tsv (C2 fail-closed)"
            );
        }
    }

    #[test]
    fn all_registered_secondary_bullets_have_an_inventory_entry() {
        for id in 0..202 {
            let parent = super::bullet_stats(id).unwrap();
            for id in parent.spawn_first..parent.spawn_first + parent.spawn_count {
                assert!(bullet_is_inventoried(id), "missing spawnBullet {id}");
            }
            for child in [
                parent.frag_bullet,
                parent.interval_bullet,
                parent.lightning_type,
            ] {
                if child >= 0 {
                    assert!(bullet_is_inventoried(child), "bullet {id} child {child}");
                }
            }
        }
    }

    #[test]
    fn scathe_family_bullet_ids_are_inventoried() {
        for id in 186..=195 {
            assert!(
                bullet_is_inventoried(id),
                "scathe-family bullet {id} is missing from bullet_inventory.tsv (C2 fail-closed)"
            );
        }
    }
}
