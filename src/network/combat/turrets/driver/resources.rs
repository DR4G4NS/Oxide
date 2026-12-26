use super::*;

impl Gun<'_> {
    fn drain(&mut self, id: i16, amount: f32) {
        let left = stored_liquid_amount(&self.tile, id) - amount;
        store::set_liquid(&mut self.tile, id, left.max(0.0));
    }

    /// Consumption uses the request from the preceding building update.
    /// A powered idle turret still has a potential turning speed.
    pub(super) fn supply(&mut self, power: f32) {
        let s = self.stats;
        let sample =
            store::consumption(&self.tile, s, &self.control, power, self.scaled, self.cheat);
        self.potential = sample.potential;
        self.efficiency = sample.efficiency;
        self.control.optional_efficiency = sample.optional;
        let liquid = self.tile.stored_liquid;
        let rate = sample.rate;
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
        let Some(liquid) = store::coolant(&self.tile, self.stats) else {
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
