//! Unit spawn / despawn and enemy-spec resolution. Units facade re-exports
//! through crate::network::units::*.

use crate::network::combat::enemy::hostile_unit_count;
use crate::network::world::*;
use dashmap::DashMap;

use super::*;

pub(crate) fn parse_unit_type(name: &str) -> Option<i16> {
    // P1: delegate to the single unit content registry (desktop 160.5 JAR
    // dump, 70 ids) instead of keeping a second name table here. Numeric
    // ids keep working for console convenience; unregistered names return
    // None so callers fail explicitly (strict mode) instead of guessing.
    crate::game::unit_types::unit_id_from_name(name).or_else(|| name.trim().parse::<i16>().ok())
}

/// Nearest enemy spawn overlay to the core; fallback for `spawn` without x/y.
pub(crate) fn nearest_enemy_spawn(world: &DynamicWorld) -> (i16, i16) {
    let (core_x, core_y) = core_world(world);
    let spawns = world.enemy_spawns.read();
    spawns
        .iter()
        .copied()
        .min_by(|left, right| {
            let dl = (f32::from(left.0) * 8.0 - core_x).powi(2)
                + (f32::from(left.1) * 8.0 - core_y).powi(2);
            let dr = (f32::from(right.0) * 8.0 - core_x).powi(2)
                + (f32::from(right.1) * 8.0 - core_y).powi(2);
            dl.total_cmp(&dr)
        })
        .unwrap_or(spawns[0])
}

/// Console `spawn` implementation: inserts `count` enemy (team 2) units built
/// from the enemy spec table, at the given tile position or at the nearest
/// enemy spawn overlay. Returns the number of units actually inserted.
pub(crate) fn spawn_enemy_units(
    world: &DynamicWorld,
    unit_type: i16,
    count: u32,
    x: Option<i16>,
    y: Option<i16>,
) -> usize {
    let Some(spec) = enemy_spec(unit_type) else {
        return 0;
    };
    // Internal types (`block`, `dummy`, generated turret-unit-build-tower) have specs
    // for wire/persistence parity but are never console-spawnable.
    if crate::game::unit_types::unit_type_internal(unit_type) {
        return 0;
    }
    if count == 0 {
        return 0;
    }
    let (base_x, base_y) = match (x, y) {
        (Some(tile_x), Some(tile_y)) => (f32::from(tile_x) * 8.0, f32::from(tile_y) * 8.0),
        _ => {
            if world.enemy_spawns.read().is_empty() {
                return 0;
            }
            let (tile_x, tile_y) = nearest_enemy_spawn(world);
            (f32::from(tile_x) * 8.0, f32::from(tile_y) * 8.0)
        }
    };
    let mut spawned = 0usize;
    for index in 0..count {
        let id = world.next_enemy_id.fetch_add(1, Ordering::Relaxed);
        // Small cluster so a multi-unit spawn does not stack on one tile.
        let spread = (index % 3) as f32 * 6.0;
        world.enemies.insert(
            id,
            EnemyUnit {
                id,
                unit_type: spec.unit_type,
                entity_class: spec.entity_class,
                team: 2,
                x: base_x + spread,
                y: base_y,
                rotation: -90.0,
                health: spec.health,
                shield: crate::game::unit_types::unit_stats(spec.unit_type)
                    .map_or(0., |s| s.initial_shield),
                status_effect: -1,
                status_duration: f32::MAX,
                statuses: Vec::new(),
                velocity_x: 0.0,
                velocity_y: 0.0,
                elevation: if crate::game::content::unit_movement(spec.unit_type).flying {
                    1.0
                } else {
                    0.0
                },
                payloads: Vec::new(),
                flag: 0.0,
                items: Vec::new(),
                mine_progress: 0.0,
                attack_reload: 0.0,
                secondary_attack_reload: 0.0,
                tertiary_attack_reload: 0.0,
                quaternary_attack_reload: 0.0,
                move_speed: spec.speed,
                attack_damage: spec.attack_damage,
                attack_reload_time: spec.attack_reload,
                attack_range: spec.attack_range,
                authority: UnitAuthority::DefaultAi,
                build_plans: Vec::new(),
                update_building: true,
                // TimedKillUnit self-destruct countdown (all MissileUnitType
                // content): vanilla spawns with time = type.lifetime.
                missile_retarget: 0.0,
                missile_target: None,
                missile_shooter: None,
                navanax_emp_reload: [0.0; 2],
                navanax_emp_side: [false; 2],
                navanax_lasers: Default::default(),
                missile_source_position: None,
                missile_source_generation: None,
                missile_time: if spec.entity_class == 39 {
                    crate::game::unit_types::unit_missile_lifetime(spec.unit_type).unwrap_or(102.0)
                } else {
                    0.0
                },
                status_agg: Default::default(),
                mech_base_rotation: None,
                ability_data: crate::game::unit_types::unit_stats(spec.unit_type)
                    .map_or_else(Vec::new, |stats| stats.initial_abilities()),
                drown_progress: 0.0,
                stored_order: None,
            },
        );
        world.register_unit_group(id);
        spawned += 1;
    }
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    spawned
}

