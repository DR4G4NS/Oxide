#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::OnceLock;

static BLOCK_REQUIREMENTS: OnceLock<HashMap<i16, Vec<(usize, i32)>>> = OnceLock::new();
static BLOCK_SIZES: OnceLock<HashMap<i16, u8>> = OnceLock::new();
static BLOCK_BUILD_TIMES: OnceLock<HashMap<i16, f32>> = OnceLock::new();
static BLOCK_BEAM_RANGES: OnceLock<HashMap<i16, i32>> = OnceLock::new();
static BLOCK_COMBAT: OnceLock<HashMap<i16, (f32, f32)>> = OnceLock::new();
static BLOCK_NAVIGATION: OnceLock<Vec<BlockNavigation>> = OnceLock::new();
static BLOCK_PATHING: OnceLock<HashMap<i16, BlockPathing>> = OnceLock::new();
static BLOCK_PLACEMENT: OnceLock<HashMap<i16, BlockPlacement>> = OnceLock::new();
static UNIT_MOVEMENT: OnceLock<HashMap<i16, UnitMovement>> = OnceLock::new();
type UnitRequirement = (i16, i32);
type UnitRecipe = (f32, Vec<UnitRequirement>);
static UNIT_REQUIREMENTS: OnceLock<HashMap<i16, UnitRecipe>> = OnceLock::new();
static UNIT_WEAPONS: OnceLock<HashMap<i16, Vec<UnitWeapon>>> = OnceLock::new();
static UNIT_INVENTORY: OnceLock<HashMap<i16, UnitInventoryEntry>> = OnceLock::new();

/// Initialized values exported by ExportBlockStats. Storage and logic
/// consumers still apply any building-specific overrides.
#[derive(Clone, Copy, Debug, Default)]
pub struct BlockStats {
    pub flags: u32,
    pub items: i32,
    pub liquids: f32,
    pub always_allow_deposit: bool,
    /// Raw content capacities are also exposed for blocks lacking a module.
    pub item_capacity: i32,
    pub liquid_capacity: f32,
    pub power_capacity: f32,
    pub range: f32,
    pub liquid_filter: u32,
    pub item_filter: u32,
    pub has_building: bool,
    pub has_items: bool,
    pub has_liquids: bool,
    /// The first output of a generic crafter, or -1.
    pub output_liquid: i16,
    /// -2 selects a floor drop, -1 is not a pump, otherwise the fixed output.
    pub pump_liquid: i16,
    pub floor_speed: f32,
    pub floor_drag: f32,
    pub drown_time: f32,
    pub shallow: bool,
    pub is_liquid: bool,
    pub floor_damage: f32,
    pub floor_status: i16,
    pub floor_status_duration: f32,
    pub liquid_drop: i16,
    pub liquid_multiplier: f32,
    pub size: u8,
    pub insulated: bool,
    pub base_explosiveness: f32,
    pub explosiveness_scale: f32,
    pub flammability_scale: f32,
    pub explosion_item_cap: i32,
    pub buffered_power: bool,
    pub targetable: bool,
    pub target_priority: f32,
    pub deflect_chance: f32,
    pub lightning_chance: f32,
    pub lightning_damage: f32,
    pub lightning_length: i32,
    pub shield_health: f32,
    pub break_cooldown: f32,
    pub regen_speed: f32,
    pub absorb_lasers: bool,
    pub can_overdrive: bool,
    pub has_power: bool,
    pub power_usage: f32,
    /// Building.version for MSAV, BuildPayload and world streams.
    pub revision: u8,
    pub unloadable: bool,
    pub is_duct: bool,
    pub no_update_disabled: bool,
    pub liquid_pressure: f32,
    pub instant_transfer: bool,
    pub output_items: bool,
    /// Size of the initialized subclass data without any variable-length contents.
    pub empty_tail: usize,
    pub separate_item_capacity: bool,
    pub instant_deconstruct: bool,
    /// Logic-configurable item, block, liquid, unit type and clear handlers.
    pub logic_config: u8,
    pub fuel_duration: f32,
    pub power_production: f32,
    pub craft_time: f32,
    pub warmup_speed: f32,
    pub heat_output: f32,
    pub heat_rate: f32,
    pub suppressable: bool,
    pub unit_move_breakable: bool,
    pub rebuildable: bool,
    pub conveyor_or_conduit: bool,
    pub crush_fragile: bool,
    pub crush_damage_multiplier: f32,
    pub base_score: f32,
    pub category: u8,
    pub drill: bool,
    pub resource_anchor: bool,
    pub sandbox_only: bool,
    pub payload_path: bool,
    pub solidifies: bool,
    pub placeable_floor: bool,
    pub floating: bool,
    pub placeable_liquid: bool,
    pub requires_water: bool,
    pub env_enabled: i32,
    pub env_required: i32,
    pub env_disabled: i32,
    pub attack_range: f32,
}

static BLOCK_STATS: &[BlockStats] = &include!(concat!(env!("OUT_DIR"), "/block_stats.rs"));

