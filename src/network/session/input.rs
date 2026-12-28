//! Socket reads and session-local player copies can outlive a frame, a
//! respawn or an entire match. Check both owners after acquiring the same
//! boundary used to publish a world and commit campaign commands.
use super::{DynamicWorld, SessionPlayer, WorldStore};
use std::sync::Arc;

pub(crate) fn lock_for_packet<'a>(
    store: &'a WorldStore,
    expected: &Arc<DynamicWorld>,
    player: Option<&mut SessionPlayer>,
    joined: bool,
) -> Option<parking_lot::ReentrantMutexGuard<'a, ()>> {
    let turn = store.transition.lock();
    if !Arc::ptr_eq(expected, &store.load()) {
        return None;
    }
    if let Some(local) = player {
        if joined {
            let matches = |p: &SessionPlayer| p.id == local.id && p.uuid == local.uuid;
            // A core respawn can change the unit ID while retaining the
            // connection. A replacement connection has a different player ID.
            let active = expected
                .player_sessions
                .get(&local.unit_id)
                .filter(|p| matches(p))
                .map(|p| p.value().clone())
                .or_else(|| {
                    expected
                        .player_sessions
                        .iter()
                        .find(|p| matches(p))
                        .map(|p| p.value().clone())
                })?;
            *local = active;
        } else {
            // ConnectPacket installed the body before sending the stream.
            // A UUID handoff may already have retired this pending owner.
            expected
                .players
                .get(&local.unit_id)
                .filter(|p| p.player_id == local.id && p.uuid == local.uuid)?;
        }
    }
    Some(turn)
}
