//! Fixed volleys and direct projectile injection for the older regression cases.
//! These examples intentionally retain their original parameters. Runtime fire
//! comes from the initialized weapon and bullet tables through combat::mounts.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_projectile(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_position: Option<i32>,
    target_id: i32,
    bullet_id: i16,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    damage: f32,
    speed: f32,
    distance: f32,
    lifetime_scale: f32,
) -> i32 {
    spawn_projectile_for_team(
        world,
        out,
        source_position,
        target_id,
        bullet_id,
        source_x,
        source_y,
        target_x,
        target_y,
        damage,
        speed,
        distance,
        lifetime_scale,
        1,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_projectile_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_position: Option<i32>,
    target_id: i32,
    bullet_id: i16,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    damage: f32,
    speed: f32,
    distance: f32,
    lifetime_scale: f32,
    team: u8,
) -> i32 {
    if let Some(owner) = source_position.map(|p| (true, p)) {
        world.weapon_aims.insert(owner, (target_x, target_y));
    }
    let angle = (target_y - source_y)
        .atan2(target_x - source_x)
        .to_degrees();
    if let Some(id) = spawn_launcher_unit(
        world,
        bullet_id,
        team,
        None,
        source_position,
        source_x,
        source_y,
        angle,
    ) {
        return id;
    }
    let total_ticks = if speed <= 0.0 { 0.0 } else { distance / speed };
    let projectile_id = world.next_projectile_id.fetch_add(1, Ordering::Relaxed);
    // C2: uninventoried ids must not silently degrade to plain direct damage.
    // ASTRA R03: freeze Rules.unitDamage / blockDamage at fire, not impact.
    let damage = crate::game::bullet_catalog::inventoried_damage(bullet_id, damage)
        * fire_damage_rule(world, team, source_position.is_some());
    world.projectiles.insert(
        projectile_id,
        Projectile {
            target_id,
            shooter_id: -1,
            team,
            bullet_id,
            damage,
            splash_damage: 0.0,
            splash_radius: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: false,
            armor_multiplier: projectile_armor_multiplier(bullet_id),
            remaining_ticks: total_ticks,
            total_ticks,
            source_x,
            source_y,
            target_x,
            target_y,
            lifetime_scale,
            source_position,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: target_x,
            aim_y: target_y,
        },
    );
    if let Ok(payload) = encode_create_bullet_payload(
        bullet_id,
        team,
        source_x,
        source_y,
        angle,
        damage,
        1.0,
        lifetime_scale,
    ) {
        if let Ok(frame) = frame_generated_packet(CREATE_BULLET_PACKET_ID, &payload, false) {
            out.broadcast(frame);
        }
    }
    projectile_id
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_enemy_horizon_bomb(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_id: i32,
    damage_multiplier: f32,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
) -> i32 {
    const BULLET_ID: i16 = 31;
    const SPEED: f32 = 0.7;
    const LIFETIME: f32 = 30.0;
    const DIRECT_DAMAGE: f32 = 13.5;
    const SPLASH_DAMAGE: f32 = 27.0;
    const SPLASH_RADIUS: f32 = 25.0;

    let dx = target_x - source_x;
    let dy = target_y - source_y;
    let distance = dx.hypot(dy);
    let travel = (SPEED * LIFETIME).min(distance);
    let (impact_x, impact_y) = if distance > 0.001 {
        (
            source_x + dx / distance * travel,
            source_y + dy / distance * travel,
        )
    } else {
        (source_x, source_y)
    };
    let angle = dy.atan2(dx).to_degrees();
    let projectile_id = world.next_projectile_id.fetch_add(1, Ordering::Relaxed);
    world.projectiles.insert(
        projectile_id,
        Projectile {
            target_id: source_id,
            shooter_id: source_id,
            team: 2,
            bullet_id: BULLET_ID,
            damage: DIRECT_DAMAGE * damage_multiplier,
            splash_damage: SPLASH_DAMAGE * damage_multiplier,
            splash_radius: SPLASH_RADIUS,
            status_effect: 18,
            status_duration: 60.0,
            pierce_units: 0,
            pierce_buildings: 0,
            homing_range: 0.0,
            homing_power: 0.0,
            homing_delay: -1.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: false,
            armor_multiplier: 1.0,
            remaining_ticks: LIFETIME,
            total_ticks: LIFETIME,
            source_x,
            source_y,
            target_x: impact_x,
            target_y: impact_y,
            lifetime_scale: 1.0,
            source_position: None,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: -1.0,
            aim_y: -1.0,
        },
    );
    if let Ok(payload) = encode_create_bullet_payload(
        BULLET_ID,
        2,
        source_x,
        source_y,
        angle,
        DIRECT_DAMAGE * damage_multiplier,
        1.0,
        1.0,
    ) {
        if let Ok(frame) = frame_generated_packet(CREATE_BULLET_PACKET_ID, &payload, false) {
            out.broadcast(frame);
        }
    }
    projectile_id
}

#[derive(Clone, Copy)]
pub(crate) struct EnemyProjectileVolley {
    pub(crate) bullet_id: i16,
    pub(crate) shots: u8,
    pub(crate) direct_damage: f32,
    pub(crate) splash_damage: f32,
    pub(crate) splash_radius: f32,
    pub(crate) speed: f32,
    pub(crate) lifetime: f32,
    pub(crate) inaccuracy: f32,
    pub(crate) velocity_random: f32,
    pub(crate) homing_range: f32,
    /// Vanilla turn-rate cap = homingPower * 50 degrees per tick
    /// (BulletType.updateHoming: Angles.moveToward(rotation, angleTo, ...)).
    pub(crate) homing_power: f32,
    /// Vanilla BulletType.homingDelay (JAR constructor default -1f; no
    /// content class overrides it): updateHoming does nothing before
    /// bullet.time >= homingDelay.
    pub(crate) homing_delay: f32,
    /// Vanilla Weapon.mirror (default TRUE): UnitType.init appends a flipped
    /// copy of every mirrored weapon (local muzzle x negated) and both mounts
    /// fire the full shot pattern on their own reload.
    /// 1 = single mount, 2 = mirrored pair.
    pub(crate) mirrored_mounts: u8,
    /// Vanilla Weapon.x of the primary mount (desktop.jar probe dump); the
    /// flipped copy fires from -mount_x.
    pub(crate) mount_offset: f32,
    pub(crate) collides_air: bool,
    pub(crate) collides_ground: bool,
    pub(crate) heals: bool,
    pub(crate) status_effect: i16,
    pub(crate) status_duration: f32,
    pub(crate) pierce_units: u8,
    pub(crate) pierce_buildings: u8,
}

pub(crate) const RISSO_GUN: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 41,
    shots: 1,
    direct_damage: 9.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 2.5,
    lifetime: 60.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 4.0,
    homing_delay: -1.0,
};

pub(crate) const RISSO_MISSILE: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 42,
    shots: 1,
    direct_damage: 12.0,
    splash_damage: 10.0,
    splash_radius: 25.0,
    speed: 2.7,
    lifetime: 65.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 60.0,
    homing_power: 0.08,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

pub(crate) const MINKE_GUN: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 43,
    shots: 1,
    direct_damage: 3.0,
    splash_damage: 40.5,
    splash_radius: 15.0,
    speed: 4.2,
    lifetime: 52.5,
    inaccuracy: 8.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 5.0,
    homing_delay: -1.0,
};

