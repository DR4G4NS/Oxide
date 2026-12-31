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
    /// The grid has already collected these buildings in placement order.
    /// Check the complete set again, including additions, but only copy
    /// battery tiles. Any topology edit falls back to a new graph walk.
    fn from_grid(world: &DynamicWorld, revision: u64) -> Option<Self> {
        let layout = {
            let meter = world.game_state.extras.power_meter.read();
            let layout = meter.topology.clone()?;
            if !layout
                .sites
                .is_sorted_by_key(|s| meter.key(s.position, s.generation))
            {
                return None;
            }
            layout
        };
        let mut ports: HashMap<_, _> = layout
            .sites
            .iter()
            .enumerate()
            .map(|(i, s)| (s.position, i))
            .collect();
        let mut batteries = Vec::new();
        let mut count = 0;
        for tile in world.tiles.iter() {
            let Some(role) = super::power_role(tile.block) else {
                continue;
            };
            let index = *ports.get(&tile.position)?;
            if !super::graph::same_site(&layout.sites[index], &tile, &role) {
                return None;
            }
            if role.battery_capacity > 0. {
                batteries.push((index, tile.clone(), role));
            }
            count += 1;
        }
        if count != layout.sites.len() {
            return None;
        }
        for (group, members) in layout.components.iter().enumerate() {
            for &member in members {
                *ports.get_mut(&layout.sites[member].position)? = group;
            }
        }
        // Sum in the grid's member order, independent of map iteration.
        batteries.sort_unstable_by_key(|entry| entry.0);
        let mut groups = vec![Vec::new(); layout.components.len()];
        for (_, tile, role) in batteries {
            groups[ports[&tile.position]].push((tile, role));
        }
        Some(Self {
            revision,
            ports,
            groups,
        })
    }

    fn new(world: &DynamicWorld, revision: u64) -> Self {
        Self::from_grid(world, revision).unwrap_or_else(|| Self::build(world, revision))
    }

    fn build(world: &DynamicWorld, revision: u64) -> Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::economy::tests::{erekir_test_world, erekir_tile};

    #[test]
    fn matched_grid_and_fresh_diode_banks_have_the_same_members_and_order() {
        let w = erekir_test_world();
        let pos = |x: i32| (x << 16) | 7;
        let add = |x, block, age| {
            let p = pos(x);
            let mut t = erekir_tile(p, block, 0);
            t.team = 1;
            t.generation = age;
            t.occupied = vec![p];
            w.tiles.insert(p, t);
        };
        for (x, age) in [(2, 9), (3, 3), (4, 2), (7, 8), (8, 7)] {
            add(x, 306, age);
        }
        add(5, 302, 10);
        let compare = || {
            let fresh = Banks::build(&w, 2);
            let matched = Banks::from_grid(&w, 2).unwrap();
            assert_eq!(fresh.ports, matched.ports);
            let members = |b: &Banks| {
                b.groups
                    .iter()
                    .map(|group| group.iter().map(|(t, _)| t.identity()).collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            };
            assert_eq!(members(&fresh), members(&matched));
        };
        assert!(Banks::from_grid(&w, 2).is_none());
        compare();
        w.tiles.get_mut(&pos(3)).unwrap().enabled = false;
        w.tiles.get_mut(&pos(4)).unwrap().power_stored = 0.75;
        assert!(Banks::from_grid(&w, 2).is_some());
        compare();
        // A link or a placement can change without advancing navigation.
        w.tiles.get_mut(&pos(5)).unwrap().power_links.push(pos(8));
        assert!(Banks::from_grid(&w, 2).is_none());
        compare();
        add(6, 306, 11);
        assert!(Banks::from_grid(&w, 2).is_none());
        compare();
        w.tiles.remove(&pos(7));
        assert!(Banks::from_grid(&w, 2).is_none());
        compare();
        add(2, 306, 12);
        assert!(Banks::from_grid(&w, 2).is_none());
        compare();
    }
}
