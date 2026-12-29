//! Automatic doors scan the team's ground bodies using the simulation clock.
//! The trigger rectangle intersects their full hitboxes, including corners.
use crate::{
    game::{
        building::AUTO_DOOR,
        content::{block_size, unit_movement},
    },
    network::{
        buildings::construction::building_world_center,
        outbound::FrameEmit,
        units::unit_is_grounded,
        wire::encode::encode_auto_door_toggle_frame,
        world::{DynamicTile, DynamicWorld},
    },
    state::game_state::GameState,
};
use std::sync::atomic::Ordering;

pub(crate) fn initialize(t: &mut DynamicTile, game: &GameState) {
    if t.block == AUTO_DOOR.block {
        // AutoDoorBuild draws a start offset, then Building.create
        // replaces the Interval. Later constructors still observe the draw.
        game.extras.destruction.lock().rand.next_float();
        t.production_progress = 0.;
    }
}

fn occupied(world: &DynamicWorld, pos: i32, team: u8) -> bool {
    let (x, y) = building_world_center(pos, AUTO_DOOR.block);
    let side = f32::from(block_size(AUTO_DOOR.block)) * 8.0 + 2.0 * AUTO_DOOR.margin;
    let left = x - side * 0.5;
    let bottom = y - side * 0.5;
    // Pilots keep their standard unit in the group. Core ships are airborne.
    world.enemies.iter().any(|u| {
        if u.team != team
            || !unit_is_grounded(u.elevation)
            || unit_movement(u.unit_type).allow_leg_step
        {
            return false;
        }
        let size = u.hit_size();
        let ux = u.x - size * 0.5;
        let uy = u.y - size * 0.5;
        left < ux + size && left + side > ux && bottom < uy + size && bottom + side > uy
    })
}

pub(crate) fn advance(world: &DynamicWorld, out: &dyn FrameEmit) -> bool {
    let mut doors: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == AUTO_DOOR.block)
        .map(|t| (t.generation, t.position))
        .collect();
    if doors.len() > 1 {
        let group = world.game_state.extras.buildings.lock();
        doors.sort_unstable_by_key(|&(g, k)| (group.slot(k, g).unwrap_or(usize::MAX), g, k));
    }
    let now = *world.game_state.simulation_time.read();
    let mut changed = false;
    for (generation, pos) in doors {
        let team = {
            let Some(mut t) = world
                .tiles
                .get_mut(&pos)
                .filter(|t| t.block == AUTO_DOOR.block && t.generation == generation)
            else {
                continue;
            };
            // Interval.get uses the elapsed clock even when updates were
            // disabled. A successful poll discards any excess time.
            let last = t.production_progress;
            if !t.enabled || (now >= last && now - last < AUTO_DOOR.period) {
                continue;
            }
            t.production_progress = now;
            t.team
        };
        let open = occupied(world, pos, team);
        {
            let Some(mut t) = world.tiles.get_mut(&pos).filter(|t| {
                t.block == AUTO_DOOR.block && t.generation == generation && t.team == team
            }) else {
                continue;
            };
            if t.door_open == open {
                continue;
            }
            t.door_open = open;
        }
        crate::network::buildings::placement::repack_door(world, pos, AUTO_DOOR.block, open);
        world.navigation_revision.fetch_add(1, Ordering::Relaxed);
        if let Ok(frame) = encode_auto_door_toggle_frame(pos, open) {
            out.broadcast(frame);
        }
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests;
