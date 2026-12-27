//! Damage application: player/pierce/rail/splash/EMP, core damage,
//! kill_enemy and unit-death paths.

use crate::network::buildings::construction::dynamic_at;
use crate::network::combat::enemy::{damage_building, hostile_unit_count};
use crate::network::units::mining::heal_building_for_team;
use crate::network::wire::bootstrap::emit_game_over_packet_with_winner;
use crate::network::wire::encode::{
    encode_build_destroyed_frame, encode_build_health_update_frame, encode_enemy_entity_snapshots,
    encode_initial_entity_snapshot, frame_generated_packet,
};
use crate::network::world::*;
use dashmap::DashMap;

use super::*;

/// Entry into an axis-aligned hitbox expanded by the bullet's half-size.
/// HitboxComp uses rectangles, including at the endpoints of a swept step.
pub(crate) fn segment_hitbox_entry(
    from: (f32, f32),
    to: (f32, f32),
    center: (f32, f32),
    half_size: f32,
) -> Option<f32> {
    let mut enter = 0.0f32;
    let mut leave = 1.0f32;
    for (start, end, middle) in [(from.0, to.0, center.0), (from.1, to.1, center.1)] {
        let delta = end - start;
        if delta.abs() < 0.00001 {
            if (start - middle).abs() > half_size {
                return None;
            }
        } else {
            let a = (middle - half_size - start) / delta;
            let b = (middle + half_size - start) / delta;
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
            if enter > leave {
                return None;
            }
        }
    }
    Some(enter)
}

pub(crate) fn projectile_line_targets(
    world: &DynamicWorld,
    team: u8,
    from: (f32, f32),
    to: (f32, f32),
    collision: crate::game::bullet_catalog::BulletCollision,
) -> Vec<(f32, ProjectileHit)> {
    let mut targets = Vec::new();
    if collision.ground && collision.tiles {
        let mut seen = HashSet::new();
        let mut core_teams = registered_core_teams(world);
        if !core_teams.contains(&1) {
            core_teams.push(1);
        }
        for core_team in core_teams {
            if core_team == team {
                continue;
            }
            let mut cores = team_core_snapshot(world, core_team);
            if cores.is_empty() && core_team == 1 && *world.game_state.core_health.read() > 0.0 {
                cores.push(TeamCore {
                    position: world.core_position,
                    block: 339,
                    health: *world.game_state.core_health.read(),
                    max_health: world.core_max_health,
                });
            }
            for core in cores {
                seen.insert(core.position);
                if core.health <= 0.0 {
                    continue;
                }
                if let Some(t) = building_line_entry(from, to, core.position, core.block) {
                    targets.push((t, ProjectileHit::Core(core_team, core.position)));
                }
            }
        }
        for tile in world.tiles.iter() {
            if !seen.insert(tile.position)
                || tile.block == 0
                || (tile.team == team && !collision.team)
            {
                continue;
            }
            if let Some(t) = building_line_entry(from, to, tile.position, tile.block) {
                targets.push((t, ProjectileHit::Building(tile.position)));
            }
        }
        for tile in world.base_buildings.iter() {
            if (tile.team == team && !collision.team) || !seen.insert(tile.position) {
                continue;
            }
            if let Some(t) = building_line_entry(from, to, tile.position, tile.block) {
                targets.push((t, ProjectileHit::Building(tile.position)));
            }
        }
    }
    targets.sort_by(|a, b| a.0.total_cmp(&b.0));
    targets
}

/// EntityCollisions checks overlap at the start of the step, then a
/// swept box at non-zero relative velocity. With one stationary axis the
/// entry and exit quotients are reversed infinities on the JVM. Contact is
/// therefore made on the next frame if the bodies still overlap then.
pub(super) fn moving_body_entry(
    from: (f32, f32),
    to: (f32, f32),
    center: (f32, f32),
    half: f32,
) -> Option<f32> {
    if (from.0 - center.0).abs() < half && (from.1 - center.1).abs() < half {
        return Some(1.0);
    }
    if from.0 == to.0 || from.1 == to.1 {
        return None;
    }
    if from.0.min(to.0) >= center.0 + half
        || from.0.max(to.0) <= center.0 - half
        || from.1.min(to.1) >= center.1 + half
        || from.1.max(to.1) <= center.1 - half
    {
        return None;
    }
    segment_hitbox_entry(from, to, center, half)
}

pub(super) fn unit_line_targets(
    world: &DynamicWorld,
    team: u8,
    from: (f32, f32),
    to: (f32, f32),
    collision: crate::game::bullet_catalog::BulletCollision,
    physical: bool,
) -> Vec<(f32, ProjectileHit)> {
    let intersect = if physical {
        moving_body_entry
    } else {
        segment_hitbox_entry
    };
    let mut targets = Vec::new();
    if collision.air {
        let players: Vec<_> = world
            .players
            .iter()
            .filter(|p| !p.dead && p.team != team)
            .map(|p| (p.unit_id, p.team, p.x, p.y))
            .collect();
        for (id, side, x, y) in players {
            if possessed_unit_id(world, id).is_some() {
                continue;
            }
            let Some(size) = super::avatar::hittable_size(world, side, x, y) else {
                continue;
            };
            if let Some(t) = intersect(from, to, (x, y), (size + collision.hit_size) * 0.5) {
                targets.push((t, ProjectileHit::Player(id)));
            }
        }
    }
    for unit in world.enemies.iter() {
        if unit.team == team || unit.health <= 0.0 {
            continue;
        }
        let movement = crate::game::content::unit_movement(unit.unit_type);
        if !crate::network::units::unit_check_target(
            unit.elevation,
            collision.air,
            collision.ground,
        ) || crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| {
            !(s.hittable || (s.vulnerable_with_payloads && !unit.payloads.is_empty()))
        }) {
            continue;
        }
        if let Some(t) = intersect(
            from,
            to,
            (unit.x, unit.y),
            (movement.hit_size + collision.hit_size) * 0.5,
        ) {
            targets.push((t, ProjectileHit::Unit(unit.id)));
        }
    }
    super::destruction::wrecks::contacts(world, team, from, to, collision, physical, &mut targets);
    targets.sort_by(|a, b| a.0.total_cmp(&b.0));
    targets
}

fn building_line_entry(from: (f32, f32), to: (f32, f32), position: i32, block: i16) -> Option<f32> {
    let size = crate::game::content::block_size(block);
    let offset = if size.is_multiple_of(2) { 4.0 } else { 0.0 };
    segment_hitbox_entry(
        from,
        to,
        (
            (position >> 16) as i16 as f32 * 8.0 + offset,
            position as i16 as f32 * 8.0 + offset,
        ),
        f32::from(size) * 4.0,
    )
}

