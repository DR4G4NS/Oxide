//! Unit death and destruction occur at different times for aircraft.
//! A falling aircraft can still intercept shots. Its body and scheduled effects
//! advance on the simulation thread, outside the live-unit map.

mod blast;
mod defeat;
pub(super) use blast::explosion_structures;
pub(crate) use blast::{crush, footfall};
pub(crate) use defeat::retire_team;
mod hazards;
pub(super) mod wrecks;

use crate::game::content::{block_stats, item_stats, liquid_stats, unit_movement};
use crate::game::unit_types::unit_stats;
use crate::network::combat::terrain_drag;
use crate::network::outbound::FrameEmit;
use crate::network::protocol::UNIT_DESTROY_PACKET_ID;
use crate::network::units::unit_fields::unit_stack;
use crate::network::wire::encode::frame_generated_packet;
use crate::network::world::{CarriedPayload, DynamicTile, DynamicWorld, EnemyUnit};
use crate::state::destruction::{
    CargoExplosion, DeathEffect, Destruction, Explosion, Remains, TimedEffect, Wreck,
};

pub(crate) use hazards::fireball;
pub(super) use hazards::{directed_lightning, tick_fireball, Chain};

fn crash_multiplier(world: &DynamicWorld, team: u8) -> f32 {
    let rules = world.wave_rules.read();
    let local = rules.team_rule(team);
    rules.unit_damage_multiplier
        * local.unit_damage_multiplier
        * rules.unit_crash_damage_multiplier
        * local.unit_crash_damage_multiplier
}

fn stack_explosion(unit: &EnemyUnit) -> Option<Explosion> {
    let (kind, count) = unit_stack(unit)?;
    let material = item_stats(kind)?;
    let stats = unit_stats(unit.unit_type)?;
    let amount = count as f32;
    Some(Explosion {
        ignore: Some(unit.team),
        radius: unit_movement(unit.unit_type).hit_size + stats.leg_length / 3.4,
        explosive: 2.0 + material.explosiveness * amount * 1.53,
        fuel: if material.flammability > 1.0 {
            material.flammability * amount / 1.9
        } else {
            0.0
        },
        charge: material.charge * (f64::from(amount).powf(f64::from(1.11f32)) as f32) * 160.0,
    })
}

fn building_explosion(tile: &DynamicTile) -> CargoExplosion {
    let content = block_stats(tile.block);
    let mut explosive = content.base_explosiveness;
    let mut fuel = 0.0;
    let mut charge = if content.buffered_power {
        tile.power_stored
            .clamp(0.0, content.power_capacity.max(0.0))
    } else {
        0.0
    };
    if content.has_items {
        let fallback = [(tile.stored_item, tile.stored_amount)];
        // Item turrets mirror the top ammo entry in stored_item for old
        // checkpoints. Only their separate ItemModule can fuel a blast.
        let magazine = crate::game::turrets::turret(tile.block).is_some_and(|s| s.item_turret());
        let items = if tile.inventory.is_empty() && !magazine {
            fallback.as_slice()
        } else {
            tile.inventory.as_slice()
        };
        for &(kind, count) in items {
            let Some(material) = item_stats(kind) else {
                continue;
            };
            let amount = count.clamp(0, content.explosion_item_cap.max(0)) as f32;
            explosive += material.explosiveness * amount;
            fuel += material.flammability * amount;
            charge += material.charge * (f64::from(amount).powf(f64::from(1.1f32)) as f32) * 150.0;
        }
    }
    let mut liquids = Vec::new();
    if content.has_liquids {
        liquids.extend_from_slice(&tile.liquid_inventory);
        if tile.stored_liquid >= 0 {
            if let Some((_, value)) = liquids.iter_mut().find(|(id, _)| *id == tile.stored_liquid) {
                *value = tile.liquid_amount;
            } else {
                liquids.push((tile.stored_liquid, tile.liquid_amount));
            }
        }
        liquids.retain(|(kind, amount)| {
            *amount > 0.0 && amount.is_finite() && liquid_stats(*kind).is_some()
        });
        liquids.sort_unstable_by_key(|&(kind, _)| kind);
        for &(kind, amount) in &liquids {
            let Some(liquid) = liquid_stats(kind) else {
                continue;
            };
            fuel += liquid.flammability * amount * 0.5;
            explosive += liquid.explosiveness * amount * 0.5;
        }
    }
    CargoExplosion {
        blast: Explosion {
            ignore: None,
            radius: f32::from(content.size) * 4.0,
            explosive: explosive * 3.5 * content.explosiveness_scale,
            fuel: fuel * content.flammability_scale,
            charge,
        },
        liquids,
    }
}

