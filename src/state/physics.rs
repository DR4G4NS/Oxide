use crate::engine::arc_rand::ArcRand;

/// The physics frame and its random streams are transient. Keep one
/// independent draw sequence in each layer for perfectly stacked bodies.
#[derive(Debug)]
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

#[derive(Debug, Default)]
pub(crate) struct Physics {
    pub layers: [Layer; 4],
    pub members: Vec<(i32, usize)>,
    pub pending: Vec<(i32, f32, f32)>,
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
}

/// Active building instances in Groups.build order. On removal the final
/// member takes the retiring building's slot, even across block families.
#[derive(Debug, Default)]
pub(crate) struct BuildingGroup {
    entries: Vec<(i32, u64)>,
    slots: std::collections::HashMap<i32, usize>,
    initialized: bool,
}

impl BuildingGroup {
    pub fn retire(&mut self, pos: i32, generation: u64) {
        let Some(index) = self.slot(pos, generation) else {
            return;
        };
        self.slots.remove(&pos);
        self.entries.swap_remove(index);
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

    /// Cover bulk loads and changes made outside normal placement, such
    /// as a host switching maps. Map chunks use row-major order.
    pub fn reconcile(
        &mut self,
        live: &std::collections::HashMap<i32, (u64, i16)>,
    ) -> &[(i32, u64)] {
        self.initialized = true;
        let mut i = 0;
        while i < self.entries.len() {
            let (pos, generation) = self.entries[i];
            if live.get(&pos).is_some_and(|&(age, _)| age == generation) {
                i += 1;
            } else {
                self.retire(pos, generation);
            }
        }
        if self.entries.len() < live.len() {
            let mut new: Vec<_> = live
                .iter()
                .filter(|(pos, _)| !self.slots.contains_key(pos))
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
