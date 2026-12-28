//! Liquids and puddle simulation. The economy facade re-exports these through
//! crate::network::economy::*.

use crate::network::buildings::construction::encode_begin_place_for_unit;
use crate::network::buildings::power as power_nodes;
use crate::network::buildings::snapshot::*;
use crate::network::wire::frame_generated_packet;
use crate::network::world::*;
use crate::state::game_state::GameState;
use dashmap::DashMap;

use super::*;

pub(crate) fn memory_capacity(block: i16) -> Option<usize> {
    let size = crate::game::logic_blocks::logic_stats(block).memory;
    (size > 0).then_some(size)
}

pub(crate) fn liquid_capacity(block: i16) -> Option<f32> {
    let stats = crate::game::content::block_stats(block);
    // The specialised consumer tables also carry these capacities.
    // A disagreement would give power, flow and sync different limits.
    let capacity = match block {
        REGEN_PROJECTOR_BLOCK => crate::game::building::REGEN.capacity,
        SHOCKWAVE_TOWER_BLOCK => crate::game::building::SHOCKWAVE.capacity,
        _ => stats.liquid_capacity,
    };
    debug_assert_eq!(capacity, stats.liquid_capacity);
    stats.has_liquids.then_some(capacity)
}

// Multi-output crafters own their liquid dumping; their input must never leak
// through the generic current-liquid transport path.
pub(crate) fn set_crafter_liquid(tile: &mut DynamicTile, liquid: i16, amount: f32) {
    if tile.stored_liquid >= 0
        && !tile
            .liquid_inventory
            .iter()
            .any(|(id, _)| *id == tile.stored_liquid)
    {
        tile.liquid_inventory
            .push((tile.stored_liquid, tile.liquid_amount));
    }
    if let Some(entry) = tile
        .liquid_inventory
        .iter_mut()
        .find(|(id, _)| *id == liquid)
    {
        entry.1 = amount.max(0.0);
    } else {
        tile.liquid_inventory.push((liquid, amount.max(0.0)));
    }
    let threshold = if matches!(tile.block, 335 | 336 | 382 | 383 | 389..=392 | 434) {
        0.0
    } else {
        0.000001
    };
    tile.liquid_inventory.retain(|(_, n)| *n > threshold);
    tile.stored_liquid = match tile.block {
        200 => 0,
        335 | 336 => 8,
        382 | 383 | 389..=392 | 434 => liquid,
        _ => 9,
    };
    tile.liquid_amount = tile
        .liquid_inventory
        .iter()
        .find(|(id, _)| *id == tile.stored_liquid)
        .map_or(0.0, |(_, n)| *n);
}

/// This pass only owns liquid transport blocks. Crafters and generators
/// dump their products in their own update. A tank on a consuming block
/// cannot by itself send its coolant or input back into a pipe.
pub(crate) fn liquid_can_output(block: i16, _liquid: i16) -> bool {
    is_conduit(block)
        || is_liquid_router(block)
        || is_liquid_bridge(block)
        || is_pump(block)
        || matches!(block, 409 | 414)
}

pub(crate) fn base_block_at(world: &DynamicWorld, position: i32) -> Option<i16> {
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    (x >= 0 && y >= 0 && x < world.width && y < world.height)
        .then(|| world.base_blocks[(y * world.width + x) as usize])
}

/// A floor can accept naval movement without supplying any pumpable liquid.
pub(crate) fn floor_liquid_drop(floor: i16) -> Option<(i16, f32)> {
    let stats = crate::game::content::block_stats(floor);
    (stats.liquid_multiplier > 0.0 && stats.liquid_drop >= 0)
        .then_some((stats.liquid_drop, stats.liquid_multiplier))
}

