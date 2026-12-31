//! Unit content registry (SOL-AUDIT P1: unified UnitTypes registry).
//!
//! This module is the single owner of the unit content table for the
//! 160.9 target. The id<->name pairs were dumped from the pinned desktop JAR
//! by enumerating `Vars.content.units()` (70 UnitTypes, including Erekir
//! units and internal missiles) — IDs are never inferred from source order.
//!
//! Per ARCHITECTURE.md, domain modules (logic, network/units, save_io)
//! delegate here instead of keeping their own unit tables.

/// Official v160.9 unit content ids and names (JAR dump, 70 entries).
pub const UNIT_NAMES: &[(i16, &str)] = &[
    (0, "dagger"),
    (1, "mace"),
    (2, "fortress"),
    (3, "scepter"),
    (4, "reign"),
    (5, "nova"),
    (6, "pulsar"),
    (7, "quasar"),
    (8, "vela"),
    (9, "corvus"),
    (10, "crawler"),
    (11, "atrax"),
    (12, "spiroct"),
    (13, "arkyid"),
    (14, "toxopid"),
    (15, "flare"),
    (16, "horizon"),
    (17, "zenith"),
    (18, "antumbra"),
    (19, "eclipse"),
    (20, "mono"),
    (21, "poly"),
    (22, "mega"),
    (23, "quad"),
    (24, "oct"),
    (25, "risso"),
    (26, "minke"),
    (27, "bryde"),
    (28, "sei"),
    (29, "omura"),
    (30, "retusa"),
    (31, "oxynoe"),
    (32, "cyerce"),
    (33, "aegires"),
    (34, "navanax"),
    (35, "alpha"),
    (36, "beta"),
    (37, "gamma"),
    (38, "stell"),
    (39, "locus"),
    (40, "precept"),
    (41, "vanquish"),
    (42, "conquer"),
    (43, "merui"),
    (44, "cleroi"),
    (45, "anthicus"),
    (46, "anthicus-missile"),
    (47, "tecta"),
    (48, "collaris"),
    (49, "elude"),
    (50, "avert"),
    (51, "obviate"),
    (52, "quell"),
    (53, "quell-missile"),
    (54, "disrupt"),
    (55, "disrupt-missile"),
    (56, "renale"),
    (57, "latum"),
    (58, "evoke"),
    (59, "incite"),
    (60, "emanate"),
    (61, "block"),
    (62, "manifold"),
    (63, "assembly-drone"),
    (64, "dummy"),
    (65, "scathe-missile"),
    (66, "scathe-missile-phase"),
    (67, "scathe-missile-surge"),
    (68, "scathe-missile-surge-split"),
    (69, "turret-unit-build-tower"),
];

/// Number of registered unit content ids in the v160.9 target.
pub const UNIT_COUNT: usize = UNIT_NAMES.len();

/// Controller assigned to a unit spawned on the wave team.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaveAI {
    Ground,
    Flying,
    FlyingFollow,
    Defender,
    Suicide,
    Hug,
    Builder,
    Missile,
    Cargo,
    Assembler,
    No,
}