/// Cap and environment removals invoke destroy() directly. An aircraft
/// still applies impact damage, without entering the falling group.
pub(super) fn forced(world: &DynamicWorld, out: &dyn FrameEmit, unit: &EnemyUnit) {
    let impact = unit_movement(unit.unit_type).flying
        && unit_stats(unit.unit_type).is_some_and(|s| s.create_wreck);
    destroy(world, out, remains(unit, unit.spawned_by_core), impact);
    if !impact {
        if let Ok(frame) =
            frame_generated_packet(UNIT_DESTROY_PACKET_ID, &unit.id.to_be_bytes(), false)
        {
            out.broadcast(frame);
        }
    }
}

fn remains(unit: &EnemyUnit, spawned_by_core: bool) -> Remains {
    Remains {
        id: unit.id,
        kind: unit.unit_type,
        team: unit.team,
        x: unit.x,
        y: unit.y,
        spawned_by_core,
        stack: if spawned_by_core {
            None
        } else {
            stack_explosion(unit)
        },
        // UnitPayload has no destroyed() effect. BuildPayload invokes
        // Building.onDestroyed for the contents of the carried building.
        cargo: unit
            .payloads
            .iter()
            .filter_map(|payload| match payload {
                CarriedPayload::Unit(_) => None,
                CarriedPayload::Build(build) => Some(building_explosion(&build.tile)),
            })
            .collect(),
    }
}

/// True while a falling unit still owns its slot in Groups.unit.
pub(super) fn unit_death(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    during_status: bool,
) -> bool {
    // In a status turn the lethal effect has already run. Later effects
    // can restore health while leaving the transient death flag set.
    let health = if during_status {
        unit.health
    } else {
        unit.health.min(0.)
    };
    fall(world, out, unit, unit.spawned_by_core, health)
}

pub(super) fn avatar_death(world: &DynamicWorld, out: &dyn FrameEmit, unit: &EnemyUnit) {
    if !fall(world, out, unit, true, unit.health) {
        world.release_unit_slot(unit.id);
    }
}

fn new_fall(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    spawned_by_core: bool,
    stats: &crate::game::unit_types::UnitStats,
) -> Wreck {
    let mut body = Box::new(unit.clone());
    body.spawned_by_core = spawned_by_core;
    if matches!(
        body.authority,
        crate::network::world::UnitAuthority::Player { .. }
    ) {
        // Player.clearUnit relinquishes control even though the body
        // remains in Groups.unit and Groups.sync for its fall.
        body.authority = crate::network::units::default_unit_authority(world, &body);
    }
    Wreck {
        controller_active: false,
        orphan: false,
        field_active: unit.ability_runtime.as_deref().is_some_and(|a| a.active),
        field_scale: unit
            .ability_runtime
            .as_deref()
            .map_or(0., |a| a.radius_scale),
        tether: (unit.unit_type == 62)
            .then(|| crate::network::units::tether::falling_home(world, &mut body)),
        unit: body,
        previous: (unit.x, unit.y),
        health: unit.health,
        shield: unit.shield,
        armor: super::damage::unit_effective_armor(unit),
        health_multiplier: crate::network::units::StatusContainer::status_aggregate(unit).health,
        hittable: stats.hittable || (stats.vulnerable_with_payloads && !unit.payloads.is_empty()),
        elevation: unit.elevation,
        vx: unit.velocity_x,
        vy: unit.velocity_y,
        drag: stats.drag * terrain_drag(world, unit),
    }
}

/// Core aircraft still fall and destroy their cargo, but cause neither
/// inventory explosions nor impact damage of their own.
fn fall(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    spawned_by_core: bool,
    health: f32,
) -> bool {
    let Some(stats) = unit_stats(unit.unit_type) else {
        return false;
    };
    let movement = unit_movement(unit.unit_type);
    if movement.flying && stats.create_wreck {
        let mut wreck = new_fall(world, unit, spawned_by_core, stats);
        wreck.health = health;
        world
            .game_state
            .extras
            .destruction
            .lock()
            .wrecks
            .push(wreck);
        true
    } else {
        destroy(world, out, remains(unit, spawned_by_core), false);
        false
    }
}

