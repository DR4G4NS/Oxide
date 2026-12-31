//! Authoritative per-team core inventory capacity and deposits.
//!
//! Mindustry shares one item module across every core owned by a team. The
//! per-item capacity is the sum of all core capacities plus adjacent Serpulo
//! containers/vaults (`StorageBlock.coreMerge`). Direct stacks delivered
//! through linked storage can take this module over the HUD limit.

use crate::network::economy::{inventory::inventory_team, items_for_team_mut};
use crate::network::world::{team_core_snapshot, DynamicWorld, TeamCore};
use std::collections::HashSet;

pub(crate) mod delivery;
pub(crate) mod storage;

pub(crate) const ITEM_COUNT: usize = 22;

/// Logic.play: clear previous inventories and add the map loadout, capped
/// independently for each team's shared core storage.
pub(crate) fn initialize_loadout(world: &DynamicWorld) {
    let loadout = world.wave_rules.read().loadout.clone();
    let mut teams: Vec<u8> = world.cores.iter().map(|entry| *entry.key()).collect();
    teams.push(1); // legacy core-position worlds use the sharded inventory
    teams.sort_unstable();
    teams.dedup();
    world.game_state.extras.legacy_core_links.write().clear();
    world
        .game_state
        .extras
        .suppressed_core_effects
        .lock()
        .clear();
    world.game_state.team_items.clear();
    for team in teams {
        let capacity = core_item_capacity(world, team);
        let mut items = vec![0i32; ITEM_COUNT];
        for &(item, amount) in &loadout {
            if let Some(stored) = items.get_mut(item as usize) {
                *stored = stored.saturating_add(amount.max(0)).min(capacity);
            }
        }
        *items_for_team_mut(world, team) = items;
    }
}

/// Loading a saved match keeps its shared module. Starting a new round
/// on the same map instead distributes the Rules loadout in Logic.play.
/// Every core of a team serializes the same module, so restore it once.
pub(crate) fn restore_saved_modules(world: &DynamicWorld) {
    let primary = world
        .cores
        .iter()
        .map(|core| (*core.key(), core.position))
        .collect::<Vec<_>>();
    for (team, pos) in primary {
        let Some(inventory) = world.tiles.get(&pos).map(|t| t.inventory.clone()) else {
            continue;
        };
        // CoreBlock.onProximityUpdate leaves amounts untouched during
        // generation. Stock campaign maps can start above capacity.
        let mut amounts = vec![0; ITEM_COUNT];
        for (item, n) in inventory {
            if let Some(count) = amounts.get_mut(item as usize) {
                *count = n.max(0);
            }
        }
        *items_for_team_mut(world, team) = amounts;
    }
    // Linked stores serialize a copy of the same ItemModule. Keep only
    // the shared ledger live so a checkpoint cannot count or restore
    // obsolete local copies when the network later changes.
    let stores: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.inventory.is_empty() && (339..=348).contains(&t.block))
        .map(|t| t.value().clone())
        .collect();
    for store in stores {
        if crate::game::content::is_core(store.block)
            || crate::network::economy::storage_linked_to_core(world, &store)
        {
            if let Some(mut live) = world.tiles.get_mut(&store.position) {
                live.inventory.clear();
            }
        }
    }
}

pub(crate) fn core_block_capacity(block: i16) -> i32 {
    if crate::game::content::is_core(block) {
        crate::game::content::block_stats(block).item_capacity
    } else {
        0
    }
}

fn core_merge_storage_capacity(block: i16) -> i32 {
    let stats = crate::game::content::block_stats(block);
    if stats.core_merge {
        stats.item_capacity
    } else {
        0
    }
}

/// Check for a cardinal neighbour in the core square without materializing
/// every cell. An overlapping cell also has a neighbour in any square wider
/// than one tile. Old maps can still have that overlap during replacement.
pub(crate) fn touches_core(occupied: &[i32], core: &TeamCore) -> bool {
    let span = (i32::from(crate::game::content::block_size(core.block)) - 1).max(0);
    let left = (core.position >> 16) - span / 2;
    let bottom = i32::from(core.position as i16) - span / 2;
    occupied.iter().any(|&position| {
        let x = position >> 16;
        let y = i32::from(position as i16);
        let distance =
            (x - x.clamp(left, left + span)).abs() + (y - y.clamp(bottom, bottom + span)).abs();
        distance == 1 || distance == 0 && span > 0
    })
}