pub fn block_stats(id: i16) -> BlockStats {
    BLOCK_STATS.get(id as usize).copied().unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ItemStats {
    pub explosiveness: f32,
    pub flammability: f32,
    pub radioactivity: f32,
    pub charge: f32,
    pub hardness: u8,
    pub cost: f32,
    pub health_scaling: f32,
    pub low_priority: bool,
    pub buildable: bool,
    pub serpulo: bool,
    pub erekir: bool,
    pub sun: bool,
    pub removed: bool,
}

pub fn item_stats(id: i16) -> Option<&'static ItemStats> {
    static DATA: &[ItemStats] = &include!(concat!(env!("OUT_DIR"), "/item_stats.rs"));
    DATA.get(id as usize)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LiquidStats {
    pub explosiveness: f32,
    pub flammability: f32,
    pub temperature: f32,
    pub heat_capacity: f32,
    pub viscosity: f32,
    pub gas: bool,
    pub coolant: bool,
    pub block_reactive: bool,
    pub move_through_blocks: bool,
    pub incinerable: bool,
    pub boil_point: f32,
    pub cap_puddles: bool,
    /// Liquid ids on whose surface this liquid pools instead of reacting.
    pub can_stay_on: u32,
    pub spread_target: i16,
    pub max_spread: f32,
    pub spread_conversion: f32,
    pub spread_damage: f32,
    pub remove_scaling: f32,
    pub effect: i16,
}

pub fn liquid_stats(id: i16) -> Option<&'static LiquidStats> {
    static DATA: &[LiquidStats] = &include!(concat!(env!("OUT_DIR"), "/liquid_stats.rs"));
    DATA.get(id as usize)
}

/// Initialized Block.itemDrop and Floor.wallOre. A natural solid block
/// can expose its own item (graphitic wall) or its wall ore overlay.
#[derive(Clone, Copy)]
pub struct OreDrop {
    pub item: i16,
    pub hardness: u8,
    pub wall_ore: bool,
}

pub fn ore_drop(block: i16) -> Option<OreDrop> {
    static DROPS: OnceLock<HashMap<i16, OreDrop>> = OnceLock::new();
    DROPS
        .get_or_init(|| {
            include_str!("ore_drops.tsv")
                .lines()
                .skip(1)
                .map(|line| {
                    let mut fields = line.split('\t');
                    let id = fields.next().unwrap().parse().unwrap();
                    let item = fields.next().unwrap().parse().unwrap();
                    let hardness = fields.next().unwrap().parse().unwrap();
                    let wall_ore = fields.next().unwrap().parse().unwrap();
                    (
                        id,
                        OreDrop {
                            item,
                            hardness,
                            wall_ore,
                        },
                    )
                })
                .collect()
        })
        .get(&block)
        .copied()
}

pub fn floor_drop(floor: i16, overlay: i16) -> Option<(i16, u8)> {
    let drop = ore_drop(overlay).or_else(|| ore_drop(floor))?;
    Some((drop.item, drop.hardness))
}

pub fn wall_drop(block: i16, overlay: i16) -> Option<(i16, u8)> {
    if !block_navigation(block).solid {
        return None;
    }
    let drop = ore_drop(block)
        .or_else(|| ore_drop(overlay).filter(|d| d.wall_ore && !block_pathing(block).synthetic))?;
    Some((drop.item, drop.hardness))
}

/// ContentType ordinal and ID in the initialized vanilla registry.
pub(crate) fn valid_content_id(kind: u8, id: i16) -> bool {
    static COUNTS: OnceLock<Vec<i16>> = OnceLock::new();
    let counts = COUNTS.get_or_init(|| {
        include_str!("content_counts.tsv")
            .lines()
            .skip(1)
            .enumerate()
            .map(|(index, line)| {
                let mut fields = line.split('\t');
                assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), index);
                fields.nth(1).unwrap().parse().unwrap()
            })
            .collect()
    });
    id >= 0
        && counts
            .get(usize::from(kind))
            .is_some_and(|&limit| id < limit)
}

#[derive(Clone, Copy, Default)]
pub struct BlockNavigation {
    pub solid: bool,
    pub team_passable: bool,
    pub floor: bool,
    pub deep: bool,
    pub damages: bool,
    pub liquid: bool,
}

#[derive(Clone, Copy, Default)]
pub struct BlockPathing {
    pub synthetic: bool,
    pub fills_tile: bool,
    pub force_dark: bool,
}

pub fn block_pathing(block: i16) -> BlockPathing {
    *BLOCK_PATHING
        .get_or_init(|| {
            include_str!("block_pathing.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let mut fields = line.split('\t');
                    let id = fields.next().unwrap().parse().unwrap();
                    let synthetic = fields.next().unwrap().parse().unwrap();
                    let fills_tile = fields.next().unwrap().parse().unwrap();
                    let force_dark = fields.next().unwrap().parse().unwrap();
                    (
                        id,
                        BlockPathing {
                            synthetic,
                            fills_tile,
                            force_dark,
                        },
                    )
                })
                .collect()
        })
        .get(&block)
        .unwrap_or(&BlockPathing::default())
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Replacement {
    #[default]
    Ordinary,
    Core,
    Conveyor,
    Stack,
    StaticWall,
    ClearWall,
    ClearOre,
}

#[derive(Clone, Copy, Default)]
pub struct BlockPlacement {
    pub size: u8,
    pub group: u8,
    pub replaceable: bool,
    pub always_replace: bool,
    pub rotate: bool,
    pub quick_rotate: bool,
    pub privileged: bool,
    any_replace: bool,
    family: i16,
    kind: Replacement,
    synthetic: bool,
    pub allow_repair: bool,
    pub instant_build: bool,
    pub breakable: bool,
    pub overlap: f32,
}