/// Values after content initialization, including mirrored weapons. Regenerate
/// with tools/inspect/ExportUnitStats.java. Both pinned JARs verify the TSV.
#[derive(Clone, Copy, Debug)]
pub struct UnitStats {
    pub entity_class: u8,
    pub health: f32,
    pub speed: f32,
    pub armor: f32,
    pub mounts: u8,
    pub build_speed: f32,
    pub mine_tier: i8,
    pub mine_speed: f32,
    pub item_capacity: i32,
    pub range: f32,
    pub accel: f32,
    pub drag: f32,
    pub rotate_speed: f32,
    pub omni_movement: bool,
    pub abilities: u8,
    pub mine_range: f32,
    pub build_range: f32,
    pub mine_walls: bool,
    pub mine_floor: bool,
    pub mine_hardness_scaling: bool,
    pub flowfield_path_type: u8,
    pub control_path_type: u8,
    pub can_drown: bool,
    pub drown_time_multiplier: f32,
    pub use_unit_cap: bool,
    pub logic_controllable: bool,
    pub player_controllable: bool,
    pub can_boost: bool,
    pub internal: bool,
    pub is_enemy: bool,
    pub ground_solidity: bool,
    pub allowed_in_payloads: bool,
    pub payload_capacity: f32,
    pub default_command: u8,
    pub commands: u32,
    pub stances: u32,
    pub env_enabled: i32,
    pub env_disabled: i32,
    pub env_required: i32,
    pub command_ai: bool,
    pub mine_items: u32,
    pub boost_when_mining: bool,
    pub max_range: f32,
    /// UnitComp.sense reads the raw content value even without Payloadc.
    pub type_payload_capacity: f32,
    pub boost_multiplier: f32,
    pub rise_speed: f32,
    pub descent_speed: f32,
    pub wobble: bool,
    pub floor_multiplier: f32,
    pub hovering: bool,
    pub mech: bool,
    pub tank: bool,
    pub crawl: bool,
    pub water_move: bool,
    pub leg_count: u8,
    pub leg_length: f32,
    pub leg_base_offset: f32,
    pub leg_straightness: f32,
    pub base_leg_straightness: f32,
    pub leg_straight_length: f32,
    pub lock_leg_base: bool,
    pub crawl_slowdown: f32,
    pub crawl_slowdown_frac: f32,
    pub rotate_move_first: bool,
    pub strafe_penalty: f32,
    pub leg_groups: u8,
    pub leg_forward_scale: f32,
    pub leg_move_space: f32,
    pub leg_pair_offset: f32,
    pub leg_length_scale: f32,
    pub leg_min_length: f32,
    pub leg_max_length: f32,
    pub leg_continuous: bool,
    pub immunities: u32,
    pub create_wreck: bool,
    pub crash_damage_multiplier: f32,
    pub fall_speed: f32,
    pub wreck_health_multiplier: f32,
    pub hittable: bool,
    pub killable: bool,
    pub vulnerable_with_payloads: bool,
    pub targetable: bool,
    pub knockback_multiplier: f32,
    pub target_air: bool,
    pub target_ground: bool,
    pub face_target: bool,
    pub auto_drop_bombs: bool,
    pub single_target: bool,
    pub target_under_blocks: bool,
    pub circle_target: bool,
    pub aim_dst: f32,
    pub auto_find_target: bool,
    pub circle_target_radius: f32,
    pub initial_shield: f32,
    pub initial_ability: f32,
    pub base_rotate_speed: f32,
    pub leg_splash_damage: f32,
    pub leg_splash_range: f32,
    pub boost_when_building: bool,
    pub rotate_to_building: bool,
    pub can_attack: bool,
    pub wave_ai: WaveAI,
    /// Ordered BlockFlag ordinals plus one, least significant first.
    /// Byte 255 invokes the regular local search and zero terminates the list.
    pub target_flags: u32,
    pub bounded: bool,
    pub crush_damage: f32,
    pub crush_fragile: bool,
    pub death_spawn: i16,
    pub death_count: u32,
    pub death_extra: u32,
    pub death_spread: f32,
    pub death_facing: bool,
    pub death_liquid: i16,
    pub death_amount: f32,
    pub death_rad_scale: f32,
    pub death_amount_scale: f32,
    pub death_noise_mag: f32,
    pub death_noise_scl: f32,
    pub walk_sound: bool,
    pub dps_estimate: f32,
}

impl UnitStats {
    /// Only the first ability can start with nonzero data in the stock tables.
    /// The extractor checks that condition when regenerating the registry.
    pub(crate) fn initial_abilities(&self, unit_health: f32) -> Vec<f32> {
        if self.initial_ability == 0.0 {
            Vec::new()
        } else {
            vec![self.initial_ability * unit_health]
        }
    }
}

pub static UNIT_STATS: [UnitStats; UNIT_COUNT] =
    include!(concat!(env!("OUT_DIR"), "/unit_stats.rs"));

