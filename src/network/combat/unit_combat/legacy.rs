//! Regression helpers for the former per-unit weapon clock. Only the tests
//! construct these volleys. Live units advance each physical mount separately.
use super::*;

#[derive(Clone, Copy)]
pub(crate) enum AlliedWeaponFire {
    Projectile(EnemyProjectileVolley),
}

pub(crate) fn generic_unit_weapon_volley(
    unit: &EnemyUnit,
    weapon: crate::game::content::UnitWeapon,
) -> EnemyProjectileVolley {
    // Keep the richer hand-audited definitions (homing, inaccuracy and
    // special pierce caps) whenever this is the unit's primary mount. The
    // generated TSV supplies every remaining side mount and every Erekir
    // weapon, which used to fall through to invisible instant damage.
    if let Some(primary) = enemy_projectile_volley(unit.unit_type) {
        if primary.bullet_id == weapon.bullet_id {
            return primary;
        }
    }

    let (direct_damage, splash_damage, splash_radius) = match weapon.bullet_id {
        // Spawn-unit launchers have no terminal splash of their own. Direct
        // carriers spawn at fire; Quell103 delegates to its104 fragment later.
        // Damage belongs to the spawned missile's own death weapon.
        92 | 103 | 106 => (weapon.damage, 0.0, 0.0),
        _ => (
            weapon.damage,
            weapon.splash_damage,
            weapon.splash_radius.max(0.0),
        ),
    };
    // A speed-zero entry is a beam/rail/bomb whose range is encoded in its
    // BulletType rather than in this export. Giving the server-side flight a
    // derived speed preserves the official lifetime and reaches exactly the
    // unit's authoritative attack range; CreateBullet still uses the
    // client's registered BulletType and velocityScale=1.
    let speed = if weapon.speed <= 0.0 {
        unit.attack_range / weapon.lifetime.max(1.0)
    } else {
        weapon.speed
    };
    EnemyProjectileVolley {
        bullet_id: weapon.bullet_id,
        shots: weapon.shots,
        mirrored_mounts: if weapon.mirror { 2 } else { 1 },
        mount_offset: weapon.mount_x,
        direct_damage,
        splash_damage,
        splash_radius,
        speed,
        lifetime: weapon.lifetime.max(1.0),
        inaccuracy: 0.0,
        velocity_random: 0.0,
        homing_range: 0.0,
        homing_power: 0.0,
        homing_delay: -1.0,

        collides_air: true,
        collides_ground: true,
        heals: false,
        status_effect: weapon.status_effect,
        status_duration: weapon.status_duration,
        pierce_units: if weapon.pierce_units { u8::MAX } else { 0 },
        pierce_buildings: if weapon.pierce_buildings { u8::MAX } else { 0 },
    }
}

pub(crate) fn unit_weapon_timer(unit: &EnemyUnit, index: usize) -> f32 {
    match index {
        0 => unit.attack_reload,
        1 => unit.secondary_attack_reload,
        2 => unit.tertiary_attack_reload,
        _ => unit.quaternary_attack_reload,
    }
}

pub(crate) fn set_unit_weapon_timer(unit: &mut EnemyUnit, index: usize, value: f32) {
    match index {
        0 => unit.attack_reload = value,
        1 => unit.secondary_attack_reload = value,
        2 => unit.tertiary_attack_reload = value,
        _ => unit.quaternary_attack_reload = value,
    }
}

/// Vanilla WeaponsComp counts down and stays at 0 (ready). Counting up, that
/// is a cap at `reload`. Extra idle time must not dump as simultaneous shots
/// (ASTRA E06).
pub(crate) fn accumulate_weapon_timer(timer: f32, delta: f32, reload: f32) -> f32 {
    let reload = reload.max(0.0001);
    (timer + delta.max(0.0)).min(reload)
}

pub(crate) fn take_weapon_shot(timer: &mut f32, reload: f32) -> bool {
    let reload = reload.max(0.0001);
    if *timer >= reload {
        *timer = 0.0;
        true
    } else {
        false
    }
}

/// Advance every mount's reload without firing, capped at each weapon's period.
pub(crate) fn accumulate_unit_weapon_timers(unit: &mut EnemyUnit, delta_ticks: f32) {
    accumulate_idle_weapon_timers(unit, delta_ticks);
}

pub(crate) fn accumulate_wave_weapon_timers(unit: &mut EnemyUnit, delta_ticks: f32) {
    accumulate_idle_weapon_timers(unit, delta_ticks);
}

