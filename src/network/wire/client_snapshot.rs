//! ClientSnapshot apply + bounded (non-strict/strict) movement and mining
//! update. The listener adapter re-exports these through
//! crate::network::listener::*.

use crate::network::decoders::ClientSnapshot;
use crate::network::world::{ControlledUnit, DynamicWorld, PlayerCombatState, SessionPlayer};
use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::network::buildings::construction::{dynamic_at, effective_block};
use crate::network::units::mining::{mine_cost, mine_rate, unit_mine_result};
use crate::network::units::StatusContainer;
use crate::network::wire::auth::player_team;
use crate::network::wire::transfer::broadcast_player_snapshot;
use crate::network::wire::transfer::encode_transfer_item_to_frame;
use crate::network::wire::unit_control::player_core_unit_content_id;
use crate::network::world::core_position_for_team;

/// NetServer accepts a retransmission of the current sequence. Only an
/// older sequence drops the entire packet, including the manual controls.
pub(crate) fn client_snapshot_is_current(
    player: &SessionPlayer,
    snapshot: &ClientSnapshot,
) -> bool {
    snapshot.snapshot_id >= player.last_snapshot
}

/// A unit mismatch gates displacement and velocity only. Even the -1
/// reported by a client without a local body cannot move the server unit.
pub(crate) fn client_snapshot_unit_matches(
    player: &SessionPlayer,
    snapshot: &ClientSnapshot,
) -> bool {
    match player.controlled_unit {
        ControlledUnit::Core => snapshot.unit_id == player.unit_id,
        ControlledUnit::Standard(unit_id) => snapshot.unit_id == unit_id,
        ControlledUnit::Building(_) => true,
    }
}

/// Motion requires both a current packet and a matching live body.
/// Build plans use [`client_snapshot_applies_build_plans`].
pub(crate) fn client_snapshot_applies(player: &SessionPlayer, snapshot: &ClientSnapshot) -> bool {
    client_snapshot_is_current(player, snapshot)
        && !snapshot.dead
        && client_snapshot_unit_matches(player, snapshot)
}

/// Official `NetServer.clientSnapshot` copies `unit.plans` before the
/// dead/position block (`player.isBuilder()`). A stuck `PlayerCombatState.dead`
/// must not skip `BeginPlace`: the 159.7 client still draws local ghosts and
/// fires the beam after a respawn the server has not accepted.
pub(crate) fn client_snapshot_applies_build_plans(
    player: &SessionPlayer,
    snapshot: &ClientSnapshot,
) -> bool {
    client_snapshot_is_current(player, snapshot)
        && matches!(
            player.controlled_unit,
            ControlledUnit::Core | ControlledUnit::Standard(_)
        )
}

/// Returns the authoritative position to send via SetPosition, if any.
pub(crate) fn apply_client_snapshot(
    player: &mut SessionPlayer,
    snapshot: &ClientSnapshot,
    strict: bool,
    elapsed_ms: u64,
) -> Option<(f32, f32)> {
    const ALPHA_SPEED: f32 = 3.0; // UnitTypes.alpha speed, world units/tick
    apply_client_snapshot_with_speed(player, snapshot, strict, elapsed_ms, ALPHA_SPEED, false)
}

pub(crate) fn apply_client_snapshot_with_speed(
    player: &mut SessionPlayer,
    snapshot: &ClientSnapshot,
    strict: bool,
    elapsed_ms: u64,
    unit_speed: f32,
    can_boost: bool,
) -> Option<(f32, f32)> {
    apply_movement(
        player,
        snapshot,
        strict,
        elapsed_ms,
        Limits {
            speed: unit_speed,
            boost: can_boost,
            ground: None,
        },
    )
}

struct Limits<'a> {
    speed: f32,
    boost: bool,
    ground: Option<(&'a DynamicWorld, &'a crate::network::world::EnemyUnit)>,
}

fn limited(x: f32, y: f32, maximum: f32) -> (f32, f32) {
    let length = x * x + y * y;
    let cap = maximum * maximum;
    if length > cap {
        let ratio = (cap / length).sqrt();
        (x * ratio, y * ratio)
    } else {
        (x, y)
    }
}

