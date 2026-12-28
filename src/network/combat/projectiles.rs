//! Live projectile integration, contacts, delayed emission and fragments.

#[cfg(test)]
mod legacy;
#[cfg(test)]
pub(crate) use legacy::*;

use crate::network::buildings::construction::effective_building_team;
use crate::network::combat::enemy::{
    apply_enemy_support_abilities, damage_building, enemy_max_health,
};
use crate::network::simulation::{simulate_enemy_point_defense, simulate_enemy_statuses};
use crate::network::units::mining::heal_building_for_team;
use crate::network::wire::encode::{
    encode_build_destroyed_frame, encode_build_health_update_frame, frame_generated_packet,
};
use crate::network::world::*;
use dashmap::DashMap;

use super::*;

pub(super) fn fire_damage_rule(world: &DynamicWorld, team: u8, from_building: bool) -> f32 {
    let rules = world.wave_rules.read();
    if from_building {
        rules.block_damage_multiplier * rules.team_rule(team).block_damage_multiplier
    } else {
        rules.unit_damage_multiplier * rules.team_rule(team).unit_damage_multiplier
    }
}

fn inventoried_hit(bullet_id: i16, damage: f32, splash: f32) -> (f32, f32) {
    if crate::game::bullet_catalog::bullet_is_inventoried(bullet_id) {
        (damage, splash)
    } else {
        (0.0, 0.0)
    }
}

/// SAP lifesteal strength per bullet id (SapBulletType.sapStrength).
pub(crate) fn sap_strength(bullet_id: i16) -> f32 {
    crate::game::bullet_catalog::bullet_stats(bullet_id).map_or(0.0, |b| b.sap_strength)
}

/// Weapon.shoot.shotDelay per bullet id: burst shots of a volley are fired
/// `shotDelay` ticks apart (UnitTypes.java scepter-weapon shotDelay 4,
/// flare shotDelay 3). Pending shots are excluded from collision and replay
/// until creation; their flight lifetime starts only at launch.
pub(crate) fn volley_shot_delay(bullet_id: i16) -> f32 {
    match bullet_id {
        10 => 4.0, // scepter-weapon burst (3 shots)
        30 => 3.0, // flare burst (3 shots)
        _ => 0.0,
    }
}

/// Beam-class bullets routed through the line-damage path
/// (`Damage.collideLine`) instead of the single-target impact path:
/// vela 18 and corvus 20. Only vela is a real `ContinuousLaserBulletType`;
/// corvus is a plain `LaserBulletType` that hits ONCE.
pub(crate) fn is_continuous_laser(bullet_id: i16) -> bool {
    // JAR class probe: only 18 (vela continuous laser) is a
    // ContinuousLaserBulletType. 20 (corvus) is a LaserBulletType - a single
    // 560-damage beam impact, not per-interval damage.
    bullet_id == 18
}

/// Armor scaling for direct and secondary projectile contacts.
pub(crate) fn projectile_armor_multiplier(bullet_id: i16) -> f32 {
    crate::game::bullet_catalog::bullet_stats(bullet_id).map_or(1.0, |b| {
        if b.pierce_armor {
            0.0
        } else {
            b.armor_multiplier
        }
    })
}