fn accumulate_idle_weapon_timers(unit: &mut EnemyUnit, delta_ticks: f32) {
    let delta = effective_unit_reload_delta(unit, delta_ticks);
    if unit.unit_type == 34 {
        collect_navanax_emp_mounts(unit, delta, false);
    }
    let weapons = crate::game::content::unit_weapons(unit.unit_type);
    if weapons.is_empty() {
        unit.attack_reload =
            accumulate_weapon_timer(unit.attack_reload, delta, unit.attack_reload_time);
        return;
    }
    for (index, weapon) in weapons.iter().copied().take(4).enumerate() {
        let reload = (weapon.reload * if weapon.mirror { 2.0 } else { 1.0 }).max(0.0001);
        let timer = accumulate_weapon_timer(unit_weapon_timer(unit, index), delta, reload);
        set_unit_weapon_timer(unit, index, timer);
    }
}

pub(crate) fn drain_weapon_timer(
    timer: &mut f32,
    reload: f32,
    fire: AlliedWeaponFire,
    out: &mut Vec<AlliedWeaponFire>,
) {
    drain_weapon_timer_n(timer, reload, fire, out, usize::MAX);
}

fn drain_weapon_timer_n(
    timer: &mut f32,
    reload: f32,
    fire: AlliedWeaponFire,
    out: &mut Vec<AlliedWeaponFire>,
    max_bursts: usize,
) {
    let reload = reload.max(0.0001);
    if max_bursts == 1 {
        // Runtime updates fire at most once and discard overshoot, as a
        // countdown reset to reload would. Idle credit is never a backlog.
        *timer = timer.min(reload);
    }
    let mut bursts = 0;
    while *timer >= reload && bursts < max_bursts {
        *timer -= reload;
        out.push(fire);
        bursts += 1;
    }
}

pub(crate) fn collect_allied_weapon_fire(
    unit: &mut EnemyUnit,
    delta_ticks: f32,
    target_distance: f32,
) -> Option<Vec<AlliedWeaponFire>> {
    collect_allied_weapon_fire_n(unit, delta_ticks, target_distance, usize::MAX)
}

/// One burst per mount: the 60 Hz server tick. Large `delta_ticks` must not
/// dump idle overcharge as simultaneous volleys (ASTRA E06 / factory fire).
pub(crate) fn collect_allied_weapon_fire_tick(
    unit: &mut EnemyUnit,
    delta_ticks: f32,
    target_distance: f32,
) -> Option<Vec<AlliedWeaponFire>> {
    collect_allied_weapon_fire_n(unit, delta_ticks, target_distance, 1)
}

