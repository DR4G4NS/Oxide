//! Unit spawn / despawn and enemy-spec resolution. Units facade re-exports
//! through crate::network::units::*.

use crate::network::world::*;
use crate::network::{
    combat::{enemy::refresh_hostiles, limits::Additions},
    outbound::FrameEmit,
};
use dashmap::DashMap;

use super::*;

/// Each active spawn pushes hittable non-wave units after their move.
/// This runs even between waves. For remote ships VelComp also updates
/// the reported position, so a later marker sees the first displacement.
pub(crate) fn repel_from_spawns(world: &DynamicWorld, u: &mut EnemyUnit, dt: f32, remote: bool) {
    let (team, radius, needs_core) = {
        let rules = world.wave_rules.read();
        if !rules.waves_enabled || rules.wave_team == u.team {
            return;
        }
        let empty = rules.empty_spawn_override && rules.spawn_groups.is_empty();
        if empty && !rules.attack_mode {
            return;
        }
        (rules.wave_team, rules.drop_zone_radius, empty)
    };
    if needs_core && !world.cores.contains_key(&team) {
        return;
    }
    let markers = world.enemy_spawns.read();
    if markers.is_empty() {
        return;
    }
    let Some(size) =
        crate::network::combat::avatar::hittable_size(u.unit_type, !u.payloads.is_empty())
    else {
        return;
    };
    let reach = radius + size * 0.5 + 1.;
    for &(col, row) in markers.iter() {
        let dx = u.x - f32::from(col) * 8.;
        let dy = u.y - f32::from(row) * 8.;
        let d2 = dx * dx + dy * dy;
        if d2 == 0. || d2 >= reach * reach {
            continue;
        }
        let strength = 1.1 - d2.sqrt() / reach;
        let scale = (strength * strength / d2).sqrt();
        let impulse = (dx * scale * (0.45 * dt), dy * scale * (0.45 * dt));
        u.velocity_x += impulse.0;
        u.velocity_y += impulse.1;
        if remote {
            u.x += impulse.0;
            u.y += impulse.1;
        }
    }
}

pub(crate) fn parse_unit_type(name: &str) -> Option<i16> {
    // P1: delegate to the single unit content registry (desktop 160.5 JAR
    // dump, 70 ids) instead of keeping a second name table here. Numeric
    // ids keep working for console convenience; unregistered names return
    // None so callers fail explicitly (strict mode) instead of guessing.
    crate::game::unit_types::unit_id_from_name(name).or_else(|| name.trim().parse::<i16>().ok())
}

/// The console command accepts attack cores as fallback coordinates.
pub(crate) fn console_spawns(world: &DynamicWorld, rules: &WaveRules) -> Vec<(i16, i16)> {
    let mut points = world.enemy_spawns.read().clone();
    if rules.attack_mode && rules.waves_spawn_at_cores {
        for core in team_core_snapshot(world, rules.wave_team) {
            let pos = ((core.position >> 16) as i16, core.position as i16);
            if !points.contains(&pos) {
                points.push(pos);
            }
        }
    }
    points
}

pub(crate) fn nearest_enemy_spawn(world: &DynamicWorld) -> Option<(i16, i16)> {
    let (core_x, core_y) = core_world(world);
    let spawns = console_spawns(world, &world.wave_rules.read());
    spawns.iter().copied().min_by(|left, right| {
        let dl =
            (f32::from(left.0) * 8.0 - core_x).powi(2) + (f32::from(left.1) * 8.0 - core_y).powi(2);
        let dr = (f32::from(right.0) * 8.0 - core_x).powi(2)
            + (f32::from(right.1) * 8.0 - core_y).powi(2);
        dl.total_cmp(&dr)
    })
}

/// Console `spawn` implementation: inserts `count` enemy (team 2) units built
/// from the enemy spec table, at the given tile position or at the nearest
/// enemy spawn overlay. Returns the number of units actually inserted.
pub(crate) fn spawn_enemy_units(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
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
            let Some((tile_x, tile_y)) = nearest_enemy_spawn(world) else {
                return 0;
            };
            (f32::from(tile_x) * 8.0, f32::from(tile_y) * 8.0)
        }
    };
    let mut additions = Additions::new(world, 2, unit_type);
    let mut spawned = 0usize;
    for index in 0..count {
        let spread = (index % 3) as f32 * 6.;
        let unit = new_body(world, spec, 2, (base_x + spread, base_y), -90., false);
        additions.added(world, out, unit.id);
        world.register_unit_group(unit.id);
        world.enemies.insert(unit.id, unit);
        spawned += 1;
    }
    refresh_hostiles(world);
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
    let unit = new_body(world, spec, team, (x, y), rotation, false);
    let id = unit.id;
    world.enemies.insert(id, unit);
    world.register_unit_group(id);
    refresh_hostiles(world);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    Some(id)
}

/// Both autonomous commanders and base builders replenish the ship
/// belonging to the first core, using different limits and timers.
pub(crate) fn reinforce(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    multiplier: usize,
) -> bool {
    use crate::{
        game::unit_types::core_block_unit_type,
        network::{
            buildings::construction::building_world_center, economy::team_unit_count,
            world::team_core_snapshot,
        },
    };
    let cores = team_core_snapshot(world, team);
    let Some(first) = cores.first() else {
        return false;
    };
    let Some(kind) = core_block_unit_type(first.block) else {
        return false;
    };
    if team_unit_count(world, team, kind) >= cores.len() * multiplier {
        return false;
    }
    let mut additions = Additions::new(world, team, kind);
    // Unit creation initializes the controller timers before the core is drawn.
    let Some(id) = spawn_unit_world(world, kind, team, 0., 0., 0.) else {
        return false;
    };
    let index = world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .sequence_index(cores.len());
    let core = cores[index];
    if let Some(mut u) = world.enemies.get_mut(&id) {
        (u.x, u.y) = building_world_center(core.position, core.block);
    }
    additions.added(world, out, id);
    true
}