pub fn block_placement(block: i16) -> BlockPlacement {
    *BLOCK_PLACEMENT
        .get_or_init(|| {
            include_str!("block_placement.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let mut fields = line.split('\t');
                    let id = fields.next().unwrap().parse().unwrap();
                    let size = fields.next().unwrap().parse().unwrap();
                    let group = match fields.next().unwrap() {
                        "none" => 0,
                        "walls" => 1,
                        "projectors" => 2,
                        "turrets" => 3,
                        "transportation" => 4,
                        "power" => 5,
                        "liquids" => 6,
                        "drills" => 7,
                        "units" => 8,
                        "logic" => 9,
                        "payloads" => 10,
                        "heat" => 11,
                        other => panic!("unknown official block group {other}"),
                    };
                    let replaceable = fields.next().unwrap().parse().unwrap();
                    let always_replace = fields.next().unwrap().parse().unwrap();
                    let rotate = fields.next().unwrap().parse().unwrap();
                    let quick_rotate = fields.next().unwrap().parse().unwrap();
                    let privileged = fields.next().unwrap().parse().unwrap();
                    (
                        id,
                        BlockPlacement {
                            size,
                            group,
                            replaceable,
                            always_replace,
                            rotate,
                            quick_rotate,
                            privileged,
                            any_replace: fields.next().unwrap().parse().unwrap(),
                            family: fields.next().unwrap().parse().unwrap(),
                            kind: match fields.next().unwrap() {
                                "ordinary" => Replacement::Ordinary,
                                "core" => Replacement::Core,
                                "belt" => Replacement::Conveyor,
                                "stack" => Replacement::Stack,
                                "wall" => Replacement::StaticWall,
                                "clearWall" => Replacement::ClearWall,
                                "clearOre" => Replacement::ClearOre,
                                other => panic!("invalid replacement rule {other}"),
                            },
                            synthetic: fields.next().unwrap().parse().unwrap(),
                            allow_repair: fields.next().unwrap().parse().unwrap(),
                            instant_build: fields.next().unwrap().parse().unwrap(),
                            breakable: fields.next().unwrap().parse().unwrap(),
                            overlap: fields.next().unwrap().parse().unwrap(),
                        },
                    )
                })
                .collect()
        })
        .get(&block)
        .unwrap_or(&BlockPlacement::default())
}

/// Vanilla replacement groups plus the block-specific exceptions. The
/// family is the first content ID sharing a non-anonymous base class.
pub fn block_can_replace(new_block: i16, existing_block: i16) -> bool {
    use Replacement::*;
    let new = block_placement(new_block);
    let old = block_placement(existing_block);
    match (new.kind, old.kind) {
        (ClearOre, _) | (StaticWall, StaticWall) => return true,
        (ClearWall, _) => return existing_block != 0 && !old.synthetic,
        (Core, Core) if new_block != existing_block && new.size >= old.size => return true,
        (Conveyor, Stack) => return false,
        _ => {}
    }
    if old.always_replace {
        return true;
    }
    if old.privileged || !old.replaceable {
        return false;
    }
    if new_block == existing_block {
        return new.rotate && new.quick_rotate;
    }
    new.group != 0
        && new.group == old.group
        && (new.size == old.size
            || (new.size > old.size
                && (new.any_replace || new.family >= 0 && new.family == old.family)))
}

#[derive(Clone, Copy, Default)]
pub struct UnitMovement {
    pub hit_size: f32,
    pub physics: bool,
    pub allow_leg_step: bool,
    pub leg_physics_layer: bool,
    pub flying: bool,
    pub naval: bool,
}

/// One player-triggerable weapon mount from the official v158.1 unit table.
///
/// Repair beams, point-defense mounts and the builder beam use non-projectile
/// services (healing/interception/construction) and therefore stay out of
/// this list. Every ordinary projectile row is driven by `Unit.isShooting`,
/// including each independently reloading side mount.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitWeapon {
    pub reload: f32,
    pub shots: u8,
    pub bullet_id: i16,
    pub speed: f32,
    pub damage: f32,
    pub lifetime: f32,
    pub splash_damage: f32,
    pub splash_radius: f32,
    pub pierce_units: bool,
    pub pierce_buildings: bool,
    pub status_effect: i16,
    pub status_duration: f32,
    /// Vanilla `Weapon.mirror` (JAR default TRUE): UnitType.init appends a
    /// flipped copy (local x negated) and both mounts fire on the reload.
    pub mirror: bool,
    /// Vanilla `Weapon.x` of the primary mount in world units; the flipped
    /// mount fires from `-mount_x`.
    pub mount_x: f32,
}

fn autonomous_unit_weapon(bullet_id: i16) -> bool {
    matches!(
        bullet_id,
        // repair beams
        19 | 50 | 55 |
        // point-defense mounts
        54 | 58 | 59 | 61 | 62 | 63 | 64 | 91 |
        // Manually controllable RepairBeamWeapon core tools use a healing
        // ray service, not Projectile/Bullet damage.
        108 | 109 | 111 |
        // BuildWeapon (incite)
        110
    )
}