fn apply_bullet_impulse(world: &DynamicWorld, target: ProjectileHit, p: &Projectile) {
    let Some(m) = p.motion else {
        return;
    };
    let Some(b) =
        crate::game::bullet_catalog::bullet_stats(p.bullet_id).filter(|s| s.knockback != 0.0)
    else {
        return;
    };
    let impulse = |kind, x: f32, y: f32| {
        let k = crate::game::unit_types::unit_stats(kind)?.knockback_multiplier;
        let weight = unit_hit_size(kind).powi(2) * std::f32::consts::PI;
        let force = b.knockback * 80.0 * k;
        let (dx, dy) = (x - m.x, y - m.y);
        let length = (dx * dx + dy * dy).sqrt();
        if length == 0.0 || k <= 0.0 {
            return None;
        }
        let (fx, fy) = if b.impact {
            let a = (m.heading().0 + if force < 0.0 { 180.0 } else { 0.0 }).to_radians();
            (
                crate::game::arc_cos(a) * force.abs(),
                crate::game::arc_sin(a) * force.abs(),
            )
        } else {
            (dx / length * force, dy / length * force)
        };
        Some((fx / weight, fy / weight))
    };
    match target {
        ProjectileHit::Unit(id) => {
            if let Some(mut u) = world.enemies.get_mut(&id) {
                if let Some((x, y)) = impulse(u.unit_type, u.x, u.y) {
                    u.velocity_x += x;
                    u.velocity_y += y;
                }
            } else {
                super::destruction::wrecks::impulse(world, id, impulse);
            }
        }
        ProjectileHit::Player(id) => {
            let Some(u) = super::avatar::body(world, id) else {
                return;
            };
            if let Some((x, y)) = impulse(u.unit_type, u.x, u.y) {
                if let Some(mut session) = world.player_sessions.get_mut(&id) {
                    session.velocity_x += x;
                    session.velocity_y += y;
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn damage_projectile_target(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    target: ProjectileHit,
    projectile: &Projectile,
) -> bool {
    let damage = projectile.damage;
    apply_bullet_impulse(world, target, projectile);
    match target {
        ProjectileHit::Player(id) => super::avatar::damage_avatar(
            world,
            out,
            id,
            damage,
            projectile.armor_multiplier,
            projectile.status_effect,
            projectile.status_duration,
        ),
        ProjectileHit::Unit(id) => {
            damage_armored_unit(
                world,
                out,
                id,
                damage,
                projectile.armor_multiplier,
                projectile.status_effect,
                projectile.status_duration,
            ) > 0.0
        }
        ProjectileHit::Building(position) => {
            if effective_building_team(world, position) == projectile.team {
                if let Some(percent) = projectile_direct_heal_percent(projectile.bullet_id) {
                    world.game_state.extras.destruction.lock().rand.next_float();
                    if let Some(health) =
                        heal_building_for_team(world, position, projectile.team, percent, 0.0)
                    {
                        if let Ok(frame) = encode_build_health_update_frame(&[(position, health)]) {
                            out.broadcast(frame);
                        }
                        return true;
                    }
                }
                return false;
            }
            if let Some(site) =
                super::targeting::structure(world, ProjectileHit::Building(position))
            {
                super::rts::attacked(world, site.team, position, site.block);
            }
            let armor_multiplier = projectile.armor_multiplier
                * crate::game::bullet_catalog::bullet_stats(projectile.bullet_id)
                    .map_or(1.0, |b| b.block_armor_multiplier);
            if let Some((destroyed, health)) = super::enemy::damage_structure(
                world,
                position,
                damage * projectile.building_multiplier(),
                armor_multiplier,
            ) {
                let frame = if destroyed {
                    encode_build_destroyed_frame(position)
                } else {
                    encode_build_health_update_frame(&[(position, health)])
                };
                if let Ok(frame) = frame {
                    out.broadcast(frame);
                }
                true
            } else {
                false
            }
        }
        ProjectileHit::Core(team, position) if team == projectile.team => {
            let Some(percent) = projectile_direct_heal_percent(projectile.bullet_id) else {
                return false;
            };
            world.game_state.extras.destruction.lock().rand.next_float();
            let maximum = team_core_snapshot(world, team)
                .into_iter()
                .find(|c| c.position == position)
                .map_or(world.core_max_health, |c| c.max_health);
            if let Some(health) = heal_core_at(world, team, position, maximum * percent / 100.0) {
                if let Ok(frame) = encode_build_health_update_frame(&[(position, health)]) {
                    out.broadcast(frame);
                }
                return true;
            }
            false
        }
        ProjectileHit::Core(team, position) => {
            if let Some(site) =
                super::targeting::structure(world, ProjectileHit::Core(team, position))
            {
                super::rts::attacked(world, team, position, site.block);
            }
            damage_core_at(
                world,
                out,
                team,
                position,
                damage * projectile.building_multiplier(),
            );
            true
        }
    }
}

pub(crate) fn damage_player(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    player_id: i32,
    damage: f32,
    status_effect: i16,
    status_duration: f32,
) -> bool {
    if let Some(unit_id) = possessed_unit_id(world, player_id) {
        let Some(snapshot) = world.enemies.get(&unit_id).map(|unit| unit.clone()) else {
            return false;
        };
        if snapshot.health <= 0.0 {
            return false;
        }
        let dealt = apply_incoming_unit_damage_in_world(world, &snapshot, damage, 1.0);
        let died = {
            let Some(mut unit) = world.enemies.get_mut(&unit_id) else {
                return false;
            };
            if status_effect >= 0 && status_duration > 0.0 {
                crate::network::units::apply_status_in_world(
                    &mut *unit,
                    world,
                    status_effect,
                    status_duration,
                );
            }
            let absorbed = unit.shield.max(0.).min(dealt);
            unit.shield -= absorbed;
            unit.health -= dealt - absorbed;
            unit.health <= 0.0
        };
        if died {
            kill_enemy(world, out, unit_id);
        }
        world.persistence_dirty.store(true, Ordering::Relaxed);
        return true;
    }
    let Some(mut player) = world.players.get_mut(&player_id) else {
        return false;
    };
    if player.dead {
        return false;
    }
    let absorbed = player.shield.max(0.).min(damage);
    player.shield -= absorbed;
    player.health = (player.health - (damage - absorbed)).max(0.0);
    if status_effect >= 0 && status_duration > 0.0 {
        // A6: players also carry the StatusEntry collection; the legacy
        // fields mirror the first entry (apply_status).
        crate::network::units::apply_status_in_world(
            &mut *player,
            world,
            status_effect,
            status_duration,
        );
    }
    let died = player.health <= 0.0;
    let final_session = if died {
        player.dead = true;
        player.respawn_timer = 60.0;
        // UnitDeath invokes MechUnit.destroy() immediately. Send a reliable
        // final sync with the pair (0, 0) before the RPC; mutating only the
        // server session is insufficient when the last periodic snapshot is
        // still queued or was produced by an older server build.
        world
            .player_sessions
            .get_mut(&player.unit_id)
            .map(|mut session| {
                session.carried_item = -1;
                session.carried_amount = 0;
                session.clone()
            })
    } else {
        None
    };
    let profile = player.clone();
    let uuid = profile.uuid.clone();
    let unit_id = profile.unit_id;
    drop(player);

    if died {
        world.game_state.extras.weapons.remove(&unit_id);
        if let Some(session) = final_session {
            use crate::network::wire::visibility::{emit, Scope};
            let _ = emit(world, out, Scope::Single(&session, Some(&profile)));
        }
        let mut payload = Vec::with_capacity(4);
        use crate::network::codec::Writes;
        if payload.write_i(unit_id).is_ok() {
            if let Ok(frame) = frame_generated_packet(UNIT_DEATH_PACKET_ID, &payload, false) {
                out.broadcast(frame);
            }
        }
    }
    world.player_profiles.insert(uuid, profile);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    true
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_enemy_pierce_player_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    damage: f32,
    cap: u8,
    status_effect: i16,
    status_duration: f32,
) -> f32 {
    // Returns the total health removed from hit players, capped per target by
    // its pre-hit health (official SapBulletType heals the owner by
    // `min(target.health, damage)` per collided target).
    let mut targets: Vec<(f32, EnemyPierceTarget)> = world
        .players
        .iter()
        .filter(|player| !player.dead && possessed_unit_id(world, *player.key()).is_none())
        .filter_map(|player| {
            let (distance, progress) =
                point_segment_distance(player.x, player.y, source_x, source_y, target_x, target_y);
            (distance <= 8.0).then_some((progress, EnemyPierceTarget::Player(*player.key())))
        })
        .collect();
    targets.extend(world.enemies.iter().filter_map(|unit| {
        if unit.team != 1 || unit.health <= 0.0 {
            return None;
        }
        let (distance, progress) =
            point_segment_distance(unit.x, unit.y, source_x, source_y, target_x, target_y);
        (distance <= 8.0).then_some((progress, EnemyPierceTarget::Unit(unit.id)))
    }));
    targets.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));
    targets
        .into_iter()
        .take(usize::from(cap))
        .fold(0.0_f32, |dealt, (_, target)| match target {
            EnemyPierceTarget::Player(id) => {
                let health_before = world.players.get(&id).map(|p| p.health).unwrap_or(0.0);
                damage_player(world, out, id, damage, status_effect, status_duration);
                dealt + health_before.min(damage)
            }
            EnemyPierceTarget::Unit(id) => {
                dealt
                    + damage_allied_unit_combat(
                        world,
                        out,
                        id,
                        damage,
                        status_effect,
                        status_duration,
                    )
            }
            EnemyPierceTarget::Building(_) => dealt,
        })
}

#[derive(Clone, Copy)]
pub(crate) enum EnemyPierceTarget {
    Player(i32),
    Unit(i32),
    Building(i32),
}

/// Damage a live allied `EnemyUnit` (including a possessed body). Returns the
/// health removed, capped by pre-hit health, matching sap/beam accounting.
fn damage_allied_unit_combat(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    unit_id: i32,
    damage: f32,
    status_effect: i16,
    status_duration: f32,
) -> f32 {
    damage_armored_unit(
        world,
        out,
        unit_id,
        damage,
        1.0,
        status_effect,
        status_duration,
    )
}

pub(super) fn damage_armored_unit(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    unit_id: i32,
    damage: f32,
    armor_multiplier: f32,
    status_effect: i16,
    status_duration: f32,
) -> f32 {
    let Some(snapshot) = world.enemies.get(&unit_id).map(|unit| unit.clone()) else {
        // Wrecks still receive damage but cannot grant lifesteal or die twice.
        super::destruction::wrecks::damage(world, unit_id, damage, armor_multiplier);
        return 0.0;
    };
    if snapshot.health <= 0.0 {
        return 0.0;
    }
    let health_before = snapshot.health;
    let dealt = apply_incoming_unit_damage_in_world(world, &snapshot, damage, armor_multiplier);
    let died = {
        let Some(mut unit) = world.enemies.get_mut(&unit_id) else {
            return 0.0;
        };
        let absorbed = unit.shield.max(0.0).min(dealt);
        unit.shield -= absorbed;
        if crate::game::unit_types::unit_stats(unit.unit_type).is_none_or(|s| s.killable) {
            unit.health -= dealt - absorbed;
        }
        if status_effect >= 0
            && status_duration > 0.0
            && !unit_immune_to_status(unit.unit_type, status_effect)
        {
            crate::network::units::apply_status_in_world(
                &mut *unit,
                world,
                status_effect,
                status_duration,
            );
        }
        unit.health <= 0.0
    };
    if died {
        kill_enemy(world, out, unit_id);
    }
    health_before.min(dealt)
}

pub(crate) fn point_hits_segment(
    point_x: f32,
    point_y: f32,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    radius: f32,
) -> Option<f32> {
    let dx = target_x - source_x;
    let dy = target_y - source_y;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= f32::EPSILON {
        return ((point_x - source_x).hypot(point_y - source_y) <= radius).then_some(0.0);
    }
    let progress = ((point_x - source_x) * dx + (point_y - source_y) * dy) / length_squared;
    if !(0.0..=1.0).contains(&progress) {
        return None;
    }
    let closest_x = source_x + dx * progress;
    let closest_y = source_y + dy * progress;
    ((point_x - closest_x).hypot(point_y - closest_y) <= radius).then_some(progress)
}

#[derive(Clone, Copy)]
pub(crate) enum AlliedPierceTarget {
    Unit(i32),
    Building(i32),
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_allied_pierce_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    initial_damage: f32,
    pierce_cap: u8,
    pierce_buildings: bool,
    damage_factor: f32,
    status_effect: i16,
    status_duration: f32,
) -> bool {
    apply_allied_pierce_damage_for_team(
        world,
        out,
        1,
        source_x,
        source_y,
        target_x,
        target_y,
        initial_damage,
        pierce_cap,
        pierce_buildings,
        damage_factor,
        status_effect,
        status_duration,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_allied_pierce_damage_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    initial_damage: f32,
    pierce_cap: u8,
    pierce_buildings: bool,
    damage_factor: f32,
    status_effect: i16,
    status_duration: f32,
) -> bool {
    let mut targets: Vec<(f32, AlliedPierceTarget)> = world
        .enemies
        .iter()
        .filter(|unit| unit.team != team)
        .filter_map(|unit| {
            point_hits_segment(unit.x, unit.y, source_x, source_y, target_x, target_y, 8.0)
                .map(|progress| (progress, AlliedPierceTarget::Unit(unit.id)))
        })
        .collect();
    if pierce_buildings {
        let mut seen = HashSet::new();
        targets.extend(
            world
                .tiles
                .iter()
                .filter(|tile| tile.block != 0 && tile.team != team && seen.insert(tile.position))
                .filter_map(|tile| {
                    let x = (tile.position >> 16) as i16 as f32 * 8.0;
                    let y = tile.position as i16 as f32 * 8.0;
                    point_hits_segment(x, y, source_x, source_y, target_x, target_y, 7.0)
                        .map(|progress| (progress, AlliedPierceTarget::Building(tile.position)))
                }),
        );
        targets.extend(world.base_buildings.iter().filter_map(|building| {
            if building.team == team || !seen.insert(building.position) {
                return None;
            }
            let x = (building.position >> 16) as i16 as f32 * 8.0;
            let y = building.position as i16 as f32 * 8.0;
            point_hits_segment(x, y, source_x, source_y, target_x, target_y, 7.0)
                .map(|progress| (progress, AlliedPierceTarget::Building(building.position)))
        }));
    }
    targets.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));

    let mut damage = initial_damage;
    let mut changed = false;
    for (_, target) in targets.into_iter().take(usize::from(pierce_cap)) {
        match target {
            AlliedPierceTarget::Unit(id) => {
                let mut dead = false;
                if let Some(mut unit) = world.enemies.get_mut(&id) {
                    let dealt = apply_incoming_unit_damage_in_world(world, &unit, damage, 1.0);
                    let absorbed = unit.shield.max(0.).min(dealt);
                    unit.shield -= absorbed;
                    unit.health -= dealt - absorbed;
                    if status_effect >= 0
                        && status_duration > 0.0
                        && !unit_immune_to_status(unit.unit_type, status_effect)
                    {
                        // A6: stack into the StatusEntry collection.
                        crate::network::units::apply_status_in_world(
                            &mut *unit,
                            world,
                            status_effect,
                            status_duration,
                        );
                    }
                    dead = unit.health <= 0.0;
                    changed = true;
                }
                if dead {
                    kill_enemy(world, out, id);
                }
            }
            AlliedPierceTarget::Building(position) => {
                if let Some((destroyed, health)) = damage_building(world, position, damage) {
                    if destroyed {
                        if let Ok(frame) = encode_build_destroyed_frame(position) {
                            out.broadcast(frame);
                        }
                    } else if let Ok(frame) =
                        encode_build_health_update_frame(&[(position, health)])
                    {
                        out.broadcast(frame);
                    }
                    changed = true;
                }
            }
        }
        damage *= damage_factor;
    }
    changed
}

#[derive(Clone, Copy)]
pub(crate) enum EnemyRailTarget {
    Player(i32),
    Unit(i32),
    Building(i32),
    Core,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_enemy_rail_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    target_core: bool,
    initial_damage: f32,
    pierce_damage_factor: f32,
) -> bool {
    let mut targets: Vec<(f32, EnemyRailTarget)> = world
        .players
        .iter()
        .filter(|player| !player.dead && possessed_unit_id(world, *player.key()).is_none())
        .filter_map(|player| {
            let (distance, progress) =
                point_segment_distance(player.x, player.y, source_x, source_y, target_x, target_y);
            (distance <= 8.0).then_some((progress, EnemyRailTarget::Player(*player.key())))
        })
        .collect();
    targets.extend(world.enemies.iter().filter_map(|unit| {
        if unit.team != 1 || unit.health <= 0.0 {
            return None;
        }
        let (distance, progress) =
            point_segment_distance(unit.x, unit.y, source_x, source_y, target_x, target_y);
        (distance <= 8.0).then_some((progress, EnemyRailTarget::Unit(unit.id)))
    }));
    let mut seen = HashSet::new();
    targets.extend(
        world
            .tiles
            .iter()
            .filter(|tile| {
                tile.block != 0
                    && tile.team == 1
                    && tile.position != world.core_position
                    && seen.insert(tile.position)
            })
            .filter_map(|tile| {
                let x = (tile.position >> 16) as i16 as f32 * 8.0;
                let y = tile.position as i16 as f32 * 8.0;
                let (distance, progress) =
                    point_segment_distance(x, y, source_x, source_y, target_x, target_y);
                (distance <= 7.0).then_some((progress, EnemyRailTarget::Building(tile.position)))
            }),
    );
    targets.extend(world.base_buildings.iter().filter_map(|building| {
        if building.team != 1
            || building.position == world.core_position
            || !seen.insert(building.position)
        {
            return None;
        }
        let x = (building.position >> 16) as i16 as f32 * 8.0;
        let y = building.position as i16 as f32 * 8.0;
        let (distance, progress) =
            point_segment_distance(x, y, source_x, source_y, target_x, target_y);
        (distance <= 7.0).then_some((progress, EnemyRailTarget::Building(building.position)))
    }));
    if target_core {
        targets.push((1.0, EnemyRailTarget::Core));
    }
    targets.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));

    let mut damage = initial_damage;
    let mut changed = false;
    for (_, target) in targets {
        changed |= match target {
            EnemyRailTarget::Player(id) => damage_player(world, out, id, damage, -1, 0.0),
            EnemyRailTarget::Unit(id) => {
                damage_allied_unit_combat(world, out, id, damage, -1, 0.0) > 0.0
            }
            EnemyRailTarget::Building(position) => {
                apply_enemy_direct_damage(world, out, Some(position), false, damage)
            }
            EnemyRailTarget::Core => apply_enemy_direct_damage(world, out, None, true, damage),
        };
        damage *= pierce_damage_factor;
    }
    changed
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_enemy_shared_pierce_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    damage: f32,
    cap: u8,
    status_effect: i16,
    status_duration: f32,
) -> bool {
    let mut targets: Vec<(f32, EnemyPierceTarget)> = world
        .players
        .iter()
        .filter(|player| !player.dead && possessed_unit_id(world, *player.key()).is_none())
        .filter_map(|player| {
            let (distance, progress) =
                point_segment_distance(player.x, player.y, source_x, source_y, target_x, target_y);
            (distance <= 8.0).then_some((progress, EnemyPierceTarget::Player(*player.key())))
        })
        .collect();
    targets.extend(world.enemies.iter().filter_map(|unit| {
        if unit.team != 1 || unit.health <= 0.0 {
            return None;
        }
        let (distance, progress) =
            point_segment_distance(unit.x, unit.y, source_x, source_y, target_x, target_y);
        (distance <= 8.0).then_some((progress, EnemyPierceTarget::Unit(unit.id)))
    }));
    let mut seen = HashSet::new();
    targets.extend(
        world
            .tiles
            .iter()
            .filter(|tile| tile.block != 0 && tile.team == 1 && seen.insert(tile.position))
            .filter_map(|tile| {
                let x = (tile.position >> 16) as i16 as f32 * 8.0;
                let y = tile.position as i16 as f32 * 8.0;
                let (distance, progress) =
                    point_segment_distance(x, y, source_x, source_y, target_x, target_y);
                (distance <= 7.0).then_some((progress, EnemyPierceTarget::Building(tile.position)))
            }),
    );
    targets.extend(world.base_buildings.iter().filter_map(|building| {
        if building.team != 1 || !seen.insert(building.position) {
            return None;
        }
        let x = (building.position >> 16) as i16 as f32 * 8.0;
        let y = building.position as i16 as f32 * 8.0;
        let (distance, progress) =
            point_segment_distance(x, y, source_x, source_y, target_x, target_y);
        (distance <= 7.0).then_some((progress, EnemyPierceTarget::Building(building.position)))
    }));
    targets.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));
    targets
        .into_iter()
        .take(usize::from(cap))
        .fold(false, |changed, (_, target)| {
            let hit = match target {
                EnemyPierceTarget::Player(id) => {
                    damage_player(world, out, id, damage, status_effect, status_duration)
                }
                EnemyPierceTarget::Unit(id) => {
                    damage_allied_unit_combat(
                        world,
                        out,
                        id,
                        damage,
                        status_effect,
                        status_duration,
                    ) > 0.0
                }
                EnemyPierceTarget::Building(position) => {
                    apply_enemy_direct_damage(world, out, Some(position), false, damage)
                }
            };
            hit || changed
        })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_enemy_pierce_building_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
    damage: f32,
    cap: u8,
) -> bool {
    let mut seen = HashSet::new();
    let mut targets: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && tile.team == 1 && seen.insert(tile.position))
        .filter_map(|tile| {
            let x = (tile.position >> 16) as i16 as f32 * 8.0;
            let y = tile.position as i16 as f32 * 8.0;
            let (distance, progress) =
                point_segment_distance(x, y, source_x, source_y, target_x, target_y);
            (distance <= 7.0).then_some((progress, tile.position, x, y))
        })
        .collect();
    targets.extend(world.base_buildings.iter().filter_map(|building| {
        if building.team != 1 || !seen.insert(building.position) {
            return None;
        }
        let x = (building.position >> 16) as i16 as f32 * 8.0;
        let y = building.position as i16 as f32 * 8.0;
        let (distance, progress) =
            point_segment_distance(x, y, source_x, source_y, target_x, target_y);
        (distance <= 7.0).then_some((progress, building.position, x, y))
    }));
    targets.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));
    let mut changed = false;
    for (_, position, _, _) in targets.into_iter().take(usize::from(cap)) {
        changed |= apply_enemy_direct_damage(world, out, Some(position), false, damage);
    }
    changed
}

