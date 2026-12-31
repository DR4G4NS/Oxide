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
    registered: usize,
}

struct Slot {
    wire: i32,
    notice: Option<Vec<u8>>,
    phase: Phase,
}

#[derive(PartialEq, Eq)]
enum Phase {
    Pending,
    Connected,
    Full,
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
        live.by_slot.insert(
            slot,
            Slot {
                wire,
                notice: None,
                phase: Phase::Pending,
            },
        );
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

    /// Arc promotes a TCP socket into the connection list only at
    /// RegisterUDP. Queue the acknowledgement while the lease is held.
    /// An unsuccessful queue reservation leaves the handshake retryable.
    pub(crate) fn confirm(&self, wire: i32, limit: u32, enqueue: impl FnOnce(i32, bool) -> bool) {
        let mut live = self.0.lock();
        let Some(&slot) = live.by_wire.get(&wire) else {
            return;
        };
        let full = capacity_reached(limit, live.registered);
        let Some(entry) = live.by_slot.get_mut(&slot) else {
            return;
        };
        if entry.phase != Phase::Pending || !enqueue(slot, full) {
            return;
        }
        if full {
            entry.phase = Phase::Full;
        } else {
            entry.phase = Phase::Connected;
            live.registered += 1;
        }
    }

    pub(crate) fn full(&self, slot: i32) -> bool {
        self.0
            .lock()
            .by_slot
            .get(&slot)
            .is_some_and(|entry| entry.phase == Phase::Full)
    }

    #[cfg(test)]
    pub(crate) fn with_slot<R>(&self, wire: i32, action: impl FnOnce(i32) -> R) -> Option<R> {
        let live = self.0.lock();
        live.by_wire.get(&wire).copied().map(action)
    }
}

pub(crate) fn capacity_reached(limit: u32, registered: usize) -> bool {
    limit > 0 && registered >= limit as usize
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut live = self.owner.0.lock();
        if live
            .by_slot
            .remove(&self.slot)
            .is_some_and(|entry| entry.phase == Phase::Connected)
        {
            live.registered -= 1;
        }
        live.by_wire.remove(&self.wire);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_counts_udp_registrations_and_closes_only_after_a_successful_ack() {
        let registry = Registrations::default();
        let reserve = || registry.allocate(|_| false).unwrap();
        let first_tcp = reserve();
        let first_udp = reserve();
        let retry = reserve();
        registry.confirm(first_udp.wire, 1, |slot, full| {
            assert_eq!(first_udp.slot, slot);
            assert!(!full);
            true
        });
        registry.confirm(first_udp.wire, 1, |_, _| panic!("duplicate confirmation"));
        registry.confirm(first_tcp.wire, 1, |_, full| {
            assert!(full);
            true
        });
        assert!(registry.full(first_tcp.slot));
        registry.confirm(retry.wire, 1, |_, full| {
            assert!(full);
            false
        });
        assert!(!registry.full(retry.slot));
        drop(first_udp);
        registry.confirm(first_tcp.wire, 0, |_, _| panic!("refusal cannot reopen"));
        registry.confirm(retry.wire, 1, |_, full| {
            assert!(!full);
            true
        });
        let open = reserve();
        registry.confirm(open.wire, 0, |_, full| {
            assert!(!full);
            true
        });
        assert_eq!(registry.0.lock().registered, 2);
        drop((retry, open, first_tcp));
        assert_eq!(registry.0.lock().registered, 0);
    }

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