/// Carried and placed buildings go through the same onDestroyed effects.
/// Deconstruction and schematic replacement do not trigger these events.
pub(super) fn building_death(world: &DynamicWorld, tile: &DynamicTile) {
    use crate::network::buildings::payload::{cargo_center, processing_payload};
    // A line destroys its input before its own storage. An item already
    // being dismantled has left the input, and UnitPayload has no blast.
    if let Some(CarriedPayload::Build(b)) = tile.payload.as_deref() {
        if !processing_payload(tile) {
            destroy_machine(world, &b.tile, cargo_center(tile));
        }
    }
    let center = crate::network::economy::building_center(tile.position, tile.block);
    destroy_machine(world, tile, center);
}

fn destroy_machine(world: &DynamicWorld, tile: &DynamicTile, (x, y): (f32, f32)) {
    if let Some(spec) = crate::game::reactor::reactor(tile.block) {
        let s = crate::network::economy::generators::Run::load(tile);
        let active = match tile.block {
            315 => {
                s.heat >= 0.5
                    || crate::network::economy::inventory_count(
                        &tile.inventory,
                        crate::network::buildings::reactor::THORIUM_ITEM,
                    ) >= 5
            }
            323 => s.heat > 0.,
            _ => s.warmup >= spec.min_warmup,
        };
        if active && world.wave_rules.read().reactor_explosions {
            world
                .game_state
                .extras
                .destruction
                .lock()
                .effects
                .push(TimedEffect {
                    x,
                    y,
                    delay: 0.,
                    action: DeathEffect::Reactor(tile.block),
                });
        }
    }
    if tile.block == 0 || !world.wave_rules.read().damage_explosions {
        return;
    }
    let cargo = building_explosion(tile);
    schedule_building(&mut world.game_state.extras.destruction.lock(), x, y, cargo);
}

fn schedule_building(queue: &mut Destruction, x: f32, y: f32, cargo: CargoExplosion) {
    for (liquid, amount) in cargo.liquids {
        for i in 0..(amount / 5.0).ceil().min(30.0) as i32 {
            queue.effects.push(TimedEffect {
                x,
                y,
                delay: i as f32 * 0.5,
                action: DeathEffect::Spill {
                    liquid,
                    amount: (amount / 4.0).min(10.0),
                    radius: cargo.blast.radius as i32,
                },
            });
        }
    }
    schedule(queue, x, y, cargo.blast);
}

fn destroy(world: &DynamicWorld, out: &dyn FrameEmit, unit: Remains, crashed: bool) {
    let (x, y) = (unit.x, unit.y);
    let multiplier = crash_multiplier(world, unit.team);
    let (allow, payloads, default) = {
        let rules = world.wave_rules.read();
        (
            rules.damage_explosions,
            rules.unit_payload_explode,
            rules.default_team,
        )
    };
    // UnitDestroyEvent runs at impact. Merely killing an aircraft or
    // losing a tether during its fall is not a destruction event.
    crate::network::simulation::statistics::killed(world, unit.team == default, unit.kind);
    if crashed {
        if let Ok(frame) =
            frame_generated_packet(UNIT_DESTROY_PACKET_ID, &unit.id.to_be_bytes(), false)
        {
            out.broadcast(frame);
        }
    }
    if allow {
        let mut queue = world.game_state.extras.destruction.lock();
        if payloads {
            for cargo in unit.cargo {
                schedule_building(&mut queue, x, y, cargo);
            }
        }
        if multiplier > 0.0 {
            if let Some(stack) = unit.stack {
                schedule(&mut queue, x, y, stack);
            }
        }
    }
    if crashed && !unit.spawned_by_core && multiplier > 0.0 {
        if let Some(stats) = unit_stats(unit.kind) {
            let size = f64::from(unit_movement(unit.kind).hit_size);
            let damage = size.powf(0.75) as f32 * stats.crash_damage_multiplier * 2.5 * multiplier;
            let radius = size.powf(f64::from(0.94f32)) as f32 * 1.25;
            blast::impact(
                world,
                out,
                blast::Impact {
                    ignore: Some(unit.team),
                    x,
                    y,
                    damage,
                    radius,
                    crash: true,
                },
            );
        }
    }
}