/// Construct a unit with its actual chassis, abilities, controller and
/// creation timers. A wave or logic spawn runs unloaded() after add().
pub(crate) fn new_body(
    world: &DynamicWorld,
    spec: EnemySpec,
    team: u8,
    at: (f32, f32),
    rotation: f32,
    unloaded: bool,
) -> EnemyUnit {
    let id = world.next_entity_id();
    let unit = body(world, spec, team, id, at, rotation);
    initialize_spawn(world, &unit, Some(unloaded));
    unit
}

/// A carried unit is created, but not added to Groups.unit until dropped.
pub(crate) fn carried_body(world: &DynamicWorld, kind: i16, team: u8) -> Option<EnemyUnit> {
    let unit = passenger_body(world, kind, team, 0, -90.)?;
    // PayloadComp.pickup samples the pickup pitch on the server, too.
    world.game_state.extras.destruction.lock().rand.next_float();
    Some(unit)
}

/// UnitType.create initializes the controller when an item is produced,
/// even if a closed output delays the unit's first tick.
pub(crate) fn passenger_body(
    world: &DynamicWorld,
    kind: i16,
    team: u8,
    id: i32,
    rotation: f32,
) -> Option<EnemyUnit> {
    let unit = body(world, enemy_spec(kind)?, team, id, (0., 0.), rotation);
    initialize_spawn(world, &unit, None);
    Some(unit)
}

fn body(
    world: &DynamicWorld,
    spec: EnemySpec,
    team: u8,
    id: i32,
    (x, y): (f32, f32),
    rotation: f32,
) -> EnemyUnit {
    let mut unit = EnemyUnit {
        id,
        unit_type: spec.unit_type,
        entity_class: spec.entity_class,
        team,
        x,
        y,
        rotation,
        health: spec.health,
        shield: crate::network::combat::abilities::initial_shield(world, spec.unit_type, team),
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
        missile_intent: None,
        navanax_emp_reload: [0.0; 2],
        navanax_emp_side: [false; 2],
        navanax_lasers: Default::default(),
        missile_source_position: None,
        missile_source_generation: None,
        spawned_by_core: false,
        missile_clock: None,
        missile_time: if spec.entity_class == 39 {
            crate::game::unit_types::unit_missile_lifetime(spec.unit_type).unwrap_or(102.0)
        } else {
            0.0
        },
        status_agg: Default::default(),
        mech_base_rotation: crate::network::units::steering::initial_base(spec.unit_type),
        tether: None,
        ability_runtime: None,
        ability_data: crate::game::unit_types::unit_stats(spec.unit_type)
            .map_or_else(Vec::new, |stats| {
                stats.initial_abilities(crate::network::combat::unit_health_rule(world, team))
            }),
        drown_progress: 0.0,
        restored_activity: None,
        stored_order: None,
    };
    unit.authority = default_unit_authority(world, &unit);
    unit
}

fn initialize_spawn(world: &DynamicWorld, u: &EnemyUnit, added: Option<bool>) {
    use crate::game::unit_types::{unit_stats, WaveAI};
    let Some(stats) = unit_stats(u.unit_type) else {
        return;
    };
    let (phase, secondary) = {
        let mut state = world.game_state.extras.destruction.lock();
        let rng = &mut state.rand;
        if stats.crawl {
            rng.next_float(); // crawlTime
        }
        rng.next_float(); // UnitComp.resupplyTime
        if stats.wave_ai == WaveAI::Missile {
            return;
        }
        (rng.next_float() * 40., rng.next_float() * 60.)
    };
    let Some(unloaded) = added else { return };
    initial_legs(world, u, unloaded);
    if matches!(u.authority, UnitAuthority::DefaultAi)
        && !matches!(
            stats.wave_ai,
            WaveAI::Cargo | WaveAI::Assembler | WaveAI::No
        )
    {
        let mut weapons = crate::state::weapons::Armament::new(u.unit_type);
        let now = *world.game_state.simulation_time.read();
        if stats.wave_ai == WaveAI::Builder {
            crate::network::simulation::units::builder::initialize(
                world,
                u.id,
                crate::state::game_state::BuilderMode::Core,
                now - secondary,
            );
        }
        weapons.tracking.scan_time = now - phase;
        weapons.guidance.initialized = stats.wave_ai != WaveAI::Builder;
        world.game_state.extras.weapons.insert(u.id, weapons);
    }
}

/// Legged units initialize their gait on entry into the unit group. A
/// payload or wave immediately repositions the feet again on unloading.
pub(crate) fn initial_legs(world: &DynamicWorld, u: &EnemyUnit, unloaded: bool) {
    if crate::game::unit_types::unit_stats(u.unit_type).is_some_and(|stats| stats.leg_count > 0) {
        let distance = {
            let mut state = world.game_state.extras.destruction.lock();
            if unloaded {
                state.rand.next_float();
            }
            state.rand.next_float() * 100.
        };
        super::terrain::initial_stride(world, u, distance, unloaded);
    }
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