pub(crate) fn point_segment_distance(
    point_x: f32,
    point_y: f32,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
) -> (f32, f32) {
    let dx = target_x - source_x;
    let dy = target_y - source_y;
    let length_squared = dx * dx + dy * dy;
    let progress = if length_squared <= 0.0001 {
        0.0
    } else {
        (((point_x - source_x) * dx + (point_y - source_y) * dy) / length_squared).clamp(0.0, 1.0)
    };
    let closest_x = source_x + dx * progress;
    let closest_y = source_y + dy * progress;
    ((point_x - closest_x).hypot(point_y - closest_y), progress)
}

pub(crate) fn building_exists(world: &DynamicWorld, position: i32) -> bool {
    dynamic_at(world, position).is_some_and(|tile| tile.block != 0 && tile.team == 1)
        || world
            .base_buildings
            .get(&position)
            .is_some_and(|building| building.team == 1)
}

pub(crate) fn nearest_player_building_in_range(
    world: &DynamicWorld,
    x: f32,
    y: f32,
    range: f32,
) -> Option<(i32, f32, f32)> {
    let mut nearest: Option<(f32, i32, f32, f32)> = None;
    for tile in world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && tile.team == 1)
    {
        let target_x = (tile.position >> 16) as i16 as f32 * 8.0;
        let target_y = tile.position as i16 as f32 * 8.0;
        let distance = (target_x - x).hypot(target_y - y);
        if distance <= range && nearest.is_none_or(|current| distance < current.0) {
            nearest = Some((distance, tile.position, target_x, target_y));
        }
    }
    for building in world
        .base_buildings
        .iter()
        .filter(|building| building.team == 1)
    {
        let target_x = (building.position >> 16) as i16 as f32 * 8.0;
        let target_y = building.position as i16 as f32 * 8.0;
        let distance = (target_x - x).hypot(target_y - y);
        if distance <= range && nearest.is_none_or(|current| distance < current.0) {
            nearest = Some((distance, building.position, target_x, target_y));
        }
    }
    nearest.map(|(_, position, x, y)| (position, x, y))
}

