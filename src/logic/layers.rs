//! Privileged map edits use the same terrain, building and ore registries
//! as unit movement, construction and save loading.
use super::{ops::TileLayer, WorldView};
use crate::{
    game::{block_names::block_name_from_id, content::block_navigation},
    network::{
        buildings::construction::{self, effective_block},
        combat::{floor_at_tile, overlay_at_tile},
        units::mining::update_ore_index,
        wire::calls,
    },
};
use std::sync::atomic::Ordering;

impl WorldView<'_> {
    pub fn setblock(&self, layer: TileLayer, block: i16, x: f64, y: f64, team: u8, rotation: f64) {
        let (x, y) = (x as i32, y as i32);
        let world = self.world;
        if !(0..world.width).contains(&x)
            || !(0..world.height).contains(&y)
            || block_name_from_id(block).is_none()
        {
            return;
        }
        let pos = (x << 16) | y;
        let properties = block_navigation(block);
        let extras = &world.game_state.extras;
        let call = match layer {
            TileLayer::Floor
                if properties.placeable_floor && floor_at_tile(world, x, y) != block =>
            {
                // Tile.setFloorNet(floor) uses the empty overlay. Changing to
                // the current floor is a no-op and preserves its ore.
                extras.floor_overrides.insert(pos, block);
                extras.overlay_overrides.insert(pos, 0);
                update_ore_index(world, &[pos], effective_block(world, pos));
                world.navigation_revision.fetch_add(1, Ordering::Relaxed);
                calls::encode_set_floor_frame(pos, block, 0)
            }
            TileLayer::Ore
                if (properties.overlay || block == 0) && overlay_at_tile(world, x, y) != block =>
            {
                extras.overlay_overrides.insert(pos, block);
                update_ore_index(world, &[pos], effective_block(world, pos));
                calls::encode_set_overlay_frame(pos, block)
            }
            TileLayer::Block if !properties.floor || block == 0 => {
                let rotation = (rotation as i32).clamp(0, 3) as u8;
                let Some(changes) =
                    construction::replacement::set_block(world, pos, block, team, rotation)
                else {
                    return;
                };
                if let Ok(frame) =
                    calls::encode_set_tile_frame(pos, block, team, i32::from(rotation))
                {
                    extras.queue_call(frame);
                }
                for (position, config) in changes.power_node_configs {
                    if let Ok(frame) =
                        crate::network::wire::encode_tile_config_broadcast(-1, position, &config)
                    {
                        extras.queue_call(frame);
                    }
                }
                world.persistence_dirty.store(true, Ordering::Relaxed);
                return;
            }
            _ => return,
        };
        if let Ok(frame) = call {
            extras.queue_call(frame);
        }
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
}