/// Limit velocity for all game modes. In strict mode, cap displacement first,
/// resolve ground contacts, then measure the remaining position discrepancy.
fn apply_movement(
    player: &mut SessionPlayer,
    snapshot: &ClientSnapshot,
    strict: bool,
    elapsed_ms: u64,
    limits: Limits<'_>,
) -> Option<(f32, f32)> {
    player.last_snapshot = snapshot.snapshot_id;
    player.mouse_x = snapshot.mouse_x;
    player.mouse_y = snapshot.mouse_y;
    player.rotation = snapshot.rotation.rem_euclid(360.0);
    player.boosting = limits.boost && snapshot.boosting;
    player.shooting = snapshot.shooting;
    player.building = snapshot.building;
    player.selection = snapshot.selection;
    if snapshot.dead || !client_snapshot_unit_matches(player, snapshot) {
        return None;
    }
    let corrected = if strict {
        let dt = elapsed_ms.min(1500) as f32 / 1000. * 60.;
        let (dx, dy) = limited(
            snapshot.x - player.x,
            snapshot.y - player.y,
            dt * limits.speed * 1.1,
        );
        (player.x, player.y) = if let Some((world, unit)) = limits.ground {
            crate::network::units::collision::slide(world, unit, dx, dy)
        } else {
            (player.x + dx, player.y + dy)
        };
        (!crate::game::within(snapshot.x, snapshot.y, player.x, player.y, 112.))
            .then_some((player.x, player.y))
    } else {
        player.x = snapshot.x;
        player.y = snapshot.y;
        None
    };
    (player.velocity_x, player.velocity_y) =
        limited(snapshot.velocity_x, snapshot.velocity_y, limits.speed);
    corrected
}

/// Applies a ClientSnapshot to the unit currently exposed by Player.writeSync.
/// Standard possessed units update their authoritative EnemyUnit transform;
/// block proxy units accept aim/shoot state but remain fixed to their building.
pub(crate) fn apply_controlled_client_snapshot(
    player: &mut SessionPlayer,
    snapshot: &ClientSnapshot,
    world: &DynamicWorld,
    strict: bool,
    elapsed_ms: u64,
) -> Option<(f32, f32)> {
    use crate::network::combat::aim;
    let cursor = (snapshot.mouse_x, snapshot.mouse_y);
    match player.controlled_unit {
        ControlledUnit::Core => {
            // H4: player core/unit movement uses Floor.speedMultiplier when
            // the live unit is grounded (alpha itself is flying).
            if let Some(unit) = world.enemies.get(&player.unit_id).map(|unit| unit.clone()) {
                player.weapon_aim = Some(aim::pointer(&unit, cursor));
                let floor = crate::network::combat::floor_at(world, unit.x, unit.y);
                let speed =
                    crate::network::combat::effective_unit_speed_on_floor(&unit, Some(floor))
                        .max(0.05);
                apply_client_snapshot_with_speed(player, snapshot, strict, elapsed_ms, speed, false)
            } else {
                let floor = crate::network::combat::floor_at(world, player.x, player.y);
                let content = player_core_unit_content_id(
                    world,
                    player_team(world, player),
                    player.x,
                    player.y,
                );
                player.weapon_aim = Some(aim::player_pointer(content, player.x, player.y, cursor));
                let stats = crate::game::unit_types::unit_stats(content)?;
                let speed = if crate::game::content::unit_movement(content).flying {
                    stats.speed
                        * crate::network::combat::unit_combat::player_strafe(
                            content,
                            player.rotation,
                            (player.velocity_x, player.velocity_y),
                        )
                } else {
                    stats.speed * crate::game::content::floor_speed_multiplier(floor)
                };
                apply_client_snapshot_with_speed(player, snapshot, strict, elapsed_ms, speed, false)
            }
        }
        ControlledUnit::Standard(unit_id) => {
            let unit = world.enemies.get(&unit_id)?.clone();
            let stats = crate::game::unit_types::unit_stats(unit.unit_type)?;
            let limits = Limits {
                speed: crate::network::combat::unit_combat::player_speed(world, &unit),
                boost: stats.can_boost
                    && !crate::game::content::unit_movement(unit.unit_type).flying,
                ground: (unit.elevation < 0.09).then_some((world, &unit)),
            };
            player.weapon_aim = Some(aim::pointer(&unit, cursor));
            // The avatar can be on the other side of the map after possession.
            (player.x, player.y) = (unit.x, unit.y);
            (player.velocity_x, player.velocity_y) = (unit.velocity_x, unit.velocity_y);
            let correction = apply_movement(player, snapshot, strict, elapsed_ms, limits);
            if stats.mech && unit.elevation >= 0.09 {
                player.shooting = false;
            }
            let builder = stats.build_speed > 0. && unit.status_aggregate().build_speed > 0.;
            if let Some(mut controlled) = world.enemies.get_mut(&unit_id) {
                controlled.x = player.x;
                controlled.y = player.y;
                controlled.rotation = player.rotation;
                if stats.mech {
                    controlled.mech_base_rotation = Some(snapshot.base_rotation);
                }
                controlled.velocity_x = player.velocity_x;
                controlled.velocity_y = player.velocity_y;
                if builder {
                    controlled.update_building = player.building;
                }
            }
            correction
        }
        ControlledUnit::Building(position) => {
            player.selection = snapshot.selection;
            player.last_snapshot = snapshot.snapshot_id;
            player.mouse_x = snapshot.mouse_x;
            player.mouse_y = snapshot.mouse_y;
            player.rotation = snapshot.rotation.rem_euclid(360.0);
            player.boosting = false;
            player.shooting = snapshot.shooting;
            player.building = false;
            if let Some(tile) = dynamic_at(world, position) {
                player.x = (tile.position >> 16) as i16 as f32 * 8.0;
                player.y = tile.position as i16 as f32 * 8.0;
            }
            None
        }
    }
}