pub fn unit_stats(id: i16) -> Option<&'static UnitStats> {
    UNIT_STATS.get(id as usize)
}

/// Official `Vars.defaultEnv` (v160.5): terrestrial + spores + groundOil +
/// groundWater + oxygen.
pub const RULES_ENV_DEFAULT: i32 = 1 | 8 | 32 | 64 | 128;

/// Initialized command membership is independent of movement class.
/// A unit must also expose a player controller to receive RTS orders.
pub fn unit_type_allows_command(id: i16, command: u8) -> bool {
    unit_stats(id).is_some_and(|stats| {
        stats.command_ai && command < 32 && (stats.commands & (1 << command)) != 0
    })
}

pub fn unit_player_controllable(id: i16) -> bool {
    unit_stats(id).is_some_and(|stats| stats.player_controllable)
}

/// CommandAI.setStance applies exclusions in arrival order. The stop
/// action clears orders at the RPC boundary and is never an active bit.
pub(crate) fn enable_stance(bits: u32, stance: u8) -> u32 {
    const ITEMS: u32 = ((1 << 30) - 1) & !255;
    match stance {
        1..=6 => bits | (1 << stance),
        7 => (bits & !ITEMS) | (1 << 7),
        8..=29 => (bits & !(1 << 7)) | (1 << stance),
        _ => bits,
    }
}

/// Official v160.5 internal UnitTypes: hidden `block`, `dummy`, and the generated
/// `turret-unit-build-tower` created by `BuildTurret.init()`.
pub fn unit_type_internal(id: i16) -> bool {
    unit_stats(id).is_some_and(|stats| stats.internal)
}

/// Exact v160.5 `UnitType.useUnitCap` metadata.
///
/// `UnitType` defaults this field to true. `MissileUnitType` sets it false
/// for all seven vanilla missile content types, and `UnitTypes.assemblyDrone`
/// overrides it to false. Unknown IDs retain the default true value.
pub fn unit_type_use_unit_cap(id: i16) -> bool {
    unit_stats(id).is_none_or(|stats| stats.use_unit_cap)
}

/// Official `UnitType.isEnemy` (desktop 160.5 dump). Default is true.
/// `hostile_unit_count` / `waitEnemies` / wave victory use this, not team
/// membership alone (ASTRA W06): mono, mega and core units are not enemies.
pub fn unit_type_is_enemy(id: i16) -> bool {
    unit_stats(id).is_none_or(|stats| stats.is_enemy)
}

/// Exact v160.5 `MissileUnitType.lifetime` values, emitted as
/// `TimedKillUnit.lifetime`/`.time` in the unit sync stream. The
/// `MissileUnitType` constructor defaults the field to `60f * 1.7f`;
/// entries only list types that override it or rely on the default.
pub fn unit_missile_lifetime(id: i16) -> Option<f32> {
    unit_missile_spec(id).map(|spec| spec.lifetime)
}

#[derive(Clone, Copy, Debug)]
pub struct MissileSpec {
    pub speed: f32,
    pub rotate_speed: f32,
    pub homing_delay: f32,
    pub acceleration_time: f32,
    pub lifetime: f32,
    pub accel: f32,
    pub drag: f32,
    pub target_range: f32,
    pub weapon_range: f32,
    pub target_ground: bool,
    pub target_air: bool,
}

pub fn unit_missile_spec(id: i16) -> Option<MissileSpec> {
    static SPECS: std::sync::OnceLock<std::collections::HashMap<i16, MissileSpec>> =
        std::sync::OnceLock::new();
    SPECS
        .get_or_init(|| {
            include_str!("unit_missiles.tsv")
                .lines()
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(|line| {
                    let mut columns = line.split_whitespace();
                    let id = columns.next().unwrap().parse().unwrap();
                    let mut number = || columns.next().unwrap().parse::<f32>().unwrap();
                    (
                        id,
                        MissileSpec {
                            speed: number(),
                            rotate_speed: number(),
                            homing_delay: number(),
                            acceleration_time: number(),
                            lifetime: number(),
                            accel: number(),
                            drag: number(),
                            target_range: number(),
                            weapon_range: number(),
                            target_ground: columns.next().unwrap().parse().unwrap(),
                            target_air: columns.next().unwrap().parse().unwrap(),
                        },
                    )
                })
                .collect()
        })
        .get(&id)
        .copied()
}

