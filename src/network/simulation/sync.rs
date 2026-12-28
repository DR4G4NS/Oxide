//! The headless server checks elapsed wall time once per application
//! update. Entity replication, block snapshots and damage notifications
//! continue during manual pause and while waiting for players in PvP.
use super::*;
use crate::network::{
    outbound::FrameEmit,
    wire::{snapshots, MAX_SNAPSHOT_SIZE},
    world::{core_team_at_position, team_core_snapshot},
};
use std::sync::Weak;
use tokio::time::Instant;

#[derive(Default)]
struct Times {
    states: Option<u128>,
    blocks: Option<u128>,
    damage: Option<u128>,
}

#[derive(PartialEq, Debug)]
struct Due {
    states: bool,
    blocks: bool,
    damage: bool,
}

impl Times {
    fn poll(&mut self, now: u128, millis: i32, occupied: bool, damaged: bool) -> Due {
        let tick = |last: &mut Option<u128>, wait| {
            if last.is_none_or(|t| now.saturating_sub(t) >= wait) {
                *last = Some(now);
                true
            } else {
                false
            }
        };
        // Timekeeper uses a strict comparison. NetServer's state check
        // includes equality and advances even without connected players.
        Due {
            states: tick(&mut self.states, millis.max(0) as u128) && occupied,
            blocks: occupied && tick(&mut self.blocks, BLOCK_SNAPSHOT_INTERVAL.as_millis() + 1),
            damage: occupied
                && damaged
                && tick(&mut self.damage, HEALTH_SYNC_INTERVAL.as_millis() + 1),
        }
    }
}

pub(super) struct Sync {
    start: Instant,
    timers: Times,
    world: Weak<DynamicWorld>,
    pub damage: HashMap<i32, f32>,
}

impl Sync {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            timers: Times::default(),
            world: Weak::new(),
            damage: HashMap::new(),
        }
    }

    pub fn select(&mut self, world: &Arc<DynamicWorld>) {
        if !std::ptr::eq(self.world.as_ptr(), Arc::as_ptr(world)) {
            self.world = Arc::downgrade(world);
            self.damage.clear();
        }
    }

    pub fn send(
        &mut self,
        world: &Arc<DynamicWorld>,
        out: &dyn FrameEmit,
        clock: &snapshots::Clock,
        interval: i32,
        supply: Option<HashMap<i32, f32>>,
    ) {
        let now = Instant::now();
        let due = self.timers.poll(
            now.duration_since(self.start).as_millis(),
            interval,
            !world.player_sessions.is_empty(),
            !self.damage.is_empty(),
        );
        if due.states {
            if let Err(error) = clock.publish(world, now) {
                warn!("Could not encode entity snapshots: {error}");
            }
        }
        if due.blocks {
            if let Err(error) = snapshots::periodic_blocks(world, out, supply) {
                warn!("Could not encode block snapshots: {error}");
            }
        }
        if due.damage {
            send_health(world, out, &mut self.damage);
        }
    }
}

/// NetServer queues positions. A building may have healed, changed or
/// disappeared between the impact and the half-second network poll.
fn current_health(w: &DynamicWorld, pos: i32) -> Option<f32> {
    if let Some(team) = core_team_at_position(w, pos) {
        return team_core_snapshot(w, team)
            .into_iter()
            .find(|core| core.position == pos)
            .map(|core| core.health);
    }
    if let Some(tile) = dynamic_at(w, pos) {
        return (tile.block != 0).then(|| dynamic_tile_health(&tile));
    }
    base_building_at(w, pos).map(|building| building.health)
}

fn send_health(w: &DynamicWorld, out: &dyn FrameEmit, pending: &mut HashMap<i32, f32>) {
    let mut updates = take_coalesced_build_health(pending);
    updates.retain_mut(|(pos, hp)| {
        if let Some(current) = current_health(w, *pos) {
            *hp = current;
            true
        } else {
            false
        }
    });
    for part in updates.chunks(MAX_SNAPSHOT_SIZE / 8) {
        match encode_build_health_update_frame(part) {
            Ok(frame) => out.broadcast(frame),
            Err(error) => warn!("Could not encode building health: {error}"),
        }
    }
}

#[cfg(test)]
mod tests;