/// Spawn one unit at world-pixel coordinates (used by death abilities).
pub(crate) fn spawn_unit_world(
    world: &DynamicWorld,
    unit_type: i16,
    team: u8,
    x: f32,
    y: f32,
    rotation: f32,
) -> Option<i32> {
    let spec = enemy_spec(unit_type)?;
    let id = world.next_enemy_id.fetch_add(1, Ordering::Relaxed);
    world.enemies.insert(
        id,
        EnemyUnit {
            id,
            unit_type: spec.unit_type,
            entity_class: spec.entity_class,
            team,
            x,
            y,
            rotation,
            health: spec.health,
            shield: crate::game::unit_types::unit_stats(spec.unit_type)
                .map_or(0., |s| s.initial_shield),
            status_effect: -1,
            status_duration: f32::MAX,
            statuses: Vec::new(),
            velocity_x: 0.0,
            velocity_y: 0.0,
            elevation: if crate::game::content::unit_movement(spec.unit_type).flying {
                1.0
            } else {
                0.0
            },
            payloads: Vec::new(),
            flag: 0.0,
            items: Vec::new(),
            mine_progress: 0.0,
            attack_reload: 0.0,
            secondary_attack_reload: 0.0,
            tertiary_attack_reload: 0.0,
            quaternary_attack_reload: 0.0,
            move_speed: spec.speed,
            attack_damage: spec.attack_damage,
            attack_reload_time: spec.attack_reload,
            attack_range: spec.attack_range,
            authority: UnitAuthority::DefaultAi,
            build_plans: Vec::new(),
            update_building: true,
            missile_retarget: 0.0,
            missile_target: None,
            missile_shooter: None,
            navanax_emp_reload: [0.0; 2],
            navanax_emp_side: [false; 2],
            navanax_lasers: Default::default(),
            missile_source_position: None,
            missile_source_generation: None,
            missile_time: if spec.entity_class == 39 {
                crate::game::unit_types::unit_missile_lifetime(spec.unit_type).unwrap_or(102.0)
            } else {
                0.0
            },
            status_agg: Default::default(),
            mech_base_rotation: None,
            ability_data: crate::game::unit_types::unit_stats(spec.unit_type)
                .map_or_else(Vec::new, |stats| stats.initial_abilities()),
            drown_progress: 0.0,
            stored_order: None,
        },
    );
    world.register_unit_group(id);
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    Some(id)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct EnemySpec {
    pub(crate) unit_type: i16,
    pub(crate) entity_class: u8,
    pub(crate) health: f32,
    pub(crate) speed: f32,
    pub(crate) attack_damage: f32,
    pub(crate) attack_reload: f32,
    pub(crate) attack_range: f32,
}

/// RepairFieldAbility(amount, reload, range) triples dumped from the
/// desktop.jar 159.7 content. `amount` is flat health (healPercent = 0):
/// every `reload` ticks the owner heals EVERY damaged allied unit within
/// `range` (Units.nearby includes the owner; buildings are not healed by
/// this ability).
pub(crate) const REPAIR_FIELD_ABILITIES: &[(i16, f32, f32, f32)] = &[
    (5, 10.0, 240.0, 60.0),    // nova
    (21, 5.0, 480.0, 50.0),    // poly
    (24, 130.0, 120.0, 140.0), // oct
];

pub(crate) fn repair_field_spec(unit_type: i16) -> Option<(f32, f32, f32)> {
    REPAIR_FIELD_ABILITIES
        .iter()
        .find(|entry| entry.0 == unit_type)
        .map(|(_, amount, reload, range)| (*amount, *reload, *range))
}

// Keep default wave definitions and every spawn path on the same unit data.
pub(crate) const DAGGER: EnemySpec = registered_spec(0);
pub(crate) const MACE: EnemySpec = registered_spec(1);
pub(crate) const CRAWLER: EnemySpec = registered_spec(10);
pub(crate) const FORTRESS: EnemySpec = registered_spec(2);
pub(crate) const SCEPTER: EnemySpec = registered_spec(3);
pub(crate) const REIGN: EnemySpec = registered_spec(4);
pub(crate) const NOVA: EnemySpec = registered_spec(5);
pub(crate) const PULSAR: EnemySpec = registered_spec(6);
pub(crate) const QUASAR: EnemySpec = registered_spec(7);
pub(crate) const VELA: EnemySpec = registered_spec(8);
pub(crate) const ATRAX: EnemySpec = registered_spec(11);
pub(crate) const SPIROCT: EnemySpec = registered_spec(12);
pub(crate) const FLARE: EnemySpec = registered_spec(15);
pub(crate) const MONO: EnemySpec = registered_spec(20);
pub(crate) const RISSO: EnemySpec = registered_spec(25);
pub(crate) const RETUSA: EnemySpec = registered_spec(30);
pub(crate) const HORIZON: EnemySpec = registered_spec(16);
pub(crate) const ZENITH: EnemySpec = registered_spec(17);
pub(crate) const ANTUMBRA: EnemySpec = registered_spec(18);
pub(crate) const CORVUS: EnemySpec = registered_spec(9);
pub(crate) const TOXOPID: EnemySpec = registered_spec(14);

/// The legacy combat model aggregates multi-shot weapons into one attack.
/// Keep its damage, reload and engagement radius separate from UnitType.range.
const fn registered_spec(unit_type: i16) -> EnemySpec {
    let stats = crate::game::unit_types::UNIT_STATS[unit_type as usize];
    let (attack_damage, attack_reload, attack_range) = match unit_type {
        0 => (9.0, 13.0, 145.0),       // dagger
        1 => (74.0, 22.0, 50.0),       // mace
        2 => (20.0, 60.0, 240.0),      // fortress
        3 => (210.0, 45.0, 216.0),     // scepter
        4 => (80.0, 9.0, 195.0),       // reign
        5 => (13.0, 30.0, 156.0),      // nova
        6 => (45.0, 36.0, 80.0),       // pulsar
        7 => (45.0, 55.0, 160.0),      // quasar
        8 => (35.0, 155.0, 180.0),     // vela
        9 => (560.0, 350.0, 460.0),    // corvus
        10 => (81.0, 24.0, 28.0),      // crawler
        11 => (13.0, 9.0, 100.0),      // atrax
        12 => (46.0, 14.0, 75.0),      // spiroct
        13 => (40.0, 9.0, 180.0),      // arkyid
        14 => (220.0, 30.0, 180.0),    // toxopid
        15 => (27.0, 80.0, 150.0),     // flare
        16 => (27.0, 24.0, 140.0),     // horizon
        17 => (14.0, 40.0, 140.0),     // zenith
        18 => (110.0, 20.0, 200.0),    // antumbra
        19 => (115.0, 45.0, 300.0),    // eclipse
        20 => (0.0, 1.0, 50.0),        // mono
        21 => (12.0, 30.0, 130.0),     // poly
        22 => (10.0, 24.0, 180.0),     // mega
        23 => (374.0, 55.0, 140.0),    // quad
        24 => (0.0, 1.0, 200.0),       // oct
        25 => (9.0, 13.0, 175.5),      // risso
        26 => (43.5, 10.0, 220.0),     // minke
        27 => (85.0, 65.0, 268.0),     // bryde
        28 => (87.0, 45.0, 260.0),     // sei
        29 => (1_250.0, 110.0, 500.0), // omura
        30 => (12.0, 22.0, 100.0),     // retusa
        31 => (23.0, 5.0, 100.0),      // oxynoe
        32 => (25.0, 60.0, 200.0),     // cyerce
        33 => (80.0, 30.0, 180.0),     // aegires
        34 => (110.0, 65.0, 300.0),    // navanax
        35 => (9.0, 13.0, 145.0),      // alpha
        36 => (11.0, 13.0, 150.0),     // beta
        37 => (14.0, 13.0, 160.0),     // gamma
        38 => (30.0, 50.0, 160.0),     // stell
        39 => (36.0, 18.0, 130.0),     // locus
        40 => (90.0, 80.0, 196.0),     // precept
        41 => (112.5, 80.0, 180.0),    // vanquish
        42 => (270.0, 100.0, 280.0),   // conquer
        43 => (30.0, 63.0, 138.0),     // merui
        44 => (22.5, 33.0, 140.0),     // cleroi
        45 => (1.5, 130.0, 100.0),     // anthicus
        46 => (140.0, 1.0, 25.0),      // anthicus-missile
        47 => (38.25, 40.0, 231.0),    // tecta
        48 => (195.0, 130.0, 330.0),   // collaris
        49 => (12.0, 40.0, 150.0),     // elude
        50 => (22.0, 35.0, 90.0),      // avert
        51 => (56.25, 140.0, 180.0),   // obviate
        52 => (52.5, 55.0, 128.0),     // quell
        53 => (110.0, 1.0, 25.0),      // quell-missile
        54 => (2.25, 70.0, 100.0),     // disrupt
        55 => (140.0, 1.0, 25.0),      // disrupt-missile
        56 => (0.0, 1.0, 8.0),         // renale
        57 => (0.0, 1.0, 8.0),         // latum
        58 => (0.0, 20.0, 60.0),       // evoke
        59 => (0.0, 20.0, 60.0),       // incite
        60 => (0.0, 20.0, 65.0),       // emanate
        61 => (0.0, 1.0, 8.0),         // block
        62 => (0.0, 1.0, 8.0),         // manifold
        63 => (0.0, 1.0, 8.0),         // assembly-drone
        64 => (0.0, 1.0, 8.0),         // dummy
        65 => (1_000.0, 1.0, 65.0),    // scathe-missile
        66 => (320.0, 1.0, 120.0),     // scathe-missile-phase
        67 => (1_800.0, 1.0, 40.0),    // scathe-missile-surge
        68 => (180.0, 1.0, 35.0),      // scathe-missile-surge-split
        69 => (0.0, 1.0, 8.0),         // turret-unit-build-tower
        _ => unreachable!(),
    };
    EnemySpec {
        unit_type,
        entity_class: stats.entity_class,
        health: stats.health,
        speed: stats.speed,
        attack_damage,
        attack_reload,
        attack_range,
    }
}

pub(crate) fn enemy_spec(unit_type: i16) -> Option<EnemySpec> {
    ((unit_type as usize) < crate::game::unit_types::UNIT_COUNT).then(|| registered_spec(unit_type))
}