/// PumpBuild.onProximityUpdate (Pump.java:138-146): the pump's liquid comes
/// from the floor under its footprint; `amount` sums liquidMultiplier over
/// every covered tile with a pumpable floor (the LAST floor's liquid wins,
/// which equals the first for legal placements). Returns None on no liquid
/// floor, exactly like `canPump` rejecting the tile.
pub(crate) fn pump_floor_liquid(world: &DynamicWorld, tile: &DynamicTile) -> Option<(i16, f32)> {
    let mut liquid = None;
    let mut amount = 0.0;
    super::attributes::floors(world, tile, |floor| {
        if let Some((id, multiplier)) = floor_liquid_drop(floor) {
            liquid = Some(id);
            amount += multiplier;
        }
    });
    liquid.map(|id| (id, amount))
}

pub(crate) fn is_conduit(block: i16) -> bool {
    matches!(block, 286..=288 | 296)
}

pub(crate) fn is_liquid_router(block: i16) -> bool {
    matches!(block, 289 | 290 | 291 | 299 | 300 | 301)
}

pub(crate) fn is_liquid_junction(block: i16) -> bool {
    matches!(block, 292 | 297)
}

pub(crate) fn is_liquid_bridge(block: i16) -> bool {
    matches!(block, 293 | 294 | 298)
}

pub(crate) fn is_pump(block: i16) -> bool {
    crate::game::content::block_stats(block).pump_liquid != -1
        && crate::game::content::block_stats(block).has_liquids
}

pub(crate) fn aligned_direction(from: i32, to: i32) -> Option<u8> {
    let fx = (from >> 16) as i16 as i32;
    let fy = from as i16 as i32;
    let tx = (to >> 16) as i16 as i32;
    let ty = to as i16 as i32;
    if ty == fy && tx != fx {
        Some(if tx > fx { 0 } else { 2 })
    } else if tx == fx && ty != fy {
        Some(if ty > fy { 1 } else { 3 })
    } else {
        None
    }
}

/// Tile.absoluteRelativeTo uses the building centre, including the
/// half-cell displacement of even-sized blocks. Ties select the Y axis.
fn edge_direction(from: &DynamicTile, pos: i32) -> Option<u8> {
    let shift = i32::from(crate::game::content::block_size(from.block) % 2 == 0);
    let dx = 2 * ((pos >> 16) - (from.position >> 16)) - shift;
    let dy = 2 * (i32::from(pos as i16) - i32::from(from.position as i16)) - shift;
    if dx.abs() > dy.abs() {
        (dx.abs() >= 2).then_some(if dx > 0 { 0 } else { 2 })
    } else {
        (dy.abs() >= 2).then_some(if dy > 0 { 1 } else { 3 })
    }
}

/// Junctions forward along the incoming side. After the first hop
/// each junction lies on the same row or column, so the map extent is
/// a bound even for lines longer than the old sixteen-hop limit.
pub(crate) fn resolve_liquid_destination(
    world: &DynamicWorld,
    source: i32,
    mut target: i32,
) -> i32 {
    let mut direction = None;
    for _ in 0..world.width.max(world.height) {
        let Some(tile) = dynamic_at(world, target) else {
            return target;
        };
        if !is_liquid_junction(tile.block) || !tile.enabled {
            return tile.position;
        }
        if direction.is_none() {
            direction = dynamic_at(world, source)
                .and_then(|from| edge_direction(&from, tile.position))
                .or_else(|| aligned_direction(source, tile.position));
        }
        let Some(dir) = direction else {
            return tile.position;
        };
        target = offset_position(tile.position, dir);
    }
    target
}

pub(crate) fn same_liquid_amount(tile: &DynamicTile, liquid: i16) -> f32 {
    stored_liquid_amount(tile, liquid)
}

/// `BuildingComp.dumpLiquid` offer: `(fract - ofract) * capacity / scaling`.
pub(crate) fn dump_liquid_offer(
    source_amount: f32,
    source_cap: f32,
    dest_amount: f32,
    dest_cap: f32,
    scaling: f32,
) -> f32 {
    if source_cap <= 0.0 || dest_cap <= 0.0 || scaling <= 0.0 || source_amount <= 0.0001 {
        return 0.0;
    }
    let fract = source_amount / source_cap;
    let ofract = (dest_amount / dest_cap).clamp(0.0, 1.0);
    if ofract >= fract {
        return 0.0;
    }
    ((fract - ofract) * source_cap / scaling)
        .min(source_amount)
        .max(0.0)
}

