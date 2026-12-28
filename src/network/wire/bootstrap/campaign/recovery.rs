//! The old launch point is recorded by the campaign, independently of the
//! core locations in a replacement preset. Reuse it only on the same map
//! dimensions and preset. A different map must never inherit old plans.
use super::{preset, ruins_world, team_core_snapshot, Campaign, DynamicWorld, Result};
use crate::network::{
    buildings::construction::{block_footprint, replacement},
    economy::items_for_team_mut,
};

pub(super) enum Source<'a> {
    Hosted(&'a DynamicWorld),
    Archived(Box<DynamicWorld>),
}

impl Source<'_> {
    pub(super) fn world(&self) -> &DynamicWorld {
        match self {
            Self::Hosted(old) => old,
            Self::Archived(old) => old,
        }
    }
}

pub(super) fn prepare<'a>(
    old: &'a DynamicWorld,
    fresh: &DynamicWorld,
    progress: &Campaign,
    id: &str,
    team: u8,
    hosted: bool,
) -> Result<Option<Source<'a>>> {
    let Some(base) = progress
        .bases
        .get(id)
        .filter(|b| !b.has_core && b.losses > 0)
    else {
        return Ok(None);
    };
    let Some(origin) = base
        .origin
        .as_ref()
        .filter(|o| o.core != 0 && o.preset.as_deref() == preset(id).map(|p| p.name))
    else {
        return Ok(None);
    };
    if block_footprint(fresh, origin.core, 339).is_none() {
        return Ok(None);
    }
    let source = if hosted {
        Source::Hosted(old)
    } else {
        Source::Archived(Box::new(ruins_world(fresh, id, base)?))
    };
    let previous = source.world();
    if (fresh.width, fresh.height) != (previous.width, previous.height) {
        return Ok(None);
    }
    let cores = team_core_snapshot(fresh, team);
    if preset(id).is_none() {
        // Numbered sectors get their core from the procedural layout.
        return Ok(cores
            .first()
            .filter(|c| c.position == origin.core)
            .map(|_| source));
    }
    if cores.len() != 1 || cores[0].position != origin.core {
        // FileMapGenerator handles the override before a paid launch places
        // its selected design. No economic or defeat events escape bootstrap.
        let stock = items_for_team_mut(fresh, team).clone();
        for core in cores {
            replacement::set_block(fresh, core.position, 0, 0, 0);
        }
        replacement::set_block(fresh, origin.core, 339, team, 0);
        *items_for_team_mut(fresh, team) = stock;
        fresh
            .game_state
            .extras
            .destruction
            .lock()
            .lost_cores
            .retain(|loss| loss.team != team);
    }
    Ok(Some(source))
}
