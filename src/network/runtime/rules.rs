//! Validate and encode the complete live assignment before committing it.
use crate::network::{outbound::FrameEmit, world::DynamicWorld};
use crate::state::administration::Administration;
use std::{
    io::{Error, ErrorKind},
    sync::atomic::Ordering,
};
use tracing::{info, warn};

pub(super) fn change(
    world: &DynamicWorld,
    admin: &Administration,
    out: &dyn FrameEmit,
    key: &str,
    value: Option<serde_json::Value>,
    patch_teams: bool,
) {
    if matches!(key, "sector" | "planet" | "researched")
        && crate::network::simulation::campaign::managed(world)
    {
        warn!("Campaign progress controls '{key}' while a sector is active");
        return;
    }
    // Encode first. An invalid rule or an oversized snapshot
    // must leave both the live world and the override file intact.
    let (frame, previous_area, next_area) = {
        let mut current = world.wave_rules.write();
        let mut next = current.clone();
        if let Some(value) = value.as_ref() {
            let result = if patch_teams {
                next.assign_teams(value, true)
            } else {
                next.set_global_rule(key, value)
            };
            if let Err(error) = result {
                warn!("Cannot change rule '{key}': {error}");
                return;
            }
        }
        let encoded = crate::network::wire::bootstrap::client_visible_rules_json(world, &next)
            .and_then(|json| {
                if json.len() > u16::MAX as usize {
                    return Err(Error::new(
                        ErrorKind::InvalidInput,
                        "rules exceed world UTF limit",
                    ));
                }
                crate::network::wire::encode_set_rules_frame(&json)
            });
        let frame = match encoded {
            Ok(frame) => frame,
            Err(error) => {
                warn!("Cannot broadcast rule '{key}': {error}");
                return;
            }
        };
        match value {
            Some(value) => {
                if let Err(error) = admin.store_override(key, value, patch_teams) {
                    warn!("Cannot store rule '{key}': {error}");
                    return;
                }
            }
            None => {
                // ServerControl.rules removes the global entry.
                // Its current value lasts until the next play.
                match admin.try_remove_override(key) {
                    Ok(true) => {}
                    Ok(false) => {
                        warn!("No global rule '{key}' to remove");
                        return;
                    }
                    Err(error) => {
                        warn!("Cannot remove rule '{key}': {error}");
                        return;
                    }
                }
            }
        }
        next.publish_settings(&world.game_state);
        if current.core_capture != next.core_capture
            || current.wave_team != next.wave_team
            || current.team_rules != next.team_rules
        {
            world.navigation_revision.fetch_add(1, Ordering::Relaxed);
        }
        let previous_area = crate::network::buildings::area::Area::from(&*current);
        let next_area = crate::network::buildings::area::Area::from(&next);
        *current = next;
        world.persistence_dirty.store(true, Ordering::Relaxed);
        (frame, previous_area, next_area)
    };
    crate::network::buildings::area::changed(world, previous_area, next_area);
    if key == "objectiveFlags" {
        crate::network::simulation::objectives::restore_flags(world, &[]);
    }
    out.broadcast_critical(frame);
    info!("Updated global rule '{key}'");
}
