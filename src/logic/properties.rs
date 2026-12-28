//! Privileged SetPropI follows the building's own stack and fluid modules.
//! Player deposit rules do not participate in processor writes.
use super::WorldView;
use crate::{
    game::{
        building::FORCE,
        content::{block_stats, item_stats, liquid_stats},
    },
    network::{
        buildings::{base, bridge, cargo, conveyor, duct, turret},
        core_inventory, economy,
        world::DynamicTile,
    },
};

impl WorldView<'_> {
    pub(super) fn set_building_item(&self, pos: i32, item: i16, amount: i32) {
        if amount < 0 || item_stats(item).is_none() {
            return;
        }
        let Some(tile) = self.sensed_building(pos) else {
            return;
        };
        if !block_stats(tile.block).has_items {
            return;
        }
        if self.shared_storage(&tile) {
            self.set_shared_stock(&tile, item, amount);
            return;
        }
        let current = self
            .held_items(&tile)
            .iter()
            .filter(|v| v.0 == item)
            .map(|v| v.1)
            .sum::<i32>();
        if current > amount {
            if let Some(mut t) = self.world.tiles.get_mut(&tile.position) {
                cargo::withdraw(&mut t, item, current - amount);
            }
        } else if amount > current {
            if economy::is_plain_conveyor(tile.block) {
                if let Some(mut t) = self.world.tiles.get_mut(&tile.position) {
                    conveyor::set_stack(&mut t, item, amount - current);
                }
            } else {
                cargo::deposit(
                    self.world,
                    tile.identity(),
                    tile.block,
                    tile.team,
                    item,
                    amount - current,
                );
            }
        }
    }

    fn set_shared_stock(&self, tile: &DynamicTile, item: i16, amount: i32) {
        core_inventory::delivery::set(self.world, tile.team, tile.block, item, amount);
    }

    pub(super) fn set_building_liquid(&self, pos: i32, liquid: i16, amount: f32) {
        let Some(t) = self.sensed_building(pos) else {
            return;
        };
        let stats = block_stats(t.block);
        if !stats.has_liquids || liquid_stats(liquid).is_none() {
            return;
        }
        let n = amount.clamp(0., stats.liquid_capacity.max(0.));
        let old = economy::stored_liquid_amount(&t, liquid);
        if n >= old {
            let consumes = stats.liquid_filter & (1 << liquid) != 0;
            let current = t.stored_liquid == liquid;
            if !current && t.liquid_amount > 0.1 && !consumes {
                return;
            }
            let accepts = match t.block {
                286..=291 | 296 | 299..=301 | 408 => current || t.liquid_amount < 0.2,
                293 | 294 => {
                    (current || t.liquid_amount < 0.2)
                        && bridge::accepts(self.world, &t, t.position)
                }
                298 => duct::accepts_liquid(self.world, &t, t.position),
                409 => false,
                415 => t.enabled,
                _ if crate::game::turrets::turret(t.block).is_some_and(|s| s.liquid_turret()) => {
                    turret::liquid_ammo(t.block, liquid).is_some()
                        && (current
                            || turret::liquid_ammo(t.block, t.stored_liquid)
                                .is_none_or(|a| t.liquid_amount <= 1. / a.multiplier + 0.001))
                }
                _ => consumes,
            };
            if !accepts {
                return;
            }
        }
        if let Some(mut live) = self.world.tiles.get_mut(&t.position) {
            let previous = (live.stored_liquid, live.liquid_amount);
            base::set_liquid(&mut live, liquid, n);
            // LiquidModule.set leaves a fuller current channel selected.
            if previous.0 != liquid && n < previous.1 {
                (live.stored_liquid, live.liquid_amount) = previous;
            }
        }
    }

    pub(super) fn set_building_power(&self, pos: i32, amount: f64) {
        if let Some(mut t) = self.world.tiles.get_mut(&pos) {
            let stats = block_stats(t.block);
            if stats.buffered_power && stats.power_capacity > 0. {
                let fraction = (amount / f64::from(stats.power_capacity)) as f32;
                base::read_battery(&mut t, fraction.clamp(0., 1.));
            }
        }
    }

    pub(super) fn set_building_shield(&self, pos: i32, amount: f32) {
        if let Some(mut t) = self
            .world
            .tiles
            .get_mut(&pos)
            .filter(|t| t.block == FORCE.block)
        {
            t.production_progress =
                (FORCE.health + FORCE.phase_health * t.output_liquid_amount - amount).max(0.);
        }
    }
}