/// Player-triggerable mounts for `unit`, in the same stable order as
/// `UnitType.weapons`. The TSV is generated from the desktop 158.1 content
/// registry, so new content rows become authoritative without duplicating a
/// second hand-written unit-id switch in the simulation.
pub fn unit_weapons(unit: i16) -> &'static [UnitWeapon] {
    UNIT_WEAPONS
        .get_or_init(|| {
            let mut by_unit: HashMap<i16, Vec<UnitWeapon>> = HashMap::new();
            for line in include_str!("unit_weapons.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
            {
                let mut fields = line.split('\t');
                let unit: i16 = fields.next().unwrap().parse().unwrap();
                let _unit_name = fields.next().unwrap();
                let _weapon_name = fields.next().unwrap();
                let reload = fields.next().unwrap().parse().unwrap();
                let shots = fields.next().unwrap().parse().unwrap();
                let bullet_id = fields.next().unwrap().parse().unwrap();
                let speed = fields.next().unwrap().parse().unwrap();
                let damage = fields.next().unwrap().parse().unwrap();
                let lifetime = fields.next().unwrap().parse().unwrap();
                let splash_damage = fields.next().unwrap().parse().unwrap();
                let splash_radius = fields.next().unwrap().parse().unwrap();
                let pierce_units = fields.next().unwrap().parse().unwrap();
                let pierce_buildings = fields.next().unwrap().parse().unwrap();
                let raw_status: i16 = fields.next().unwrap().parse().unwrap();
                let status_duration = fields.next().unwrap().parse().unwrap();
                let mirror: bool = fields.next().unwrap().parse().unwrap();
                let mount_x: f32 = fields.next().unwrap().parse().unwrap();
                if autonomous_unit_weapon(bullet_id) {
                    continue;
                }
                by_unit.entry(unit).or_default().push(UnitWeapon {
                    reload,
                    shots,
                    bullet_id,
                    speed,
                    damage,
                    lifetime,
                    splash_damage,
                    splash_radius,
                    pierce_units,
                    pierce_buildings,
                    // Status id 0 in the exported table is StatusEffects.none.
                    status_effect: if raw_status == 0 { -1 } else { raw_status },
                    status_duration: if raw_status == 0 {
                        0.0
                    } else {
                        status_duration
                    },
                    mirror,
                    mount_x,
                });
            }
            by_unit
        })
        .get(&unit)
        .map_or(&[], Vec::as_slice)
}

pub fn unit_movement(unit: i16) -> UnitMovement {
    *UNIT_MOVEMENT
        .get_or_init(|| {
            include_str!("unit_movement.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let mut fields = line.split('\t');
                    let id = fields.next().unwrap().parse().unwrap();
                    let hit_size = fields.next().unwrap().parse().unwrap();
                    let physics = fields.next().unwrap().parse().unwrap();
                    let allow_leg_step = fields.next().unwrap().parse().unwrap();
                    let leg_physics_layer = fields.next().unwrap().parse().unwrap();
                    let flying = fields.next().unwrap().parse().unwrap();
                    let naval = fields.next().unwrap().parse().unwrap();
                    (
                        id,
                        UnitMovement {
                            hit_size,
                            physics,
                            allow_leg_step,
                            leg_physics_layer,
                            flying,
                            naval,
                        },
                    )
                })
                .collect()
        })
        .get(&unit)
        .unwrap_or(&UnitMovement::default())
}

/// Official `Floor.status` / `statusDuration` for environment floors.
pub fn floor_status(floor: i16) -> (i16, f32) {
    let stats = block_stats(floor);
    if stats.floor_status_duration > 0.0 {
        (stats.floor_status, stats.floor_status_duration)
    } else {
        (-1, 0.0)
    }
}

pub fn unit_hovering(unit: i16) -> bool {
    super::unit_types::unit_stats(unit).is_some_and(|stats| stats.hovering)
}

/// P2-B1: one row from `unit_inventory.tsv` classifying vanilla AI support.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitInventoryEntry {
    pub id: i16,
    pub name: &'static str,
    pub spawnable: &'static str,
    pub default_controller: &'static str,
    pub movement: &'static str,
    pub target_selection: &'static str,
    pub weapons: &'static str,
    pub payload: &'static str,
    pub mine_build: &'static str,
    pub path_cost: &'static str,
    pub rust_status: &'static str,
}

impl UnitInventoryEntry {
    pub fn simulation_supported(&self) -> bool {
        matches!(self.rust_status, "FULL" | "PARTIAL")
    }

    pub fn strict_rejected(&self) -> bool {
        self.rust_status == "REJECTED"
    }
}

/// Inventory row for a vanilla unit id, if registered (0..=69).
pub fn unit_inventory(unit: i16) -> Option<&'static UnitInventoryEntry> {
    UNIT_INVENTORY
        .get_or_init(|| {
            include_str!("unit_inventory.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let mut fields = line.split('\t');
                    let id: i16 = fields.next().unwrap().parse().unwrap();
                    let entry = UnitInventoryEntry {
                        id,
                        name: fields.next().unwrap(),
                        spawnable: fields.next().unwrap(),
                        default_controller: fields.next().unwrap(),
                        movement: fields.next().unwrap(),
                        target_selection: fields.next().unwrap(),
                        weapons: fields.next().unwrap(),
                        payload: fields.next().unwrap(),
                        mine_build: fields.next().unwrap(),
                        path_cost: fields.next().unwrap(),
                        rust_status: fields.next().unwrap(),
                    };
                    (id, entry)
                })
                .collect()
        })
        .get(&unit)
}

/// Whether the server can simulate this vanilla unit (has `enemy_spec`).
pub fn unit_simulation_supported(unit: i16) -> bool {
    unit_inventory(unit).is_some_and(|entry| entry.simulation_supported())
}

pub fn block_requirements(block: i16) -> &'static [(usize, i32)] {
    BLOCK_REQUIREMENTS
        .get_or_init(|| {
            include_str!("block_requirements.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let mut fields = line.split('\t');
                    let block = fields.next().unwrap().parse().unwrap();
                    let requirements = fields
                        .map(|field| {
                            let (item, amount) = field.split_once(':').unwrap();
                            (item.parse().unwrap(), amount.parse().unwrap())
                        })
                        .collect();
                    (block, requirements)
                })
                .collect()
        })
        .get(&block)
        .map_or(&[], Vec::as_slice)
}

