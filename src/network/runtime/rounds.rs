//! The host owns the sockets and the real-time reload deadline. A game
//! without a next map closes instead of displaying a countdown.
use crate::{
    network::{
        outbound::FrameEmit,
        packets::KickReason,
        session,
        simulation::outcome::{self, Rotation},
        wire::{bootstrap::host_map, calls::encode_update_game_over_frame},
        world::{PendingConnection, WorldStore},
    },
    state::administration::Administration,
};
use dashmap::DashMap;
use std::{sync::atomic::Ordering, time::Instant};

pub(super) async fn wait_for_rotation(rotation: &Option<Rotation>) {
    match rotation {
        Some(task) => tokio::time::sleep_until(task.deadline.into()).await,
        None => std::future::pending().await,
    }
}

pub(super) enum Action {
    Keep,
    Close,
}

/// Invoked between frames. A stale notification after a host or a mode
/// change must never consume a pending override on the new map.
pub(super) fn settle_hosted_round(
    store: &WorldStore,
    peers: &DashMap<i32, PendingConnection>,
    admin: &Administration,
    pending: &mut Option<Rotation>,
) -> Action {
    let _boundary = store.transition.lock();
    *pending = None;
    let world = store.load();
    let state = &world.game_state;
    if !state.is_hosting.load(Ordering::Acquire) || !state.game_over.load(Ordering::Acquire) {
        return Action::Keep;
    }
    let Some(winner) = *world.strategy.winner.lock() else {
        return Action::Keep;
    };
    let Some(next) = Rotation::select(&world, admin, Instant::now()) else {
        session::close_match(&world, peers, admin, KickReason::Gameover);
        return Action::Close;
    };
    outcome::announce(&world, peers, next.map.as_deref(), admin.round_wait_ticks());
    if let Ok(frame) = encode_update_game_over_frame(winner) {
        peers.broadcast_critical(frame);
    }
    if next.map.is_some() {
        *pending = Some(next);
    }
    Action::Keep
}

pub(super) fn load_scheduled_round(
    store: &WorldStore,
    peers: &DashMap<i32, PendingConnection>,
    admin: &Administration,
    pending: &mut Option<Rotation>,
) -> Action {
    let _boundary = store.transition.lock();
    let Some(mut task) = pending.take() else {
        return Action::Keep;
    };
    let world = store.load();
    let state = &world.game_state;
    if !state.is_hosting.load(Ordering::Acquire)
        || !state.game_over.load(Ordering::Acquire)
        || state.host_map_events.load(Ordering::Acquire) != task.round
    {
        return Action::Keep;
    }
    let Some(map) = task.take_due(Instant::now()) else {
        *pending = Some(task);
        return Action::Keep;
    };
    let mode = format!("{:?}", *state.mode.read()).to_lowercase();
    if let Err(err) = host_map(store, peers, &map, &mode, Some(admin)) {
        tracing::warn!("Could not rotate to map '{}': {}", map, err);
        session::stop_hosting(&world, peers, admin);
        return Action::Close;
    }
    Action::Keep
}
