//! ArcNet uses an opaque random ID to bind UDP to a TCP connection.
//! Game entities have a separate lifetime and compact, increasing IDs.
//! A lease covers even a replaced connection until its task has exited.
use crate::network::{
    protocol::{initial_unit_for_connection, player_id_for_connection},
    world::DynamicWorld,
};
use parking_lot::Mutex;
use std::{collections::HashMap, sync::Arc};

// The first avatar starts above 2,000,000. Respawns start at 2,500,000.
const LAST: i32 = 499_999;

#[derive(Default)]
struct Live {
    next: i32,
    by_wire: HashMap<i32, i32>,
    by_slot: HashMap<i32, Slot>,
}

struct Slot {
    wire: i32,
    notice: Option<Vec<u8>>,
}

#[derive(Clone, Default)]
pub(crate) struct Registrations(Arc<Mutex<Live>>);

pub(crate) struct Lease {
    pub slot: i32,
    pub wire: i32,
    owner: Registrations,
}

impl Registrations {
    pub(crate) fn reserve(&self, world: &DynamicWorld) -> Option<Lease> {
        self.allocate(|id| {
            world.strategy.synced.occupied(id)
                || world.enemies.contains_key(&id)
                || world.players.contains_key(&id)
                || world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .visible_falls()
                    .any(|u| u.unit.id == id)
        })
    }

    fn allocate(&self, occupied: impl Fn(i32) -> bool) -> Option<Lease> {
        let mut live = self.0.lock();
        let slot = (0..LAST).find_map(|_| {
            live.next = live.next % LAST + 1;
            let id = live.next;
            (!live.by_slot.contains_key(&id)
                && !occupied(player_id_for_connection(id))
                && !occupied(initial_unit_for_connection(id)))
            .then_some(id)
        })?;
        let wire = loop {
            let id: i32 = rand::random();
            if !matches!(id, 0 | -1) && id != slot && !live.by_wire.contains_key(&id) {
                break id;
            }
        };
        live.by_wire.insert(wire, slot);
        live.by_slot.insert(slot, Slot { wire, notice: None });
        Some(Lease {
            slot,
            wire,
            owner: self.clone(),
        })
    }

    /// A transport may still be waiting for ConnectPacket when another
    /// world is prepared. Protect both of its identifiers until teardown.
    pub(crate) fn reserved_ids(&self) -> std::collections::HashSet<i32> {
        self.0
            .lock()
            .by_slot
            .keys()
            .flat_map(|&slot| {
                [
                    player_id_for_connection(slot),
                    initial_unit_for_connection(slot),
                ]
            })
            .collect()
    }

    /// Call only during the initial RegisterTCP write.
    pub(crate) fn wire_id(&self, slot: i32) -> Option<i32> {
        self.0.lock().by_slot.get(&slot).map(|entry| entry.wire)
    }

    /// A console expulsion carries one final reliable message. Keep it
    /// with the lease so the writer can skip the old snapshot queue.
    pub(crate) fn stage_notice(&self, slot: i32, frame: &[u8]) -> bool {
        let mut live = self.0.lock();
        let Some(entry) = live.by_slot.get_mut(&slot) else {
            return false;
        };
        entry.notice = Some(frame.to_vec());
        true
    }

    pub(crate) fn close_frames(&self, slot: i32, kick: Vec<u8>) -> Vec<u8> {
        let notice = self
            .0
            .lock()
            .by_slot
            .get_mut(&slot)
            .and_then(|entry| entry.notice.take());
        if let Some(mut frames) = notice {
            frames.extend_from_slice(&kick);
            frames
        } else {
            kick
        }
    }

    /// Keep the lease valid through the single synchronous endpoint bind.
    pub(crate) fn with_slot<R>(&self, wire: i32, action: impl FnOnce(i32) -> R) -> Option<R> {
        let live = self.0.lock();
        live.by_wire.get(&wire).copied().map(action)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut live = self.owner.0.lock();
        live.by_slot.remove(&self.slot);
        live.by_wire.remove(&self.wire);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_wrap_skips_imports_pending_users_and_replaced_connections() {
        let registry = Registrations::default();
        let first = registry.allocate(|_| false).unwrap();
        let wire = first.wire;
        assert_eq!(first.slot, 1);
        assert_eq!(registry.with_slot(wire, |id| id), Some(1));
        assert_eq!(registry.with_slot(1, |id| id), None);
        registry.0.lock().next = LAST - 1;
        let end = registry.allocate(|_| false).unwrap();
        assert_eq!(initial_unit_for_connection(end.slot), 2_499_999);
        let next = registry
            .allocate(|id| matches!(id, 1_000_002 | 2_000_003))
            .unwrap();
        assert_eq!(next.slot, 4);
        assert_eq!(registry.wire_id(1), Some(wire));
        drop(first);
        assert_eq!(registry.with_slot(wire, |id| id), None);
        registry.0.lock().next = LAST;
        let other = registry.allocate(|_| false).unwrap();
        assert_eq!(other.slot, 1);
        assert_eq!(registry.wire_id(1), Some(other.wire));
        drop((other, next, end));
        assert!(registry.0.lock().by_wire.is_empty());
        assert!(registry.0.lock().by_slot.is_empty());
    }
}