pub fn is_player_buildable(block: i16, sandbox: bool) -> bool {
    !block_requirements(block).is_empty() || (sandbox && (410..=418).contains(&block))
}

pub fn block_size(block: i16) -> u8 {
    *BLOCK_SIZES
        .get_or_init(|| {
            include_str!("block_sizes.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let (block, size) = line.split_once('\t').unwrap();
                    (block.parse().unwrap(), size.parse().unwrap())
                })
                .collect()
        })
        .get(&block)
        .unwrap_or(&1)
}

pub fn block_build_time(block: i16) -> f32 {
    *BLOCK_BUILD_TIMES
        .get_or_init(|| {
            include_str!("block_build_times.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let (block, time) = line.split_once('\t').unwrap();
                    (block.parse().unwrap(), time.parse().unwrap())
                })
                .collect()
        })
        .get(&block)
        .unwrap_or(&20.0)
}

/// Official `BeamNode.range` in blocks (BeamNode.java field + Blocks.java
/// overrides). Only BeamNode subclasses appear; other blocks have none.
pub fn block_beam_range(block: i16) -> Option<i32> {
    BLOCK_BEAM_RANGES
        .get_or_init(|| {
            include_str!("block_beam_ranges.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let (block, range) = line.split_once('\t').unwrap();
                    (block.parse().unwrap(), range.parse().unwrap())
                })
                .collect()
        })
        .get(&block)
        .copied()
}

pub fn unit_requirements(unit: i16) -> Option<(f32, &'static [(i16, i32)])> {
    UNIT_REQUIREMENTS
        .get_or_init(|| {
            include_str!("unit_requirements.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let mut fields = line.split('\t');
                    let unit = fields.next().unwrap().parse().unwrap();
                    let build_time = fields.next().unwrap().parse().unwrap();
                    let requirements = fields
                        .map(|field| {
                            let (item, amount) = field.split_once(':').unwrap();
                            (item.parse().unwrap(), amount.parse().unwrap())
                        })
                        .collect();
                    (unit, (build_time, requirements))
                })
                .collect()
        })
        .get(&unit)
        .map(|(time, requirements)| (*time, requirements.as_slice()))
}

fn block_combat(block: i16) -> (f32, f32) {
    *BLOCK_COMBAT
        .get_or_init(|| {
            include_str!("block_combat.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(|line| {
                    let mut fields = line.split('\t');
                    let block = fields.next().unwrap().parse().unwrap();
                    let health = fields.next().unwrap().parse().unwrap();
                    let armor = fields.next().unwrap().parse().unwrap();
                    (block, (health, armor))
                })
                .collect()
        })
        .get(&block)
        .unwrap_or(&(1.0, 0.0))
}

/// Maximum building health after official base-content initialization.
pub fn block_health(block: i16) -> f32 {
    block_combat(block).0
}

/// Flat building armor used by `Damage.applyArmor`.
pub fn block_armor(block: i16) -> f32 {
    block_combat(block).1
}

/// Floor movement values are initialized by the content loader. Treat
/// unknown terrain in old saves as neutral ground.
pub fn floor_speed_multiplier(floor: i16) -> f32 {
    BLOCK_STATS
        .get(floor as usize)
        .map_or(1.0, |s| s.floor_speed)
}

pub fn floor_drag_multiplier(floor: i16) -> f32 {
    BLOCK_STATS
        .get(floor as usize)
        .map_or(1.0, |s| s.floor_drag)
}

pub fn floor_drown_time(floor: i16) -> f32 {
    block_stats(floor).drown_time
}

pub fn drown_time_multiplier(unit: i16) -> f32 {
    super::unit_types::unit_stats(unit).map_or(1.0, |s| s.drown_time_multiplier)
}

/// Floor attributes used by AttributeCrafter / SolidPump (heat / water / spores).
pub fn floor_attribute(floor: i16, attribute: FloorAttribute) -> f32 {
    match (attribute, floor) {
        (FloorAttribute::Water, 21..=27 | 59) => 1.0,
        (FloorAttribute::Heat, 37) => 0.5,  // hotrock
        (FloorAttribute::Heat, 38) => 0.75, // magmarock
        (FloorAttribute::Heat, 30) => 1.0,  // molten-slag
        (FloorAttribute::Spores, 23..=25) => 0.15,
        (FloorAttribute::Spores, 43) => 1.0, // spore-moss
        _ => 0.0,
    }
}

/// Sum of `Floor.attributes` over a `size × size` footprint (Building.sumAttribute).
pub fn attribute_sum(
    floors: &[i16],
    width: i32,
    height: i32,
    tile_x: i32,
    tile_y: i32,
    size: i32,
    attribute: FloorAttribute,
) -> f32 {
    let mut sum = 0.0;
    for dy in 0..size.max(1) {
        for dx in 0..size.max(1) {
            let fx = tile_x + dx;
            let fy = tile_y + dy;
            if fx >= 0 && fy >= 0 && fx < width && fy < height {
                let index = (fy * width + fx) as usize;
                if let Some(floor) = floors.get(index) {
                    sum += floor_attribute(*floor, attribute);
                }
            }
        }
    }
    sum
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorAttribute {
    Water,
    Heat,
    Spores,
}

/// Liquid floors per official 159.7 desktop.jar (`Floor.isLiquid`). Shallow
/// water is a high-cost ground tile, not a wall (`Pathfinder.costGround`).
pub fn floor_is_liquid(floor: i16) -> bool {
    block_navigation(floor).liquid
}

pub fn block_navigation(block: i16) -> BlockNavigation {
    *BLOCK_NAVIGATION
        .get_or_init(|| {
            include_str!("block_navigation.tsv")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .enumerate()
                .map(|(id, line)| {
                    let mut fields = line.split('\t');
                    assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), id);
                    let mut flag = || fields.next().unwrap().parse::<bool>().unwrap();
                    BlockNavigation {
                        solid: flag(),
                        team_passable: flag(),
                        floor: flag(),
                        deep: flag(),
                        damages: flag(),
                        liquid: flag(),
                    }
                })
                .collect()
        })
        .get(block as usize)
        .unwrap_or(&BlockNavigation::default())
}