fn collect_allied_weapon_fire_n(
    unit: &mut EnemyUnit,
    delta_ticks: f32,
    _target_distance: f32,
    max_bursts: usize,
) -> Option<Vec<AlliedWeaponFire>> {
    let damage_multiplier = effective_unit_damage_multiplier(unit);
    let can_shoot = unit_can_shoot(unit);
    let delta_ticks = effective_unit_reload_delta(unit, delta_ticks);
    let mut fire = Vec::new();
    match unit.unit_type {
        18 => {
            unit.attack_reload += delta_ticks;
            unit.secondary_attack_reload += delta_ticks;
            unit.tertiary_attack_reload += delta_ticks;
            drain_weapon_timer_n(
                &mut unit.attack_reload,
                40.0,
                AlliedWeaponFire::Projectile(ANTUMBRA_MISSILE),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.secondary_attack_reload,
                70.0,
                AlliedWeaponFire::Projectile(ANTUMBRA_MISSILE),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.tertiary_attack_reload,
                24.0,
                AlliedWeaponFire::Projectile(ANTUMBRA_CANNON),
                &mut fire,
                max_bursts,
            );
        }
        3 => {
            unit.attack_reload += delta_ticks;
            unit.secondary_attack_reload += delta_ticks;
            unit.tertiary_attack_reload += delta_ticks;
            drain_weapon_timer_n(
                &mut unit.attack_reload,
                90.0,
                AlliedWeaponFire::Projectile(SCEPTER_BOLT),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.secondary_attack_reload,
                24.0,
                AlliedWeaponFire::Projectile(SCEPTER_MOUNT),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.tertiary_attack_reload,
                30.0,
                AlliedWeaponFire::Projectile(SCEPTER_MOUNT),
                &mut fire,
                max_bursts,
            );
        }
        13 => {
            unit.attack_reload += delta_ticks;
            unit.secondary_attack_reload += delta_ticks;
            unit.tertiary_attack_reload += delta_ticks;
            unit.quaternary_attack_reload += delta_ticks;
            drain_weapon_timer_n(
                &mut unit.attack_reload,
                90.0,
                AlliedWeaponFire::Projectile(ARKYID_ARTILLERY),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.secondary_attack_reload,
                18.0,
                AlliedWeaponFire::Projectile(volley_with_mount_offset(ARKYID_SAP, 4.0)),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.tertiary_attack_reload,
                28.0,
                AlliedWeaponFire::Projectile(volley_with_mount_offset(ARKYID_SAP, 9.0)),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.quaternary_attack_reload,
                44.0,
                AlliedWeaponFire::Projectile(volley_with_mount_offset(ARKYID_SAP, 14.0)),
                &mut fire,
                max_bursts,
            );
        }
        19 => {
            unit.attack_reload += delta_ticks;
            unit.secondary_attack_reload += delta_ticks;
            unit.tertiary_attack_reload += delta_ticks;
            drain_weapon_timer_n(
                &mut unit.attack_reload,
                90.0,
                AlliedWeaponFire::Projectile(ECLIPSE_LASER),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.secondary_attack_reload,
                18.0,
                AlliedWeaponFire::Projectile(volley_with_mount_offset(ECLIPSE_FLAK, 11.0)),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.tertiary_attack_reload,
                24.0,
                AlliedWeaponFire::Projectile(volley_with_mount_offset(ECLIPSE_FLAK, 20.0)),
                &mut fire,
                max_bursts,
            );
        }
        12 | 14 | 22 | 25..=28 => {
            let ((primary_reload, primary), (secondary_reload, secondary)) =
                naval_weapon_volleys(unit.unit_type).unwrap();
            unit.attack_reload += delta_ticks;
            unit.secondary_attack_reload += delta_ticks;
            drain_weapon_timer_n(
                &mut unit.attack_reload,
                primary_reload,
                AlliedWeaponFire::Projectile(primary),
                &mut fire,
                max_bursts,
            );
            drain_weapon_timer_n(
                &mut unit.secondary_attack_reload,
                secondary_reload,
                AlliedWeaponFire::Projectile(secondary),
                &mut fire,
                max_bursts,
            );
        }
        8 => {
            unit.attack_reload += delta_ticks;
            drain_weapon_timer_n(
                &mut unit.attack_reload,
                155.0,
                AlliedWeaponFire::Projectile(VELA_BEAM),
                &mut fire,
                max_bursts,
            );
        }
        30 => {
            unit.attack_reload += delta_ticks;
            drain_weapon_timer_n(
                &mut unit.attack_reload,
                44.0,
                AlliedWeaponFire::Projectile(RETUSA_BOLT),
                &mut fire,
                max_bursts,
            );
            let previous = unit.tertiary_attack_reload.max(0.0);
            let current = previous + delta_ticks;
            unit.tertiary_attack_reload = current;
            unit.secondary_attack_reload = current % 90.0;
            for _ in 0..retusa_mine_shots_between(previous, current) {
                fire.push(AlliedWeaponFire::Projectile(RETUSA_MINE));
            }
        }
        34 => {
            unit.secondary_attack_reload += delta_ticks;
            for volley in collect_navanax_emp_mounts(unit, delta_ticks, can_shoot) {
                fire.push(AlliedWeaponFire::Projectile(volley));
            }
        }
        _ => {
            let weapons = crate::game::content::unit_weapons(unit.unit_type);
            if weapons.is_empty() {
                return None;
            }
            // The official controllable set has at most four independent
            // reload groups. Navanax's four synchronized plasma lasers are
            // handled above as one group.
            debug_assert!(weapons.len() <= 4);
            for (index, weapon) in weapons.iter().copied().take(4).enumerate() {
                let volley = generic_unit_weapon_volley(unit, weapon);
                // The TSV is pre-init. UnitType.init doubles each mirrored
                // mount's reload; our volley represents the pair together.
                let reload = (weapon.reload * if weapon.mirror { 2.0 } else { 1.0 }).max(0.0001);
                let mut timer = unit_weapon_timer(unit, index) + delta_ticks.max(0.0);
                if max_bursts == 1 {
                    timer = timer.min(reload);
                }
                let mut bursts = 0;
                while timer >= reload && bursts < max_bursts {
                    timer -= reload;
                    fire.push(AlliedWeaponFire::Projectile(volley));
                    bursts += 1;
                }
                set_unit_weapon_timer(unit, index, timer);
            }
        }
    }
    for shot in &mut fire {
        let AlliedWeaponFire::Projectile(volley) = shot;
        *volley = scaled_projectile_volley(*volley, damage_multiplier);
    }
    if !can_shoot {
        fire.clear();
    }
    Some(fire)
}