pub(crate) const MINKE_ARTILLERY: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 44,
    shots: 1,
    direct_damage: 20.0,
    splash_damage: 40.0,
    splash_radius: 22.5,
    speed: 3.0,
    lifetime: 73.5,
    inaccuracy: 2.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 5.0,
    homing_delay: -1.0,
};

pub(crate) const BRYDE_ARTILLERY: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 45,
    shots: 1,
    direct_damage: 15.0,
    splash_damage: 70.0,
    splash_radius: 40.0,
    speed: 3.2,
    lifetime: 84.0,
    inaccuracy: 3.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 18,
    status_duration: 60.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

pub(crate) const BRYDE_MISSILES: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 46,
    shots: 2,
    direct_damage: 12.0,
    splash_damage: 10.0,
    splash_radius: 25.0,
    speed: 2.7,
    lifetime: 70.0,
    inaccuracy: 5.0,
    velocity_random: 0.1,
    homing_range: 60.0,
    homing_power: 0.08,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 8.5,
    homing_delay: -1.0,
};

pub(crate) const SEI_LAUNCHER: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 47,
    shots: 6,
    direct_damage: 42.0,
    splash_damage: 45.0,
    splash_radius: 35.0,
    speed: 4.2,
    lifetime: 62.0,
    inaccuracy: 7.0,
    velocity_random: 0.4,
    homing_range: 80.0,
    homing_power: 0.12,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

pub(crate) const SEI_CANNON: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 48,
    shots: 3,
    direct_damage: 57.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 7.0,
    lifetime: 35.0,
    inaccuracy: 1.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 17.5,
    homing_delay: -1.0,
};

pub(crate) const RETUSA_BOLT: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 51,
    shots: 1,
    direct_damage: 12.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 5.2,
    lifetime: 30.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 4.5,
    homing_delay: -1.0,
};

pub(crate) const RETUSA_MINE: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 52,
    shots: 1,
    direct_damage: 1.0,
    splash_damage: 40.0,
    splash_radius: 32.0,
    speed: 0.7,
    lifetime: 87.0,
    inaccuracy: 2.0,
    velocity_random: 0.0,
    homing_range: 50.0,
    homing_power: 0.05,
    collides_air: false, // JAR probe: retusa mine cannot track flyers
    collides_ground: true,
    heals: true, // healPercent 4
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

pub(crate) const OMURA_RAIL: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 49,
    shots: 1,
    direct_damage: 1250.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 1.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: u8::MAX,
    pierce_buildings: u8::MAX,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

pub(crate) const ANTUMBRA_MISSILE: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 33,
    shots: 1,
    direct_damage: 18.0,
    splash_damage: 37.0,
    splash_radius: 20.0,
    speed: 2.7,
    lifetime: 50.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 50.0,
    homing_power: 0.08,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 18,
    status_duration: 60.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 17.0,
    homing_delay: -1.0,
};

