use super::*;
use crate::game::content::block_stats;

impl Gun<'_> {
    fn drain(&mut self, id: i16, amount: f32) {
        let left = stored_liquid_amount(&self.tile, id) - amount;
        store::set_liquid(&mut self.tile, id, left.max(0.0));
    }

    /// Consumption uses the request from the preceding building update.
    /// A powered idle turret still has a potential turning speed.
    pub(super) fn supply(&mut self, power: f32) {
        let s = self.stats;
        let c = &self.control;
        let needs = if s.continuous {
            c.shooting && (s.liquid_cost == 0.0 || c.active)
        } else if s.duration > 0.0 {
            c.shooting || c.fired || c.beam.is_some() || c.target.is_some()
        } else {
            c.shooting || self.tile.production_progress < s.reload
        };
        let mut available = if s.power > 0.0 {
            power.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if s.item_turret()
            && self
                .tile
                .turret
                .as_ref()
                .and_then(|t| t.magazine.last())
                .is_none_or(|e| e.1 < s.ammo_per_shot)
        {
            available = 0.0;
        }
        let liquid = self.tile.stored_liquid;
        let mut rate = 0.0;
        if s.liquid_turret() {
            if let Some(a) = store::liquid_ammo(s.block, liquid) {
                rate = s.liquid_cost / a.multiplier;
                let amount = if rate > 0.0 { rate } else { 1.0 };
                available =
                    available.min(self.tile.liquid_amount / (amount * self.scaled).max(1e-8));
            } else {
                available = 0.0;
            }
        }
        if s.fuel >= 0 {
            available = available.min(
                stored_liquid_amount(&self.tile, s.fuel) / (s.fuel_amount * self.scaled).max(1e-8),
            );
        }
        self.potential = if self.cheat { 1.0 } else { available };
        self.efficiency = if needs { self.potential } else { 0.0 };
        // Building records optional inputs before heat multiplies work speed.
        self.control.optional_efficiency = if self.cheat || s.coolant <= 0.0 {
            self.efficiency
        } else {
            self.coolant().map_or(0.0, |id| {
                self.efficiency
                    .min(stored_liquid_amount(&self.tile, id) / (s.coolant * self.scaled).max(1e-8))
            })
        };
        if s.heat > 0.0 {
            self.efficiency *=
                (self.control.heat / s.heat).clamp(f32::from(self.cheat), s.max_heat);
        }
        if self.efficiency > 0.0 && !self.cheat {
            let elapsed = self.scaled * self.efficiency;
            if s.fuel >= 0 {
                self.drain(s.fuel, s.fuel_amount * elapsed);
            }
            if rate > 0.0 {
                self.drain(
                    liquid,
                    s.liquid_cost
                        * elapsed
                        * (1.0 / store::liquid_ammo(s.block, liquid).unwrap().multiplier),
                );
            }
        }
    }

    pub(super) fn loaded(&mut self) -> Option<Ammo> {
        let s = self.stats;
        if s.item_turret() {
            let ready = store::select(&mut self.tile, s);
            if (ready || self.cheat) && self.potential > 0.0 {
                store::item_ammo(s.block, self.tile.stored_item)
            } else {
                None
            }
        } else if s.liquid_turret() {
            let a = store::liquid_ammo(s.block, self.tile.stored_liquid)?;
            let ready = if s.continuous {
                self.control.active && self.tile.liquid_amount > 0.0
            } else {
                self.tile.liquid_amount >= 1.0 / a.multiplier
            };
            ready.then_some(a)
        } else if !s.continuous || self.potential > 0.0 {
            ammunition(s.block).first()
        } else {
            None
        }
    }

    pub(super) fn pay(&mut self, a: Ammo) {
        if self.cheat || self.stats.continuous {
            return;
        }
        if a.item >= 0 {
            store::take(&mut self.tile, self.stats);
        } else if a.liquid >= 0 {
            self.drain(a.liquid, 1.0 / a.multiplier);
        }
    }

    fn cooling_effect(&self, amount: f32) {
        let mut runtime = self.world.game_state.extras.destruction.lock();
        if runtime.rand.next_double() < 0.06 * f64::from(amount) {
            runtime.rand.next_float();
            runtime.rand.next_float();
        }
    }

    fn coolant(&self) -> Option<i16> {
        let s = self.stats;
        let filter = block_stats(s.block).liquid_filter;
        let allowed = |id: i16| (0..32).contains(&id) && id != s.fuel && filter & (1u32 << id) != 0;
        if allowed(self.tile.stored_liquid) && self.tile.liquid_amount > 0.0 {
            Some(self.tile.stored_liquid)
        } else if let Some(&(l, _)) = self
            .tile
            .liquid_inventory
            .iter()
            .find(|&&(id, n)| n > 0.0 && allowed(id))
        {
            Some(l)
        } else {
            None
        }
    }

    pub(super) fn reload(&mut self, ammo: Option<Ammo>) {
        let s = self.stats;
        if s.continuous
            || s.duration > 0.0
            || self.tile.production_progress >= s.reload
            || (!s.reload_charging && self.charging())
        {
            return;
        }
        let speed = ammo.map_or(1.0, |a| a.reload_multiplier);
        self.tile.production_progress += self.scaled * speed * self.efficiency;
        if s.coolant <= 0.0 || self.efficiency <= 0.0 {
            return;
        }
        let Some(liquid) = self.coolant() else {
            return;
        };
        let Some(spec) = liquid_stats(liquid) else {
            return;
        };
        let delta = self.scaled * self.efficiency;
        let amount =
            s.coolant * (stored_liquid_amount(&self.tile, liquid) / (s.coolant * delta)).min(1.0);
        self.drain(liquid, s.coolant * delta);
        self.tile.production_progress +=
            amount * delta * spec.heat_capacity * s.coolant_multiplier * speed;
        self.cooling_effect(amount);
    }

    pub(super) fn cool_laser(&mut self) {
        if self.tile.production_progress <= 0.0 {
            return;
        }
        let s = self.stats;
        if s.coolant <= 0.0 {
            self.tile.production_progress -= self.scaled * self.efficiency;
            return;
        }
        let id = self.tile.stored_liquid.max(0);
        let capacity = liquid_stats(id).map_or(0.4, |l| l.heat_capacity);
        let amount = self.scaled
            * if self.cheat {
                s.coolant
            } else {
                self.tile.liquid_amount.min(s.coolant)
            };
        self.tile.production_progress -= amount * capacity * s.coolant_multiplier;
        if amount > 0.0 {
            self.drain(id, amount);
        }
        self.cooling_effect(amount);
    }
}