/// Player-triggered subset of a unit's mounts. Autonomous repair beams,
/// point-defense and Navanax's four auto-target plasma lasers keep running in
/// their dedicated simulations and must not be redirected by the mouse.
pub(crate) fn collect_manual_weapon_fire(
    unit: &mut EnemyUnit,
    delta_ticks: f32,
    target_distance: f32,
) -> Option<Vec<AlliedWeaponFire>> {
    if unit.unit_type != 34 {
        return collect_allied_weapon_fire_tick(unit, delta_ticks, target_distance);
    }
    let mut fire = Vec::new();
    let multiplier = effective_unit_damage_multiplier(unit);
    let delta = effective_unit_reload_delta(unit, delta_ticks);
    let can_shoot = unit_can_shoot(unit);
    for volley in collect_navanax_emp_mounts(unit, delta, can_shoot) {
        fire.push(AlliedWeaponFire::Projectile(scaled_projectile_volley(
            volley, multiplier,
        )));
    }
    Some(fire)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_allied_weapon_fire(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    fires: &[AlliedWeaponFire],
    shooter_id: i32,
    target_id: i32,
    target_position: Option<i32>,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
) {
    spawn_weapon_fire_for_team(
        world,
        out,
        fires,
        shooter_id,
        target_id,
        target_position,
        source_x,
        source_y,
        target_x,
        target_y,
        1,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_weapon_fire_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    fires: &[AlliedWeaponFire],
    shooter_id: i32,
    target_id: i32,
    target_position: Option<i32>,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    team: u8,
) {
    for fire in fires {
        match fire {
            AlliedWeaponFire::Projectile(volley) => {
                // Vanilla Weapon.mirror: every mount (the flipped copy has its
                // local muzzle x negated) fires the full shot pattern.
                for mount in 0..crate::network::combat::volley_mount_count(*volley) {
                    let lateral = crate::network::combat::volley_mount_lateral(*volley, mount);
                    for volley_shot in 0..volley.shots {
                        spawn_unit_projectile_for_team(
                            world,
                            out,
                            shooter_id,
                            target_id,
                            target_position,
                            *volley,
                            source_x,
                            source_y,
                            target_x,
                            target_y,
                            lateral,
                            volley_shot,
                            team,
                        );
                    }
                }
            }
        }
    }
}

pub(crate) fn scaled_projectile_volley(
    mut volley: EnemyProjectileVolley,
    multiplier: f32,
) -> EnemyProjectileVolley {
    volley.direct_damage *= multiplier;
    volley.splash_damage *= multiplier;
    volley
}

/// Initialized 160.5 EMP mounts: two independent 130-tick reloads. Preserve
/// sequential half-reload side flips (the old side gates the current shot).
/// Oracle Weapon.update trace: 1/0, 66/1, 132/0, 197/1, 263/0.
pub(crate) fn collect_navanax_emp_mounts(
    unit: &mut EnemyUnit,
    delta: f32,
    shooting: bool,
) -> Vec<EnemyProjectileVolley> {
    let mut shots = Vec::new();
    for index in 0..2 {
        let previous = unit.navanax_emp_reload[index];
        unit.navanax_emp_reload[index] = (previous - delta.max(0.0)).max(0.0);
        let side = unit.navanax_emp_side[index];
        let flipped = index == 1;
        if side == flipped && unit.navanax_emp_reload[index] <= 65.0 && previous > 65.0 {
            unit.navanax_emp_side[0] = !unit.navanax_emp_side[0];
            unit.navanax_emp_side[1] = !unit.navanax_emp_side[1];
        }
        if shooting && side == flipped && unit.navanax_emp_reload[index] <= 0.0001 {
            unit.navanax_emp_reload[index] = 130.0;
            let mut volley = enemy_projectile_volley(34).unwrap();
            volley.mirrored_mounts = 1;
            if flipped {
                volley.mount_offset = -volley.mount_offset;
            }
            shots.push(volley);
        }
    }
    shots
}
