//! Each payload carrier owns one local grid. Positions are not unique in
//! cargo and can already be occupied by different buildings on the map.
use super::{power_role, Bank, Supply};
use crate::game::{building::CarriedConsumption, content::block_stats};
use crate::network::{
    buildings::base::{battery_status, generator_state, read_battery},
    economy::{
        crafting, drilling, generators, is_pump, payload::is_unit_payload_block, unit_power_request,
    },
    world::{CarriedPayload, DynamicTile, DynamicWorld},
};

fn generated(tile: &DynamicTile) -> f32 {
    match tile.block {
        409 => tile.output_liquid_amount.max(0.),
        410 if tile.enabled => power_role(tile.block).unwrap().production,
        b if generators::handles(b) => {
            block_stats(b).power_production * generator_state(tile).map_or(0., |s| s.0)
        }
        _ => 0.,
    }
}

pub(in crate::network::economy) fn ready(w: &DynamicWorld, t: &DynamicTile, dt: f32) -> bool {
    if w.wave_rules.read().team_rule(t.team).cheat {
        return true;
    }
    if !t.enabled {
        return false;
    }

    let stats = block_stats(t.block);
    // A tower's optional coolant or phase fabric does not gate admission.
    // Apply the same mandatory input predicates as on the world graph.
    if crate::game::building::repair_station(t.block).is_some() {
        return super::super::stations::supplied(t);
    }
    if stats.unbuffered_consumer || crate::game::turrets::turret(t.block).is_some() {
        return super::inputs_ready(w, t, dt);
    }
    (stats.item_filter == 0
        || t.inventory
            .iter()
            .any(|&(id, n)| (0..32).contains(&id) && n > 0 && stats.item_filter & (1 << id) != 0))
        && (stats.liquid_filter == 0 || crate::network::buildings::base::has_liquid_input(t))
}

pub(in crate::network::economy) fn active(w: &DynamicWorld, t: &DynamicTile) -> bool {
    if is_unit_payload_block(t.block) {
        return unit_power_request(w, t);
    }
    if t.block == 316 {
        // The carrier's graph runs before the next consumption update.
        // If the last fraction of coolant was used, this turn still draws
        // power according to the preceding input check.
        return t.enabled;
    }
    if crafting::handles(t.block) {
        return crafting::wants_output(w, t);
    }
    if matches!(t.block, 193 | 194) {
        return super::super::separation::wants_output(t);
    }
    if drilling::handles(t.block) {
        return drilling::carried_demand(t);
    }
    if is_pump(t.block) {
        let stats = block_stats(t.block);
        return t.enabled
            && stats.pump_liquid >= 0
            && super::stored_liquid_amount(t, stats.pump_liquid) < stats.liquid_capacity - 0.01;
    }
    if matches!(t.block, 262 | 293) {
        return false;
    }
    super::should_consume_power(w, t)
}

/// Picking up a consumer disconnects its old graph and clears its status,
/// but keeps the previous building update's efficiency and input check.
pub(in crate::network::economy) fn detached(
    w: &DynamicWorld,
    live: &DynamicTile,
    t: &mut DynamicTile,
) {
    let stats = block_stats(t.block);
    if !stats.has_power {
        return;
    }
    let efficiency = if let Some(craft) = crafting::Craft::get(live) {
        craft.efficiency
    } else if let Some(generator) = generators::Run::get(live) {
        generator.efficiency
    } else if stats.unbuffered_consumer {
        live.modifiers.base_efficiency.unwrap_or(live.power_stored)
    } else {
        f32::from(live.enabled)
    };
    t.modifiers.carried = Some(CarriedConsumption {
        released: matches!(t.payload.as_deref(), Some(CarriedPayload::Unit(unit)) if unit.live_output()),
        power_ready: live
            .modifiers
            .power_ready
            .unwrap_or_else(|| ready(w, live, 1.)),
        efficiency: [(efficiency.clamp(0., 1.) * 255.) as u8; 2],
    });
}

pub(in crate::network::economy) fn distribute(
    w: &DynamicWorld,
    hold: &mut [CarriedPayload],
    dt: f32,
) -> bool {
    let mut bank = Bank::default();
    let mut demand = 0.;
    let mut production = 0.;
    let mut consumers = Vec::new();
    for (index, payload) in hold.iter().enumerate() {
        let CarriedPayload::Build(b) = payload else {
            continue;
        };
        let t = &b.tile;
        let info = block_stats(t.block);
        if !info.has_power {
            continue;
        }
        let delta = dt * t.modifiers.time_scale;
        if info.buffered_power && t.enabled {
            bank.push(index as i32, 0, battery_status(t), info.power_capacity);
        }
        if info.unbuffered_consumer {
            let ready = t.modifiers.carried.is_some_and(|c| c.power_ready);
            let extra = info.power_usage * delta;
            if ready && active(w, t) {
                demand += extra;
            }
            consumers.push((index, t.team, ready, extra));
        }
        production += generated(t) * delta;
    }
    let cheat = consumers
        .first()
        .is_some_and(|&(_, team, _, _)| w.wave_rules.read().team_rule(team).cheat);
    let mut changed = false;
    let supply = Supply::resolve(production, demand, bank.stored, |energy| {
        if cheat {
            return 0.;
        }
        bank.transfer_to(energy, |index, _, level| {
            if let CarriedPayload::Build(b) = &mut hold[index as usize] {
                if level != battery_status(&b.tile) {
                    read_battery(&mut b.tile, level);
                    b.tile.modifiers.carried.get_or_insert_default();
                    b.sync.clear();
                    changed = true;
                }
            }
        })
    });
    for (index, _, ready, extra) in consumers {
        let CarriedPayload::Build(b) = &mut hold[index] else {
            continue;
        };
        let next = if cheat {
            1.
        } else if ready {
            supply.status
        } else {
            supply.estimate(extra)
        };
        if b.tile.power_stored != next {
            b.tile.power_stored = next;
            // Power may change even when unitPayloadUpdate is off. Preserve
            // the previous efficiency bytes, including a never-run module.
            b.tile.modifiers.carried.get_or_insert_default();
            b.sync.clear();
            changed = true;
        }
    }
    changed
}
