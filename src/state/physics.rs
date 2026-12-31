use crate::engine::arc_rand::ArcRand;
mod building_group;
mod unit_group;
pub(crate) use building_group::BuildingOrder;
pub(crate) use unit_group::UnitGroup;

/// Stacked bodies draw from an independent stream per layer. A native
/// save starts new streams, while a JSON checkpoint continues each one.
#[derive(Clone, Debug)]
pub(crate) struct Layer {
    pub ids: Vec<i32>,
    pub rng: ArcRand,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            ids: vec![],
            rng: ArcRand::new(rand::random()),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Physics {
    pub layers: [Layer; 4],
    pub members: Vec<(i32, usize)>,
    /// Bodies added since the last contact pass, before group removals.
    pub arrivals: Vec<(i32, usize)>,
    pub pending: Vec<(i32, f32, f32)>,
}

impl Physics {
    /// Dropping a still active payload changes its ID, preserving the body.
    pub(crate) fn rekey(&mut self, old: i32, new: i32) {
        let rename = |id: &mut i32| {
            if *id == old {
                *id = new;
            }
        };
        for (id, _) in self.arrivals.iter_mut().chain(&mut self.members) {
            rename(id);
        }
        for layer in &mut self.layers {
            layer.ids.iter_mut().for_each(rename);
        }
        for (id, ..) in &mut self.pending {
            rename(id);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry<T> {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub value: T,
}

/// A removed bullet leaves the group immediately, but its entry in the
/// physics tree survives until the next frame. Keep just the attributes
/// that a second shield or a point-defense weapon can still observe.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BulletContact {
    pub team: u8,
    pub kind: i16,
    pub at: (f32, f32),
    pub velocity: (f32, f32),
    pub delta: (f32, f32),
    pub damage: f32,
    pub absorbed: bool,
}

#[derive(Debug, Default)]
pub(crate) struct BulletFrame {
    pub order: std::sync::Arc<[Entry<i32>]>,
    pub removed: std::collections::HashMap<i32, BulletContact>,
    /// Autonomous mounts share the unit weapon pass with primary guns.
    /// Units without an active controller use the fallback pass.
    pub point_defense: std::collections::HashSet<i32>,
    pub barriers: std::collections::HashSet<i32>,
}

/// Active building instances in Groups.build order. On removal the final
/// member takes the retiring building's slot, even across block families.
#[derive(Clone, Debug, Default)]
pub(crate) struct BuildingGroup {
    entries: Vec<(i32, u64)>,
    // The next slot to visit. Removals can occur in callbacks, after
    // the mutex has been released.
    cursor: usize,
    slots: std::collections::HashMap<i32, usize>,
    initialized: bool,
    idle: std::collections::HashMap<i32, f32>,
    sleeping: std::collections::HashMap<i32, u64>,
}

impl BuildingGroup {
    pub fn retire(&mut self, pos: i32, generation: u64) {
        if self.sleeping.get(&pos) == Some(&generation) {
            self.sleeping.remove(&pos);
        }
        let Some(index) = self.slot(pos, generation) else {
            return;
        };
        self.idle.remove(&pos);
        self.slots.remove(&pos);
        self.entries.swap_remove(index);
        if index < self.cursor {
            self.cursor -= 1;
        }
        if let Some(&(moved, _)) = self.entries.get(index) {
            self.slots.insert(moved, index);
        }
    }

    pub fn slot(&self, pos: i32, generation: u64) -> Option<usize> {
        let &i = self.slots.get(&pos)?;
        (self.entries[i].1 == generation).then_some(i)
    }

    pub fn placed(&mut self, pos: i32, generation: u64) {
        // First collect all buildings that came from the map or a save.
        if !self.initialized {
            return;
        }
        self.sleeping.remove(&pos);
        self.idle.remove(&pos);
        if let Some(&i) = self.slots.get(&pos) {
            let old = self.entries[i].1;
            if generation == old {
                return;
            }
            self.retire(pos, old);
        }
        self.slots.insert(pos, self.entries.len());
        self.entries.push((pos, generation));
    }

    pub fn has_idle(&self) -> bool {
        !self.idle.is_empty() || !self.sleeping.is_empty()
    }

    /// An active transfer or a proximity callback resets the clock. A
    /// returning building is appended, even if its old slot is available.
    pub fn wake(&mut self, pos: i32, generation: u64) {
        if self.sleeping.get(&pos) == Some(&generation) {
            self.placed(pos, generation);
        } else if self.slot(pos, generation).is_some() {
            self.idle.remove(&pos);
        }
    }

    /// Recover transports that received inventory via an external edit or
    /// a save. In-world transfers wake the receiver in the sending step.
    pub fn prepare(
        &mut self,
        live: &std::collections::HashMap<i32, (u64, i16)>,
        idle: &std::collections::HashMap<i32, bool>,
    ) {
        self.cursor = 0;
        self.reconcile(live);
        if !self.sleeping.is_empty() {
            let mut ready: Vec<_> = self
                .sleeping
                .iter()
                .filter(|(p, _)| idle.get(p) == Some(&false))
                .map(|(&p, &g)| (p, g))
                .collect();
            ready.sort_unstable_by_key(|&(p, g)| (g, p & 0xffff, p >> 16));
            for (pos, generation) in ready {
                self.wake(pos, generation);
            }
        }
    }

    pub fn next_update(&mut self) -> Option<(usize, i32, u64)> {
        let index = self.cursor;
        let &(position, age) = self.entries.get(index)?;
        self.cursor += 1;
        Some((index, position, age))
    }

    /// Leave the update group without removing the building from its tile.
    /// Only transports can wake through an incoming transfer. An empty
    /// construction site remains out of the group until replacement.
    pub fn suspend(&mut self, pos: i32, generation: u64) {
        if self.slot(pos, generation).is_some() {
            self.retire(pos, generation);
            self.sleeping.insert(pos, generation);
        }
    }

    /// Visiting a receiver before its sender can start a sleep even
    /// when the receiver rejoins the group during the same update.
    pub fn observe(
        &mut self,
        index: usize,
        pos: i32,
        generation: u64,
        inactive: Option<bool>,
        delta: f32,
    ) -> bool {
        if self.entries.get(index) != Some(&(pos, generation)) {
            return false;
        }
        match inactive {
            Some(true) => {
                let clock = self.idle.entry(pos).or_default();
                *clock += delta;
                if *clock >= 60. {
                    self.suspend(pos, generation);
                }
            }
            Some(false) => {
                self.idle.remove(&pos);
            }
            None => {}
        }
        true
    }

    /// Cover bulk loads and changes made outside normal placement, such
    /// as a host switching maps. Map chunks use row-major order.
    pub fn reconcile(
        &mut self,
        live: &std::collections::HashMap<i32, (u64, i16)>,
    ) -> &[(i32, u64)] {
        self.initialized = true;
        self.sleeping
            .retain(|pos, age| live.get(pos).is_some_and(|(live_age, _)| live_age == age));
        let mut i = 0;
        while i < self.entries.len() {
            let (pos, generation) = self.entries[i];
            if live.get(&pos).is_some_and(|&(age, _)| age == generation) {
                i += 1;
            } else {
                self.retire(pos, generation);
            }
        }
        if self.entries.len() + self.sleeping.len() < live.len() {
            let mut new: Vec<_> = live
                .iter()
                .filter(|(pos, _)| {
                    !self.slots.contains_key(pos) && !self.sleeping.contains_key(pos)
                })
                .map(|(&pos, &(age, _))| (pos, age))
                .collect();
            new.sort_unstable_by_key(|&(p, age)| (age, p & 0xffff, p >> 16));
            for (pos, age) in new {
                self.placed(pos, age);
            }
        }
        &self.entries
    }
}