/// `accept_liquid` without a known source (no conduit back-fill restriction).
pub(crate) fn accept_liquid(world: &DynamicWorld, position: i32, liquid: i16, amount: f32) -> f32 {
    accept_liquid_from(world, None, position, liquid, amount)
}

/// Normal conduits accept side and rear feeds and reject their outlet.
/// Armored conduits also restrict side feeds from non-transport blocks.
/// Without a known sender the direction test is skipped.
pub(crate) fn accept_liquid_from(
    world: &DynamicWorld,
    source: Option<i32>,
    position: i32,
    liquid: i16,
    amount: f32,
) -> f32 {
    let Some(receiver) = dynamic_at(world, position) else {
        return 0.0;
    };
    if receiver.block == 198 {
        return super::disposal::receive(world, &receiver, liquid, amount);
    }
    let target_key = receiver.position;
    // Conduit same-team gate (BuildingComp.moveLiquid, BuildingComp.java:
    // 949-953: `next.team == team` before any flow): read BEFORE taking the
    // target guard — dynamic_at iterates world.tiles and must never run while
    // a get_mut guard on the same map is alive (DashMap shard deadlock).
    if let Some(t) = dynamic_at(world, target_key).filter(|t| matches!(t.block, 293 | 294)) {
        if !t.enabled
            || source
                .is_some_and(|from| !crate::network::buildings::bridge::accepts(world, &t, from))
        {
            return 0.;
        }
    }
    let target_team = dynamic_at(world, target_key)
        .map(|tile| tile.team)
        .unwrap_or(255);
    if let Some(t) = dynamic_at(world, target_key).filter(|q| q.block == 298) {
        if !source.is_some_and(|p| crate::network::buildings::duct::accepts_liquid(world, &t, p)) {
            return 0.;
        }
    }
    if matches!(
        dynamic_at(world, target_key)
            .map(|tile| tile.block)
            .unwrap_or(0),
        286..=288 | 296 | 293 | 294
    ) {
        if let Some(source_pos) = source {
            let source_team = dynamic_at(world, source_pos)
                .map(|tile| tile.team)
                .unwrap_or(255);
            if source_team != target_team {
                return 0.0;
            }
        }
    }
    // Conduit.acceptLiquid wakes the building even if a subsequent
    // direction or contents check refuses the transfer.
    if let Some(age) = world
        .tiles
        .get(&target_key)
        .filter(|t| is_conduit(t.block))
        .map(|t| t.generation)
    {
        world
            .game_state
            .extras
            .buildings
            .lock()
            .wake(target_key, age);
    }
    // LiquidVoid.handleLiquid records flow statistics but stores no liquid.
    // Return the whole offer so the source removes it synchronously.
    if let Some(t) = dynamic_at(world, target_key).filter(|t| t.block == 415) {
        return if t.enabled { amount.max(0.0) } else { 0. };
    }
    // ArmoredConduitBuild.acceptLiquid (ArmoredConduit.java:21-28): an
    // armored conduit only accepts from another Conduit (286/287/288/296),
    // a DirectionLiquidBridge (298), a LiquidJunction (292/297), a building
    // aligned directly behind it (feeding forward), or a non-adjacent
    // source (`!source.proximity.contains(this)`; resolved bridge/junction
    // destinations). Note: LiquidBridge 293/294 are NOT transport family.
    // Read BEFORE taking the target guard — dynamic_at iterates world.tiles
    // and must never run while a get_mut guard on the same map is alive.
    if matches!(
        dynamic_at(world, target_key)
            .map(|tile| tile.block)
            .unwrap_or(0),
        288 | 296
    ) {
        if let Some(source_pos) = source {
            let from_transport = matches!(
                dynamic_at(world, source_pos)
                    .map(|tile| tile.block)
                    .unwrap_or(0),
                286..=288 | 292 | 296..=298
            );
            let rotation = dynamic_at(world, target_key)
                .map(|tile| tile.rotation)
                .unwrap_or(0);
            let sender = dynamic_at(world, source_pos);
            let behind =
                sender.as_ref().and_then(|s| edge_direction(s, target_key)) == Some(rotation);
            let adjacent = sender
                .as_ref()
                .is_some_and(|s| conveyor_facing_edge(s, target_key).is_some());
            if adjacent && !from_transport && !behind {
                return 0.0;
            }
        }
    }
    if let Some(t) = world
        .tiles
        .get(&target_key)
        .map(|b| b.clone())
        .filter(|b| matches!(b.block, 408 | 409))
    {
        if t.block == 409
            || t.stored_liquid != liquid && t.liquid_amount >= 0.2
            || source
                .and_then(|p| dynamic_at(world, p))
                .is_some_and(|s| s.block == 409)
        {
            return 0.;
        }
    }
    let approach = source.filter(|&p| p != target_key).and_then(|p| {
        dynamic_at(world, p)
            .and_then(|s| edge_direction(&s, target_key))
            .or_else(|| aligned_direction(p, target_key))
    });
    let Some(mut target) = world.tiles.get_mut(&target_key) else {
        return 0.0;
    };
    if is_liquid_junction(target.block) || target.block == 414 {
        return 0.0;
    }
    if crate::game::building::repair_station(target.block).is_some()
        || super::crafting::handles(target.block)
        || super::generators::handles(target.block)
        || super::drilling::handles(target.block)
        || matches!(
            target.block,
            193 | 194 | 209 | 249 | 252 | 281 | 393
                ..=395 | 434 | REGEN_PROJECTOR_BLOCK | SHOCKWAVE_TOWER_BLOCK
        )
    {
        return super::crafting::feed(&mut target, liquid, amount);
    }
    if is_pump(target.block) {
        return super::pumps::feed(&mut target, liquid, amount);
    }
    let Some(capacity) = liquid_capacity(target.block) else {
        return 0.0;
    };
    if let Some(spec) = crate::game::turrets::turret(target.block) {
        return crate::network::buildings::turret::deliver_liquid(
            &mut target,
            spec,
            liquid,
            amount,
        );
    }
    if matches!(target.block, 427 | 428) {
        let Some(s) = crate::game::building::pad(target.block).filter(|s| s.liquid == liquid)
        else {
            return 0.;
        };
        let current = stored_liquid_amount(&target, s.liquid);
        let accepted = amount.max(0.).min((capacity - current).max(0.));
        if accepted > 0. {
            crate::network::buildings::base::set_liquid(&mut target, s.liquid, current + accepted);
        }
        return accepted;
    }
    if let Some(recipe) = reconstructor_recipe(target.block) {
        if recipe.liquid_id != liquid || recipe.liquid_rate <= 0.0 {
            return 0.0;
        }
        let current = stored_liquid_amount(&target, liquid);
        let accepted = amount.max(0.0).min((capacity - current).max(0.0));
        if accepted > 0.0 {
            set_crafter_liquid(&mut target, liquid, current + accepted);
        }
        return accepted;
    }
    // A conduit rejects a sender on its outlet side, even when the
    // sender is a wide container or a distant bridge.
    if (is_conduit(target.block) || target.block == 298)
        && approach == Some((target.rotation + 2) % 4)
    {
        return 0.0;
    }
    // LiquidModule.add switches the current liquid but leaves residual
    // quantities in their original slots. Capacity applies per liquid.
    if is_conduit(target.block)
        || is_liquid_router(target.block)
        || is_liquid_bridge(target.block)
        || target.block == 408
    {
        if target.liquid_amount >= 0.2 && target.stored_liquid != liquid {
            return 0.0;
        }
        let current = if target.stored_liquid == liquid {
            target.liquid_amount
        } else {
            stored_liquid_amount(&target, liquid)
        };
        let accepted = amount.max(0.).min((capacity - current).max(0.));
        if accepted > 0. {
            crate::network::buildings::base::set_liquid(&mut target, liquid, current + accepted);
        }
        return accepted;
    }
    super::crafting::feed(&mut target, liquid, amount)
}

