//! Narrow outbound delivery port.
//!
//! Domain logic emits completed protocol frames through [`FrameEmit`]. It never
//! holds a connection registry or talks to sockets. The registry-backed
//! implementation lives here so `wire` does not depend on `listener`, and the
//! tick/session coordinators bind the sink after domain mutation.

#[cfg(test)]
pub(crate) mod capture;

use dashmap::DashMap;
use std::borrow::Cow;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tracing::warn;

use crate::network::protocol::packet_unreliable;
use crate::network::world::PendingConnection;

/// Domain-facing delivery sink. Adapter code implements this for the live
/// connection registry; tests use [`NOOP`].
pub trait FrameEmit {
    fn broadcast(&self, frame: Vec<u8>);
    /// Place/break RPCs that create or destroy a client `ConstructBlock`.
    /// Dropping them from a full TCP queue leaves the beam on a ghost with
    /// no fade-in; the default falls back to [`Self::broadcast`].
    fn broadcast_critical(&self, frame: Vec<u8>) {
        self.broadcast(frame);
    }
    fn enqueue_to(&self, connection_id: i32, frame: Vec<u8>, critical: bool) -> bool;
    /// One serialized call for a group of peers. A registered datagram
    /// route can use the borrowed bytes directly.
    fn send_to_group(&self, targets: &[i32], frame: &[u8]) {
        for &id in targets {
            self.enqueue_to(id, frame.to_vec(), false);
        }
    }
    fn for_each_connection(&self, visit: &mut dyn FnMut(i32));
    fn connection_ip(&self, connection_id: i32) -> String {
        let _ = connection_id;
        String::new()
    }
}

/// Test/helper sink that drops every frame.
pub struct NoopEmit;

pub const NOOP: NoopEmit = NoopEmit;

impl FrameEmit for NoopEmit {
    fn broadcast(&self, _frame: Vec<u8>) {}
    fn enqueue_to(&self, _connection_id: i32, _frame: Vec<u8>, _critical: bool) -> bool {
        true
    }
    fn for_each_connection(&self, _visit: &mut dyn FnMut(i32)) {}
}

impl FrameEmit for DashMap<i32, PendingConnection> {
    fn broadcast(&self, frame: Vec<u8>) {
        broadcast(self, frame);
    }
    fn broadcast_critical(&self, frame: Vec<u8>) {
        enqueue_broadcast_critical(self, frame);
    }
    fn enqueue_to(&self, connection_id: i32, frame: Vec<u8>, critical: bool) -> bool {
        self.get(&connection_id)
            .map(|connection| {
                enqueue_outbound_routed(connection.value(), frame, critical, critical)
            })
            .unwrap_or(false)
    }
    fn send_to_group(&self, targets: &[i32], frame: &[u8]) {
        for id in targets {
            if let Some(connection) = self.get(id) {
                enqueue_outbound_routed(&connection, frame, false, false);
            }
        }
    }
    fn for_each_connection(&self, visit: &mut dyn FnMut(i32)) {
        for entry in self.iter() {
            visit(*entry.key());
        }
    }
    fn connection_ip(&self, connection_id: i32) -> String {
        self.get(&connection_id)
            .map(|connection| connection.ip.to_string())
            .unwrap_or_default()
    }
}

impl FrameEmit for Arc<DashMap<i32, PendingConnection>> {
    fn broadcast(&self, frame: Vec<u8>) {
        self.as_ref().broadcast(frame);
    }
    fn broadcast_critical(&self, frame: Vec<u8>) {
        self.as_ref().broadcast_critical(frame);
    }
    fn enqueue_to(&self, connection_id: i32, frame: Vec<u8>, critical: bool) -> bool {
        self.as_ref().enqueue_to(connection_id, frame, critical)
    }
    fn send_to_group(&self, targets: &[i32], frame: &[u8]) {
        self.as_ref().send_to_group(targets, frame);
    }
    fn for_each_connection(&self, visit: &mut dyn FnMut(i32)) {
        self.as_ref().for_each_connection(visit);
    }
    fn connection_ip(&self, connection_id: i32) -> String {
        self.as_ref().connection_ip(connection_id)
    }
}