pub(crate) const ANTUMBRA_CANNON: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 34,
    shots: 1,
    direct_damage: 55.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 7.0,
    lifetime: 25.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 10.0,
    homing_delay: -1.0,
};

// Legacy ground/air units ported to authoritative projectiles (see
// tools/TASK_LEGACY_WEAPONS.md). The tsv in src/game/unit_weapons.tsv is the
// source of truth for bullet ids and fields; beam/sap lengths come from
// UnitTypes.java. Deviations are documented next to each constant.
pub(crate) const SCEPTER_BOLT: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 10,
    shots: 3,
    direct_damage: 70.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 8.0,
    lifetime: 27.0,
    inaccuracy: 3.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 16.0,
    homing_delay: -1.0,
};

pub(crate) const SCEPTER_MOUNT: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 9,
    shots: 1,
    direct_damage: 20.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 12.0,
    lifetime: 17.333334,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 8.5,
    homing_delay: -1.0,
};

// Scepter shotDelay (4 ticks between the 3 burst shots) is modeled by
// staggering each shot's remaining_ticks in the spawn helpers
// (volley_shot_delay). Lightning (2 hits of 20) and interval lightning (5)
// are still approximated as plain direct damage.
pub(crate) const VELA_BEAM: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 18,
    shots: 1,
    direct_damage: 35.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 160.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: u8::MAX,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

// JAR class probe: vela (18) is a ContinuousLaserBulletType - 35 damage every
// damageInterval (5 ticks) along its beam; corvus (20) is a plain
// LaserBulletType - ONE 560-damage line impact, no per-interval ticking. The
// corvus healPercent 25 + collidesTeam heal side is applied on impact for
// team-1 projectiles.
pub(crate) const CORVUS_LASER: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 20,
    shots: 1,
    direct_damage: 560.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 65.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: u8::MAX,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

// Deviation: corvus LaserBulletType heals same-team damaged buildings
// (healPercent 25, collidesTeam) along the beam; the server applies the heal
// on impact for team-1 projectiles (allied units are never healed: official
// collideLine only damages enemies and heals tiles).
pub(crate) const ATRAX_SLAG: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 22,
    shots: 1,
    direct_damage: 13.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 2.5,
    lifetime: 57.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 8,
    status_duration: 120.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 7.0,
    homing_delay: -1.0,
};

// Atrax is immune to burning(1) and melting(8): unit_immune_to_status
// blocks those statuses on every EnemyUnit application site.
pub(crate) const SPIROCT_SAP: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 23,
    shots: 1,
    direct_damage: 23.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 35.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 9,
    status_duration: 180.0,
    pierce_units: u8::MAX,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 8.5,
    homing_delay: -1.0,
};

pub(crate) const SPIROCT_SAP_MOUNT: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 24,
    shots: 1,
    direct_damage: 18.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 25.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 9,
    status_duration: 180.0,
    pierce_units: u8::MAX,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 4.0,
    homing_delay: -1.0,
};

pub(crate) const ARKYID_SAP: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 25,
    shots: 1,
    direct_damage: 40.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 30.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 9,
    status_duration: 180.0,
    pierce_units: u8::MAX,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

pub(crate) const ARKYID_ARTILLERY: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 26,
    shots: 1,
    direct_damage: 12.0,
    splash_damage: 65.0,
    splash_radius: 70.0,
    speed: 2.0,
    lifetime: 70.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 9,
    status_duration: 600.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 9.0,
    homing_delay: -1.0,
};

// Deviation: arkyid large-purple-mount lightning (3) is approximated as plain
// direct + splash damage.
pub(crate) const TOXOPID_SHRAPNEL: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 27,
    shots: 2,
    direct_damage: 110.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 10.0,
    inaccuracy: 17.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: u8::MAX,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 11.0,
    homing_delay: -1.0,
};

pub(crate) const TOXOPID_CANNON: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 28,
    shots: 1,
    direct_damage: 50.0,
    splash_damage: 75.0,
    splash_radius: 80.0,
    speed: 3.0,
    lifetime: 80.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 9,
    status_duration: 600.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

// Deviation: toxopid-cannon fragBullets (9 x 30 dmg, spread ±180 with
// random velocity 0.2..1.0 and life 0.3..1.0) are spawned deterministically
// in a full-circle spread by spawn_toxopid_fragments; lightning (5) is not
// modeled.
pub(crate) const FLARE_BOLT: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 30,
    shots: 3,
    direct_damage: 9.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 2.5,
    lifetime: 32.0,
    inaccuracy: 4.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

// Deviation: flare shotDelay 3 is modeled via volley_shot_delay (same
// staggering as the scepter burst).
pub(crate) const ECLIPSE_LASER: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 36,
    shots: 1,
    direct_damage: 115.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 0.0,
    lifetime: 16.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: u8::MAX,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 18.0,
    homing_delay: -1.0,
};

pub(crate) const ECLIPSE_FLAK: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 35,
    shots: 1,
    direct_damage: 15.0,
    splash_damage: 65.0,
    splash_radius: 25.0,
    speed: 4.0,
    lifetime: 47.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: 18,
    status_duration: 60.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