pub(super) fn schedule(queue: &mut Destruction, x: f32, y: f32, source: Explosion) {
    let Explosion {
        ignore,
        radius,
        explosive,
        fuel,
        charge,
    } = source;
    if charge > 0.0 {
        let length =
            5 + ((f64::from(charge).powf(f64::from(0.98f32)) as f32 / 500.0) as i32).clamp(1, 18);
        let damage = 3.0 + f64::from(charge).powf(f64::from(0.35f32)) as f32;
        for i in 0..(charge / 700.0).ceil().min(8.0) as u8 {
            queue.effects.push(TimedEffect {
                x,
                y,
                delay: f32::from(i) * 0.8 + queue.rand.next_float() * 4.0,
                action: DeathEffect::Bolt { damage, length },
            });
        }
    }
    for i in 0..(fuel / 4.0).ceil().min(30.0) as u8 {
        queue.effects.push(TimedEffect {
            x,
            y,
            delay: f32::from(i) / 2.0,
            action: DeathEffect::Fireball,
        });
    }
    if explosive > 2.0 {
        let count = (explosive / 11.0).clamp(1.0, 25.0) as u8;
        for i in 0..count {
            let wave = (radius + explosive).min(50.0) * (f32::from(i + 1) / f32::from(count));
            queue.effects.push(TimedEffect {
                x,
                y,
                delay: f32::from(i) * 2.0,
                action: DeathEffect::Wave {
                    ignore,
                    damage: explosive * 0.5,
                    radius: wave,
                },
            });
        }
    }
}

/// Resolve delayed effects before capturing the frame's bullet contacts.
/// Aircraft descend later, interleaved with live unit controllers.
pub(crate) fn begin_unit_frame(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    if !delta.is_finite() || delta <= 0.0 {
        return false;
    }
    // Core change callbacks observe the final topology after placement
    // or teardown. Their timers are eligible in this clock update.
    let retired = defeat::apply_losses(world, out);
    let changed = resolve(world, out, delta) || retired;
    // Time.run can create lightning. Capture those segments in the physics
    // tree before even a falling force-field carrier gets its unit turn.
    super::contacts::begin(world);
    changed
}

/// Standalone combat fixtures have no controller pass.
#[cfg(test)]
pub(crate) fn advance_destruction(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    if !delta.is_finite() || delta <= 0. {
        return false;
    }
    let changed = begin_unit_frame(world, out, delta);
    wrecks::update_unit_group(world, out, delta, |_| {}) || changed
}

fn resolve(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let mut ready = Vec::new();
    {
        let mut state = world.game_state.extras.destruction.lock();
        state.landed.clear();
        state.final_positions.swap(0, 1);
        state.final_positions[0].clear();
        if state.effects.is_empty() {
            return false;
        }
        // A blast can cause additional deaths. Release the queue before
        // dispatching and leave newly scheduled effects for the next tick.
        let mut pending = std::mem::take(&mut state.effects);
        for effect in &mut pending {
            effect.delay -= delta;
        }
        for event in pending {
            if event.delay <= 0.0 {
                ready.push(event);
            } else {
                state.effects.push(event);
            }
        }
    }
    let changed = !ready.is_empty();
    for TimedEffect { x, y, action, .. } in ready {
        match action {
            DeathEffect::PublishCore {
                position,
                block,
                owner,
            } => super::cores::publish(world, out, position, block, owner),
            DeathEffect::RetireBuilding {
                position,
                generation,
            } => defeat::retire_building(world, out, position, generation),
            DeathEffect::RetireUnit { team, id } => defeat::retire_unit(world, out, team, id),
            DeathEffect::Reactor(id) => reactor_blast(world, out, x, y, id),
            DeathEffect::Ignite(pos) => {
                crate::network::buildings::puddles::ignite(world, pos);
            }
            DeathEffect::TileDamage {
                team,
                damage,
                radius,
            } => {
                blast::splash_structures(world, out, team, x, y, damage, radius);
            }
            DeathEffect::Wave {
                ignore,
                damage,
                radius,
            } => {
                blast::impact(
                    world,
                    out,
                    blast::Impact {
                        ignore,
                        x,
                        y,
                        damage,
                        radius,
                        crash: false,
                    },
                );
                // The two offsets sampled for explosion smoke advance the
                // shared RNG even on headless servers.
                let mut state = world.game_state.extras.destruction.lock();
                state.rand.next_float();
                state.rand.next_float();
            }
            DeathEffect::Fireball => hazards::fireball(world, out, x, y),
            DeathEffect::Bolt { damage, length } => {
                hazards::lightning(world, out, x, y, damage, length)
            }
            DeathEffect::Spill {
                liquid,
                amount,
                radius,
            } => {
                let (tx, ty) = {
                    let mut state = world.game_state.extras.destruction.lock();
                    let mut offset =
                        || (state.rand.below((2 * radius + 1) as u32) as i32 - radius) as f32;
                    (
                        super::world_to_tile(x + offset()),
                        super::world_to_tile(y + offset()),
                    )
                };
                if super::navigation_index(world, tx, ty).is_some() {
                    let pos = (tx << 16) | ty;
                    crate::network::buildings::spills::deposit(
                        world, out, pos, pos, liquid, amount,
                    );
                }
            }
        }
    }
    // Time.run tasks resolve before the unit phase and can bring down
    // another aircraft on this frame.
    changed
}

