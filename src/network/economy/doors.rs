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

pub(crate) fn update(world: &DynamicWorld, out: &dyn FrameEmit, tile: &DynamicTile) -> bool {
    let now = *world.game_state.simulation_time.read();
    let last = tile.production_progress;
    // A disabled door keeps the previous poll time. The next successful
    // scan resets it to the current time and discards the excess.
    if !tile.enabled || (now >= last && now - last < AUTO_DOOR.period) {
        return false;
    }
    let pos = tile.position;
    let open = occupied(world, pos, tile.team);
    {
        let Some(mut live) = world
            .tiles
            .get_mut(&pos)
            .filter(|t| t.identity() == tile.identity() && t.team == tile.team)
        else {
            return false;
        };
        live.production_progress = now;
        if live.door_open == open {
            return false;
        }
        live.door_open = open;
    }
    crate::network::buildings::placement::repack_door(world, pos, AUTO_DOOR.block, open);
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    if let Ok(frame) = encode_auto_door_toggle_frame(pos, open) {
        out.broadcast(frame);
    }
    true
}

#[cfg(test)]
pub(crate) fn advance(world: &DynamicWorld, out: &dyn FrameEmit) -> bool {
    crate::network::buildings::activity::advance(
        world,
        0.,
        |block| block == AUTO_DOOR.block,
        |tile| update(world, out, &tile),
    )
}

#[cfg(test)]
mod tests;
