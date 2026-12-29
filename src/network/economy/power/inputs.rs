//! Admission to the grid is independent of whether the block is busy.
//! Towers and assemblers retain their latest sample across the frame
//! in which they finish consuming a batch.
use super::{inventory_count, stored_liquid_amount};
use crate::{
    game::{building, content::block_requirements, production::recipe, turrets},
    network::{
        buildings::{accelerator, build_tower, data::BuildingData, payload_production, projector},
        combat::shockwave,
        economy::{assembly, crafting, factories, regen, stations},
        world::{DynamicTile, DynamicWorld},
    },
};

pub(in crate::network::economy) fn ready(w: &DynamicWorld, t: &DynamicTile, delta: f32) -> bool {
    if !t.enabled {
        return t.block == 252
            && t.building_data.is_some()
            && build_tower::supplied(t, delta * t.modifiers.time_scale);
    }
    let dt = delta * t.modifiers.time_scale;
    let enough = |id, rate: f32| dt > 1e-8 && stored_liquid_amount(t, id) > rate * dt * 1e-7;
    if let Some(r) = recipe(t.block) {
        if !r.items.iter().all(|&(id, n)| {
            inventory_count(&t.inventory, id) >= n
                || (t.block == 316
                    && t.stored_item == id
                    && t.production_progress > 0.
                    && crate::network::economy::generators::Run::get(t).is_none())
        }) {
            return false;
        }
        if r.liquids.is_empty() {
            return true;
        }
        let scaled = if crafting::handles(t.block) {
            dt * crafting::consumption_scale(w, t, r)
        } else {
            dt
        };
        return scaled > 1e-8
            && r.liquids
                .iter()
                .all(|&(id, rate)| stored_liquid_amount(t, id) / (rate * scaled) > 1e-7);
    }
    if let Some(s) = building::projector(t.block) {
        return s.has_boost || projector::supplied(t, s);
    }
    if let Some(s) = building::repair_station(t.block) {
        return if matches!(t.building_data.as_deref(), Some(BuildingData::Repair(_))) {
            stations::supplied(t)
        } else {
            s.liquid < 0 || enough(s.liquid, s.rate)
        };
    }
    if let Some(s) = turrets::turret(t.block) {
        return (!s.item_turret() || t.ammo_units >= f32::from(s.ammo_per_shot))
            && (s.fuel < 0 || enough(s.fuel, s.fuel_amount));
    }
    match t.block {
        252 => build_tower::supplied(t, dt),
        253 if t.building_data.is_none() => enough(building::REGEN.liquid, building::REGEN.rate),
        253 => regen::supplied(t),
        254 if t.building_data.is_none() => {
            enough(building::SHOCKWAVE.liquid, building::SHOCKWAVE.rate)
        }
        254 => shockwave::supplied(t),
        377..=383 | 386..=392 => factories::stocked(t, &w.wave_rules.read(), dt),
        393..=395 => assembly::supplied(w, t, dt),
        406 | 407 => payload_production::supplied(w, t),
        427 => building::pad(t.block).is_some_and(|s| enough(s.liquid, s.amount)),
        accelerator::BLOCK => block_requirements(accelerator::CORE)
            .iter()
            .all(|&(id, n)| inventory_count(&t.inventory, id as i16) >= n),
        _ => true,
    }
}