/// Official `Building.checkSolid()` for doors (`Door`/`AutoDoor`: `!open`)
/// and `Block.solid` for every other block. Closed doors are path-solid even
/// though `block_navigation.tsv` records `solid=false` (`solidifes=true`).
pub fn building_check_solid(block: i16, door_open: bool) -> bool {
    match block {
        228 | 229 | 239 => !door_open,
        _ => block_navigation(block).solid,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Item {
    Copper = 0,
    Lead = 1,
    Metaglass = 2,
    Graphite = 3,
    Sand = 4,
    Coal = 5,
    Titanium = 6,
    Thorium = 7,
    Scrap = 8,
    Silicon = 9,
    Plastanium = 10,
    PhaseFabric = 11,
    SurgeAlloy = 12,
    SporePod = 13,
    BlastCompound = 14,
    Pyratite = 15,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Liquid {
    Water = 0,
    Slag = 1,
    Oil = 2,
    Cryofluid = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum BlockType {
    Conveyor = 0,
    Router = 1,
    Junction = 2,
    Turret = 3,
    CoreShard = 4,
    CoreFoundation = 5,
    CoreNucleus = 6,
    PowerNode = 7,
    SolarPanel = 8,
    Battery = 9,
    Wall = 10,
    Factory = 11,
}

pub struct ContentRegistry {
    pub items: HashMap<u16, Item>,
    pub liquids: HashMap<u16, Liquid>,
    pub blocks: HashMap<u16, BlockType>,
}

impl Default for ContentRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ContentRegistry {
    pub fn new() -> Self {
        let mut items = HashMap::new();
        items.insert(Item::Copper as u16, Item::Copper);
        items.insert(Item::Lead as u16, Item::Lead);
        items.insert(Item::Metaglass as u16, Item::Metaglass);
        items.insert(Item::Graphite as u16, Item::Graphite);
        items.insert(Item::Sand as u16, Item::Sand);
        items.insert(Item::Coal as u16, Item::Coal);
        items.insert(Item::Titanium as u16, Item::Titanium);
        items.insert(Item::Thorium as u16, Item::Thorium);
        items.insert(Item::Scrap as u16, Item::Scrap);
        items.insert(Item::Silicon as u16, Item::Silicon);
        items.insert(Item::Plastanium as u16, Item::Plastanium);
        items.insert(Item::PhaseFabric as u16, Item::PhaseFabric);
        items.insert(Item::SurgeAlloy as u16, Item::SurgeAlloy);
        items.insert(Item::SporePod as u16, Item::SporePod);
        items.insert(Item::BlastCompound as u16, Item::BlastCompound);
        items.insert(Item::Pyratite as u16, Item::Pyratite);

        let mut liquids = HashMap::new();
        liquids.insert(Liquid::Water as u16, Liquid::Water);
        liquids.insert(Liquid::Slag as u16, Liquid::Slag);
        liquids.insert(Liquid::Oil as u16, Liquid::Oil);
        liquids.insert(Liquid::Cryofluid as u16, Liquid::Cryofluid);

        let mut blocks = HashMap::new();
        blocks.insert(BlockType::Conveyor as u16, BlockType::Conveyor);
        blocks.insert(BlockType::Router as u16, BlockType::Router);
        blocks.insert(BlockType::Junction as u16, BlockType::Junction);
        blocks.insert(BlockType::Turret as u16, BlockType::Turret);
        blocks.insert(BlockType::CoreShard as u16, BlockType::CoreShard);
        blocks.insert(BlockType::CoreFoundation as u16, BlockType::CoreFoundation);
        blocks.insert(BlockType::CoreNucleus as u16, BlockType::CoreNucleus);
        blocks.insert(BlockType::PowerNode as u16, BlockType::PowerNode);
        blocks.insert(BlockType::SolarPanel as u16, BlockType::SolarPanel);
        blocks.insert(BlockType::Battery as u16, BlockType::Battery);
        blocks.insert(BlockType::Wall as u16, BlockType::Wall);
        blocks.insert(BlockType::Factory as u16, BlockType::Factory);

        Self {
            items,
            liquids,
            blocks,
        }
    }

    pub fn get_item(&self, id: u16) -> Option<Item> {
        self.items.get(&id).copied()
    }

    pub fn get_liquid(&self, id: u16) -> Option<Liquid> {
        self.liquids.get(&id).copied()
    }

    pub fn get_block(&self, id: u16) -> Option<BlockType> {
        self.blocks.get(&id).copied()
    }
}

/// Whether bullets/missiles may pass over a building unless explicitly targeted.
pub fn block_under_bullets(id: i16) -> bool {
    static FLAGS: std::sync::OnceLock<Vec<bool>> = std::sync::OnceLock::new();
    let flags = FLAGS.get_or_init(|| {
        include_str!("block_under_bullets.tsv")
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .enumerate()
            .map(|(index, line)| {
                let mut fields = line.split_whitespace();
                assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), index);
                fields.next().unwrap().parse::<bool>().unwrap()
            })
            .collect()
    });
    usize::try_from(id)
        .ok()
        .and_then(|id| flags.get(id))
        .copied()
        .unwrap_or(false)
}

#[cfg(test)]
mod unit_weapon_tests {
    use super::*;

    const NON_GENERIC_BULLETS: &[i16] = &[
        19, 50, 54, 55, 58, 59, 61, 62, 63, 64, 91, 108, 109, 110, 111,
    ];

    #[derive(Debug)]
    struct RawWeapon {
        unit: i16,
        unit_name: &'static str,
        weapon_name: &'static str,
        weapon: UnitWeapon,
    }

    fn raw_weapons() -> Vec<RawWeapon> {
        include_str!("unit_weapons.tsv")
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .map(|line| {
                let mut fields = line.split('\t');
                let unit = fields.next().unwrap().parse().unwrap();
                let unit_name = fields.next().unwrap();
                let weapon_name = fields.next().unwrap();
                let reload = fields.next().unwrap().parse().unwrap();
                let shots = fields.next().unwrap().parse().unwrap();
                let bullet_id = fields.next().unwrap().parse().unwrap();
                let speed = fields.next().unwrap().parse().unwrap();
                let damage = fields.next().unwrap().parse().unwrap();
                let lifetime = fields.next().unwrap().parse().unwrap();
                let splash_damage = fields.next().unwrap().parse().unwrap();
                let splash_radius = fields.next().unwrap().parse().unwrap();
                let pierce_units = fields.next().unwrap().parse().unwrap();
                let pierce_buildings = fields.next().unwrap().parse().unwrap();
                let raw_status: i16 = fields.next().unwrap().parse().unwrap();
                let raw_status_duration = fields.next().unwrap().parse().unwrap();
                let mirror: bool = fields.next().unwrap().parse().unwrap();
                let mount_x: f32 = fields.next().unwrap().parse().unwrap();
                assert!(fields.next().is_none(), "unexpected TSV field in {line}");
                RawWeapon {
                    unit,
                    unit_name,
                    weapon_name,
                    weapon: UnitWeapon {
                        reload,
                        shots,
                        bullet_id,
                        speed,
                        damage,
                        lifetime,
                        splash_damage,
                        splash_radius,
                        pierce_units,
                        pierce_buildings,
                        status_effect: if raw_status == 0 { -1 } else { raw_status },
                        status_duration: if raw_status == 0 {
                            0.0
                        } else {
                            raw_status_duration
                        },
                        mirror,
                        mount_x,
                    },
                }
            })
            .collect()
    }

    fn player_controllable(unit: i16) -> bool {
        // MissileUnitType plus manifold/assembly-drone/scathe missiles have
        // `playerControllable=false` in the official v160.5 registry.
        !matches!(unit, 46 | 53 | 55 | 62..=68)
    }

    #[test]
    fn unit_weapon_registry_matches_every_offensive_tsv_field_and_order() {
        let raw = raw_weapons();
        assert_eq!(raw.len(), 91, "the v160.5 export has 91 mount rows");

        let mut expected: HashMap<i16, Vec<UnitWeapon>> = HashMap::new();
        for row in &raw {
            assert_eq!(
                crate::game::unit_types::unit_name_from_id(row.unit),
                Some(row.unit_name),
                "unit id/name mismatch in TSV"
            );
            assert!(row.weapon.reload > 0.0 && row.weapon.reload.is_finite());
            assert!(row.weapon.shots > 0);
            assert!(row.weapon.bullet_id >= 0);
            assert!(row.weapon.speed.is_finite() && row.weapon.speed >= 0.0);
            assert!(row.weapon.damage.is_finite() && row.weapon.damage >= 0.0);
            assert!(row.weapon.lifetime.is_finite() && row.weapon.lifetime > 0.0);
            assert!(row.weapon.splash_damage.is_finite());
            assert!(row.weapon.splash_radius.is_finite());
            assert!(row.weapon.status_duration.is_finite());
            if !NON_GENERIC_BULLETS.contains(&row.weapon.bullet_id) {
                expected.entry(row.unit).or_default().push(row.weapon);
            }
        }

        assert_eq!(expected.values().map(Vec::len).sum::<usize>(), 76);
        for unit in 0..=69 {
            assert_eq!(
                unit_weapons(unit),
                expected.get(&unit).map_or(&[][..], Vec::as_slice),
                "unit {unit} registry must preserve every retained TSV field and mount order"
            );
        }
        assert!(unit_weapons(-1).is_empty());
        assert!(unit_weapons(70).is_empty());
    }

    #[test]
    fn repair_point_defense_and_build_mount_exclusion_is_exact() {
        let raw = raw_weapons();
        let excluded: Vec<_> = raw
            .iter()
            .filter(|row| NON_GENERIC_BULLETS.contains(&row.weapon.bullet_id))
            .map(|row| (row.unit, row.weapon_name, row.weapon.bullet_id))
            .collect();
        assert_eq!(
            excluded,
            vec![
                (8, "repair-beam-weapon-center-large", 19),
                (30, "repair-beam-weapon-center", 50),
                (31, "point-defense-mount", 54),
                (32, "repair-beam-weapon-center", 55),
                (33, "point-defense-mount", 58),
                (33, "point-defense-mount", 59),
                // Navanax plasma mounts keep autoTarget=true and
                // controllable=false; the simulation owns them as one
                // synchronized autonomous group while the unit is possessed.
                (34, "plasma-laser-mount", 61),
                (34, "plasma-laser-mount", 62),
                (34, "plasma-laser-mount", 63),
                (34, "plasma-laser-mount", 64),
                (44, "cleroi-point-defense", 91),
                // These player-controlled Erekir core RepairBeamWeapon mounts
                // are handled by simulation's dedicated repair-beam path, not
                // by generic projectile spawning.
                (58, "", 108),
                (59, "", 109),
                (59, "build-weapon", 110),
                (60, "", 111),
            ]
        );

        for bullet in 0..=195 {
            assert_eq!(
                autonomous_unit_weapon(bullet),
                NON_GENERIC_BULLETS.contains(&bullet),
                "generic-projectile exclusion changed for bullet {bullet}"
            );
        }
        for (unit, _, bullet) in excluded {
            assert!(
                unit_weapons(unit)
                    .iter()
                    .all(|weapon| weapon.bullet_id != bullet),
                "non-generic bullet {bullet} leaked into unit {unit} projectile controls"
            );
        }
        assert!(
            unit_weapons(33).is_empty(),
            "Aegires has only point defense"
        );
        for unit in [58, 59, 60] {
            assert!(
                unit_weapons(unit).is_empty(),
                "Erekir core unit {unit} must use the dedicated RepairBeamWeapon path"
            );
        }
    }

    #[test]
    fn every_player_controllable_unit_with_offensive_rows_is_registered() {
        const EXPECTED: &[(i16, usize)] = &[
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 3),
            (4, 1),
            (5, 1),
            (6, 1),
            (7, 1),
            (8, 1),
            (9, 1),
            (10, 1),
            (11, 1),
            (12, 2),
            (13, 4),
            (14, 2),
            (15, 1),
            (16, 1),
            (17, 1),
            (18, 3),
            (19, 3),
            (21, 1),
            (22, 2),
            (23, 1),
            (25, 2),
            (26, 2),
            (27, 2),
            (28, 2),
            (29, 1),
            (30, 2),
            (31, 1),
            (32, 1),
            (34, 1),
            (35, 1),
            (36, 1),
            (37, 1),
            (38, 1),
            (39, 1),
            (40, 1),
            (41, 3),
            (42, 1),
            (43, 1),
            (44, 1),
            (45, 1),
            (47, 1),
            (48, 1),
            (49, 1),
            (50, 1),
            (51, 1),
            (52, 1),
            (54, 1),
        ];

        let actual: Vec<_> = (0..=69)
            .filter(|unit| player_controllable(*unit))
            .filter_map(|unit| {
                let count = unit_weapons(unit).len();
                (count > 0).then_some((unit, count))
            })
            .collect();
        assert_eq!(actual, EXPECTED);
    }

    #[test]
    fn independently_reloading_mount_groups_fit_runtime_slots_except_navanax() {
        let multiple: Vec<_> = (0..=69)
            .filter_map(|unit| {
                let count = unit_weapons(unit).len();
                (count > 1).then_some((unit, count))
            })
            .collect();
        assert_eq!(
            multiple,
            vec![
                (3, 3),
                (12, 2),
                (13, 4),
                (14, 2),
                (18, 3),
                (19, 3),
                (22, 2),
                (25, 2),
                (26, 2),
                (27, 2),
                (28, 2),
                (30, 2),
                (41, 3),
            ]
        );
        let oversized: Vec<_> = (0..=69)
            .filter_map(|unit| {
                let count = unit_weapons(unit).len();
                (count > 4).then_some((unit, count))
            })
            .collect();
        assert!(oversized.is_empty());
        assert_eq!(
            unit_weapons(34)
                .iter()
                .map(|weapon| weapon.bullet_id)
                .collect::<Vec<_>>(),
            vec![60]
        );
    }

    #[test]
    fn representative_weapon_fields_cover_none_status_splash_and_piercing() {
        assert_eq!(
            unit_weapons(3)[0],
            UnitWeapon {
                reload: 45.0,
                shots: 3,
                bullet_id: 10,
                speed: 8.0,
                damage: 70.0,
                lifetime: 27.0,
                splash_damage: 0.0,
                splash_radius: -1.0,
                pierce_units: false,
                pierce_buildings: false,
                status_effect: -1,
                status_duration: 0.0,
                mirror: true,
                mount_x: 16.0,
            }
        );
        assert_eq!(
            unit_weapons(11)[0],
            UnitWeapon {
                reload: 9.0,
                shots: 1,
                bullet_id: 22,
                speed: 2.5,
                damage: 13.0,
                lifetime: 57.0,
                splash_damage: 0.0,
                splash_radius: -1.0,
                pierce_units: false,
                pierce_buildings: false,
                status_effect: 8,
                status_duration: 120.0,
                mirror: true,
                mount_x: 7.0,
            }
        );
        assert_eq!(
            unit_weapons(40)[0],
            UnitWeapon {
                reload: 80.0,
                shots: 1,
                bullet_id: 70,
                speed: 7.0,
                damage: 90.0,
                lifetime: 28.0,
                splash_damage: 50.0,
                splash_radius: 20.0,
                pierce_units: true,
                pierce_buildings: true,
                status_effect: -1,
                status_duration: 0.0,
                mirror: false,
                mount_x: 0.0,
            }
        );
    }
}
