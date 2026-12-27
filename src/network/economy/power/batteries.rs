//! Power modules operate on a fraction. Computing an energy change separately
//! for each battery changes the last bits of that fraction and eventually
//! shifts the tick that runs out of power.
use super::{DynamicTile, DynamicWorld, PowerRole};
use crate::network::buildings::base::{battery_status, read_battery};

#[derive(Default)]
pub(super) struct Bank {
    cells: Vec<(i32, u64, f32)>,
    pub(super) capacity: f32,
    pub(super) stored: f32,
    missing: f32,
}

impl Bank {
    /// Re-read each battery for every diode. Previous transfers in this
    /// building pass are already visible to the next diode in placement order.
    pub(super) fn collect<'a>(
        world: &DynamicWorld,
        members: impl Iterator<Item = &'a (DynamicTile, PowerRole)>,
    ) -> Self {
        let mut bank = Self::default();
        for (t, role) in members {
            if role.battery_capacity <= 0. {
                continue;
            }
            let Some(live) = world
                .tiles
                .get(&t.position)
                .filter(|p| p.enabled && p.block == t.block && p.generation == t.generation)
            else {
                continue;
            };
            bank.push(
                t.position,
                t.generation,
                battery_status(&live),
                role.battery_capacity,
            );
        }
        bank
    }

    pub(super) fn push(&mut self, key: i32, generation: u64, level: f32, capacity: f32) {
        self.cells.push((key, generation, level));
        self.capacity += capacity;
        self.stored += level * capacity;
        self.missing += (1. - level) * capacity;
    }

    /// Return signed energy taken from the grid. Preview calls use the
    /// same calculation without mutating the live modules.
    pub(super) fn transfer(&self, world: Option<&DynamicWorld>, energy: f32) -> f32 {
        self.transfer_to(energy, |pos, generation, next| {
            if let Some(mut live) = world
                .and_then(|w| w.tiles.get_mut(&pos))
                .filter(|t| t.generation == generation && t.enabled)
            {
                read_battery(&mut live, next);
            }
        })
    }

    pub(super) fn transfer_to(&self, energy: f32, mut write: impl FnMut(i32, u64, f32)) -> f32 {
        let charging = energy > 0.;
        let available = if charging { self.missing } else { self.stored };
        if energy == 0. || available <= 1e-6 {
            return 0.;
        }
        let fraction = (energy.abs() / available).min(1.);
        for &(pos, generation, level) in &self.cells {
            let next = if charging {
                level + (1. - level) * fraction
            } else {
                level * (1. - fraction)
            };
            write(pos, generation, next);
        }
        energy.abs().min(available).copysign(energy)
    }
}
