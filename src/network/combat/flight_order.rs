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
    before_removal: Option<i32>,
}

impl Slot {
    /// A direct hit creates its fragments while the parent still belongs
    /// to the group. Despawn callbacks run after the parent leaves it.
    pub fn removing(&mut self, world: &DynamicWorld) {
        self.before_removal = Some(world.next_projectile_id.load(Ordering::Relaxed));
    }
}

pub(super) struct Group {
    slots: Vec<Slot>,
    cursor: usize,
    next_id: i32,
    colliding: bool,
}

impl Group {
    pub fn begin(world: &DynamicWorld) -> Self {
        let previous = std::mem::take(&mut *world.game_state.extras.projectile_order.lock());
        let ids = Self::ordered(world, previous);
        Self::from_ids(world, ids)
    }

    /// Shields and point defense run outside the bullet pass. A new round
    /// may already be the group's last member when a shield intercepts one.
    /// Move that tail now, before the next hit or trail draws from the RNG.
    pub(super) fn intercept(
        world: &DynamicWorld,
        id: i32,
    ) -> Option<crate::network::world::Projectile> {
        let mut ids = world.game_state.extras.projectile_order.lock();
        if ids.len() != world.projectiles.len() {
            *ids = Self::ordered(world, std::mem::take(&mut ids));
        }
        let (_, shot) = world.projectiles.remove(&id)?;
        if let Some(i) = ids.iter().position(|&q| q == id) {
            ids.swap_remove(i);
        }
        Some(shot)
    }

    pub(super) fn ordered(world: &DynamicWorld, mut ids: Vec<i32>) -> Vec<i32> {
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
        ids
    }

    fn from_ids(world: &DynamicWorld, ids: Vec<i32>) -> Self {
        Self {
            slots: ids
                .into_iter()
                .map(|id| Slot {
                    id,
                    from: None,
                    before_removal: None,
                })
                .collect(),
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
            if let Some(limit) = self.slots[self.cursor].before_removal {
                self.append(world, limit);
            }
            self.slots.swap_remove(self.cursor);
        }
        self.append(world, world.next_projectile_id.load(Ordering::Relaxed));
        let entry = self.slots.get_mut(self.cursor)?;
        self.cursor += 1;
        Some(entry)
    }

    fn append(&mut self, world: &DynamicWorld, end: i32) {
        for id in self.next_id..end {
            if let Some(p) = world.projectiles.get(&id) {
                let from = if self.colliding {
                    p.motion.map(|m| (m.x, m.y))
                } else {
                    None
                };
                self.slots.push(Slot {
                    id,
                    from,
                    before_removal: None,
                });
            }
        }
        self.next_id = end;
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
