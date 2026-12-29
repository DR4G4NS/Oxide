//! A diode samples both battery banks on its own building turn. Share
//! the graph membership between turns, never the stored charge.
use super::{
    batteries::Bank, dynamic_at, offset_position, power_graph_components, power_role_vertices,
    DynamicTile, DynamicWorld, PowerRole,
};
use std::{collections::HashMap, sync::atomic::Ordering};

struct Banks {
    revision: u64,
    ports: HashMap<i32, usize>,
    groups: Vec<Vec<(DynamicTile, PowerRole)>>,
}

impl Banks {
    fn new(world: &DynamicWorld, revision: u64) -> Self {
        let vertices = power_role_vertices(world);
        let components = power_graph_components(world, &vertices);
        let mut groups = Vec::new();
        let mut ports = HashMap::with_capacity(vertices.len());
        for (member, index) in vertices.into_iter().zip(components) {
            ports.insert(member.0.position, index);
            if groups.len() <= index {
                groups.resize_with(index + 1, Vec::new);
            }
            if member.1.battery_capacity > 0. {
                groups[index].push(member);
            }
        }
        Self {
            revision,
            ports,
            groups,
        }
    }

    fn transfer(
        &self,
        world: &DynamicWorld,
        back_tile: &DynamicTile,
        front_tile: &DynamicTile,
    ) -> bool {
        let Some(&back) = self.ports.get(&back_tile.position) else {
            return false;
        };
        let Some(&front) = self.ports.get(&front_tile.position) else {
            return false;
        };
        if back == front {
            return false;
        }
        let back_bank = Bank::collect(world, self.groups[back].iter());
        let front_bank = Bank::collect(world, self.groups[front].iter());
        let (back_capacity, back_stored) = (back_bank.capacity, back_bank.stored);
        let (front_capacity, front_stored) = (front_bank.capacity, front_bank.stored);
        if back_capacity <= 0.0 || front_capacity <= 0.0 {
            return false;
        }
        if back_stored / back_capacity <= front_stored / front_capacity {
            return false;
        }
        let target_percentage = (front_stored + back_stored) / (front_capacity + back_capacity);
        let amount = (target_percentage * front_capacity - front_stored) / 2.0;
        let amount = amount.clamp(0., (front_capacity - front_stored).max(0.));
        let mut meter = world.game_state.extras.power_meter.write();
        *meter
            .transfers
            .entry((back_tile.position, back_tile.generation))
            .or_default() -= amount;
        *meter
            .transfers
            .entry((front_tile.position, front_tile.generation))
            .or_default() += amount;
        drop(meter);
        back_bank.transfer(Some(world), -amount);
        front_bank.transfer(Some(world), amount);
        true
    }
}

#[derive(Default)]
pub(crate) struct Diodes(Option<Banks>);

impl Diodes {
    pub(crate) fn update(&mut self, world: &DynamicWorld, tile: &DynamicTile) -> bool {
        if !tile.enabled {
            return false;
        }
        let back = offset_position(tile.position, tile.rotation.wrapping_add(2) % 4);
        let front = offset_position(tile.position, tile.rotation);
        let Some(source) = dynamic_at(world, back).filter(|t| t.team == tile.team) else {
            return false;
        };
        let Some(sink) = dynamic_at(world, front).filter(|t| t.team == tile.team) else {
            return false;
        };
        let revision = world.navigation_revision.load(Ordering::Relaxed);
        let banks = self.0.get_or_insert_with(|| Banks::new(world, revision));
        if banks.revision != revision {
            *banks = Banks::new(world, revision);
        }
        banks.transfer(world, &source, &sink)
    }
}

#[cfg(test)]
pub(crate) fn apply_power_diode_transfers(world: &DynamicWorld) {
    let mut diodes = Diodes::default();
    crate::network::buildings::activity::advance(
        world,
        0.,
        |id| id == 305,
        |t| diodes.update(world, &t),
    );
}