/// Applies `damage` to the core of `team` and returns whether this hit
/// destroyed it. The team-1 entry mirrors `GameState.core_health` so the
/// snapshots and economy heal paths keep working unchanged.
///
/// Game over:
/// - survival/attack: destroying team 1 ends the game with winner = waveTeam
///   (crux, 2), exactly like the pre-existing single-core behaviour;
/// - PvP: the destroyed team is eliminated; when at most one player team
///   still has a live core the game ends and that team wins (official
///   Logic.checkGameState "last team standing").
///
/// `Rules.canGameOver=false` suppresses the game-over flag in both modes.
pub(crate) fn damage_team_core(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    damage: f32,
) -> bool {
    let team = if team != 1 && team_core_snapshot(world, team).is_empty() {
        1
    } else {
        team
    };
    let position = team_core_snapshot(world, team)
        .first()
        .map(|core| core.position)
        .unwrap_or(world.core_position);
    damage_core_at(world, out, team, position, damage)
}

pub(crate) fn damage_core_at(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    target_position: i32,
    damage: f32,
) -> bool {
    if damage <= 0.0 {
        return false;
    }
    let cores = team_core_snapshot(world, team);
    let primary = cores
        .first()
        .map(|core| core.position)
        .unwrap_or(world.core_position);
    let target = cores
        .iter()
        .find(|core| core.position == target_position)
        .copied();
    if target.is_none()
        && !(team == 1 && target_position == world.core_position && cores.is_empty())
    {
        return false;
    }
    let previous = if team == 1 && target_position == primary {
        *world.game_state.core_health.read()
    } else {
        target.map(|core| core.health).unwrap_or(0.0)
    };
    if previous <= 0.0 {
        return false;
    }
    let block = target.map(|core| core.block).unwrap_or(339);
    let health_multiplier = {
        let rules = world.wave_rules.read();
        rules.block_health_multiplier * rules.team_rule(team).block_health_multiplier
    };
    let effective = if health_multiplier.abs() <= 0.0001 {
        previous + 1.0
    } else {
        apply_unit_armor(
            damage / health_multiplier,
            crate::game::content::block_armor(block),
        )
    };
    let health = (previous - effective).max(0.0);
    if let Some(mut list) = world.team_core_lists.get_mut(&team) {
        if let Some(core) = list
            .iter_mut()
            .find(|core| core.position == target_position)
        {
            core.health = health;
        }
    }
    let legacy_exists = {
        if let Some(mut core) = world.cores.get_mut(&team) {
            if core.position == target_position {
                core.health = health;
            }
            true
        } else {
            false
        }
    };
    if !legacy_exists {
        register_team_core(
            world,
            team,
            TeamCore {
                position: target_position,
                block,
                health,
                max_health: world.core_max_health,
            },
        );
    }
    if team == 1 && target_position == primary {
        *world.game_state.core_health.write() = health;
    }
    if let Some(mut tile) = world.tiles.get_mut(&target_position) {
        tile.health = health;
    }
    if let Some(mut tile) = world.base_buildings.get_mut(&target_position) {
        tile.health = health;
    }
    let destroyed = health <= 0.0;
    if destroyed {
        let tile = world.tiles.get(&target_position).map(|tile| tile.clone());
        if let Some(tile) = tile {
            crate::network::buildings::placement::teardown_building_in_place(
                world,
                target_position,
            );
            crate::network::buildings::plans::destroyed(world, dynamic_building_tombstone(&tile));
        }
        world.base_buildings.remove(&target_position);
    }
    let frame = if destroyed {
        encode_build_destroyed_frame(target_position)
    } else {
        encode_build_health_update_frame(&[(target_position, health)])
    };
    if let Ok(frame) = frame {
        out.broadcast(frame);
    }
    world.persistence_dirty.store(true, Ordering::Relaxed);
    // A destroyed core is removed from the ordered topology. Remaining cores
    // keep the team active and retain the shared team inventory.
    if destroyed {
        {
            crate::network::world::unregister_team_core(world, team, target_position);
            if team == 1 {
                *world.game_state.core_health.write() =
                    crate::network::world::team_core_snapshot(world, 1)
                        .first()
                        .map(|core| core.health)
                        .unwrap_or(0.0);
            }
        }
        apply_core_destroy_clear(world, team, target_position);
    }
    if !destroyed {
        return false;
    }
    info!("Core of team {} destroyed", team);
    if matches!(
        *world.game_state.mode.read(),
        crate::state::game_state::GameMode::Sandbox | crate::state::game_state::GameMode::Editor
    ) {
        // Round 74d: sandbox has no game over (official Gamemode.sandbox
        // never rotates maps). The legacy port set game_over here, so a
        // sandbox session re-hosted the map every round_wait_ticks (12 s) —
        // builds reset mid-construction, belts restarted, power relinked
        // and the world stream encode stalled the tick (ping spikes).
        return true;
    }
    let mode = *world.game_state.mode.read();
    let (can_end, attack, default_team, wave_team) = {
        let rules = world.wave_rules.read();
        (
            rules.can_game_over,
            rules.attack_mode,
            rules.default_team,
            rules.wave_team,
        )
    };
    if !can_end || !team_core_snapshot(world, team).is_empty() {
        return true;
    }
    use crate::state::game_state::GameMode;
    let winner = if attack || matches!(mode, GameMode::Pvp | GameMode::Attack) {
        attack_elimination_winner(world)
    } else {
        (team == default_team).then_some(wave_team)
    };
    if let Some(winner) = winner {
        if !world.game_state.game_over.swap(true, Ordering::Relaxed) {
            emit_game_over_packet_with_winner(world, out, winner);
        }
    }
    true
}

