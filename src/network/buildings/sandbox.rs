//! Server-authoritative behaviour for sandbox source/void blocks.
//!
//! Desktop clients run building updates locally between block snapshots.  If
//! the server omits a source, downstream factories appear to work for six
//! seconds and are then rolled back by the next authoritative snapshot.  This
//! system owns source production so prediction and authority advance together.

use crate::network::buildings::config::selected_item;
use crate::network::world::{DynamicTile, DynamicWorld};

pub(crate) const ITEM_SOURCE_BLOCK: i16 = 412;
const ITEM_SOURCE_INTERVAL: f32 = 60.0 / 100.0;

pub struct SandboxSystem;

impl SandboxSystem {
    /// Advances item sources. Liquid sources run as part of the liquid pass.
    /// Void behaviour lives at the item/liquid
    /// acceptance boundary because official voids discard synchronously. The
    /// item sink is an injected port: this domain never depends on the network
    /// listener that coordinates it.
    pub fn tick(
        world: &DynamicWorld,
        delta_ticks: f32,
        mut accept_item: impl FnMut(&DynamicWorld, i32, i16, Option<i32>) -> bool,
    ) -> bool {
        let delta_ticks = delta_ticks.max(0.0);
        let mut sources: Vec<DynamicTile> = world
            .tiles
            .iter()
            .filter(|t| !t.modifiers.editor_placed)
            .filter(|tile| tile.block == ITEM_SOURCE_BLOCK && tile.enabled)
            .map(|tile| tile.value().clone())
            .collect();
        let mut changed = false;

        sources.sort_unstable_by_key(|s| (s.generation, s.position));
        for mut source in sources {
            // Standalone callers run before the shared modifier pass.
            source.modifiers.update(delta_ticks);
            changed |= Self::advance(world, &source, delta_ticks, &mut accept_item);
        }
        changed
    }

    pub(crate) fn advance(
        world: &DynamicWorld,
        source: &DynamicTile,
        delta_ticks: f32,
        mut accept_item: impl FnMut(&DynamicWorld, i32, i16, Option<i32>) -> bool,
    ) -> bool {
        if !source.enabled {
            return false;
        }
        let Some(Some(item)) = selected_item(&source.config) else {
            return false;
        };
        let mut changed = false;
        let mut counter =
            source.transport_progress.max(0.0) + delta_ticks * source.modifiers.time_scale;
        // Repeated f32 subtraction differs from division at exact
        // boundaries (notably 3 ticks at 100 items per second).
        let mut attempts = 0i32;
        while counter >= ITEM_SOURCE_INTERVAL {
            let next = counter - ITEM_SOURCE_INTERVAL;
            if next == counter {
                // A malformed checkpoint cannot make the loop stall.
                counter = 0.;
                break;
            }
            attempts += 1;
            counter = next;
        }
        if attempts != 0 {
            crate::network::simulation::campaign::produced(world, source.team, 0, item, attempts);
        }
        let targets = super::router::neighbors(world, source);
        let mut dump = usize::try_from(source.unloader_offset.max(0)).unwrap_or(0);
        if !targets.is_empty() {
            dump %= targets.len();
            for _ in 0..attempts {
                let start = dump;
                for offset in 0..targets.len() {
                    let index = (start + offset) % targets.len();
                    dump = (dump + 1) % targets.len();
                    if accept_item(world, targets[index].0, item, Some(source.position)) {
                        break;
                    }
                }
            }
        }

        if let Some(mut live) = world.tiles.get_mut(&source.position) {
            let new_dump = i16::try_from(dump).unwrap_or(0);
            changed |= (live.transport_progress - counter).abs() > f32::EPSILON
                || live.unloader_offset != new_dump;
            live.transport_progress = counter;
            live.unloader_offset = new_dump;
            // ItemSource sets one transient item around dump(), then
            // clears it. It therefore serializes an empty ItemModule.
            live.inventory.clear();
            live.stored_item = -1;
            live.stored_amount = 0;
        }
        changed
    }
}