/// TCP-prefixed generated frames store the PacketSerializer body after the
/// u16 length. Framework keepalives and synthetic test frames do not match.
fn generated_tcp_body(frame: &[u8]) -> Option<&[u8]> {
    if frame.len() < 3 {
        return None;
    }
    let prefix = u16::from_be_bytes([frame[0], frame[1]]) as usize;
    if prefix.checked_add(2) != Some(frame.len()) {
        return None;
    }
    Some(&frame[2..])
}

/// The two length bytes belong to TCP only. Fall back to the original
/// framed bytes on a missing route or a failed datagram.
pub(crate) fn unreliable_body(frame: &[u8]) -> Option<&[u8]> {
    generated_tcp_body(frame).filter(|body| packet_unreliable(body[0]))
}

/// Only registered ArcNet peers receive game traffic. A TCP-only sink
/// has no registration phase. A failed UDP send falls back to TCP.
fn enqueue_outbound_routed<'a>(
    connection: &PendingConnection,
    frame: impl Into<Cow<'a, [u8]>>,
    critical: bool,
    force_tcp: bool,
) -> bool {
    let frame = frame.into();
    if let Some(socket) = &connection.udp_socket {
        let Some(endpoint) = *connection.udp_endpoint.read() else {
            return false;
        };
        if !force_tcp {
            if let Some(body) = unreliable_body(&frame) {
                if socket.send_to(body, endpoint).is_ok() {
                    return true;
                }
            }
        }
    }
    queue_tcp(connection, frame, critical)
}

pub(crate) fn queue_tcp<'a>(
    connection: &PendingConnection,
    frame: impl Into<Cow<'a, [u8]>>,
    critical: bool,
) -> bool {
    match connection.outbound.try_reserve() {
        Ok(slot) => {
            // Account for the frame before the writer can receive it.
            connection.outbound_queued.fetch_add(1, Ordering::Relaxed);
            slot.send(frame.into().into_owned());
            true
        }
        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
            connection.outbound_drops.fetch_add(1, Ordering::Relaxed);
            if critical {
                connection.critical_drops.fetch_add(1, Ordering::Relaxed);
                warn!(
                    "dropped critical outbound frame for {} (queue full, {} total drops)",
                    connection.ip,
                    connection.outbound_drops.load(Ordering::Relaxed)
                );
            }
            false
        }
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => false,
    }
}

pub(crate) fn broadcast(connections: &DashMap<i32, PendingConnection>, frame: Vec<u8>) {
    for connection in connections.iter() {
        enqueue_outbound_routed(connection.value(), frame.as_slice(), false, false);
    }
}

/// Reliable TCP, never dropped as a non-critical frame. BeginPlace and
/// ConstructFinish must arrive or the 159.7 client keeps the plan ghost.
pub(crate) fn enqueue_broadcast_critical(
    connections: &DashMap<i32, PendingConnection>,
    frame: Vec<u8>,
) {
    for connection in connections.iter() {
        enqueue_outbound_routed(connection.value(), frame.as_slice(), true, true);
    }
}

/// The generated forwarder excludes the calling connection only when
/// the client already performed the action locally. Player entity IDs
/// occupy a different namespace and can collide with another socket ID.
pub(crate) fn forward_call(
    connections: &DashMap<i32, PendingConnection>,
    sender: i32,
    frame: Vec<u8>,
) {
    use crate::network::protocol::{
        DELETE_PLANS_PACKET_ID, SET_PLAYER_TEAM_EDITOR_PACKET_ID, TILE_CONFIG_PACKET_ID,
        UNIT_CONTROL_PACKET_ID,
    };
    let Some(&kind) = generated_tcp_body(&frame).and_then(|body| body.first()) else {
        return;
    };
    let omit_sender = matches!(
        kind,
        DELETE_PLANS_PACKET_ID
            | SET_PLAYER_TEAM_EDITOR_PACKET_ID
            | TILE_CONFIG_PACKET_ID
            | UNIT_CONTROL_PACKET_ID
    );
    for entry in connections.iter() {
        if !omit_sender || *entry.key() != sender {
            enqueue_outbound_routed(entry.value(), frame.as_slice(), false, false);
        }
    }
}

pub(crate) fn enqueue_outbound(
    connection: &PendingConnection,
    frame: Vec<u8>,
    critical: bool,
) -> bool {
    enqueue_outbound_routed(connection, frame, critical, true)
}
