//! Power/mass-driver/reactor phases.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::logic::*;
use crate::network::buildings::power as power_nodes;
use crate::network::buildings::snapshot::*;
use crate::network::combat::enemy::damage_building;
use crate::network::combat::*;
use crate::network::economy::spec::{
    generator_fuel, inventory_add, inventory_remove, inventory_total,
};
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::network::wire::encode::encode_build_destroyed_frame;
use crate::network::world::*;
use crate::state::game_state::GameState;
use dashmap::DashMap;
use tracing::{debug, error, info, warn};

use super::*;

pub fn simulate_mass_drivers(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    crate::network::buildings::driver::advance(world, delta_ticks, power)
}

pub fn simulate_generators(world: &DynamicWorld, delta_ticks: f32) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block == 308)
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(mut generator) = world.tiles.get_mut(&key) else {
            continue;
        };
        if generator.production_progress <= 0.0 {
            let fuel = generator
                .inventory
                .iter()
                .find_map(|(item, amount)| (*amount > 0).then_some(*item))
                .filter(|item| generator_fuel(*item).is_some());
            if let Some(item) = fuel {
                let (_, duration_multiplier) = generator_fuel(item).unwrap();
                if inventory_remove(&mut generator.inventory, item, 1) {
                    generator.stored_item = item;
                    generator.production_progress = 120.0 * duration_multiplier;
                    changed = true;
                }
            }
        }
        if generator.production_progress > 0.0 {
            generator.production_progress = (generator.production_progress
                - delta_ticks * generator.modifiers.time_scale)
                .max(0.0);
            if generator.production_progress == 0.0 {
                generator.stored_item = -1;
            }
            changed = true;
        }
    }
    changed
}

pub fn simulate_reactors_with_network(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let (mut changed, overheats) = reactor::tick(world, delta_ticks);
    changed |= simulate_impact_reactors(world, delta_ticks);

    for overheat in overheats {
        // NuclearReactor.updateTile calls kill() at heat >= .999. Sending the
        // ordinary BuildDestroyed call lets the official client run its own
        // reactor explosion effect/sound while the server remains authority
        // for the resulting radial damage.
        if damage_building(world, overheat.position, f32::MAX).is_some() {
            if let Ok(frame) = encode_build_destroyed_frame(overheat.position) {
                out.broadcast(frame);
            }
            changed = true;
        }
        if overheat.explosion_enabled {
            let x = (overheat.position >> 16) as i16 as f32 * 8.0;
            let y = overheat.position as i16 as f32 * 8.0;
            // The two existing splash services partition default-team and
            // opposing targets. Together they implement Damage.damage's
            // team-agnostic reactor blast without duplicating packet logic.
            changed |= apply_allied_splash_damage(
                world,
                out,
                x,
                y,
                reactor::EXPLOSION_DAMAGE,
                reactor::EXPLOSION_RADIUS,
                1.0,
                -1,
                0.0,
            );
            changed |= apply_enemy_splash_damage(
                world,
                out,
                x,
                y,
                reactor::EXPLOSION_DAMAGE,
                reactor::EXPLOSION_RADIUS,
                1.0,
                -1,
                0.0,
                1.0,
            );
        }
    }
    changed
}

/// ImpactReactor simulation: consumes blast compound (item 14, 140 ticks duration)
/// and cryofluid (liquid 3, 0.25/tick = 15/s). Warmup approaches 1.0 at 0.001/tick
/// (matching official ImpactReactor.warmupSpeed) and stores the warmup float in
/// `output_liquid_amount` so `encode_power_generator_sync` broadcasts the exact state.
pub fn simulate_impact_reactors(world: &DynamicWorld, delta_ticks: f32) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block == 316)
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    let power = crate::network::economy::compute_power_efficiency(world);
    for key in keys {
        // Power is sampled before mutating the reactor.
        let status = power.get(&key).copied().unwrap_or(0.0);
        let Some(mut reactor) = world.tiles.get_mut(&key) else {
            continue;
        };
        let fuel_item = 14;
        let duration = 140.0;
        let scaled_delta = delta_ticks * reactor.modifiers.time_scale;

        let cryo_amount = crate::network::economy::stored_liquid_amount(&reactor, 3);
        let cryo_rate = (0.25 * scaled_delta).min(cryo_amount);
        // ConsumeLiquid.efficiency needs enough cryo for one edelta of
        // consumePower's companion consumeLiquid(0.25). Warmup only climbs
        // when efficiency >= 0.9999, i.e. ~0.25 units buffered.
        let has_cryo = cryo_amount >= 0.25 * scaled_delta.max(0.000_001);

        if reactor.production_progress <= 0.0
            && inventory_remove(&mut reactor.inventory, fuel_item, 1)
        {
            reactor.stored_item = fuel_item;
            reactor.production_progress += duration;
            changed = true;
        }
        let operating = (reactor.production_progress > 0.0
            || inventory_count(&reactor.inventory, fuel_item) > 0)
            && has_cryo
            && reactor.enabled
            && status >= 0.99;
        let old_warmup = reactor.output_liquid_amount;
        // Mindustry: warmup = Mathf.lerpDelta(warmup, 1f, 0.001f * timeScale).
        // Cooldown uses a smooth decay so transient conveyor delays do not wipe warmup.
        let new_warmup = if operating {
            let lerped = old_warmup + (1.0 - old_warmup) * (0.001 * scaled_delta).clamp(0.0, 1.0);
            if (1.0 - lerped).abs() <= 0.001 {
                1.0
            } else {
                lerped
            }
        } else {
            let lerped = old_warmup + (0.0 - old_warmup) * (0.01 * scaled_delta).clamp(0.0, 1.0);
            if lerped <= 0.0001 {
                0.0
            } else {
                lerped
            }
        };

        if (new_warmup - old_warmup).abs() > f32::EPSILON {
            reactor.output_liquid_amount = new_warmup;
            changed = true;
        }

        if operating {
            if let Some((_, amount)) = reactor
                .liquid_inventory
                .iter_mut()
                .find(|(liquid, _)| *liquid == 3)
            {
                *amount = (*amount - cryo_rate).max(0.0);
            } else {
                reactor.liquid_amount = (reactor.liquid_amount - cryo_rate).max(0.0);
                if reactor.liquid_amount <= 0.0001 {
                    reactor.liquid_amount = 0.0;
                    if reactor.stored_liquid == 3 {
                        reactor.stored_liquid = -1;
                    }
                }
            }
            if reactor.production_progress > 0.0 {
                reactor.production_progress = (reactor.production_progress - scaled_delta).max(0.0);
            }
            if reactor.production_progress <= 0.0 {
                if inventory_remove(&mut reactor.inventory, fuel_item, 1) {
                    reactor.stored_item = fuel_item;
                    reactor.production_progress += duration;
                } else {
                    reactor.stored_item = -1;
                }
            }
            changed = true;
        }
    }
    changed
}