/// Loading can ask for capacity before the building index is published.
/// During a team transfer the owning team can already have changed while
/// the building is still indexed in its old layer. Select by position and
/// check actual ownership after releasing the tree.
fn adjacent_storage(world: &DynamicWorld, cores: &[TeamCore]) -> Option<Vec<(i32, usize)>> {
    let registry = world.strategy.target_sites.read();
    let sites = registry.as_ref()?;
    let mut positions = Vec::new();
    for (index, core) in cores.iter().enumerate() {
        let (x, y) = crate::network::buildings::construction::building_world_center(
            core.position,
            core.block,
        );
        let half = f32::from(crate::game::content::block_size(core.block)) * 4. + 8.;
        sites.visit_rect(
            [x - half, y - half, half * 2., half * 2.],
            |_| true,
            |pos| {
                if sites
                    .block(pos)
                    .is_some_and(|block| core_merge_storage_capacity(block) > 0)
                {
                    positions.push((pos, index));
                }
            },
        );
    }
    positions.sort_unstable();
    positions.dedup();
    Some(positions)
}

/// Maximum amount of each item shared by `team`'s cores.
pub(crate) fn core_item_capacity(world: &DynamicWorld, team: u8) -> i32 {
    capacity_for_owner(world, inventory_team(world, team))
}

/// ServerControl writes the shared module directly. This operation does not
/// mine or deposit items and must not advance production statistics.
pub(crate) fn fill_core_items(world: &DynamicWorld, team: u8) -> bool {
    let capacity = capacity_for_owner(world, team);
    if capacity == 0 {
        return false;
    }
    *crate::network::economy::inventory::items_for_owner_mut(world, team) =
        vec![capacity; ITEM_COUNT];
    true
}

pub(crate) fn capacity_for_owner(world: &DynamicWorld, team: u8) -> i32 {
    let mut cores = team_core_snapshot(world, team);
    // Legacy/custom worlds may expose only `core_position`; preserve that
    // compatibility as a sharded core instead of turning every deposit into
    // a rejection. Prefer the actual tile/base block when it is available.
    if cores.is_empty() && team == 1 && *world.game_state.core_health.read() > 0. {
        let position = world.core_position;
        let x = (position >> 16) as i16 as i32;
        let y = position as i16 as i32;
        let base = if x >= 0 && y >= 0 && x < world.width && y < world.height {
            world.base_blocks[(y * world.width + x) as usize]
        } else {
            0
        };
        let block = world
            .tiles
            .get(&position)
            .map(|tile| tile.block)
            .filter(|block| core_block_capacity(*block) > 0)
            .or_else(|| (core_block_capacity(base) > 0).then_some(base))
            .unwrap_or(339);
        cores.push(TeamCore {
            position,
            block,
            health: *world.game_state.core_health.read(),
            max_health: world.core_max_health,
        });
    }
    if cores.is_empty() {
        return 0;
    }
    let mut capacity = cores.iter().fold(0i32, |total, core| {
        total.saturating_add(core_block_capacity(core.block))
    });
    // On a published map only storage within one cell of a core can
    // contribute. The same container may border two cores and appear in
    // both registries. Match the live tile before the base copy.
    if let Some(positions) = adjacent_storage(world, &cores) {
        // Keep each candidate paired with the nearby cores. Distant cores
        // cannot contribute, and a store touching two still counts once.
        for group in positions.chunk_by(|a, b| a.0 == b.0) {
            let pos = group[0].0;
            let extra = |owner: u8, block: i16, cells: &[i32]| {
                let space = core_merge_storage_capacity(block);
                (space > 0
                    && owner == team
                    && group.iter().any(|&(_, i)| touches_core(cells, &cores[i])))
                .then_some(space)
            };
            let live = world
                .tiles
                .get(&pos)
                .and_then(|t| extra(t.team, t.block, &t.occupied));
            let space = live.or_else(|| {
                world
                    .base_buildings
                    .get(&pos)
                    .and_then(|t| extra(t.team, t.block, &t.occupied))
            });
            capacity = capacity.saturating_add(space.unwrap_or(0));
        }
        return capacity.max(0);
    }
    let mut counted = HashSet::new();

    // Loaded map buildings are commonly represented in both registries.
    // Deduplicate by their origin before adding core-merge storage capacity.
    for tile in world.tiles.iter() {
        let extra = core_merge_storage_capacity(tile.block);
        if extra > 0
            && tile.team == team
            && cores.iter().any(|core| touches_core(&tile.occupied, core))
            && counted.insert(tile.position)
        {
            capacity = capacity.saturating_add(extra);
        }
    }
    for building in world.base_buildings.iter() {
        let extra = core_merge_storage_capacity(building.block);
        if extra > 0
            && building.team == team
            && cores
                .iter()
                .any(|core| touches_core(&building.occupied, core))
            && counted.insert(building.position)
        {
            capacity = capacity.saturating_add(extra);
        }
    }
    capacity.max(0)
}