// Deviation: eclipse laser side beams (sideAngle 20, sideLength 80) are not
// modeled; the main beam is approximated as a piercing beam projectile.
pub(crate) const POLY_MISSILE: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 37,
    shots: 1,
    direct_damage: 12.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 4.0,
    lifetime: 50.0,
    inaccuracy: 15.0,
    velocity_random: 0.5,
    homing_range: 50.0,
    homing_power: 0.08,
    collides_air: true,
    collides_ground: true,
    heals: true, // healPercent 5.5
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 3.75,
    homing_delay: -1.0,
};

// Poly missile homes per the JAR (homingPower 0.08, range 50); healing
// allies (healPercent 5.5) is applied on impact for team-1 projectiles.
pub(crate) const MEGA_HEAL_A: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 38,
    shots: 1,
    direct_damage: 10.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 5.2,
    lifetime: 35.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: true,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 8.0,
    homing_delay: -1.0,
};

pub(crate) const MEGA_HEAL_B: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 39,
    shots: 1,
    direct_damage: 8.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 5.2,
    lifetime: 35.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: true,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 2,
    mount_offset: 4.0,
    homing_delay: -1.0,
};

pub(crate) const QUAD_BOMB: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 40,
    shots: 1,
    direct_damage: 154.0,
    splash_damage: 220.0,
    splash_radius: 80.0,
    speed: 0.0,
    lifetime: 70.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

// Deviation: quad bomb drops (autoDropBombs, maxRange 30) are approximated by
// a 30-tile maximum travel; the 15% max-health heal for allies is applied on
// splash for team-1 projectiles.

// Unit shields and repair pulses update with the holder's abilities.
// Vela (8) also fires its primary beam via the volley table.

// Aegires (33) has no standard projectile weapon: its two point-defense mounts
// (bullets 58/59, 30 damage) only intercept hostile bullets
// (simulate_enemy_point_defense) and its EnergyFieldAbility is simulated
// separately. This entry approximates the primary point-defense bolt for the
// generic attack fallback so aegires units use their official bullet id
// instead of invisible instant damage (documented deviation).
pub(crate) const AEGIRES_PD: EnemyProjectileVolley = EnemyProjectileVolley {
    bullet_id: 58,
    shots: 1,
    direct_damage: 30.0,
    splash_damage: 0.0,
    splash_radius: 0.0,
    speed: 1.0,
    lifetime: 40.0,
    inaccuracy: 0.0,
    velocity_random: 0.0,
    homing_range: 0.0,
    homing_power: 0.0,
    collides_air: true,
    collides_ground: true,
    heals: false,
    status_effect: -1,
    status_duration: 0.0,
    pierce_units: 0,
    pierce_buildings: 0,
    mirrored_mounts: 1,
    mount_offset: 0.0,
    homing_delay: -1.0,
};

pub(crate) fn retusa_mine_shots_between(previous: f32, current: f32) -> usize {
    if !previous.is_finite() || !current.is_finite() || current <= previous {
        return 0;
    }
    let first_cycle = (((previous - 14.0).max(0.0) / 90.0).floor() as i32).max(1);
    let last_cycle = (current / 90.0).floor() as i32 + 1;
    let mut shots = 0;
    for cycle in first_cycle..=last_cycle {
        for delay in [0.0, 7.0, 14.0] {
            let event = cycle as f32 * 90.0 + delay;
            if event > previous && event <= current {
                shots += 1;
            }
        }
    }
    shots
}

pub(crate) fn naval_weapon_volleys(
    unit_type: i16,
) -> Option<((f32, EnemyProjectileVolley), (f32, EnemyProjectileVolley))> {
    // Cycle lengths are the vanilla per-mount fire period: UnitType.init
    // doubles Weapon.reload when it appends the flipped mirror copy, so a
    // mirrored volley fires BOTH mounts every declared*2 ticks. Mount counts
    // come from volley_mount_count so the table stays tsv-driven.
    fn cycle(reload: f32, volley: EnemyProjectileVolley) -> f32 {
        reload * f32::from(volley_mount_count(volley))
    }
    match unit_type {
        // Legacy dual-mount units now also use this primary/secondary table:
        // spiroct (sap + sap mount), toxopid (shrapnel + cannon), mega
        // (heal-weapon-mount pair). Declared reloads match
        // src/game/unit_weapons.tsv.
        12 => Some((
            (cycle(14.0, SPIROCT_SAP), SPIROCT_SAP),
            (cycle(18.0, SPIROCT_SAP_MOUNT), SPIROCT_SAP_MOUNT),
        )),
        14 => Some((
            (cycle(30.0, TOXOPID_SHRAPNEL), TOXOPID_SHRAPNEL),
            (cycle(210.0, TOXOPID_CANNON), TOXOPID_CANNON),
        )),
        22 => Some((
            (cycle(24.0, MEGA_HEAL_A), MEGA_HEAL_A),
            (cycle(15.0, MEGA_HEAL_B), MEGA_HEAL_B),
        )),
        25 => Some((
            (cycle(13.0, RISSO_GUN), RISSO_GUN),
            (cycle(25.0, RISSO_MISSILE), RISSO_MISSILE),
        )),
        26 => Some((
            (cycle(10.0, MINKE_GUN), MINKE_GUN),
            (cycle(30.0, MINKE_ARTILLERY), MINKE_ARTILLERY),
        )),
        27 => Some((
            (cycle(65.0, BRYDE_ARTILLERY), BRYDE_ARTILLERY),
            (cycle(20.0, BRYDE_MISSILES), BRYDE_MISSILES),
        )),
        28 => Some((
            (cycle(45.0, SEI_LAUNCHER), SEI_LAUNCHER),
            (cycle(60.0, SEI_CANNON), SEI_CANNON),
        )),
        _ => None,
    }
}