/// Target priority is authoritative content, not inferred from unit family.
pub fn unit_target_priority(id: i16) -> f32 {
    static PRIORITIES: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    let values = PRIORITIES.get_or_init(|| {
        include_str!("unit_target_priority.tsv")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .enumerate()
            .map(|(index, line)| {
                let mut fields = line.split_whitespace();
                assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), index);
                fields.next().unwrap().parse().unwrap()
            })
            .collect()
    });
    usize::try_from(id)
        .ok()
        .and_then(|id| values.get(id))
        .copied()
        .unwrap_or(0.0)
}

/// CoreBlock.unitType for vanilla core blocks (Blocks.java v160.5).
pub fn core_block_unit_type(block: i16) -> Option<i16> {
    match block {
        339 => Some(35),
        340 => Some(36),
        341 => Some(37),
        342 => Some(58),
        343 => Some(59),
        344 => Some(60),
        _ => None,
    }
}

/// Official `UnitType.coreUnitDock`. Only Erekir core ships dock in place
/// on `InputHandler.unitClear`; Serpulo alpha/beta/gamma fall through to
/// `playerSpawn` at the best core (ASTRA C07).
pub fn core_unit_dock(unit_type: i16) -> bool {
    matches!(unit_type, 58..=60)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitEnvFlags {
    pub enabled: i32,
    pub disabled: i32,
    pub required: i32,
}

/// Planet filters after the initialized unit type has applied its defaults.
pub fn unit_env_flags(id: i16) -> UnitEnvFlags {
    unit_stats(id).map_or(
        UnitEnvFlags {
            enabled: 1,
            disabled: 16,
            required: 0,
        },
        |stats| UnitEnvFlags {
            enabled: stats.env_enabled,
            disabled: stats.env_disabled,
            required: stats.env_required,
        },
    )
}

pub fn unit_supports_env(id: i16, env: i32) -> bool {
    let flags = unit_env_flags(id);
    (flags.enabled & env) != 0
        && (flags.disabled & env) == 0
        && (flags.required == 0 || (flags.required & env) == flags.required)
}

/// Official v160.5 `UnitType.logicControllable`: true unless
/// explicitly disabled. False for the following content ids:
/// - `manifold` (62), `assembly-drone` (63) and `dummy` (64).
/// - every `MissileUnitType` (MissileUnitType.java 18 sets the flag false):
///   anthicus-missile (46), quell-missile (53), disrupt-missile (55),
///   and the scathe missiles (65-68).
///
/// `ubind` refuses these types (`type.logicControllable` gate in
/// LExecutor.UnitBindI) — the type never reaches the round-robin cache.
pub fn unit_type_logic_controllable(id: i16) -> bool {
    unit_stats(id).is_none_or(|stats| stats.logic_controllable)
}

/// Official unit content name by id (None for unregistered ids).
pub fn unit_name_from_id(id: i16) -> Option<&'static str> {
    UNIT_NAMES
        .iter()
        .find(|(registered, _)| *registered == id)
        .map(|(_, name)| *name)
}

