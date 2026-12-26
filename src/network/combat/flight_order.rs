//! Bullet update and collision iterate the same unordered entity group.
//! Removing a body moves the tail into the vacant slot. This changes which
//! impact consumes the next random sample and can move a fire by a full tile.
use crate::network::world::DynamicWorld;
use std::collections::HashSet;
use std::sync::atomic::Ordering;

type Point = (f32, f32);

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub id: i32,
    pub from: Option<Point>,
}

pub(super) struct Group {
    slots: Vec<Slot>,
    cursor: usize,
    next_id: i32,
    colliding: bool,
}

impl Group {
    pub fn begin(world: &DynamicWorld) -> Self {
        let mut ids = std::mem::take(&mut *world.game_state.extras.projectile_order.lock());
        // Shield and defense updates can remove projectiles between passes.
        let mut i = 0;
        while i < ids.len() {
            if world.projectiles.contains_key(&ids[i]) {
                i += 1;
            } else {
                ids.swap_remove(i);
            }
        }
        if ids.len() != world.projectiles.len() {
            let known: HashSet<_> = ids.iter().copied().collect();
            let first = ids.len();
            ids.extend(
                world
                    .projectiles
                    .iter()
                    .map(|p| *p.key())
                    .filter(|id| !known.contains(id)),
            );
            ids[first..].sort_unstable();
        }
        Self {
            slots: ids.into_iter().map(|id| Slot { id, from: None }).collect(),
            cursor: 0,
            next_id: world.next_projectile_id.load(Ordering::Relaxed),
            colliding: false,
        }
    }

    pub fn next(&mut self, world: &DynamicWorld) -> Option<&mut Slot> {
        if self.cursor > 0
            && !world
                .projectiles
                .contains_key(&self.slots[self.cursor - 1].id)
        {
            self.cursor -= 1;
            self.slots.swap_remove(self.cursor);
        }
        // Fragments, interval rounds and lightning can join the same pass.
        let end = world.next_projectile_id.load(Ordering::Relaxed);
        for id in self.next_id..end {
            if let Some(p) = world.projectiles.get(&id) {
                let from = if self.colliding {
                    p.motion.map(|m| (m.x, m.y))
                } else {
                    None
                };
                self.slots.push(Slot { id, from });
            }
        }
        self.next_id = end;
        let entry = self.slots.get_mut(self.cursor)?;
        self.cursor += 1;
        Some(entry)
    }

    pub fn collide(&mut self) {
        self.cursor = 0;
        self.colliding = true;
    }

    pub fn finish(self, world: &DynamicWorld) {
        *world.game_state.extras.projectile_order.lock() =
            self.slots.into_iter().map(|s| s.id).collect();
    }
}
