//! Restore a committed slot without changing the live world on error.
use super::save_slot_path;
use crate::network::{
    outbound::broadcast,
    protocol::KICK_PACKET_ID,
    simulation::campaign,
    wire::{
        bootstrap::{checkpoint, resume_match},
        encode::frame_generated_packet,
        persistence::{autosave, encode_typeio_string},
    },
    world::{DynamicWorld, PendingConnection, WorldStore},
};
use crate::state::administration::Administration;
use dashmap::DashMap;
use std::io;
use tracing::{info, warn};

pub(super) enum Slot {
    Json(String),
    Native(String),
}

pub(super) fn automatic(world: &DynamicWorld) -> io::Result<Slot> {
    // An independent MSAV cannot replace the sector ledger. A campaign
    // continues to use the checkpoint, as do older installations.
    if !campaign::managed(world) {
        if let Some(file) = autosave::select(world.save_path())? {
            return Ok(Slot::Native(format!("auto/{file}")));
        }
    }
    Ok(Slot::Json("autosave1".to_owned()))
}

pub(super) fn restore_slot(
    source: Slot,
    store: &WorldStore,
    connections: &DashMap<i32, PendingConnection>,
    admin: &Administration,
) {
    let world = store.load();
    let base = world.save_path();
    match source {
        Slot::Native(slot) => {
            let path = if let Some(name) = slot.strip_prefix("auto/") {
                autosave::named(base, name)
            } else {
                save_slot_path(base, &slot).map(|path| path.with_extension("msav"))
            };
            let result = path
                .and_then(std::fs::read)
                .and_then(|save| resume_match(store, connections, save, &slot, Some(admin)));
            match result {
                Ok(status) => info!(
                    "Resumed .msav slot '{}' on '{}' for {} players",
                    slot, status.map_name, status.restreamed
                ),
                Err(err) => warn!("Could not load .msav slot '{}': {}", slot, err),
            }
        }
        Slot::Json(slot) => {
            let result = save_slot_path(base, &slot).and_then(|path| {
                checkpoint::slot(store, &path, admin)?;
                Ok(path)
            });
            match result {
                Ok(path) => {
                    info!("Loaded runtime world from {}", path.display());
                    if let Ok(payload) = encode_typeio_string(
                        "[accent]World loaded by console; reconnecting is required.",
                    ) {
                        if let Ok(frame) = frame_generated_packet(KICK_PACKET_ID, &payload, false) {
                            broadcast(connections, frame);
                        }
                    }
                }
                Err(err) => warn!("Could not load slot '{}': {}", slot, err),
            }
        }
    }
}