/// Official unit content id by name (case-insensitive; `arklyid` is accepted
/// as the historical community alias of `arkyid`). Unregistered names return
/// None so callers can fail explicitly instead of guessing.
pub fn unit_id_from_name(name: &str) -> Option<i16> {
    let normalized = name.trim().to_ascii_lowercase();
    if normalized == "arklyid" {
        return Some(13);
    }
    UNIT_NAMES
        .iter()
        .find(|(_, registered)| **registered == normalized)
        .map(|(id, _)| *id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_registry_matches_desktop_1605_dump() {
        // The 70 id/name pairs were dumped from desktop.jar 160.5
        // (Vars.content.units()); ids are contiguous 0..=69.
        assert_eq!(UNIT_COUNT, 70);
        for (index, (id, name)) in UNIT_NAMES.iter().enumerate() {
            assert_eq!(*id as usize, index, "ids are contiguous 0..=69");
            assert!(!name.is_empty());
            assert_eq!(unit_name_from_id(*id), Some(*name));
            assert_eq!(unit_id_from_name(name), Some(*id));
        }
        // Round-trip and explicit rejection.
        assert_eq!(unit_id_from_name("DAGGER"), Some(0));
        assert_eq!(unit_id_from_name("stell"), Some(38));
        assert_eq!(unit_name_from_id(64), Some("dummy"));
        assert_eq!(unit_name_from_id(69), Some("turret-unit-build-tower"));
        assert_eq!(unit_name_from_id(-1), None);
        assert_eq!(unit_name_from_id(70), None);
        assert_eq!(unit_id_from_name("not-a-unit"), None);
        assert_eq!(unit_id_from_name(""), None);
        // Historical alias.
        assert_eq!(unit_id_from_name("arklyid"), Some(13));
    }

    #[test]
    fn unit_type_internal_matches_v1605() {
        assert!(unit_type_internal(61));
        assert!(unit_type_internal(64));
        assert!(unit_type_internal(69));
        assert!(!unit_type_internal(0));
        assert!(!unit_type_internal(46));
    }

    #[test]
    fn unit_type_use_unit_cap_matches_v1605_metadata() {
        // MissileUnitType.java:20 and UnitTypes.java:4612.
        for id in [46, 53, 55, 63, 64, 65, 66, 67, 68] {
            assert!(!unit_type_use_unit_cap(id), "id {id} must ignore unit cap");
        }
        assert!(unit_type_use_unit_cap(0));
        assert!(
            unit_type_use_unit_cap(62),
            "manifold retains UnitType default"
        );
        assert!(
            unit_type_use_unit_cap(70),
            "unknown IDs retain UnitType default"
        );
    }

    #[test]
    fn unit_type_is_enemy_matches_v1605_dump() {
        assert!(unit_type_is_enemy(0), "dagger");
        assert!(unit_type_is_enemy(21), "poly");
        assert!(!unit_type_is_enemy(20), "mono");
        assert!(!unit_type_is_enemy(22), "mega");
        assert!(!unit_type_is_enemy(35), "alpha");
        assert!(!unit_type_is_enemy(36), "beta");
        assert!(!unit_type_is_enemy(37), "gamma");
        assert!(unit_type_is_enemy(61), "block keeps UnitType default");
    }

    #[test]
    fn core_env_support_matches_official_planet_defaults() {
        let erekir_env = 16 | 1;
        assert!(unit_supports_env(58, erekir_env));
        assert!(!unit_supports_env(36, erekir_env));
        let default_env = RULES_ENV_DEFAULT;
        assert!(unit_supports_env(36, default_env));
        assert!(unit_supports_env(58, default_env));
    }

    #[test]
    fn logic_controllable_flag_matches_desktop_1605_sources() {
        // Every regular unit is logic-controllable...
        for (id, _) in UNIT_NAMES {
            let name = unit_name_from_id(*id).unwrap();
            match *id {
                46 | 53 | 55 | 62..=68 => {
                    assert!(
                        !unit_type_logic_controllable(*id),
                        "{name} must not be logic-controllable"
                    );
                }
                _ => assert!(
                    unit_type_logic_controllable(*id),
                    "{name} must be logic-controllable"
                ),
            }
        }
        // Unknown ids (outside the 0..=69 registry) keep the permissive
        // default: only the known 160.5 non-controllable types are
        // refused, and they must not panic.
        assert!(unit_type_logic_controllable(-1));
        assert!(unit_type_logic_controllable(70));
    }
}