pub(crate) fn update_mining(
    player: &mut SessionPlayer,
    snapshot: &ClientSnapshot,
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
) -> std::io::Result<()> {
    const CORE_TRANSFER_RANGE: f32 = 220.0;
    let team = player_team(world, player);
    let content = match player.controlled_unit {
        ControlledUnit::Core => player_core_unit_content_id(world, team, player.x, player.y),
        ControlledUnit::Standard(id) => {
            let Some(unit_type) = world
                .enemies
                .get(&id)
                .filter(|unit| {
                    unit.health > 0.0
                        && unit.authority
                            == (crate::network::world::UnitAuthority::Player {
                                player_id: player.id,
                            })
                })
                .map(|unit| unit.unit_type)
            else {
                return Ok(());
            };
            unit_type
        }
        ControlledUnit::Building(_) => return Ok(()),
    };
    let Some(stats) = crate::game::unit_types::unit_stats(content) else {
        return Ok(());
    };

    let now = std::time::Instant::now();
    let elapsed = now
        .duration_since(player.mining_updated)
        .as_secs_f32()
        .min(0.25);
    player.mining_updated = now;
    let Some(position) = snapshot.mining_position else {
        player.mining_position = None;
        player.mining_progress = 0.0;
        return Ok(());
    };
    if !snapshot.plans.is_empty() {
        return Ok(());
    }
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    if x < 0
        || y < 0
        || x >= world.width
        || y >= world.height
        || !crate::game::within(
            x as f32 * 8.0,
            y as f32 * 8.0,
            player.x,
            player.y,
            stats.mine_range,
        )
    {
        player.mining_position = None;
        player.mining_progress = 0.0;
        return Ok(());
    }
    let Some((item, hardness)) = unit_mine_result(world, stats, position) else {
        player.mining_position = None;
        player.mining_progress = 0.0;
        return Ok(());
    };
    let core = crate::network::world::team_core_snapshot(world, team)
        .into_iter()
        .min_by(|a, b| {
            let distance = |pos: i32| {
                (player.x - (pos >> 16) as f32 * 8.0).hypot(player.y - pos as i16 as f32 * 8.0)
            };
            distance(a.position).total_cmp(&distance(b.position))
        });
    let core_position = core.map_or_else(|| core_position_for_team(world, team), |c| c.position);
    let core_x = (core_position >> 16) as f32 * 8.0;
    let core_y = core_position as i16 as f32 * 8.0;
    let within_core = crate::game::within(player.x, player.y, core_x, core_y, CORE_TRANSFER_RANGE);
    if player.mining_position != Some(position) {
        player.mining_position = Some(position);
        player.mining_progress = 0.0;
    }
    player.mining_progress += elapsed * 60.0 * mine_rate(world, team, stats);
    let required = mine_cost(stats, hardness);
    if player.mining_progress < required {
        return Ok(());
    }
    player.mining_progress = 0.0;

    // Player units offload the mined item immediately. If a full core
    // rejects it, keep it on the unit if the single stack permits it.
    let accepted = if within_core {
        let _guard = world.persistence_lock.lock();
        crate::network::core_inventory::deposit_core_items(world, team, item, 1)
    } else {
        0
    };
    if accepted == 1 {
        world.persistence_dirty.store(true, Ordering::Relaxed);
        let source = player
            .controlled_unit
            .standard_id()
            .unwrap_or(player.unit_id);
        if let Ok(frame) = encode_transfer_item_to_frame(
            source,
            item,
            1,
            x as f32 * 8.0,
            y as f32 * 8.0,
            core_position,
        ) {
            out.broadcast(frame);
        }
    } else if player.carried_amount < stats.item_capacity
        && (player.carried_amount == 0 || player.carried_item == item)
    {
        player.carried_item = item;
        player.carried_amount += 1;
        crate::network::wire::transfer::store_controlled_stack(world, player);
        world.persistence_dirty.store(true, Ordering::Relaxed);
    } else {
        player.mining_position = None;
    }
    broadcast_player_snapshot(player, world, out)?;
    Ok(())
}

pub(crate) fn mine_result(world: &DynamicWorld, position: i32) -> Option<(i16, u8)> {
    if effective_block(world, position) != 0 {
        return None;
    }
    raw_mine_result(world, position)
}

pub(crate) fn raw_mine_result(world: &DynamicWorld, position: i32) -> Option<(i16, u8)> {
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    if x < 0 || y < 0 || x >= world.width || y >= world.height {
        return None;
    }
    crate::game::content::floor_drop(
        crate::network::combat::floor_at_tile(world, x, y),
        crate::network::combat::overlay_at_tile(world, x, y),
    )
}