/// Heals `team`'s core by `amount` (clamped to its maximum). Mirrors
/// `GameState.core_health` for team 1. Returns whether health changed.
pub(crate) fn heal_team_core(world: &DynamicWorld, team: u8, amount: f32) -> bool {
    let position = team_core_snapshot(world, team)
        .first()
        .map_or(world.core_position, |core| core.position);
    heal_core_at(world, team, position, amount).is_some()
}

pub(crate) fn heal_core_at(world: &DynamicWorld, team: u8, pos: i32, amount: f32) -> Option<f32> {
    if amount <= 0.0 {
        return None;
    }
    let cores = team_core_snapshot(world, team);
    let primary = team == 1 && cores.first().map_or(world.core_position, |c| c.position) == pos;
    let (previous, max) = if primary {
        (
            *world.game_state.core_health.read(),
            cores
                .first()
                .map_or(world.core_max_health, |core| core.max_health),
        )
    } else {
        let core = cores.iter().find(|c| c.position == pos)?;
        (core.health, core.max_health)
    };
    let health = (previous + amount).min(max);
    if previous <= 0.0 || health <= previous {
        return None;
    }
    if primary {
        *world.game_state.core_health.write() = health;
    }
    if let Some(mut entry) = world.cores.get_mut(&team) {
        if entry.position == pos {
            entry.health = health;
        }
    }
    if let Some(mut list) = world.team_core_lists.get_mut(&team) {
        if let Some(core) = list.iter_mut().find(|c| c.position == pos) {
            core.health = health;
        }
    }
    // The dynamic map is also the source for save and join building bodies.
    if let Some(mut tile) = world
        .tiles
        .get_mut(&pos)
        .filter(|tile| tile.team == team && (339..=344).contains(&tile.block))
    {
        tile.health = health;
    }
    Some(health)
}

fn core_world_xy(position: i32) -> (f32, f32) {
    let tx = (position >> 16) as i16 as f32;
    let ty = position as i16 as f32;
    (tx * 8.0, ty * 8.0)
}

/// Official `Teams.timeDestroy` (Teams.java:362): when an AI core dies with
/// `Rules.coreDestroyClear`, same-team buildings inside `enemyCoreBuildRadius`
/// become derelict unless another remaining core still covers them.
pub(crate) fn apply_core_destroy_clear(world: &DynamicWorld, team: u8, core_position: i32) {
    let (range, ai) = {
        let rules = world.wave_rules.read();
        (rules.enemy_core_build_radius, rules.is_ai_team(team))
    };
    if !world.wave_rules.read().core_destroy_clear || !ai || range <= 0.0 {
        return;
    }
    let remaining = crate::network::world::team_core_snapshot(world, team);
    let (cx, cy) = core_world_xy(core_position);
    let keys: Vec<i32> = world
        .tiles
        .iter()
        .filter(|tile| {
            tile.team == team && !crate::network::buildings::snapshot::is_core_block(tile.block)
        })
        .map(|tile| *tile.key())
        .collect();
    for key in keys {
        let Some(tile) = world.tiles.get(&key) else {
            continue;
        };
        let (x, y) = core_world_xy(tile.position);
        if (x - cx).hypot(y - cy) > range {
            continue;
        }
        let covered = remaining.iter().any(|core| {
            let (ox, oy) = core_world_xy(core.position);
            (ox - x).hypot(oy - y) <= range
        });
        drop(tile);
        if covered {
            continue;
        }
        if let Some(mut live) = world.tiles.get_mut(&key) {
            live.team = 0;
        }
    }
}

/// Logic.checkGameState uses TeamData.isAlive (a core), independent of
/// connected players and wave units. Ignore derelict and count each team once.
pub(crate) fn attack_elimination_winner(world: &DynamicWorld) -> Option<u8> {
    let (pvp, default_team, wave_team) = {
        let rules = world.wave_rules.read();
        (rules.pvp, rules.default_team, rules.wave_team)
    };
    let pvp = pvp || *world.game_state.mode.read() == crate::state::game_state::GameMode::Pvp;
    let mut teams = registered_core_teams(world);
    teams.retain(|&team| {
        team != 0
            && team_core_snapshot(world, team)
                .iter()
                .any(|c| c.health > 0.0)
    });
    // Legacy single-core worlds have only GameState.core_health. When
    // that shared core falls, keep their wave-team defeat convention.
    if teams.is_empty() {
        return Some(if *world.game_state.core_health.read() > 0.0 {
            1
        } else {
            wave_team
        });
    }
    if teams.len() == 1 || (!pvp && !teams.contains(&default_team)) {
        Some(teams[0])
    } else {
        None
    }
}