pub(crate) fn simulate_liquids(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let mut keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| liquid_capacity(tile.block).is_some())
        .map(|tile| *tile.key())
        .collect();
    keys.sort_unstable();
    let mut changed = false;
    for key in &keys {
        let Some(snapshot) = world.tiles.get(key).map(|tile| tile.clone()) else {
            continue;
        };
        if matches!(snapshot.block, 198 | 209) {
            changed |= super::disposal::update(
                world,
                &snapshot,
                delta_ticks,
                power.get(key).copied().unwrap_or(0.),
            );
        } else if is_pump(snapshot.block) {
            changed |= super::pumps::run(
                world,
                &snapshot,
                delta_ticks,
                power.get(key).copied().unwrap_or(1.),
            );
        }
    }
    for key in keys {
        let Some(mut snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        if !liquid_can_output(snapshot.block, snapshot.stored_liquid) {
            continue;
        }
        if snapshot.block == 298 {
            crate::network::buildings::duct::update_link(world, &snapshot);
        }
        let bridge = matches!(snapshot.block, 293 | 294);
        if bridge {
            changed |= crate::network::buildings::bridge::advance(
                world,
                snapshot,
                delta_ticks,
                power.get(&key).copied().unwrap_or(0.),
            );
            let Some(updated) = world.tiles.get(&key).map(|t| t.clone()) else {
                continue;
            };
            snapshot = updated;
            if !crate::network::buildings::bridge::can_flow(&snapshot, None) {
                continue;
            }
        }
        let pump = is_pump(snapshot.block);
        let stats = crate::game::content::block_stats(snapshot.block);
        if !snapshot.enabled && stats.no_update_disabled {
            continue;
        }
        let is_liquid_source = snapshot.block == 414;
        let (source_liquid, source_amount) = if is_liquid_source {
            let Some(liquid) =
                crate::network::buildings::config::selected_liquid(&snapshot.config).flatten()
            else {
                if let Some(mut live) = world
                    .tiles
                    .get_mut(&key)
                    .filter(|t| t.identity() == snapshot.identity())
                {
                    changed |= live.stored_liquid != -1 || !live.liquid_inventory.is_empty();
                    live.stored_liquid = -1;
                    live.liquid_amount = 0.;
                    live.liquid_inventory.clear();
                }
                continue;
            };
            (liquid, stats.liquid_capacity)
        } else if pump {
            super::pumps::current(world, &snapshot)
        } else {
            (snapshot.stored_liquid, snapshot.liquid_amount)
        };
        let conduit = is_conduit(snapshot.block);
        // Official cadence (A4, supersedes the A3 1 Hz reading):
        // Conduit$ConduitBuild.updateTile runs `moveLiquidForward` on every
        // update while `liquids.currentAmount() > 0.0001f &&
        // timer(timerFlow, 1)` (Conduit.java:249-255). Building.timer
        // delegates to arc.util.Interval, whose check compares game TICKS
        // (`Time.time - times[id] >= time`, Arc/arc-core Interval.java), so
        // interval 1 passes on EVERY update step regardless of delta size.
        // The flow itself has NO delta scaling: each simulate_liquids call
        // applies ONE discrete pressure step (+ leak), exactly like one
        // official updateTile call on a laggy frame with delta > 1.
        if source_amount <= if bridge { 0. } else { 0.0001 } {
            continue;
        }
        let bridge_range = if snapshot.block == 293 || snapshot.block == 298 {
            // reinforced-bridge-conduit range = 4 (Blocks.java:2434).
            Some(4)
        } else if snapshot.block == 294 {
            Some(12)
        } else {
            None
        };
        let bridge_link = bridge_range.and_then(|range| valid_bridge_link(world, &snapshot, range));
        let directional_liquid_bridge = snapshot.block == 298;
        let pressure_flow = conduit || directional_liquid_bridge || bridge_link.is_some();
        let targets: Vec<i32> = if let Some(link) = bridge_link {
            vec![link]
        } else if pressure_flow {
            vec![offset_position(snapshot.position, snapshot.rotation)]
        } else {
            // Proximity covers the complete perimeter, merging linked
            // cells that address the same neighbouring building.
            crate::network::buildings::router::neighbors(world, &snapshot)
                .into_iter()
                .map(|(p, _)| p)
                .collect()
        };
        let capacity = stats.liquid_capacity;
        if source_amount > 0.0001 && !pressure_flow {
            crate::network::simulation::campaign::produced(
                world,
                snapshot.team,
                4,
                source_liquid,
                1,
            );
        }
        let mut remaining_transfer = source_amount;
        for target in targets {
            if bridge && !crate::network::buildings::bridge::can_flow(&snapshot, Some(target)) {
                continue;
            }
            if remaining_transfer <= 0. {
                break;
            }
            let dest = resolve_liquid_destination(world, key, target);
            if snapshot.occupied.contains(&dest) {
                continue;
            }
            let Some(next) = dynamic_at(world, dest).filter(|t| t.team == snapshot.team) else {
                continue;
            };
            let Some(dest_cap) = liquid_capacity(next.block).filter(|&cap| cap > 0.) else {
                continue;
            };
            let dest_amount = same_liquid_amount(&next, source_liquid);
            let offered = if pressure_flow {
                let fraction = remaining_transfer / capacity * stats.liquid_pressure;
                let other = dest_amount / dest_cap;
                ((fraction - other).clamp(0., 1.) * capacity).min(remaining_transfer)
            } else {
                dump_liquid_offer(
                    remaining_transfer,
                    capacity,
                    dest_amount,
                    dest_cap,
                    if bridge { 1. } else { 2. },
                )
            }
            .min(dest_cap - dest_amount);
            if offered <= 0. {
                continue;
            }
            let accepted = accept_liquid_from(world, Some(key), dest, source_liquid, offered);
            if accepted > 0.0 {
                remaining_transfer -= accepted;
                if is_liquid_source {
                    changed = true;
                    continue;
                }
                if let Some(mut source) = world.tiles.get_mut(&key) {
                    if bridge {
                        crate::network::buildings::bridge::mark_flow(&mut source, accepted);
                    }
                    crate::network::buildings::base::set_liquid(
                        &mut source,
                        source_liquid,
                        remaining_transfer.max(0.),
                    );
                }
                changed = true;
            }
        }
        if is_liquid_source {
            // A snapshot request can arrive while the server is routing
            // the liquid. Publish only the final balance and preserve any
            // previous selection still stored in the module.
            if let Some(mut live) = world
                .tiles
                .get_mut(&key)
                .filter(|t| t.identity() == snapshot.identity())
            {
                changed |=
                    live.stored_liquid != source_liquid || live.liquid_amount != remaining_transfer;
                crate::network::buildings::base::set_liquid(
                    &mut live,
                    source_liquid,
                    remaining_transfer,
                );
            }
        }
        if conduit && snapshot.block != 288 {
            // Conduit.moveLiquidForward(leaks=true): when its front is an
            // in-map, non-solid tile without a liquid building, 2/3 of the
            // current contents becomes a puddle. PlatedConduit (288) is the
            // ArmoredConduit whose constructor sets leaks=false; reinforced
            // conduit (296) explicitly opts back into leaks=true.
            let front = offset_position(snapshot.position, snapshot.rotation);
            let empty_dynamic = dynamic_at(world, front).is_none_or(|tile| tile.block == 0);
            let empty_base = base_block_at(world, front) == Some(0);
            if empty_dynamic && empty_base {
                if let Some(mut source) = world.tiles.get_mut(&key) {
                    let leaked = source.liquid_amount.max(0.0) / 1.5;
                    if leaked > 0.0001 {
                        let liquid = source.stored_liquid;
                        let remaining = (source.liquid_amount - leaked).max(0.);
                        crate::network::buildings::base::set_liquid(&mut source, liquid, remaining);
                        drop(source);
                        // P1: the leaked liquid becomes an authoritative
                        // puddle on the front tile (official
                        // Conduit.moveLiquidForward -> Puddles.deposit).
                        if liquid >= 0 {
                            crate::network::buildings::spills::deposit(
                                world, out, front, key, liquid, leaked,
                            );
                        }
                        changed = true;
                    }
                }
            }
        }
    }
    // B9: refresh the puddle spread passability masks with the live block
    // lookup. `PuddleSystem::tick` consumes them in the same world-loop
    // step (official PuddleComp.update reads `other.block()` live, JAR
    // offsets 195-239).
    world
        .puddles
        .refresh_spread_masks(|position, liquid| puddle_spread_passable(world, position, liquid));
    changed
}