/// Beam/sap/shrapnel lengths for speed-0 unit bullets, in world units
/// (pixels). Sources: UnitTypes.java weapon definitions (LaserBulletType.length,
/// SapBulletType.length, ShrapnelBulletType.length, quad bomb maxRange).
pub(crate) fn unit_weapon_beam_length(bullet_id: i16) -> Option<f32> {
    match bullet_id {
        18 => Some(180.0), // vela continuous laser
        20 => Some(460.0), // corvus laser
        23 => Some(75.0),  // spiroct sap
        24 => Some(40.0),  // spiroct mount-purple-weapon sap
        25 => Some(55.0),  // arkyid sap
        27 => Some(90.0),  // toxopid shrapnel
        36 => Some(230.0), // eclipse laser
        40 => Some(30.0),  // quad bomb maxRange
        _ => None,
    }
}

pub(crate) fn projectile_maximum_travel(volley: EnemyProjectileVolley, velocity_scale: f32) -> f32 {
    unit_weapon_beam_length(volley.bullet_id).unwrap_or(if volley.bullet_id == 49 {
        500.0 // RailBulletType.length
    } else {
        volley.speed * velocity_scale * volley.lifetime
    })
}

pub(crate) fn enemy_projectile_volley(unit_type: i16) -> Option<EnemyProjectileVolley> {
    match unit_type {
        0 => Some(EnemyProjectileVolley {
            bullet_id: 6,
            shots: 1,
            direct_damage: 9.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            speed: 2.5,
            lifetime: 60.0,
            inaccuracy: 0.0,
            velocity_random: 0.0,
            homing_range: 0.0,
            homing_power: 0.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            mirrored_mounts: 2,
            mount_offset: 4.0,
            homing_delay: -1.0,
        }),
        1 => Some(EnemyProjectileVolley {
            bullet_id: 7,
            shots: 1,
            direct_damage: 74.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            speed: 4.2,
            lifetime: 13.0,
            inaccuracy: 0.0,
            velocity_random: 0.0,
            homing_range: 0.0,
            homing_power: 0.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            status_effect: 1,
            status_duration: 300.0,
            pierce_units: 2,
            pierce_buildings: 2,
            mirrored_mounts: 2,
            mount_offset: 5.0,
            homing_delay: -1.0,
        }),
        2 => Some(EnemyProjectileVolley {
            bullet_id: 8,
            shots: 1,
            direct_damage: 20.0,
            splash_damage: 80.0,
            splash_radius: 35.0,
            speed: 2.0,
            lifetime: 106.5,
            inaccuracy: 0.0,
            velocity_random: 0.0,
            homing_range: 0.0,
            homing_power: 0.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            mirrored_mounts: 2,
            mount_offset: 9.0,
            homing_delay: -1.0,
        }),
        4 => Some(EnemyProjectileVolley {
            bullet_id: 12,
            shots: 1,
            direct_damage: 80.0,
            splash_damage: 18.0,
            splash_radius: 13.0,
            speed: 13.0,
            lifetime: 15.0,
            inaccuracy: 0.0,
            velocity_random: 0.0,
            homing_range: 0.0,
            homing_power: 0.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 10,
            pierce_buildings: 0,
            mirrored_mounts: 2,
            mount_offset: 21.5,
            homing_delay: -1.0,
        }),
        17 => Some(EnemyProjectileVolley {
            bullet_id: 32,
            shots: 2,
            direct_damage: 14.0,
            splash_damage: 15.0,
            splash_radius: 25.0,
            speed: 3.0,
            lifetime: 50.0,
            inaccuracy: 5.0,
            velocity_random: 0.2,
            homing_range: 60.0,
            homing_power: 0.08,
            collides_air: true,
            collides_ground: true,
            heals: false,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            mirrored_mounts: 2,
            mount_offset: 7.0,
            homing_delay: -1.0,
        }),
        29 => Some(OMURA_RAIL),
        31 => Some(EnemyProjectileVolley {
            bullet_id: 53,
            shots: 1,
            direct_damage: 23.0,
            splash_damage: 0.0,
            splash_radius: 0.0,
            speed: 3.4,
            lifetime: 18.0,
            inaccuracy: 10.0,
            velocity_random: 0.0,
            homing_range: 0.0,
            homing_power: 0.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            status_effect: 1,
            status_duration: 240.0,
            pierce_units: u8::MAX,
            pierce_buildings: 0,
            mirrored_mounts: 2,
            mount_offset: 4.5,
            homing_delay: -1.0,
        }),
        32 => Some(EnemyProjectileVolley {
            bullet_id: 56,
            shots: 1,
            direct_damage: 25.0,
            splash_damage: 25.0,
            splash_radius: 30.0,
            speed: 2.5,
            lifetime: 80.0,
            inaccuracy: 1.0,
            velocity_random: 0.1,
            homing_range: 0.0,
            homing_power: 0.0,
            collides_air: true,
            collides_ground: true,
            heals: false,
            status_effect: -1,
            status_duration: 0.0,
            pierce_units: 0,
            pierce_buildings: 0,
            mirrored_mounts: 2,
            mount_offset: 9.0,
            homing_delay: -1.0,
        }),
        34 => {
            let b = crate::game::bullet_catalog::bullet_stats(60)?;
            Some(EnemyProjectileVolley {
                bullet_id: 60,
                shots: 1,
                direct_damage: b.damage,
                splash_damage: b.splash_damage,
                splash_radius: b.splash_damage_radius,
                speed: 5.0,
                lifetime: 60.0,
                inaccuracy: 0.0,
                velocity_random: 0.0,
                homing_range: 0.0,
                homing_power: 0.0,
                collides_air: true,
                collides_ground: true,
                heals: true,
                status_effect: b.status,
                status_duration: b.status_duration,
                pierce_units: 0,
                pierce_buildings: 0,
                mirrored_mounts: 2,
                mount_offset: 17.5,
                homing_delay: -1.0,
            })
        }
        8 => Some(VELA_BEAM),
        9 => Some(CORVUS_LASER),
        11 => Some(ATRAX_SLAG),
        15 => Some(FLARE_BOLT),
        21 => Some(POLY_MISSILE),
        23 => Some(QUAD_BOMB),
        // Legacy units whose primary weapon resolves through this table.
        // Values follow src/game/unit_weapons.tsv and UnitTypes.java; the
        // secondary mounts stay in the dedicated enemy branches and in
        // collect_allied_weapon_fire / naval_weapon_volleys (documented).
        3 => Some(SCEPTER_BOLT), // scepter-weapon: bullet 10, 70 dmg, 3-shot burst, reload 45
        12 => Some(SPIROCT_SAP), // spiroct-weapon: bullet 23, 23 dmg sap, reload 14
        13 => Some(ARKYID_ARTILLERY), // large-purple-mount: bullet 26, 12 dmg + 65/70 splash, reload 45; the three spiroct-weapons (25) fire on secondary timers
        14 => Some(TOXOPID_SHRAPNEL), // large-purple-mount: bullet 27, 110 dmg, 2 shots, reload 30
        19 => Some(ECLIPSE_LASER),    // large-laser-mount: bullet 36, 115 dmg, reload 45
        22 => Some(MEGA_HEAL_A), // heal-weapon-mount: bullet 38, reload 24 (damage/heal bolt, 5.5% max)
        30 => Some(RETUSA_BOLT), // retusa-weapon: bullet 51, 12 dmg, reload 22
        33 => Some(AEGIRES_PD), // point-defense-mount: bullet 58, 30 dmg (approximation, see AEGIRES_PD)
        _ => None,
    }
}