pub(crate) fn apply_enemy_direct_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    target_position: Option<i32>,
    target_core: bool,
    damage: f32,
) -> bool {
    if let Some(position) = target_position {
        if let Some((destroyed, health)) = damage_building(world, position, damage) {
            let frame = if destroyed {
                encode_build_destroyed_frame(position)
            } else {
                encode_build_health_update_frame(&[(position, health)])
            };
            if let Ok(frame) = frame {
                out.broadcast(frame);
            }
            return true;
        }
    }
    if target_core {
        // The wave enemy attacks the sharded core (team 1). Per-team core
        // damage + game-over handling live in `damage_team_core`, which also
        // mirrors team-1 health into GameState.core_health.
        damage_team_core(world, out, 1, damage);
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_allied_splash_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    x: f32,
    y: f32,
    damage: f32,
    radius: f32,
    unit_damage_scale: f32,
    status_effect: i16,
    status_duration: f32,
) -> bool {
    apply_allied_splash_damage_for_team(
        world,
        out,
        1,
        x,
        y,
        damage,
        radius,
        unit_damage_scale,
        status_effect,
        status_duration,
        1.0,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_allied_splash_damage_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    x: f32,
    y: f32,
    damage: f32,
    radius: f32,
    unit_damage_scale: f32,
    status_effect: i16,
    status_duration: f32,
    building_damage_multiplier: f32,
) -> bool {
    apply_splash_damage_filtered(
        world,
        out,
        team,
        x,
        y,
        damage,
        radius,
        unit_damage_scale,
        status_effect,
        status_duration,
        building_damage_multiplier,
        true,
        true,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_splash_damage_filtered(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    x: f32,
    y: f32,
    damage: f32,
    radius: f32,
    unit_damage_scale: f32,
    status_effect: i16,
    status_duration: f32,
    building_damage_multiplier: f32,
    air: bool,
    ground: bool,
    scaled_splash: bool,
) -> bool {
    let hit = AreaDamage {
        ignore: Some(team),
        x,
        y,
        damage,
        radius,
        air,
        ground,
    };
    let changed = hit.units(
        world,
        out,
        unit_damage_scale,
        (status_effect, status_duration),
        scaled_splash,
    );
    if !ground {
        return changed;
    }
    super::destruction::splash_structures(
        world,
        out,
        Some(team),
        x,
        y,
        damage * building_damage_multiplier,
        radius,
    ) || changed
}

#[derive(Clone, Copy)]
pub(crate) struct AreaDamage {
    pub ignore: Option<u8>,
    pub x: f32,
    pub y: f32,
    pub damage: f32,
    pub radius: f32,
    pub air: bool,
    pub ground: bool,
}

impl AreaDamage {
    /// LExecutor's explosion is scaled by hit size. Piercing changes only
    /// the building damage algorithm. Unit armor and shields still apply.
    pub(crate) fn explode(
        self,
        world: &DynamicWorld,
        out: &dyn crate::network::outbound::FrameEmit,
        pierce: bool,
    ) {
        if self.radius < 0. {
            return;
        }
        self.units(world, out, 1., (-1, 0.), true);
        if self.ground {
            super::destruction::explosion_structures(world, out, self, pierce);
        }
    }

    fn units(
        self,
        world: &DynamicWorld,
        out: &dyn crate::network::outbound::FrameEmit,
        unit_damage_scale: f32,
        (status_effect, status_duration): (i16, f32),
        scaled_splash: bool,
    ) -> bool {
        let Self {
            ignore,
            x,
            y,
            radius,
            damage,
            air,
            ground,
        } = self;
        let scale = |ux: f32, uy: f32, size: f32| {
            let dx = ux - x;
            let dy = uy - y;
            let d2 = dx * dx + dy * dy;
            let reach = radius + if scaled_splash { size * 0.5 } else { 0. };
            if d2 >= reach * reach || reach <= 0. {
                return None;
            }
            let distance = d2.sqrt();
            let edge = if scaled_splash {
                (distance - size * 0.5).max(0.0)
            } else {
                distance
            };
            let fraction = if radius > 0.00001 {
                1.0 - edge / radius
            } else {
                1.0
            };
            Some(damage * (fraction + (1.0 - fraction) * 0.4))
        };
        let ids: Vec<_> = world
            .enemies
            .iter()
            .filter(|unit| {
                Some(unit.team) != ignore
                    && unit.health > 0.0
                    && crate::network::units::unit_check_target(unit.elevation, air, ground)
                    && crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| {
                        s.hittable || (s.vulnerable_with_payloads && !unit.payloads.is_empty())
                    })
            })
            .filter_map(|unit| {
                let size = crate::game::content::unit_movement(unit.unit_type).hit_size;
                let amount = scale(unit.x, unit.y, size)?;
                Some((unit.id, amount, size))
            })
            .collect();
        // ExplosionShield is queried by dynamic explosion waves and aircraft
        // crashes. Bullet splash runs after interception and can reach a body
        // inside an active shield.
        let mut dead = Vec::new();
        let mut changed = air
            && super::destruction::wrecks::splash(
                world,
                ignore,
                (x, y),
                radius,
                unit_damage_scale,
                scale,
            );
        for (id, amount, size) in ids {
            if let Some(mut unit) = world.enemies.get_mut(&id) {
                let dealt =
                    apply_incoming_unit_damage_in_world(world, &unit, amount, unit_damage_scale);
                let dx = unit.x - x;
                let dy = unit.y - y;
                let d2 = dx * dx + dy * dy;
                let scale = if d2 > 0. && size > 0. {
                    let fraction = if radius > 0. {
                        1. - d2.sqrt() / radius
                    } else {
                        1.
                    };
                    let momentum = fraction * 2. / (size * size * std::f32::consts::PI);
                    (momentum * momentum / d2).sqrt()
                } else {
                    // Vec2.setLength keeps a zero vector. The subsequent
                    // addition also normalizes negative zero at the center.
                    1.
                };
                unit.velocity_x += dx * scale;
                unit.velocity_y += dy * scale;
                let absorbed = unit.shield.max(0.).min(dealt);
                unit.shield -= absorbed;
                unit.health -= dealt - absorbed;
                if status_effect >= 0
                    && status_duration > 0.0
                    && !unit_immune_to_status(unit.unit_type, status_effect)
                {
                    // A6: stack into the StatusEntry collection.
                    crate::network::units::apply_status_in_world(
                        &mut *unit,
                        world,
                        status_effect,
                        status_duration,
                    );
                }
                if unit.health <= 0.0 {
                    dead.push(id);
                }
                changed = true;
            }
        }
        for id in dead {
            kill_enemy(world, out, id);
        }
        if air {
            let players: Vec<_> = world
                .players
                .iter()
                .filter(|p| !p.dead && Some(p.team) != ignore)
                .map(|p| (p.unit_id, p.team, p.x, p.y))
                .collect();
            for (id, side, px, py) in players {
                if possessed_unit_id(world, id).is_some() {
                    continue;
                }
                let Some(amount) = super::avatar::hittable_size(world, side, px, py)
                    .and_then(|size| scale(px, py, size))
                else {
                    continue;
                };
                changed |= super::avatar::damage_avatar(
                    world,
                    out,
                    id,
                    amount,
                    unit_damage_scale,
                    status_effect,
                    status_duration,
                );
            }
        }
        changed
    }
}

/// Quad compatibility wrapper. BulletType.createSplashDamage heals damaged
/// allied buildings; unit healing is intentionally not part of that method.
pub(crate) fn apply_quad_bomb_heal(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    x: f32,
    y: f32,
    radius: f32,
) -> bool {
    apply_splash_building_heal_for_team(world, out, 1, x, y, radius, 15.0)
}

pub(crate) fn apply_quad_bomb_heal_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    x: f32,
    y: f32,
    radius: f32,
) -> bool {
    apply_splash_building_heal_for_team(world, out, team, x, y, radius, 15.0)
}

pub(crate) fn apply_splash_building_heal_for_team(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    x: f32,
    y: f32,
    radius: f32,
    heal_percent: f32,
) -> bool {
    let mut changed = false;
    let mut seen = HashSet::new();
    let dynamic: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && tile.team == team && seen.insert(tile.position))
        .filter_map(|tile| {
            let target_x = (tile.position >> 16) as i16 as f32 * 8.0;
            let target_y = tile.position as i16 as f32 * 8.0;
            ((target_x - x).hypot(target_y - y) <= radius).then_some(tile.position)
        })
        .collect();
    let base: Vec<_> = world
        .base_buildings
        .iter()
        .filter(|building| building.team == team && seen.insert(building.position))
        .filter_map(|building| {
            let target_x = (building.position >> 16) as i16 as f32 * 8.0;
            let target_y = building.position as i16 as f32 * 8.0;
            ((target_x - x).hypot(target_y - y) <= radius).then_some(building.position)
        })
        .collect();
    for position in dynamic.into_iter().chain(base) {
        if let Some(health) = heal_building_for_team(world, position, team, heal_percent, 0.0) {
            if let Ok(frame) = encode_build_health_update_frame(&[(position, health)]) {
                out.broadcast(frame);
            }
            changed = true;
        }
    }
    changed
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_enemy_splash_damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    x: f32,
    y: f32,
    damage: f32,
    radius: f32,
    unit_damage_scale: f32,
    status_effect: i16,
    status_duration: f32,
    building_damage_multiplier: f32,
) -> bool {
    let mut targets: HashSet<i32> = world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && tile.team == 1)
        .filter_map(|tile| {
            let target_x = (tile.position >> 16) as i16 as f32 * 8.0;
            let target_y = tile.position as i16 as f32 * 8.0;
            ((target_x - x).hypot(target_y - y) <= radius).then_some(tile.position)
        })
        .collect();
    targets.extend(world.base_buildings.iter().filter_map(|building| {
        let target_x = (building.position >> 16) as i16 as f32 * 8.0;
        let target_y = building.position as i16 as f32 * 8.0;
        ((target_x - x).hypot(target_y - y) <= radius).then_some(building.position)
    }));
    // Official BulletType.buildingDamageMultiplier: buildings (and the
    // core) take damage * multiplier; units and players take full splash.
    let building_damage = damage * building_damage_multiplier;
    let mut destroyed = Vec::new();
    let mut health_updates = Vec::new();
    for position in targets {
        if let Some((is_destroyed, health)) = damage_building(world, position, building_damage) {
            if is_destroyed {
                destroyed.push(position);
            } else {
                health_updates.push((position, health));
            }
        }
    }
    if !health_updates.is_empty() {
        if let Ok(frame) = encode_build_health_update_frame(&health_updates) {
            out.broadcast(frame);
        }
    }
    for position in &destroyed {
        if let Ok(frame) = encode_build_destroyed_frame(*position) {
            out.broadcast(frame);
        }
    }
    let (core_x, core_y) = core_world(world);
    let core_hit = (core_x - x).hypot(core_y - y) <= radius;
    if core_hit {
        // The wave enemy's splash reaches the sharded core (team 1);
        // per-team damage + game over live in damage_team_core.
        damage_team_core(world, out, 1, building_damage);
    }
    let mut player_hit = false;
    let player_ids: Vec<_> = world
        .players
        .iter()
        .filter(|player| {
            !player.dead
                && possessed_unit_id(world, *player.key()).is_none()
                && (player.x - x).hypot(player.y - y) <= radius
        })
        .map(|player| *player.key())
        .collect();
    for player_id in player_ids {
        player_hit |= damage_player(
            world,
            out,
            player_id,
            damage * unit_damage_scale,
            status_effect,
            status_duration,
        );
    }
    let unit_ids: Vec<_> = world
        .enemies
        .iter()
        .filter(|unit| {
            unit.team == 1 && unit.health > 0.0 && (unit.x - x).hypot(unit.y - y) <= radius
        })
        .map(|unit| unit.id)
        .collect();
    let mut unit_hit = false;
    for unit_id in unit_ids {
        unit_hit |= damage_allied_unit_combat(
            world,
            out,
            unit_id,
            damage * unit_damage_scale,
            status_effect,
            status_duration,
        ) > 0.0;
    }
    core_hit || player_hit || unit_hit || !destroyed.is_empty() || !health_updates.is_empty()
}

