//! Resolve wave origins and create the group at each eligible spawn. A
//! filter always identifies the original overlay or core, even when the
//! final ground position is a rally point or an open area in front of it.
use crate::{
    game::{
        arc_angle, arc_cos, arc_sin,
        content::{block_size, unit_movement},
        offset_degrees,
        unit_types::unit_stats,
    },
    network::{
        buildings::construction::building_world_center,
        combat::{world_to_tile, AreaDamage},
        outbound::FrameEmit,
        units::{
            apply_status_in_world, carried_body, initial_official_wave_groups, map_wave_spawns,
            new_body, WaveSpawn,
        },
        wire::encode::encode_spawn_effect,
        world::{team_core_snapshot, CarriedPayload, DynamicWorld, EnemyUnit, TeamCore},
    },
};
use std::sync::atomic::Ordering;

type Point = (f32, f32);

#[derive(Clone, Copy)]
struct Origin {
    key: i32,
    point: Point,
}

fn ground_entry(world: &DynamicWorld, core: TeamCore, destination: Point) -> Option<Point> {
    if let Some(command) = world.building_commands.get(&core.position) {
        return Some((command.target_x, command.target_y));
    }
    let at = building_world_center(core.position, core.block);
    let mut dx = destination.0 - at.0;
    let mut dy = destination.1 - at.1;
    let limit = 16. + f32::from(block_size(core.block)) * 4. * std::f32::consts::SQRT_2;
    let squared = dx * dx + dy * dy;
    if squared > limit * limit {
        let scale = (limit * limit / squared).sqrt();
        dx *= scale;
        dy *= scale;
    }
    for _ in 0..30 {
        let position = (at.0 + dx, at.1 + dy);
        let (x, y) = (world_to_tile(position.0), world_to_tile(position.1));
        // Geometry.circle uses a strict radius. Integer points exactly
        // three tiles from the center must not force another step.
        let free = (-3..=3).all(|i| {
            (-3..=3).all(|j| {
                i * i + j * j >= 9
                    || !crate::network::units::terrain::solid_tile(world, x + i, y + j)
            })
        });
        if free {
            return Some(position);
        }
        let len2 = dx * dx + dy * dy;
        if len2 == 0. {
            return None;
        }
        let next = len2.sqrt() + 8.8;
        let scale = (next * next / len2).sqrt();
        dx *= scale;
        dy *= scale;
    }
    None
}

pub(crate) fn flyer_origin(world: &DynamicWorld, tile: (i16, i16), air_use_spawns: bool) -> Point {
    let (x, y) = (f32::from(tile.0), f32::from(tile.1));
    if air_use_spawns {
        return (x * 8., y * 8.);
    }
    let (w, h) = (world.width as f32, world.height as f32);
    let angle = arc_angle(x - w * 0.5, y - h * 0.5);
    let (dx, dy) = offset_degrees(angle, w.max(h) * std::f32::consts::SQRT_2 * 8.);
    (
        (w * 4. + dx).clamp(0., w * 8.),
        (h * 4. + dy).clamp(0., h * 8.),
    )
}

/// Base planning consults the same ground entries without triggering
/// the drop-zone damage associated with an actual wave.
pub(crate) fn last_ground_spawn(world: &DynamicWorld) -> Option<(i32, i32)> {
    let ground = origins(world, None).0;
    let at = ground.last()?.point;
    let (x, y) = (world_to_tile(at.0), world_to_tile(at.1));
    super::navigation_index(world, x, y).map(|_| (x, y))
}
fn origins(world: &DynamicWorld, out: Option<&dyn FrameEmit>) -> (Vec<Origin>, Vec<Origin>) {
    let (waves, air, cores, wave_team, default_team, radius) = {
        let r = world.wave_rules.read();
        (
            r.waves_enabled,
            r.air_use_spawns,
            r.waves_spawn_at_cores && r.attack_mode,
            r.wave_team,
            r.default_team,
            r.drop_zone_radius,
        )
    };
    let mut ground = Vec::new();
    let mut flyers = Vec::new();
    let overlays = world.enemy_spawns.read().clone();
    for tile in overlays {
        let key = (i32::from(tile.0) << 16) | i32::from(tile.1 as u16);
        flyers.push(Origin {
            key,
            point: flyer_origin(world, tile, air),
        });
        if waves {
            let point = (f32::from(tile.0) * 8., f32::from(tile.1) * 8.);
            ground.push(Origin { key, point });
            // Shockwaves belong to overlays and execute before any unit adds.
            let Some(out) = out else { continue };
            AreaDamage {
                ignore: Some(wave_team),
                x: point.0,
                y: point.1,
                damage: 99_999_999.,
                radius,
                air: true,
                ground: true,
            }
            .spawn_zone(world, out);
        }
    }
    if cores {
        let target = team_core_snapshot(world, default_team)
            .first()
            .map(|c| building_world_center(c.position, c.block));
        for c in team_core_snapshot(world, wave_team) {
            flyers.push(Origin {
                key: c.position,
                point: building_world_center(c.position, c.block),
            });
            if let Some(point) = target.and_then(|goal| ground_entry(world, c, goal)) {
                ground.push(Origin {
                    key: c.position,
                    point,
                });
            }
        }
    }
    (ground, flyers)
}

