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
    removed: bool,
}

impl Slot {
    /// A direct hit creates its fragments while the parent still belongs
    /// to the group. Despawn callbacks run after the parent leaves it.
    pub fn removing(&mut self, world: &DynamicWorld) {
        self.before_removal = Some(world.next_projectile_id.load(Ordering::Relaxed));
    }

    /// During flight only the current slot can be retired. Shield and
    /// point-defense interceptions happen outside these two passes.
    pub fn remove(&mut self, world: &DynamicWorld) {
        world.projectiles.remove(&self.id);
        self.removed = true;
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
                    removed: false,
                })
                .collect(),
            cursor: 0,
            next_id: world.next_projectile_id.load(Ordering::Relaxed),
            colliding: false,
        }
    }

    pub fn next(&mut self, world: &DynamicWorld) -> Option<&mut Slot> {
        if self.cursor > 0 && self.slots[self.cursor - 1].removed {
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
                    removed: false,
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

#[test]
fn removal_swaps_the_last_live_child_before_appending_despawn_shots() {
    use super::tests::{lightning_test_projectile, test_world};
    for hit in [false, true] {
        let (world, _) = test_world();
        let add = |id| {
            world
                .projectiles
                .insert(id, lightning_test_projectile(id, 6, 0.));
            world.next_projectile_id.store(id + 1, Ordering::Relaxed);
        };
        add(1);
        add(2);
        let mut group = Group::begin(&world);
        let slot = group.next(&world).unwrap();
        assert_eq!(slot.id, 1);
        add(3);
        if hit {
            slot.removing(&world);
        }
        add(4);
        slot.remove(&world);
        let mut order = vec![];
        while let Some(slot) = group.next(&world) {
            order.push(slot.id);
        }
        assert_eq!(order, if hit { [3, 2, 4] } else { [2, 3, 4] });
        group.collide();
        while let Some(slot) = group.next(&world) {
            if slot.id == 2 {
                slot.remove(&world);
            }
        }
        group.finish(&world);
        let final_order = world.game_state.extras.projectile_order.lock().clone();
        assert_eq!(final_order, if hit { [3, 4] } else { [4, 3] });
        assert_eq!(Group::ordered(&world, final_order.clone()), final_order);
    }
}