// Navanax EmpBulletType (158.1): radius = 100, healPercent = 20,
// timeIncrease = 3, timeDuration = 60 * 20 = 1200, powerDamageScl = 3,
// damage = 60 (so the power strike deals 60 * 3 = 180).
/// A laser-absorbing structure intercepts the EMP before it reaches a unit
/// or power building on the other side.
pub(super) fn first_absorber(
    world: &DynamicWorld,
    team: u8,
    from: (f32, f32),
    to: (f32, f32),
) -> Option<i32> {
    let packed = |(x, y)| (world_to_tile(x) << 16) | i32::from(world_to_tile(y) as u16);
    let mut hit = None;
    crate::network::buildings::power::raycast_tiles(packed(from), packed(to), |cell| {
        let block = crate::network::buildings::effective_block(world, cell);
        if crate::game::content::block_stats(block).absorb_lasers
            && effective_building_team(world, cell) != team
        {
            hit = Some(cell);
            true
        } else {
            false
        }
    });
    hit
}

fn emp_blocked(world: &DynamicWorld, team: u8, x: f32, y: f32, tx: f32, ty: f32) -> bool {
    first_absorber(world, team, (x, y), (tx, ty)).is_some()
}

/// The electrical pulse follows radial damage. Its strength is independent
/// of distance within the EMP radius, with an additional power-graph test.
pub(crate) fn apply_emp_bullet_effects(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    x: f32,
    y: f32,
    radius: f32,
    damage: f32,
) -> bool {
    let Some(stats) = crate::game::bullet_catalog::bullet_stats(60) else {
        return false;
    };
    let mut changed = false;
    let unshielded = |tx: f32, ty: f32, size: f32| {
        crate::game::within(x, y, tx, ty, radius + size / 2.0)
            && !emp_blocked(world, team, x, y, tx, ty)
    };
    let targets: Vec<_> = world
        .enemies
        .iter()
        .filter_map(|u| {
            let body = crate::game::unit_types::unit_stats(u.unit_type)?;
            (u.team != team
                && u.health > 0.0
                && (body.hittable || (body.vulnerable_with_payloads && !u.payloads.is_empty())))
            .then(|| {
                (
                    u.id,
                    u.x,
                    u.y,
                    crate::game::content::unit_movement(u.unit_type).hit_size,
                )
            })
        })
        .collect();
    for (id, ux, uy, size) in targets {
        if unshielded(ux, uy, size) {
            changed |= damage_allied_unit_combat(
                world,
                out,
                id,
                damage * stats.emp_unit_damage,
                stats.status,
                stats.status_duration,
            ) > 0.0;
        }
    }
    let players: Vec<_> = world
        .players
        .iter()
        .filter(|p| !p.dead && p.team != team)
        .map(|p| (p.unit_id, p.x, p.y, p.team))
        .collect();
    for (id, px, py, player_team) in players {
        let kind = crate::network::wire::unit_control::player_core_unit_content_id(
            world,
            player_team,
            px,
            py,
        );
        if possessed_unit_id(world, id).is_none()
            && unshielded(px, py, crate::game::content::unit_movement(kind).hit_size)
        {
            changed |= damage_player(
                world,
                out,
                id,
                damage * stats.emp_unit_damage,
                stats.status,
                stats.status_duration,
            );
        }
    }
    // Read all production before any building is disabled by the pulse.
    let vertices = power_role_vertices(world);
    let components = power_graph_components(world, &vertices);
    let producing: HashSet<_> = vertices
        .iter()
        .enumerate()
        .filter_map(|(i, (tile, _))| {
            effective_power_role(world, tile, 1.0)
                .filter(|role| role.production > 0.0)
                .map(|_| components[i])
        })
        .collect();
    let active: HashSet<_> = vertices
        .iter()
        .enumerate()
        .filter_map(|(i, (tile, _))| producing.contains(&components[i]).then_some(tile.position))
        .collect();
    let mut seen = HashSet::new();
    let mut positions: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && seen.insert(tile.position))
        .filter_map(|tile| {
            let tile_x = (tile.position >> 16) as i16 as f32 * 8.0;
            let tile_y = tile.position as i16 as f32 * 8.0;
            ((tile_x - x).hypot(tile_y - y) <= radius).then_some(tile.position)
        })
        .collect();
    positions.extend(world.base_buildings.iter().filter_map(|building| {
        if !seen.insert(building.position) {
            return None;
        }
        let building_x = (building.position >> 16) as i16 as f32 * 8.0;
        let building_y = building.position as i16 as f32 * 8.0;
        ((building_x - x).hypot(building_y - y) <= radius).then_some(building.position)
    }));
    for position in positions {
        let (building_team, block) = world
            .tiles
            .get(&position)
            .map(|tile| (tile.team, tile.block))
            .or_else(|| {
                world
                    .base_buildings
                    .get(&position)
                    .map(|building| (building.team, building.block))
            })
            .unwrap_or((0, 0));
        if block == 0 || !crate::game::content::block_stats(block).has_power {
            continue;
        }
        if building_team == team {
            if let Some(health) =
                heal_building_for_team(world, position, team, stats.heal_percent, 0.0)
            {
                if let Ok(frame) = encode_build_health_update_frame(&[(position, health)]) {
                    out.broadcast(frame);
                }
                changed = true;
            }
            if block_can_emp_boost(block) && building_time_scale(world, position) < stats.emp_boost
            {
                if let Some(mut tile) = world.tiles.get_mut(&position) {
                    tile.modifiers
                        .apply_boost(stats.emp_boost, stats.emp_duration);
                }
                changed = true;
            }
        } else if active.contains(&position) {
            let (tx, ty) =
                crate::network::buildings::construction::building_world_center(position, block);
            if emp_blocked(world, team, x, y, tx, ty) {
                continue;
            }
            if let Some(mut tile) = world.tiles.get_mut(&position) {
                tile.modifiers
                    .apply_slowdown(stats.emp_slowdown, stats.emp_duration);
            }
            let Some((destroyed, health)) =
                damage_building(world, position, damage * stats.emp_power_damage)
            else {
                continue;
            };
            if destroyed {
                if let Ok(frame) = encode_build_destroyed_frame(position) {
                    out.broadcast(frame);
                }
            } else if let Ok(frame) = encode_build_health_update_frame(&[(position, health)]) {
                out.broadcast(frame);
            }
            changed = true;
        }
    }
    changed
}