/// Official `Tile.block()` for a position: a dynamic building wins over the
/// map block layer; out-of-bounds tiles have no block (null tile in Java).
pub(crate) fn tile_block_at(world: &DynamicWorld, position: i32) -> Option<i16> {
    let x = position >> 16;
    let y = i32::from(position as i16);
    navigation_index(world, x, y)?;
    Some(crate::network::buildings::effective_block(world, position))
}

/// B9: official `PuddleComp.update` spread passability — a neighbor
/// receives the deposit only when `block() == air || liquid.moveThroughBlocks`
/// Neoplasm is permitted to spread across buildings.
pub(crate) fn puddle_spread_passable(world: &DynamicWorld, position: i32, liquid: i16) -> bool {
    let moves_through_blocks =
        crate::network::buildings::puddles::liquid_moves_through_blocks(liquid);
    tile_block_at(world, position).is_some_and(|block| block == 0 || moves_through_blocks)
}

/// Applies the effect pulse after the evaporation and spread pass.
pub(crate) fn simulate_puddle_tile_effects(world: &DynamicWorld, delta_ticks: f32) -> bool {
    use crate::network::buildings::puddles::{
        axis_aligned_overlap, ignite, liquid_ignites_from_puddle, liquid_status_effect,
        puddle_effect_rect_size, PUDDLE_STATUS_DURATION,
    };

    let delta = delta_ticks.max(0.0);
    let pulses = world.puddles.take_effect_pulses(delta);
    let mut changed = !pulses.is_empty();
    for pulse in pulses {
        let (px, py) = pulse.center;
        let rect_size = puddle_effect_rect_size(pulse.amount);
        if let Some(status) = liquid_status_effect(pulse.liquid) {
            for mut unit in world.enemies.iter_mut() {
                if !unit_receives_puddle_effect(&unit) {
                    continue;
                }
                let hit = crate::game::content::unit_movement(unit.unit_type).hit_size;
                if axis_aligned_overlap(px, py, rect_size, unit.x, unit.y, hit) {
                    crate::network::units::apply_status_in_world(
                        &mut *unit,
                        world,
                        status,
                        PUDDLE_STATUS_DURATION,
                    );
                    changed = true;
                }
            }
        }
        if liquid_ignites_from_puddle(pulse.liquid)
            && tile_has_building(world, pulse.tile)
            && world.game_state.extras.destruction.lock().rand.next_float() < 0.5
        {
            changed |= ignite(world, pulse.tile);
        }
    }
    changed
}

pub(crate) fn tile_has_building(world: &DynamicWorld, position: i32) -> bool {
    if let Some(tile) = crate::network::buildings::dynamic_at(world, position) {
        return tile.block != 0 && tile.health > 0.0;
    }
    crate::network::combat::base_building_at(world, position)
        .is_some_and(|b| b.block != 0 && b.health > 0.0)
}

/// Official `unit.isGrounded() && !unit.type.hovering`.
pub(crate) fn unit_receives_puddle_effect(unit: &EnemyUnit) -> bool {
    unit.elevation < 0.001
        && crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| !s.hovering)
}