/// Legacy producers and building refunds target the team's primary core.
pub(crate) fn deposit_core_items(world: &DynamicWorld, team: u8, item: i16, amount: i32) -> i32 {
    let owner = inventory_team(world, team);
    let position = team_core_snapshot(world, owner)
        .first()
        .map_or(world.core_position, |c| c.position);
    delivery::at_core(world, owner, position, item, amount, false)
}

/// Partial checkpoints overlay a different topology and need capacity
/// repair. Complete checkpoints also preserve imported over-capacity stock.
pub(crate) fn normalize_loaded_inventories(world: &DynamicWorld, complete: bool) -> bool {
    let mut teams: Vec<u8> = world
        .team_core_lists
        .iter()
        .map(|entry| *entry.key())
        .collect();
    teams.extend(world.cores.iter().map(|entry| *entry.key()));
    teams.extend(world.game_state.team_items.iter().map(|entry| *entry.key()));
    teams.push(1);
    teams.sort_unstable();
    teams.dedup();

    let mut changed = false;
    for team in teams {
        let capacity = core_item_capacity(world, team);
        if capacity <= 0 {
            continue;
        }
        let mut items = items_for_team_mut(world, team);
        if items.len() < ITEM_COUNT {
            items.resize(ITEM_COUNT, 0);
            changed = true;
        }
        for amount in items.iter_mut() {
            let repaired = (*amount).clamp(0, if complete { i32::MAX } else { capacity });
            changed |= repaired != *amount;
            *amount = repaired;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_core_capacities_match_v158() {
        assert_eq!(core_block_capacity(339), 4_000);
        assert_eq!(core_block_capacity(340), 9_000);
        assert_eq!(core_block_capacity(341), 13_000);
        assert_eq!(core_block_capacity(342), 2_000);
        assert_eq!(core_block_capacity(343), 3_000);
        assert_eq!(core_block_capacity(344), 4_000);
        assert_eq!(core_block_capacity(345), 0);
    }

    fn footprint(position: i32, block: i16) -> Vec<(i32, i32)> {
        let size = i32::from(crate::game::content::block_size(block)).max(1);
        let origin_x = (position >> 16) as i16 as i32;
        let origin_y = position as i16 as i32;
        let offset = -(size - 1) / 2;
        let mut result = Vec::with_capacity((size * size) as usize);
        for dy in 0..size {
            for dx in 0..size {
                result.push((origin_x + offset + dx, origin_y + offset + dy));
            }
        }
        result
    }

    #[test]
    fn core_contacts_match_cell_pairs_including_replacement_and_map_edges() {
        for block in [0, 339, 340, 341, 342, 343, 344] {
            for (cx, cy) in [(0i32, 0i32), (32767, 32767), (-32768, -32768), (-21, 39)] {
                let position = (cx << 16) | (cy & 65535);
                let core = TeamCore {
                    position,
                    block,
                    health: 1.,
                    max_health: 1.,
                };
                let cells = footprint(position, block);
                assert!(!touches_core(&[], &core));
                for dx in -7..=7 {
                    for dy in -7..=7 {
                        let x = i32::from((cx + dx) as i16);
                        let y = i32::from((cy + dy) as i16);
                        let test = (x << 16) | (y & 65535);
                        let expected = cells
                            .iter()
                            .any(|&(a, b)| (x - a).abs() + (y - b).abs() == 1);
                        assert_eq!(
                            touches_core(&[test], &core),
                            expected,
                            "{block} {cx} {cy} {x} {y}"
                        );
                        assert_eq!(touches_core(&[123456, test], &core), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn footprint_matches_even_and_odd_core_sizes() {
        let p = (20 << 16) | 30;
        let shard = footprint(p, 339);
        assert_eq!(shard.len(), 9);
        assert!(shard.contains(&(20, 30)));
        let foundation = footprint(p, 340);
        assert_eq!(foundation.len(), 16);
        assert!(foundation.contains(&(19, 29)));
        assert!(foundation.contains(&(22, 32)));
    }
}