/// Number of mounts that fire one weapon definition per reload. Vanilla
/// `Weapon.mirror` defaults to TRUE: `UnitType.init` appends a flipped copy of
/// every mirrored weapon (local muzzle x negated) and WeaponsComp fires every
/// mount with its own reload timer and the full shot pattern.
pub(crate) fn volley_mount_count(volley: EnemyProjectileVolley) -> u8 {
    volley.mirrored_mounts.clamp(1, 2)
}

/// Copy of `volley` with an explicit lateral muzzle offset. Shared volley
/// consts (one weapon definition fired by several reload timers) need the
/// per-mount Weapon.x of each timer group, e.g. arkyid's three spiroct-weapons
/// mounts at x=4/9/14 and eclipse's two large-artillery mounts at x=11/20.
pub(crate) fn volley_with_mount_offset(
    volley: EnemyProjectileVolley,
    mount_offset: f32,
) -> EnemyProjectileVolley {
    let mut adjusted = volley;
    adjusted.mount_offset = mount_offset;
    adjusted
}

/// Lateral muzzle offset of `mount` in world units, perpendicular to the aim
/// line (vanilla Weapon.x of the primary mount; the flipped copy negates it).
pub(crate) fn volley_mount_lateral(volley: EnemyProjectileVolley, mount: u8) -> f32 {
    if mount == 0 {
        volley.mount_offset
    } else {
        -volley.mount_offset
    }
}