fn reactor_blast(world: &DynamicWorld, out: &dyn FrameEmit, x: f32, y: f32, id: i16) {
    let Some(s) = crate::game::reactor::reactor(id) else {
        return;
    };
    blast::impact(
        world,
        out,
        blast::Impact {
            ignore: None,
            x,
            y,
            damage: s.damage,
            radius: s.radius as f32 * 8.,
            crash: false,
        },
    );
    if s.break_props || s.ignition > 0. {
        let (cx, cy) = (super::world_to_tile(x), super::world_to_tile(y));
        let r = s.radius;
        for dx in -r..=r {
            for dy in -r..=r {
                if dx * dx + dy * dy >= r * r {
                    continue;
                }
                let (tx, ty) = (cx + dx, cy + dy);
                let valid = super::navigation_index(world, tx, ty).is_some();
                if s.ignition > 0. {
                    let distance = ((dx * dx + dy * dy) as f32).sqrt();
                    let probability = s.ignition
                        * if s.ignition_scale {
                            1. - (distance / (r as f32)).sqrt()
                        } else {
                            1.
                        };
                    // Draw once per circle cell including cells outside the map.
                    let mut state = world.game_state.extras.destruction.lock();
                    if state.rand.next_float() < probability && valid {
                        state.effects.push(TimedEffect {
                            x,
                            y,
                            delay: distance / s.propagation,
                            action: DeathEffect::Ignite((tx << 16) | ty),
                        });
                    }
                }
                if valid && s.break_props {
                    crate::network::buildings::construction::break_prop(
                        world,
                        out,
                        (tx << 16) | ty,
                        None,
                    );
                }
            }
        }
    }
    if s.balls > 0 {
        let n = 1 + world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .below(s.balls as u32);
        for _ in 0..n {
            hazards::reactor_fireball(world, out, x, y);
        }
    }
    if s.puddle < 0 {
        return;
    }
    for _ in 0..s.puddles {
        let (angle, distance) = {
            let mut state = world.game_state.extras.destruction.lock();
            (
                (state.rand.next_float() * 360.).to_radians(),
                state.rand.next_float() * s.puddle_range,
            )
        };
        let tx = super::world_to_tile(x + crate::game::arc_cos(angle) * distance);
        let ty = super::world_to_tile(y + crate::game::arc_sin(angle) * distance);
        if super::navigation_index(world, tx, ty).is_some() {
            let pos = (tx << 16) | ty;
            crate::network::buildings::spills::deposit(
                world,
                out,
                pos,
                pos,
                s.puddle,
                s.puddle_amount,
            );
        }
    }
}

#[test]
fn ammo_is_separate_from_explosive_cargo_even_on_legacy_tiles() {
    let mut gun = DynamicTile {
        block: 358,
        ..Default::default()
    };
    let ammo = crate::game::turrets::ORDNANCE[22].item;
    while crate::network::buildings::turret::insert(&mut gun, ammo) {}
    assert!(gun.stored_amount > 0);
    assert_eq!(building_explosion(&gun).blast.explosive, 0.);
    gun.turret = None;
    assert_eq!(building_explosion(&gun).blast.explosive, 0.);
    gun.inventory.push((ammo, gun.stored_amount));
    assert!(building_explosion(&gun).blast.explosive > 2.);
    gun.inventory.clear();
    gun.block = 345;
    assert!(building_explosion(&gun).blast.explosive > 2.);
}
