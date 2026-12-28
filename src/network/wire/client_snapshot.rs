//! ClientSnapshot applies control inputs and bounded movement. The listener adapter re-exports these through
//! crate::network::listener::*.

use crate::network::decoders::ClientSnapshot;
use crate::network::world::{ControlledUnit, DynamicWorld, SessionPlayer};

use crate::network::buildings::construction::{dynamic_at, effective_block};
use crate::network::units::StatusContainer;
use crate::network::wire::auth::player_team;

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
    player.viewport = snapshot.viewport;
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
/// Live packets carry a receive time. Direct target comparisons use
/// `None` and read the same pose as the official unit's snapSync().
pub(crate) fn apply_controlled_client_snapshot(
    player: &mut SessionPlayer,
    snapshot: &ClientSnapshot,
    world: &DynamicWorld,
    strict: bool,
    elapsed_ms: u64,
    received: Option<std::time::Instant>,
) -> Option<(f32, f32)> {
    use crate::network::{
        combat::aim,
        units::interpolation::{self, Pose},
    };
    // Strict checks already moved the body. Without verification the
    // requested point becomes the target and the current body stays put.
    let record = |player: &mut SessionPlayer, mut current: Pose| {
        let Some(now) = received else {
            return snapshot.base_rotation;
        };
        let mut target = Pose::of(player, snapshot.base_rotation);
        target.rotation = snapshot.rotation;
        if strict {
            current.position = target.position;
        }
        interpolation::receive(world, player, current, target, now);
        (player.x, player.y) = current.position;
        player.rotation = current.rotation;
        current.base
    };
    // MinerComp validates the current beam every tick. A null target
    // pauses the clock, including across packet loss and retargeting.
    player.mining_position = snapshot.mining_position.filter(|&tile| {
        player.controlled_unit.building_position().is_none()
            && (0..world.width).contains(&(tile >> 16))
            && (0..world.height).contains(&i32::from(tile as i16))
    });
    let cursor = (snapshot.mouse_x, snapshot.mouse_y);
    match player.controlled_unit {
        ControlledUnit::Core => {
            let current = Pose::of(player, 0.);
            // H4: player core/unit movement uses Floor.speedMultiplier when
            // the live unit is grounded (alpha itself is flying).
            let (kind, pointer, speed) =
                if let Some(unit) = world.enemies.get(&player.unit_id).map(|unit| unit.clone()) {
                    let floor = crate::network::combat::floor_at(world, unit.x, unit.y);
                    let speed =
                        crate::network::combat::effective_unit_speed_on_floor(&unit, Some(floor))
                            .max(0.05);
                    (unit.unit_type, aim::pointer(&unit, cursor), speed)
                } else {
                    let floor = crate::network::combat::floor_at(world, player.x, player.y);
                    let content = crate::network::combat::avatar::session_kind(
                        world,
                        player,
                        player_team(world, player),
                    );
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
                    let status = world
                        .players
                        .get(&player.unit_id)
                        .map_or(1., |p| p.status_aggregate().speed);
                    (
                        content,
                        aim::player_pointer(content, player.x, player.y, cursor),
                        speed * status,
                    )
                };
            player.weapon_aim = Some(pointer);
            let correction = apply_client_snapshot_with_speed(
                player, snapshot, strict, elapsed_ms, speed, false,
            );
            crate::network::combat::mounts::accept_input(
                world,
                player.unit_id,
                kind,
                pointer,
                player.shooting,
            );
            record(player, current);
            correction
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
            let pointer = aim::pointer(&unit, cursor);
            player.weapon_aim = Some(pointer);
            // The avatar can be on the other side of the map after possession.
            (player.x, player.y) = (unit.x, unit.y);
            (player.velocity_x, player.velocity_y) = (unit.velocity_x, unit.velocity_y);
            player.rotation = unit.rotation;
            let current = Pose::of(player, unit.mech_base_rotation.unwrap_or_default());
            let correction = apply_movement(player, snapshot, strict, elapsed_ms, limits);
            let base = record(player, current);
            if stats.mech && unit.elevation >= 0.09 {
                player.shooting = false;
            }
            crate::network::combat::mounts::accept_input(
                world,
                unit_id,
                unit.unit_type,
                pointer,
                player.shooting,
            );
            let builder = stats.build_speed > 0. && unit.status_aggregate().build_speed > 0.;
            if let Some(mut controlled) = world.enemies.get_mut(&unit_id) {
                controlled.x = player.x;
                controlled.y = player.y;
                controlled.rotation = player.rotation;
                if stats.mech {
                    controlled.mech_base_rotation = Some(base);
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
            player.viewport = snapshot.viewport;
            player.last_snapshot = snapshot.snapshot_id;
            player.mouse_x = snapshot.mouse_x;
            player.mouse_y = snapshot.mouse_y;
            player.rotation = snapshot.rotation.rem_euclid(360.0);
            player.boosting = false;
            player.shooting = snapshot.shooting;
            player.building = false;
            if let Some(tile) = dynamic_at(world, position) {
                player.building = tile.block == 252 && snapshot.building;
                (player.x, player.y) =
                    crate::network::buildings::construction::building_world_center(
                        tile.position,
                        tile.block,
                    );
            }
            None
        }
    }
}

/// Input readers work on a detached copy while the simulation may finish
/// a mining transfer. Publish the input without rolling back the timer or
/// the inventory that belongs to the current body.
pub(crate) fn publish_input(world: &DynamicWorld, player: &mut SessionPlayer) {
    if let Some(mut live) = world.player_sessions.get_mut(&player.unit_id) {
        if live.id == player.id && live.controlled_unit == player.controlled_unit {
            player.mining_progress = live.mining_progress;
            player.carried_item = live.carried_item;
            player.carried_amount = live.carried_amount;
            *live = player.clone();
        }
    }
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