pub(crate) fn simulate_player_combat(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let mut changed = false;
    // A possessed world unit is already in the normal unit status pass.
    // Advance only the core avatar here. A fatal effect follows the same
    // death and respawn path as other player damage after releasing the guard.
    use crate::network::units::StatusContainer;
    let ids: Vec<_> = world.players.iter().map(|player| *player.key()).collect();
    for id in ids {
        let controlling = world
            .player_sessions
            .get(&id)
            .is_some_and(|s| s.controlled_unit != ControlledUnit::Core);
        let fatal = !controlling
            && world.players.get_mut(&id).is_some_and(|mut current| {
                if current.dead || (current.status_effect < 0 && current.statuses.is_empty()) {
                    return false;
                }
                let kind = crate::network::units::status_kind(&*current, world);
                let rule = unit_health_rule(world, current.team);
                changed |= current.tick_statuses_scaled(delta_ticks, kind, rule);
                current.health <= 0.
            });
        if fatal {
            damage_player(world, out, id, 0., -1, 0.);
        }
        let Some(mut player) = world.players.get_mut(&id) else {
            continue;
        };
        let mut respawned = false;
        let mut replacement_id = id;
        if player.dead {
            player.respawn_timer = (player.respawn_timer - delta_ticks).max(0.0);
            if player.respawn_timer == 0.0 {
                player.dead = false;

                player.shield = 0.0;
                crate::network::units::StatusContainer::clear_statuses(&mut *player);
                // Respawn on the player's OWN team core (PvP/Attack maps
                // carry one core per team; fallback: the sharded core).
                let (core_x, core_y) = core_world_for_team(world, player.team);
                player.health = super::avatar::spawn_health(world, player.team, core_x, core_y);
                player.x = core_x;
                player.y = core_y;
                replacement_id = world
                    .next_player_unit_id
                    .fetch_add(1, Ordering::Relaxed)
                    .max(2_500_000);
                player.unit_id = replacement_id;
                respawned = true;
            }
            changed = true;
        }
        let profile = player.clone();
        let uuid = profile.uuid.clone();
        let player_id = profile.player_id;
        drop(player);
        if respawned {
            world.players.remove(&id);
            world.players.insert(replacement_id, profile.clone());
            if let Some((_, mut session)) = world.player_sessions.remove(&id) {
                // Death/respawn clears Player.unit before the session is
                // re-keyed to its replacement core avatar.
                crate::network::units::switch_player_unit(world, &mut session, None);
                session.unit_id = replacement_id;
                session.x = profile.x;
                session.y = profile.y;
                session.shooting = false;
                session.weapon_aim = None;
                session.boosting = false;
                session.mining_position = None;
                session.mining_progress = 0.0;
                session.carried_item = -1;
                session.carried_amount = 0;
                world.player_sessions.insert(replacement_id, session);
            }
        }
        world.player_profiles.insert(uuid, profile);
        if changed {
            world.persistence_dirty.store(true, Ordering::Relaxed);
        }
        if respawned {
            let position = world.core_position;
            let mut payload = Vec::with_capacity(8);
            use crate::network::codec::Writes;
            if payload.write_i(position).is_ok() && payload.write_i(player_id).is_ok() {
                if let Ok(frame) = frame_generated_packet(PLAYER_SPAWN_PACKET_ID, &payload, false) {
                    out.broadcast(frame);
                }
            }
        }
    }
    changed
}

pub(crate) use crate::network::units::immune_to_status as unit_immune_to_status;

pub(crate) fn enemy_armor(unit_type: i16) -> f32 {
    crate::game::unit_types::unit_stats(unit_type).map_or(0.0, |stats| stats.armor)
}

pub(crate) fn apply_unit_armor(damage: f32, armor: f32) -> f32 {
    (damage - armor).max(damage * 0.1)
}

/// Official `ShieldComp` armor: `armorOverride >= 0 ? armorOverride : armor`.
pub(crate) fn unit_effective_armor(unit: &EnemyUnit) -> f32 {
    crate::network::units::StatusContainer::status_aggregate(unit)
        .armor_override
        .unwrap_or_else(|| enemy_armor(unit.unit_type))
}

/// Official `ShieldComp.damage`: armor, then divide by status healthMultiplier
/// and `Rules.unitHealth(team)` (ASTRA R03). Raw HP stays `type.health`.
pub(crate) fn apply_incoming_unit_damage(unit: &EnemyUnit, damage: f32, armor_mult: f32) -> f32 {
    apply_incoming_unit_damage_scaled(unit, damage, armor_mult, 1.0)
}

pub(crate) fn unit_health_rule(world: &DynamicWorld, team: u8) -> f32 {
    let rules = world.wave_rules.read();
    (rules.unit_health_multiplier * rules.team_rule(team).unit_health_multiplier).max(0.000_001)
}

pub(crate) fn apply_incoming_unit_damage_in_world(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    damage: f32,
    armor_mult: f32,
) -> f32 {
    apply_incoming_unit_damage_scaled(unit, damage, armor_mult, unit_health_rule(world, unit.team))
}

fn apply_incoming_unit_damage_scaled(
    unit: &EnemyUnit,
    damage: f32,
    armor_mult: f32,
    health_rule: f32,
) -> f32 {
    let armored = apply_unit_armor(damage, unit_effective_armor(unit) * armor_mult);
    let status_health = crate::network::units::StatusContainer::status_aggregate(unit).health;
    crate::network::units::scaled_damage(armored, status_health, health_rule)
}

pub(crate) fn kill_enemy(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    target_id: i32,
) {
    if !world.enemies.contains_key(&target_id) {
        return;
    }
    // Keep the final non-null stack invariant ordered before UnitDeath. This makes the
    // client safe even if its most recent periodic state came from an older or
    // partially decoded snapshot: generated destroy() dereferences item() when
    // amount is positive. Fog of war: skip the unfiltered all-unit snapshot
    // (periodic 50ms path is already per-viewer).
    if !world.wave_rules.read().fog {
        if let Ok(snapshots) = encode_enemy_entity_snapshots(world) {
            for snapshot in snapshots {
                if let Ok(frame) =
                    frame_generated_packet(ENTITY_SNAPSHOT_PACKET_ID, &snapshot, true)
                {
                    out.broadcast(frame);
                }
            }
        }
    }
    let Some(removed) = detach(world, target_id) else {
        return;
    };
    if removed.team != world.wave_rules.read().default_team {
        world.game_state.game_stats.write().enemy_units_destroyed += 1;
    }
    let mut payload = Vec::with_capacity(4);
    use crate::network::codec::Writes;
    if payload.write_i(target_id).is_ok() {
        if let Ok(frame) = frame_generated_packet(UNIT_DEATH_PACKET_ID, &payload, false) {
            out.broadcast(frame);
        }
    }
    super::destruction::unit_death(world, out, &removed);
    super::mounts::on_death(world, out, &removed);
    super::abilities::spawn_on_death(world, out, &removed);
    // The last body added by a death ability takes the parent's group slot.
    world.unregister_unit_group(target_id);
}

/// Remove a body without triggering its weapons, explosion or death abilities.
pub(super) fn safe_death(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    id: i32,
) -> bool {
    if detach(world, id).is_none() {
        return false;
    }
    world.unregister_unit_group(id);
    let mut reference = vec![2];
    reference.extend_from_slice(&id.to_be_bytes());
    if let Ok(frame) = frame_generated_packet(UNIT_SAFE_DEATH_PACKET_ID, &reference, false) {
        out.broadcast(frame);
    }
    true
}

fn detach(world: &DynamicWorld, target_id: i32) -> Option<EnemyUnit> {
    let (_, removed) = world.enemies.remove(&target_id)?;
    world.weapon_aims.remove(&(false, target_id));
    world.mono_mining_targets.remove(&target_id);
    world
        .game_state
        .extras
        .logic_transfer_times
        .remove(&target_id);
    // P0-01: the order and any possession die with the unit; a session left
    // pointing at the dead unit returns to its core avatar.
    crate::network::units::detach_unit_control(world, target_id);
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    Some(removed)
}