/// Fire one weapon definition the way vanilla does: once per mount (mirrored
/// weapons fire their full shot pattern from both mounts), each shot through
/// [`spawn_enemy_projectile`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_enemy_volley(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_id: i32,
    target_position: Option<i32>,
    target_core: bool,
    volley: EnemyProjectileVolley,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
) {
    for mount in 0..volley_mount_count(volley) {
        let lateral = volley_mount_lateral(volley, mount);
        for shot_index in 0..volley.shots {
            spawn_enemy_projectile(
                world,
                out,
                source_id,
                target_position,
                target_core,
                volley,
                source_x,
                source_y,
                target_x,
                target_y,
                lateral,
                shot_index,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_allied_unit_projectile(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    shooter_id: i32,
    target_id: i32,
    target_position: Option<i32>,
    volley: EnemyProjectileVolley,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    shot_index: u8,
) -> i32 {
    spawn_allied_unit_projectile_lateral(
        world,
        out,
        shooter_id,
        target_id,
        target_position,
        volley,
        source_x,
        source_y,
        target_x,
        target_y,
        0.0,
        shot_index,
        1,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_allied_unit_projectile_lateral(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    shooter_id: i32,
    target_id: i32,
    target_position: Option<i32>,
    volley: EnemyProjectileVolley,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    mount_lateral: f32,
    shot_index: u8,
    team: u8,
) -> i32 {
    spawn_unit_projectile_for_team(
        world,
        out,
        shooter_id,
        target_id,
        target_position,
        volley,
        source_x,
        source_y,
        target_x,
        target_y,
        mount_lateral,
        shot_index,
        team,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_unit_projectile_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    shooter_id: i32,
    target_id: i32,
    target_position: Option<i32>,
    volley: EnemyProjectileVolley,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    mount_lateral: f32,
    shot_index: u8,
    team: u8,
) -> i32 {
    spawn_weapon_round(
        world,
        out,
        shooter_id,
        target_id,
        target_position,
        volley,
        source_x,
        source_y,
        target_x,
        target_y,
        mount_lateral,
        shot_index,
        team,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_enemy_projectile(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_id: i32,
    target_position: Option<i32>,
    target_core: bool,
    volley: EnemyProjectileVolley,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    mount_lateral: f32,
    shot_index: u8,
) -> i32 {
    spawn_weapon_round(
        world,
        out,
        source_id,
        source_id,
        target_position,
        volley,
        source_x,
        source_y,
        target_x,
        target_y,
        mount_lateral,
        shot_index,
        2,
        Some(target_core),
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_weapon_round(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    shooter_id: i32,
    target_id: i32,
    target_position: Option<i32>,
    volley: EnemyProjectileVolley,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    mount_lateral: f32,
    shot_index: u8,
    team: u8,
    wave_target_core: Option<bool>,
) -> i32 {
    world
        .weapon_aims
        .insert((false, shooter_id), (target_x, target_y));
    let dx = target_x - source_x;
    let dy = target_y - source_y;
    let distance = dx.hypot(dy);
    // Mirror geometry (WeaponsComp): the muzzle sits at local (weapon.x * side,
    // weapon.y) rotated by unit.rotation - 90. With facing ~ aim direction the
    // offset is perpendicular to the aim line: mount_lateral * (sin, -cos).
    // The aim vector is computed FROM THE ACTUAL MUZZLE so every mount's shot
    // converges on the target point, like vanilla bullets fired at a target.
    let (source_x, source_y) = if mount_lateral != 0.0 && distance > 0.001 {
        (
            source_x + mount_lateral * dy / distance,
            source_y - mount_lateral * dx / distance,
        )
    } else {
        (source_x, source_y)
    };
    let dx = target_x - source_x;
    let dy = target_y - source_y;
    let distance = dx.hypot(dy);
    let shot_fraction = if volley.shots <= 1 {
        0.5
    } else {
        f32::from(shot_index) / f32::from(volley.shots - 1)
    };
    let angle_offset = (shot_fraction - 0.5) * volley.inaccuracy;
    let velocity_scale = 1.0 + (shot_fraction * 2.0 - 1.0) * volley.velocity_random;
    let maximum_travel = projectile_maximum_travel(volley, velocity_scale);
    let collision = crate::game::bullet_catalog::bullet_collision(volley.bullet_id);
    let physical = collision.collides
        && unit_weapon_beam_length(volley.bullet_id).is_none()
        && spawn_unit_bullet_payload(volley.bullet_id).is_none();
    let travel = if physical && !collision.scale_life {
        maximum_travel
    } else {
        distance.min(maximum_travel)
    };
    let heading = if physical {
        crate::game::arc_angle(dx, dy)
    } else {
        dy.atan2(dx).to_degrees()
    };
    let angle = heading + angle_offset;
    let (sin, cos) = angle.to_radians().sin_cos();
    let (impact_x, impact_y) = (source_x + cos * travel, source_y + sin * travel);
    let adjusted_speed = volley.speed * velocity_scale;
    let total_ticks = if adjusted_speed > 0.0 {
        travel / adjusted_speed
    } else {
        volley.lifetime
    };
    let lifetime_scale = if physical && collision.scale_life {
        crate::game::bullet_catalog::bullet_stats(volley.bullet_id)
            .map_or(1.0, |b| (distance / b.range.max(0.0001)).clamp(0.0, 1.0))
    } else {
        1.0
    };
    let delay = volley_shot_delay(volley.bullet_id) * f32::from(shot_index);
    if let Some(id) = spawn_launcher_unit(
        world,
        volley.bullet_id,
        team,
        Some(shooter_id),
        None,
        source_x,
        source_y,
        angle,
    ) {
        return id;
    }
    let projectile_id = world.next_projectile_id.fetch_add(1, Ordering::Relaxed);
    let rule = fire_damage_rule(world, team, false);
    let mut projectile = Projectile {
        target_id,
        shooter_id,
        team,
        bullet_id: volley.bullet_id,
        damage: volley.direct_damage * rule,
        splash_damage: volley.splash_damage * rule,
        splash_radius: volley.splash_radius,
        status_effect: volley.status_effect,
        status_duration: volley.status_duration,
        pierce_units: volley.pierce_units,
        pierce_buildings: volley.pierce_buildings,
        homing_range: volley.homing_range,
        homing_power: volley.homing_power,
        homing_delay: volley.homing_delay,
        collides_air: volley.collides_air,
        collides_ground: volley.collides_ground,
        heals: volley.heals,
        enemy_target_position: target_position,
        enemy_target_core: wave_target_core.unwrap_or(false),
        apply_direct_on_impact: wave_target_core.is_none_or(|core| {
            distance <= maximum_travel + 0.001 && (volley.pierce_buildings == 0 || core)
        }),
        armor_multiplier: projectile_armor_multiplier(volley.bullet_id),
        remaining_ticks: total_ticks,
        total_ticks,
        source_x,
        source_y,
        target_x: impact_x,
        target_y: impact_y,
        lifetime_scale,
        source_position: None,
        damage_interval: continuous_damage_interval(volley.bullet_id),
        damage_timer: 0.0,
        motion: None,
        collided: Vec::new(),
        aim_x: target_x,
        aim_y: target_y,
    };
    if delay > 0. {
        world.pending_projectiles.insert(
            projectile_id,
            PendingProjectile {
                remaining_ticks: delay,
                projectile,
                angle,
                pattern: [mount_lateral, angle_offset, velocity_scale],
            },
        );
        return projectile_id;
    }
    if physical {
        let owner = world
            .enemies
            .get(&shooter_id)
            .map(|u| (u.velocity_x, u.velocity_y))
            .unwrap_or_default();
        projectile.launch_motion(world, projectile_id, angle, velocity_scale, owner);
    }
    emit_round(out, &projectile, angle, velocity_scale);
    world.projectiles.insert(projectile_id, projectile);
    projectile_id
}

/// Per-interval damage (official `ContinuousBulletType.damageInterval` = 5):
/// only the `ContinuousLaserBulletType` beams re-apply damage every interval
/// over their lifetime (vela-weapon, UnitTypes.java: damage 35, lifetime 160).
/// The corvus-weapon is a plain `LaserBulletType` (extends BulletType, NOT
/// ContinuousBulletType): it applies its full 560 damage exactly once along
/// the beam, then keeps drawing until its 65-tick lifetime ends - no
/// per-interval repetition.
fn continuous_damage_interval(bullet_id: i16) -> Option<f32> {
    match bullet_id {
        18 => Some(5.0),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_continuous_projectile(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_position: i32,
    target_id: i32,
    bullet_id: i16,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    damage: f32,
    duration: f32,
    damage_interval: f32,
) {
    spawn_continuous_projectile_for_team(
        world,
        out,
        source_position,
        target_id,
        bullet_id,
        source_x,
        source_y,
        target_x,
        target_y,
        damage,
        duration,
        damage_interval,
        1,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_continuous_projectile_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_position: i32,
    target_id: i32,
    bullet_id: i16,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    damage: f32,
    duration: f32,
    damage_interval: f32,
    team: u8,
) {
    let projectile_id = spawn_projectile_for_team(
        world,
        out,
        Some(source_position),
        target_id,
        bullet_id,
        source_x,
        source_y,
        target_x,
        target_y,
        damage,
        0.0,
        0.0,
        duration / 16.0,
        team,
    );
    if let Some(mut projectile) = world.projectiles.get_mut(&projectile_id) {
        projectile.remaining_ticks = duration;
        projectile.total_ticks = duration;
        projectile.damage_interval = Some(damage_interval);
    }
}

pub(crate) fn spawn_unit_frag_carrier(bullet_id: i16) -> i16 {
    crate::game::bullet_catalog::bullet_stats(bullet_id)
        .map(|s| s.frag_bullet)
        .filter(|&child| spawn_unit_bullet_payload(child).is_some())
        .unwrap_or(bullet_id)
}

pub(crate) fn current_building_weapon_aim(
    world: &DynamicWorld,
    position: i32,
) -> Option<(f32, f32)> {
    if let Some(session) = crate::network::units::controlling_session_for_building(world, position)
    {
        return Some((session.mouse_x, session.mouse_y));
    }
    let logic = world.tiles.get(&position).and_then(|t| t.logic_control);
    if let Some((x, y, _, target_id)) = logic {
        return world
            .enemies
            .get(&target_id)
            .map(|u| (u.x, u.y))
            .or(Some((x, y)));
    }
    world.weapon_aims.get(&(true, position)).map(|a| *a)
}