fn groups(world: &DynamicWorld) -> Vec<WaveSpawn> {
    let wave = world
        .game_state
        .wave
        .load(Ordering::Relaxed)
        .saturating_sub(1);
    let rules = world.wave_rules.read();
    if rules.is_default() {
        initial_official_wave_groups(wave)
    } else {
        map_wave_spawns(wave, &rules)
    }
}

pub(crate) fn spawn_wave(world: &DynamicWorld, out: &dyn FrameEmit) {
    let now = *world.game_state.simulation_time.read();
    world
        .game_state
        .extras
        .spawner_until
        .store((now + 121.).to_bits(), Ordering::Relaxed);
    let (ground, flyers) = origins(world, Some(out));
    let mut spawned = 0;
    let difficulty = world.game_state.extras.campaign.lock().difficulty();
    for mut group in groups(world) {
        group.amount = difficulty.count(
            group.amount,
            group.status_effect == crate::game::status::STATUS_BOSS,
        );
        let air = unit_movement(group.spec.unit_type).flying;
        let sites = if air { &flyers } else { &ground };
        for origin in sites {
            if group.spawn == -1 || group.spawn == origin.key {
                spawn_at(world, out, &group, origin.point, air);
                spawned += group.amount;
            }
        }
    }
    let wave = world.game_state.wave.fetch_add(1, Ordering::Relaxed);
    if let Some(p) = world.game_state.extras.campaign.lock().statistics_mut() {
        p.waves_lasted = p.waves_lasted.saturating_add(1);
    }
    // Headless Logic.runWave advances the round, leaving the saved
    // GameStats.wavesLasted unchanged. A paused server still needs a save.
    world.persistence_dirty.store(true, Ordering::Relaxed);
    *world.game_state.wave_time.write() =
        world.wave_rules.read().wave_spacing * difficulty.multipliers().2;
    refresh_count(world);
    tracing::info!("Spawned wave {wave} with {spawned} units");
}

/// Privileged `spawnwave x y false` uses the literal coordinates, even
/// for aircraft, without changing the wave number or countdown.
pub(crate) fn spawn_wave_at(world: &DynamicWorld, out: &dyn FrameEmit, x: f32, y: f32) {
    let key = ((x as i32) << 16) | i32::from(y as i16 as u16);
    for group in groups(world) {
        if group.spawn == -1 || group.spawn == key {
            spawn_at(world, out, &group, (x * 8., y * 8.), false);
        }
    }
    refresh_count(world);
}

fn refresh_count(world: &DynamicWorld) {
    world
        .game_state
        .enemies_count
        .store(super::hostile_unit_count(world), Ordering::Relaxed);
    world.persistence_dirty.store(true, Ordering::Relaxed);
}

fn spawn_at(world: &DynamicWorld, out: &dyn FrameEmit, group: &WaveSpawn, at: Point, air: bool) {
    let team = group
        .team
        .unwrap_or_else(|| world.wave_rules.read().wave_team);
    let Some(stats) = unit_stats(group.spec.unit_type) else {
        return;
    };
    let mut additions =
        crate::network::combat::limits::Additions::new(world, team, group.spec.unit_type);
    for _ in 0..group.amount {
        let point = {
            let mut effects = world.game_state.extras.destruction.lock();
            let rng = &mut effects.rand;
            if air {
                // The flyer margin is zero. Both range calls still advance the stream.
                (at.0 + rng.range(0.), at.1 + rng.range(0.))
            } else {
                let angle = rng.next_float() * std::f32::consts::TAU;
                (at.0 + arc_cos(angle) * 16., at.1 + arc_sin(angle) * 16.)
            }
        };
        let rotation = arc_angle(
            world.width as f32 * 4. - point.0,
            world.height as f32 * 4. - point.1,
        );
        let mut unit = new_body(world, group.spec, team, point, rotation, true);
        additions.added(world, out, unit.id);
        spawn_effect(world, out, &mut unit);
        if group.status_effect > 0 {
            apply_status_in_world(&mut unit, world, group.status_effect, 999_999.);
        }
        if let Some(&(item, amount)) = group.items.first() {
            let amount = amount.min(stats.item_capacity);
            if amount > 0 {
                unit.items.push((item, amount));
            }
        }
        unit.shield = group.shield;
        if matches!(unit.entity_class, 5 | 23 | 26 | 36) {
            unit.payloads = group
                .payloads
                .iter()
                .filter_map(|kind| carried_body(world, *kind, team))
                .map(CarriedPayload::Unit)
                .collect();
        }
        world.register_unit_group(unit.id);
        world.enemies.insert(unit.id, unit);
    }
}

pub(crate) fn spawn_effect(world: &DynamicWorld, out: &dyn FrameEmit, unit: &mut EnemyUnit) {
    apply_status_in_world(unit, world, crate::game::status::STATUS_UNMOVING, 30.);
    apply_status_in_world(unit, world, crate::game::status::STATUS_INVINCIBLE, 60.);
    if let Ok(frame) = encode_spawn_effect(unit) {
        out.broadcast(frame);
    }
}