/// Official BulletType.buildingDamageMultiplier for splash applied to buildings.
pub(crate) fn projectile_building_damage_multiplier(bullet_id: i16) -> f32 {
    crate::game::bullet_catalog::bullet_stats(bullet_id)
        .map_or(1.0, |b| b.building_damage_multiplier)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_create_bullet_payload(
    bullet_id: i16,
    team: u8,
    x: f32,
    y: f32,
    angle: f32,
    damage: f32,
    velocity_scale: f32,
    lifetime_scale: f32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(29);
    payload.write_s(bullet_id)?;
    payload.write_b(team)?;
    payload.write_f(x)?;
    payload.write_f(y)?;
    payload.write_f(angle)?;
    payload.write_f(damage)?;
    payload.write_f(velocity_scale)?;
    payload.write_f(lifetime_scale)?;
    Ok(payload)
}

pub(crate) fn encode_projectile_replay_payload(
    projectile: &Projectile,
    current_target: Option<(f32, f32)>,
) -> std::io::Result<Vec<u8>> {
    let remaining_fraction = if projectile.total_ticks > 0.0001 {
        (projectile.remaining_ticks / projectile.total_ticks).clamp(0.001, 1.0)
    } else {
        1.0
    };
    // Beam-class bullets stay anchored at the shooter for the whole
    // lifetime, even when only their damage repeats per interval.
    let continuous =
        is_continuous_laser(projectile.bullet_id) || projectile.damage_interval.is_some();
    let (x, y) = if continuous {
        (projectile.source_x, projectile.source_y)
    } else {
        projectile_position(projectile)
    };
    let (target_x, target_y) = if continuous {
        current_target.unwrap_or((projectile.target_x, projectile.target_y))
    } else {
        (projectile.target_x, projectile.target_y)
    };
    let (angle, speed) = projectile
        .emission()
        .unwrap_or_else(|| ((target_y - y).atan2(target_x - x).to_degrees(), 1.0));
    encode_create_bullet_payload(
        projectile.bullet_id,
        projectile.team,
        x,
        y,
        angle,
        projectile.damage,
        speed,
        (projectile.lifetime_scale * remaining_fraction).max(0.001),
    )
}

/// Official 160.5 `BulletType.spawnUnit` payloads. Direct carriers spawn a
/// missile at the muzzle instead of becoming a bullet. Quell103 first flies
/// as a real bullet and its104 fragment carrier spawns on termination.
pub(crate) fn spawn_unit_bullet_payload(bullet_id: i16) -> Option<i16> {
    let kind = crate::game::bullet_catalog::bullet_stats(bullet_id)?.spawn_unit;
    (kind >= 0).then_some(kind)
}

/// Bullet.update runs building raycasts and expiry. Groups.bullet.collide
/// then checks the survivors, including the newly created children, against
/// unit bodies. Keep the pre-update point until the second pass completes.
enum Step<'a> {
    Update(f32, Option<(f32, f32)>),
    Units((f32, f32), &'a super::sweep::Frame),
}

fn simulate_ballistic_projectile(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    slot: &mut super::flight_order::Slot,
    mut projectile: Projectile,
    step: Step<'_>,
) -> bool {
    let id = slot.id;
    let mut collision = crate::game::bullet_catalog::bullet_collision(projectile.bullet_id);
    collision.air &= projectile.collides_air;
    collision.ground &= projectile.collides_ground;
    let units = matches!(step, Step::Units(..));
    let physical = projectile.motion.is_some();
    let mut changed = false;
    let (from, mut to) = match step {
        Step::Units(from, _) => (from, projectile.segment(0.0).0),
        Step::Update(delta, aim) => {
            let (from, to) = projectile.segment(delta);
            if physical {
                if let Some(beam) = crate::game::bullet_catalog::bullet_stats(projectile.bullet_id)
                    .filter(|b| b.continuous_interval > 0.0)
                {
                    changed |= super::beams::pulse(world, out, &mut projectile, beam);
                }
                let age = projectile.motion.unwrap().age;
                if projectile.advance_motion(world, delta.max(0.0), aim) {
                    super::secondary::interval(world, out, &projectile, to);
                }
                if projectile.bullet_id == super::bolts::ID
                    && super::bolts::receive(world, &mut projectile)
                {
                    slot.removing(world);
                    despawn(world, out, &projectile, to);
                    projectile.motion.unwrap().retire(world);
                    world.projectiles.remove(&id);
                    return true;
                }
                if projectile.bullet_id == crate::network::buildings::puddles::FIRE_BALL_BULLET_ID {
                    changed |= super::destruction::tick_fireball(world, to, delta);
                }
                if crate::game::bullet_catalog::bullet_stats(projectile.bullet_id).is_some_and(
                    |b| {
                        b.liquid >= 0
                            && super::liquid_rounds::consumed(world, out, b, to, id, age, delta)
                    },
                ) {
                    projectile.motion.unwrap().retire(world);
                    world.projectiles.remove(&id);
                    return true;
                }
            } else {
                projectile.remaining_ticks -= delta.max(0.0);
            }
            (from, to)
        }
    };
    let stats = crate::game::bullet_catalog::bullet_stats(projectile.bullet_id);
    let hits = if !collision.collides {
        Vec::new()
    } else if let Step::Units(_, bodies) = step {
        bodies.contacts(projectile.team, from, to, collision)
    } else if collision.ground
        && collision.tiles
        && (collision.collide_floor || collision.collide_terrain)
        && super::contact::terrain_contact(world, from, to, collision)
    {
        // Removal precedes the hit flag. Reuse expiry so splash, pitch
        // and secondary effects run once at the end of the movement step.
        projectile.remaining_ticks = 0.;
        Vec::new()
    } else {
        let mut targets =
            super::damage::projectile_line_targets(world, projectile.team, from, to, collision);
        if !physical {
            targets.extend(super::damage::unit_line_targets(
                world,
                projectile.team,
                from,
                to,
                collision,
            ));
            targets.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        targets
            .into_iter()
            .map(|(t, target)| {
                let point = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                (point, target)
            })
            .collect()
    };
    (projectile.damage, projectile.splash_damage) = inventoried_hit(
        projectile.bullet_id,
        projectile.damage,
        projectile.splash_damage,
    );

    let mut removed = false;
    for (point, target) in hits {
        if projectile.collided.contains(&target) {
            continue;
        }
        let contact = if projectile.motion.is_some()
            && matches!(
                target,
                ProjectileHit::Building(_) | ProjectileHit::Core(_, _)
            ) {
            let Some(c) =
                super::contact::BuildingContact::on_segment(world, &projectile, target, from, to)
            else {
                continue;
            };
            Some(c)
        } else {
            None
        };
        let (x, y) = contact.map_or(point, |c| c.point);
        if units {
            changed |= projectile_impact_effects(world, out, &projectile, x, y);
        }
        changed |= super::damage::damage_projectile_target(world, out, target, &projectile);
        if let Some(c) = contact {
            if c.react(world, out, &mut projectile) && !collision.team {
                changed = true;
                removed = projectile.remaining_ticks <= 0.0;
                break;
            }
            // BulletComp.tileRaycast moves the bullet itself when the
            // tile center is closer. Piercing shots resume here, and
            // lightning uses the bullet's position for the first node.
            if let Some(motion) = projectile.motion.as_mut() {
                (motion.x, motion.y) = c.point;
                to = c.point;
            }
        }
        if !units {
            if let Some(c) =
                contact.filter(|c| c.team != projectile.team && stats.is_some_and(|b| b.make_fire))
            {
                changed |= crate::network::buildings::puddles::ignite(world, c.pos);
            }
            changed |= projectile_impact_effects(world, out, &projectile, x, y);
        }
        projectile.collided.push(target);
        let pierce = match target {
            ProjectileHit::Unit(_) | ProjectileHit::Player(_) => projectile.pierce_units,
            ProjectileHit::Building(_) | ProjectileHit::Core(_, _) => projectile.pierce_buildings,
        };
        if pierce == 0 || projectile.collided.len() >= usize::from(pierce) {
            removed = true;
            break;
        }
        // Piercing buildings still terminates the ray for this tick.
        if contact.is_some() {
            break;
        }
    }
    if removed || projectile.remaining_ticks <= 0.0 {
        slot.removing(world);
    }
    if !removed && projectile.remaining_ticks <= 0.0 {
        changed |= despawn(world, out, &projectile, to);
        removed = true;
    }
    if removed {
        changed |= super::secondary::on_remove(world, out, &projectile, to, false);
        if let Some(motion) = projectile.motion {
            motion.retire(world);
        }
        world.projectiles.remove(&id);
    } else {
        world.projectiles.insert(id, projectile);
    }
    changed
}

/// Expiry and point defense both call BulletType.despawned. A collision
/// which has already applied its impact takes the separate removal path.
pub(super) fn despawn(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    p: &Projectile,
    at: (f32, f32),
) -> bool {
    let changed = crate::game::bullet_catalog::bullet_collision(p.bullet_id).despawn_hit
        && impact(world, out, p, at, Impact::Despawn);
    world.game_state.extras.destruction.lock().rand.next_float(); // despawn pitch
    if p.bullet_id == super::bolts::ID {
        super::bolts::scatter(world, p, false);
    }
    changed
}

pub(super) fn projectile_impact_effects(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    p: &Projectile,
    x: f32,
    y: f32,
) -> bool {
    impact(world, out, p, (x, y), Impact::Collision)
}

enum Impact {
    Collision,
    Despawn,
    Absorbed,
}

/// Bullet.absorb still runs the despawn callback and its pitch draw, then
/// removal. The absorbed flag suppresses splash and EMP effects, while
/// incendiaries and lightning still use the impact point.
pub(super) fn absorb(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    p: &Projectile,
    at: (f32, f32),
) {
    if crate::game::bullet_catalog::bullet_collision(p.bullet_id).despawn_hit {
        impact(world, out, p, at, Impact::Absorbed);
    }
    world.game_state.extras.destruction.lock().rand.next_float();
    if p.bullet_id == super::bolts::ID {
        super::bolts::scatter(world, p, false);
    }
    super::secondary::on_remove(world, out, p, at, true);
}

fn impact(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    p: &Projectile,
    at: (f32, f32),
    kind: Impact,
) -> bool {
    let (x, y) = at;
    let direct = matches!(kind, Impact::Collision);
    let angle = super::secondary::heading(p);
    let stats = crate::game::bullet_catalog::bullet_stats(p.bullet_id);
    if let Some(b) = stats.filter(|b| b.liquid >= 0) {
        return super::liquid_rounds::impact(world, out, b, at, 1.0);
    }
    // The hit sound samples its pitch even in a headless world.
    world.game_state.extras.destruction.lock().rand.next_float();
    if direct && p.bullet_id == super::bolts::ID {
        super::bolts::scatter(world, p, true);
        return true;
    }
    let mut changed = false;
    if let Some(b) = stats.filter(|b| {
        direct
            && b.frag_on_hit
            && (b.pierce_frag_cap < 0 || p.collided.len() < b.pierce_frag_cap as usize)
    }) {
        changed |=
            super::secondary::fragments(world, out, super::secondary::Owner::of(p), b, at, angle);
    }
    if let Some(b) = stats.filter(|b| b.incend_amount > 0 && b.incend_chance > 0.0) {
        if b.incend_chance >= 1.0
            || world.game_state.extras.destruction.lock().rand.next_float() < b.incend_chance
        {
            for _ in 0..b.incend_amount {
                let (tx, ty) = {
                    let mut state = world.game_state.extras.destruction.lock();
                    (
                        world_to_tile(x + state.rand.range(b.incend_spread)),
                        world_to_tile(y + state.rand.range(b.incend_spread)),
                    )
                };
                if navigation_index(world, tx, ty).is_some() {
                    changed |= crate::network::buildings::puddles::ignite(world, (tx << 16) | ty);
                }
            }
        }
    }
    if !matches!(kind, Impact::Absorbed) {
        // Direct damage is fixed on launch. An explosive samples the
        // shooter's damage multiplier again on impact, including any
        // overclock pulse received or lost while the shell was in flight.
        // Detached owners retain the launch value.
        let owner = super::secondary::Owner::of(p);
        let splash = stats
            .filter(|b| {
                p.motion.is_some()
                    && b.splash_damage > 0.
                    && crate::game::bullet_catalog::bullet_is_inventoried(p.bullet_id)
                    && (owner.building.is_some()
                        || owner.missile.is_some()
                        || world.enemies.contains_key(&owner.unit))
            })
            .map_or(p.splash_damage, |b| {
                b.splash_damage * owner.multiplier(world)
            });
        // Malign has a positive splash radius and zero base splash
        // damage. Units in range still receive the radial impulse.
        if p.splash_radius > 0.0
            && (splash > 0.0 || stats.is_some_and(|b| b.splash_damage_radius > 0.))
        {
            let collision = crate::game::bullet_catalog::bullet_collision(p.bullet_id);
            changed |= super::damage::apply_splash_damage_filtered(
                world,
                out,
                p.team,
                x,
                y,
                splash,
                p.splash_radius,
                p.armor_multiplier,
                p.status_effect,
                p.status_duration,
                p.building_multiplier(),
                collision.air && p.collides_air,
                collision.ground && p.collides_ground,
                stats,
            );
        }
        if let Some(percent) = projectile_splash_heal_percent(p.bullet_id) {
            changed |= apply_splash_building_heal_for_team(
                world,
                out,
                p.team,
                x,
                y,
                p.splash_radius,
                percent,
            );
        }
        if let Some(emp) =
            crate::game::bullet_catalog::bullet_stats(p.bullet_id).filter(|b| b.emp_radius > 0.0)
        {
            changed |=
                apply_emp_bullet_effects(world, out, p.team, x, y, emp.emp_radius, emp.damage);
        }
    }
    if stats.is_some_and(|b| b.lightning > 0) {
        let center = p.motion.map_or(at, |m| (m.x, m.y));
        super::lightning::strike(
            world,
            out,
            super::secondary::Owner::of(p),
            p.bullet_id,
            center,
            angle,
        );
        changed = true;
    }
    changed
}

pub(crate) fn simulate_projectiles(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    super::contacts::end(world);
    prune_weapon_aims(world);
    let mut world_changed = super::mounts::plasma::update(world, out, delta_ticks);
    let newly_launched = advance_pending_projectiles(world, out, delta_ticks);
    let mut group = super::flight_order::Group::begin(world);
    while let Some(slot) = group.next(world) {
        let id = slot.id;
        let delta_ticks = newly_launched.get(&id).copied().unwrap_or(delta_ticks);
        if newly_launched.contains_key(&id) && delta_ticks <= 0.0 {
            continue;
        }
        let candidate = world
            .projectiles
            .get(&id)
            .filter(|p| p.homing_range > 0.0 && p.homing_power > 0.0001)
            .map(|p| p.clone());
        let homing_aim = candidate
            .as_ref()
            .and_then(|p| super::homing::aim(world, p, delta_ticks));
        if let Some((tx, ty)) =
            homing_aim.filter(|_| candidate.as_ref().is_some_and(|p| p.motion.is_none()))
        {
            if let Some(mut projectile) = world.projectiles.get_mut(&id) {
                // Official BulletType.updateHoming steering:
                // vel.setAngle(Angles.moveToward(vel.angle(), angleTo(target),
                // homingPower * Time.delta * 50f)). The heading turns toward
                // the target at most homingPower * 50 degrees per tick -- it
                // does NOT snap. In this lerp model the heading is the
                // direction from the current position to the stored impact
                // point, so rotate that point around the bullet by the
                // capped angle step. Vanilla rates are degrees/tick; the
                // rotation below works in radians, so convert first.
                let turn_rate = (projectile.homing_power * 50.0 * delta_ticks).to_radians();
                let progress = 1.0 - projectile.remaining_ticks / projectile.total_ticks;
                let bx =
                    projectile.source_x + (projectile.target_x - projectile.source_x) * progress;
                let by =
                    projectile.source_y + (projectile.target_y - projectile.source_y) * progress;
                let to_target_x = projectile.target_x - bx;
                let to_target_y = projectile.target_y - by;
                let to_aim_x = tx - bx;
                let to_aim_y = ty - by;
                if turn_rate > 0.0
                    && to_target_x * to_target_x + to_target_y * to_target_y > 1.0e-6
                    && to_aim_x * to_aim_x + to_aim_y * to_aim_y > 1.0e-6
                {
                    use std::f32::consts::PI;
                    use std::f32::consts::TAU;
                    let heading = to_target_y.atan2(to_target_x);
                    let desired = to_aim_y.atan2(to_aim_x);
                    // Shortest signed angle delta, bounded math (no loops).
                    let diff = (desired - heading + PI).rem_euclid(TAU) - PI;
                    let step = diff.clamp(-turn_rate, turn_rate);
                    if step != 0.0 {
                        let (sin, cos) = step.sin_cos();
                        projectile.target_x = bx + to_target_x * cos - to_target_y * sin;
                        projectile.target_y = by + to_target_x * sin + to_target_y * cos;
                        if progress < 1.0 {
                            projectile.source_x =
                                (bx - projectile.target_x * progress) / (1.0 - progress);
                            projectile.source_y =
                                (by - projectile.target_y * progress) / (1.0 - progress);
                        }
                    }
                }
                // turn_rate <= 0 cannot happen here (gate above), and even if
                // it could, vanilla would keep the bullet ballistic instead
                // of snapping onto the aim point.
            }
        }
        // LightningBulletType and spawnUnit carriers execute an immediate
        // effect/creation path; their default collides flag does not make
        // them moving bullet entities.
        let ballistic = world
            .projectiles
            .get(&id)
            .filter(|p| {
                p.damage_interval.is_none()
                    && (p.motion.is_some()
                        || (p.bullet_id != 15
                            && spawn_unit_bullet_payload(p.bullet_id).is_none()
                            && crate::game::bullet_catalog::bullet_collision(p.bullet_id).collides))
            })
            .map(|p| p.clone());
        if let Some(projectile) = ballistic {
            if let Some(m) = projectile.motion {
                if crate::game::bullet_catalog::bullet_collision(projectile.bullet_id).collides {
                    slot.from = Some((m.x, m.y));
                }
            }
            world_changed |= simulate_ballistic_projectile(
                world,
                out,
                slot,
                projectile,
                Step::Update(delta_ticks, homing_aim),
            );
            continue;
        }
        let impact = if let Some(mut projectile) = world.projectiles.get_mut(&id) {
            if let Some(interval) = projectile.damage_interval {
                let elapsed = delta_ticks.max(0.0).min(projectile.remaining_ticks);
                projectile.remaining_ticks -= elapsed;
                projectile.damage_timer += elapsed;
                let hits = (projectile.damage_timer / interval).floor();
                projectile.damage_timer -= hits * interval;
                let expired = projectile.remaining_ticks <= 0.0;
                let (damage, splash) = inventoried_hit(
                    projectile.bullet_id,
                    projectile.damage * hits,
                    projectile.splash_damage,
                );
                (hits > 0.0 || expired).then_some((
                    projectile.target_id,
                    projectile.shooter_id,
                    projectile.team,
                    projectile.bullet_id,
                    damage,
                    splash,
                    projectile.splash_radius,
                    projectile.status_effect,
                    projectile.status_duration,
                    projectile.target_x,
                    projectile.target_y,
                    projectile.enemy_target_position,
                    projectile.enemy_target_core,
                    projectile.apply_direct_on_impact,
                    projectile.armor_multiplier,
                    projectile.pierce_units,
                    projectile.pierce_buildings,
                    projectile.homing_range,
                    projectile.remaining_ticks,
                    projectile.total_ticks,
                    projectile.source_x,
                    projectile.source_y,
                    projectile.source_position,
                    expired,
                ))
            } else {
                projectile.remaining_ticks -= delta_ticks;
                let (damage, splash) = inventoried_hit(
                    projectile.bullet_id,
                    projectile.damage,
                    projectile.splash_damage,
                );
                (projectile.remaining_ticks <= 0.0).then_some((
                    projectile.target_id,
                    projectile.shooter_id,
                    projectile.team,
                    projectile.bullet_id,
                    damage,
                    splash,
                    projectile.splash_radius,
                    projectile.status_effect,
                    projectile.status_duration,
                    projectile.target_x,
                    projectile.target_y,
                    projectile.enemy_target_position,
                    projectile.enemy_target_core,
                    projectile.apply_direct_on_impact,
                    projectile.armor_multiplier,
                    projectile.pierce_units,
                    projectile.pierce_buildings,
                    projectile.homing_range,
                    projectile.remaining_ticks,
                    projectile.total_ticks,
                    projectile.source_x,
                    projectile.source_y,
                    projectile.source_position,
                    true,
                ))
            }
        } else {
            None
        };
        let Some((
            target_id,
            shooter_id,
            team,
            bullet_id,
            damage,
            splash_damage,
            splash_radius,
            status_effect,
            status_duration,
            impact_x,
            impact_y,
            enemy_target_position,
            enemy_target_core,
            apply_direct_on_impact,
            armor_multiplier,
            pierce_units,
            pierce_buildings,
            homing_range,
            remaining_ticks,
            impact_total_ticks,
            source_x,
            source_y,
            _source_position,
            mut expired,
        )) = impact
        else {
            continue;
        };
        // ASTRA R03: BulletType.damageMultiplier is frozen into the projectile
        // at fire (spawn_unit_projectile / spawn_projectile). Changing rules
        // while a bullet is in flight must not change the already-emitted damage.
        let mut enemy_target_position = enemy_target_position;
        let mut impact_x = impact_x;
        let mut impact_y = impact_y;
        // Official BulletComp.update -> tileRaycast: while in flight, a bullet
        // collides with the first solid enemy building its segment crosses
        // (bullet hitSize default 4). Beams (61-64), the continuous lasers
        // (18/20) and the rail (49) are handled by their own ray logic above.
        // Official BulletComp.update -> tileRaycast collides with the first
        // solid enemy building the source->current segment crosses, even when
        // the nominal target is the core. Beams (61-64) and the rail (49) use
        // their own ray logic and are excluded. The segment is evaluated every
        // tick (position after this tick's advance); when a building is hit
        // the bullet is consumed there instead of flying on.
        if !(61..=64).contains(&bullet_id) && !is_continuous_laser(bullet_id) && bullet_id != 49 {
            let progress = {
                let total = impact_total_ticks;
                if total <= 0.0001 {
                    1.0
                } else {
                    (1.0 - remaining_ticks / total).clamp(0.0, 1.0)
                }
            };
            let bx = source_x + (impact_x - source_x) * progress;
            let by = source_y + (impact_y - source_y) * progress;
            if let Some((hit_pos, hit_x, hit_y)) = crate::network::economy::projectile_building_hit(
                world, source_x, source_y, bx, by, team, bullet_id, 4.0,
            ) {
                enemy_target_position = Some(hit_pos);
                impact_x = hit_x;
                impact_y = hit_y;
                expired = true;
            }
        }
        if team == 2
            && expired
            && homing_range > 0.0
            && !enemy_target_core
            && enemy_target_position.is_none_or(|position| !building_exists(world, position))
        {
            if let Some((position, x, y)) =
                nearest_player_building_in_range(world, impact_x, impact_y, homing_range)
            {
                enemy_target_position = Some(position);
                impact_x = x;
                impact_y = y;
            }
        }
        if team == 2 {
            // SAP lifesteal gate: official SapBulletType heals the shooter
            // inside applyDamage, i.e. only when the beam actually hit a
            // target. Track whether this impact reached anything.
            let mut sap_hit_something = false;
            let mut sap_dealt = 0.0_f32;
            if is_continuous_laser(bullet_id) && damage > 0.0 {
                // Official ContinuousBulletType.update runs Damage.collideLine
                // over the full beam every damageInterval: EVERY unit, player
                // and building on the line takes `damage` per interval, and
                // the beam keeps piercing up to its locked target (core
                // included when the beam was fired at it).
                world_changed |= apply_enemy_shared_pierce_damage(
                    world,
                    out,
                    source_x,
                    source_y,
                    impact_x,
                    impact_y,
                    damage,
                    pierce_units,
                    status_effect,
                    status_duration,
                );
                if enemy_target_core {
                    damage_team_core(world, out, 1, damage);
                    world_changed = true;
                }
            } else if (61..=64).contains(&bullet_id) && damage > 0.0 {
                world_changed |= apply_enemy_direct_damage(
                    world,
                    out,
                    enemy_target_position,
                    enemy_target_core,
                    damage,
                );
            } else if expired && bullet_id == 49 {
                world_changed |= apply_enemy_rail_damage(
                    world,
                    out,
                    source_x,
                    source_y,
                    impact_x,
                    impact_y,
                    enemy_target_core,
                    damage,
                    0.5,
                );
            } else if expired && pierce_units > 0 && pierce_buildings > 0 {
                world_changed |= apply_enemy_shared_pierce_damage(
                    world,
                    out,
                    source_x,
                    source_y,
                    impact_x,
                    impact_y,
                    damage,
                    pierce_units.min(pierce_buildings),
                    status_effect,
                    status_duration,
                );
            } else if expired && pierce_units > 0 {
                let player_dealt = apply_enemy_pierce_player_damage(
                    world,
                    out,
                    source_x,
                    source_y,
                    impact_x,
                    impact_y,
                    damage,
                    pierce_units,
                    status_effect,
                    status_duration,
                );
                if matches!(bullet_id, 23..=25) && player_dealt > 0.0 {
                    sap_hit_something = true;
                    sap_dealt = player_dealt;
                }
                world_changed |= player_dealt > 0.0;
            } else if expired && pierce_buildings > 0 {
                world_changed |= apply_enemy_pierce_building_damage(
                    world,
                    out,
                    source_x,
                    source_y,
                    impact_x,
                    impact_y,
                    damage,
                    pierce_buildings,
                );
            }
            if expired
                && bullet_id != 49
                && !(61..=64).contains(&bullet_id)
                && !is_continuous_laser(bullet_id)
                && apply_direct_on_impact
                && damage > 0.0
            {
                let direct = apply_enemy_direct_damage(
                    world,
                    out,
                    enemy_target_position,
                    enemy_target_core,
                    damage,
                );
                if matches!(bullet_id, 23..=25) && direct {
                    sap_hit_something = true;
                }
                world_changed |= direct;
            }
            if expired && splash_damage > 0.0 && splash_radius > 0.0 {
                world_changed |= apply_enemy_splash_damage(
                    world,
                    out,
                    impact_x,
                    impact_y,
                    splash_damage,
                    splash_radius,
                    armor_multiplier,
                    status_effect,
                    status_duration,
                    projectile_building_damage_multiplier(bullet_id),
                );
            }
            if expired && bullet_id == 60 {
                world_changed |= apply_emp_bullet_effects(
                    world,
                    out,
                    team,
                    impact_x,
                    impact_y,
                    splash_radius,
                    damage,
                );
            }
            if expired && matches!(bullet_id, 23..=25) && damage > 0.0 && sap_hit_something {
                // SAP lifesteal (spiroct/arkyid): heal the shooter by
                // sapStrength * beam damage, only when the beam actually hit
                // a target (official SapBulletType.applyDamage heals the
                // owner inside the damage application; an expiring beam that
                // touched nothing heals nothing).
                if let Some(mut source) = world.enemies.get_mut(&shooter_id) {
                    // Official SapBulletType.applyDamage: heal by
                    // min(target.health, damage) * sapStrength per target.
                    let heal = (sap_dealt * sap_strength(bullet_id))
                        .min((enemy_max_health(&source) - source.health).max(0.0));
                    source.health += heal;
                }
            }
            if expired {
                world_changed |=
                    super::secondary::at_endpoint(world, out, id, (impact_x, impact_y));
                world.projectiles.remove(&id);
            }
            continue;
        }
        let piercing =
            pierce_units > 0 && (enemy_target_position.is_none() || pierce_buildings > 0);
        let (hit, dead) = if piercing {
            let (pierce_x, pierce_y) = if bullet_id == 49 {
                let dx = impact_x - source_x;
                let dy = impact_y - source_y;
                let distance = dx.hypot(dy);
                if distance > 0.001 {
                    (
                        source_x + dx / distance * 500.0,
                        source_y + dy / distance * 500.0,
                    )
                } else {
                    (impact_x, impact_y)
                }
            } else {
                (impact_x, impact_y)
            };
            let changed = apply_allied_pierce_damage_for_team(
                world,
                out,
                team,
                source_x,
                source_y,
                pierce_x,
                pierce_y,
                damage,
                pierce_units,
                pierce_buildings > 0,
                if bullet_id == 49 { 0.5 } else { 1.0 },
                status_effect,
                status_duration,
            );
            (changed, false)
        } else if let Some(mut enemy) = world
            .enemies
            .get_mut(&target_id)
            .filter(|enemy| enemy.team != team)
        {
            let damage =
                apply_incoming_unit_damage_in_world(world, &enemy, damage, armor_multiplier);
            enemy.raw_damage(damage);
            if status_effect >= 0
                && status_duration > 0.0
                && !unit_immune_to_status(enemy.unit_type, status_effect)
            {
                // A6: statuses go into the StatusEntry collection so they
                // stack with active statuses and survive tick_statuses
                // (simulate_enemy_statuses reads the collection).
                crate::network::units::apply_status_in_world(
                    &mut *enemy,
                    world,
                    status_effect,
                    status_duration,
                );
            }
            (true, enemy.health <= 0.0)
        } else if let Some(position) = enemy_target_position {
            // Beam/bomb bullets (speed 0, unit-fired) expire at their max
            // travel; only damage/heal the targeted building when the impact
            // point actually reaches it (official maxRange/length semantics).
            let reached = if matches!(bullet_id, 17 | 18 | 20 | 23 | 24 | 25 | 27 | 36 | 40) {
                let building_x = (position >> 16) as i16 as f32 * 8.0;
                let building_y = position as i16 as f32 * 8.0;
                (building_x - impact_x).hypot(building_y - impact_y) <= 1.0
            } else {
                true
            };
            let changed = if reached
                && effective_building_team(world, position) == team
                && projectile_direct_heal_percent(bullet_id).is_some()
            {
                let heal_percent = projectile_direct_heal_percent(bullet_id).unwrap();
                if let Some(health) =
                    heal_building_for_team(world, position, team, heal_percent, 0.0)
                {
                    if let Ok(frame) = encode_build_health_update_frame(&[(position, health)]) {
                        out.broadcast(frame);
                    }
                    true
                } else {
                    false
                }
            } else if reached {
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
                    true
                } else {
                    false
                }
            } else {
                false
            };
            (changed, false)
        } else {
            (false, false)
        };
        world_changed |= hit;
        if expired && splash_damage > 0.0 && splash_radius > 0.0 {
            world_changed |= apply_allied_splash_damage_for_team(
                world,
                out,
                team,
                impact_x,
                impact_y,
                splash_damage,
                splash_radius,
                armor_multiplier,
                status_effect,
                status_duration,
                projectile_building_damage_multiplier(bullet_id),
            );
        }
        if expired && splash_radius > 0.0 {
            if let Some(heal_percent) = projectile_splash_heal_percent(bullet_id) {
                world_changed |= apply_splash_building_heal_for_team(
                    world,
                    out,
                    team,
                    impact_x,
                    impact_y,
                    splash_radius,
                    heal_percent,
                );
            }
        }
        if expired && bullet_id == 60 {
            world_changed |= apply_emp_bullet_effects(
                world,
                out,
                team,
                impact_x,
                impact_y,
                splash_radius,
                damage,
            );
        }
        if expired && matches!(bullet_id, 23..=25) && damage > 0.0 {
            // Allied SAP lifesteal: heal the same-team shooter.
            // shooter by sapStrength * beam damage, mirroring the enemy side.
            if let Some(mut shooter) = world.enemies.get_mut(&shooter_id) {
                if shooter.team == team {
                    let maximum = enemy_max_health(&shooter);
                    let heal =
                        (damage * sap_strength(bullet_id)).min((maximum - shooter.health).max(0.0));
                    shooter.health += heal;
                }
            }
        }
        if expired {
            world_changed |= super::secondary::at_endpoint(world, out, id, (impact_x, impact_y));
        }
        let persistent_beam = world
            .projectiles
            .get(&id)
            .is_some_and(|p| p.damage_interval.is_some());
        if expired || (!persistent_beam && (dead || !world.enemies.contains_key(&target_id))) {
            world.projectiles.remove(&id);
        }
        if dead {
            kill_enemy(world, out, target_id);
        }
    }
    group.collide();
    let mut bodies = None;
    while let Some(slot) = group.next(world) {
        let Some(from) = slot.from else { continue };
        let id = slot.id;
        if let Some(p) = world.projectiles.get(&id).map(|p| p.clone()) {
            world_changed |= simulate_ballistic_projectile(
                world,
                out,
                slot,
                p,
                Step::Units(
                    from,
                    bodies.get_or_insert_with(|| super::sweep::Frame::new(world)),
                ),
            );
        }
    }
    group.finish(world);
    world_changed
}

// A queued volley owns simulation data only. Build the RPC from the
// actual round on release, including after a host checkpoint.
fn emit_round(
    out: &dyn crate::network::outbound::FrameEmit,
    p: &Projectile,
    angle: f32,
    speed: f32,
) {
    let (angle, speed) = p.emission().unwrap_or((angle, speed));
    if let Ok(payload) = encode_create_bullet_payload(
        p.bullet_id,
        p.team,
        p.source_x,
        p.source_y,
        angle,
        p.damage,
        speed,
        p.lifetime_scale,
    ) {
        if let Ok(frame) = frame_generated_packet(CREATE_BULLET_PACKET_ID, &payload, false) {
            out.broadcast(frame);
        }
    }
}

fn advance_pending_projectiles(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
) -> HashMap<i32, f32> {
    let mut ids: Vec<_> = world.pending_projectiles.iter().map(|p| *p.key()).collect();
    ids.sort_unstable();
    let mut launched = HashMap::new();
    for id in ids {
        let ready = if let Some(mut shot) = world.pending_projectiles.get_mut(&id) {
            shot.remaining_ticks -= delta.max(0.0);
            shot.remaining_ticks <= 0.0
        } else {
            false
        };
        if ready {
            if let Some((
                _,
                PendingProjectile {
                    remaining_ticks: remaining,
                    mut projectile,
                    angle: mut emitted_angle,
                    pattern,
                },
            )) = world.pending_projectiles.remove(&id)
            {
                // A removed unit cannot finish a scheduled weapon burst.
                if projectile.shooter_id >= 0 && !world.enemies.contains_key(&projectile.shooter_id)
                {
                    continue;
                }
                if let Some(shooter) = world.enemies.get(&projectile.shooter_id).map(|u| u.clone())
                {
                    let (aim_x, aim_y) = current_unit_weapon_aim(world, &shooter)
                        .unwrap_or((projectile.aim_x, projectile.aim_y));
                    let angle = (aim_y - shooter.y).atan2(aim_x - shooter.x);
                    let source_x = shooter.x + pattern[0] * angle.sin();
                    let source_y = shooter.y - pattern[0] * angle.cos();
                    let heading =
                        (aim_y - source_y).atan2(aim_x - source_x) + pattern[1].to_radians();
                    let distance = (projectile.target_x - projectile.source_x)
                        .hypot(projectile.target_y - projectile.source_y);
                    projectile.source_x = source_x;
                    projectile.source_y = source_y;
                    projectile.target_x = source_x + heading.cos() * distance;
                    projectile.target_y = source_y + heading.sin() * distance;
                    projectile.aim_x = aim_x;
                    projectile.aim_y = aim_y;
                    projectile.launch_motion(
                        world,
                        id,
                        heading.to_degrees(),
                        pattern[2],
                        (shooter.velocity_x, shooter.velocity_y),
                    );
                    emitted_angle = heading.to_degrees();
                } else if projectile.shooter_id < 0 {
                    projectile.launch_motion(world, id, emitted_angle, pattern[2], (0.0, 0.0));
                }
                emit_round(out, &projectile, emitted_angle, pattern[2]);
                world.projectiles.insert(id, projectile);
                launched.insert(id, -remaining);
            }
        }
    }
    launched
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_launcher_unit(
    world: &DynamicWorld,
    bullet_id: i16,
    team: u8,
    shooter: Option<i32>,
    source_position: Option<i32>,
    x: f32,
    y: f32,
    angle: f32,
) -> Option<i32> {
    let unit_type = spawn_unit_bullet_payload(bullet_id)?;
    let b = crate::game::bullet_catalog::bullet_stats(bullet_id)?;
    let angle = {
        let mut state = world.game_state.extras.destruction.lock();
        angle + (b.angle_offset + state.rand.range(b.random_angle_offset))
    };
    let source_generation = source_position.and_then(|p| {
        world
            .tiles
            .get(&p)
            .map(|t| t.generation)
            .or_else(|| world.base_buildings.contains_key(&p).then_some(u64::MAX))
    });
    let id = crate::network::units::spawn_unit_world(world, unit_type, team, x, y, angle)?;
    if let Some(mut missile) = world.enemies.get_mut(&id) {
        missile.missile_shooter = shooter;
        missile.missile_source_position = source_position;
        missile.missile_source_generation = source_generation;
        if let Some(spec) = crate::game::unit_types::unit_missile_spec(unit_type) {
            if spec.acceleration_time <= 0.0 {
                missile.velocity_x = crate::game::arc_cos(angle.to_radians()) * spec.speed;
                missile.velocity_y = crate::game::arc_sin(angle.to_radians()) * spec.speed;
            }
        }
    }
    Some(id)
}

pub(crate) fn current_unit_weapon_aim(
    world: &DynamicWorld,
    shooter: &EnemyUnit,
) -> Option<(f32, f32)> {
    if let Some(session) = world
        .player_sessions
        .iter()
        .find(|s| s.controlled_unit.standard_id() == Some(shooter.id))
    {
        if session.mouse_x.is_finite() && session.mouse_y.is_finite() {
            return Some((session.mouse_x, session.mouse_y));
        }
    }
    world.weapon_aims.get(&(false, shooter.id)).map(|aim| *aim)
}

fn prune_weapon_aims(world: &DynamicWorld) {
    let owners: Vec<_> = world.weapon_aims.iter().map(|entry| *entry.key()).collect();
    for owner in owners {
        let alive = if owner.0 {
            world
                .tiles
                .get(&owner.1)
                .is_some_and(|t| t.block != 0 && t.health > 0.0)
                || world
                    .base_buildings
                    .get(&owner.1)
                    .is_some_and(|b| b.health > 0.0)
        } else {
            world.enemies.contains_key(&owner.1)
        };
        if !alive {
            world.weapon_aims.remove(&owner);
        }
    }
}
