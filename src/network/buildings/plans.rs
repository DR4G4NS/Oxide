//! Player and builder queues shared by construction and replication.

use crate::network::decoders::BuildPlan;
use crate::network::economy::default_unit_command;
use crate::network::world::{ControlledUnit, DynamicTile, DynamicWorld, EnemyUnit, SessionPlayer};

use crate::network::units::unit_orders::unit_build_speed;

/// The site is still part of the world after its builder leaves. Keep
/// the partial tile and its ledger, but release the old work assignment.
pub(crate) fn detach_player_plans(world: &DynamicWorld, unit: i32, actor: i32) {
    world
        .strategy
        .player_plans
        .remove_if(&unit, |_, q| q.player == actor);
    world
        .pending_breaks
        .retain(|_, op| op.builder.id != actor || op.builder.unit_id != unit);
    for mut build in world.pending_builds.iter_mut() {
        if build.builder.id == actor && build.builder.unit_id == unit {
            build.activity = crate::network::world::BuildActivity::Idle;
        }
    }
}

pub(crate) fn pause_player_build_queue(world: &DynamicWorld, session: &SessionPlayer) {
    detach_player_plans(world, session.unit_id, session.id);
    if let ControlledUnit::Standard(unit_id) = session.controlled_unit {
        if let Some(mut unit) = world.enemies.get_mut(&unit_id).filter(|u| {
            u.authority
                == (crate::network::world::UnitAuthority::Player {
                    player_id: session.id,
                })
        }) {
            unit.update_building = false;
            unit.build_plans.clear();
        }
    }
}

pub(crate) fn sync_unit_build_plans(
    world: &DynamicWorld,
    player: &SessionPlayer,
    plans: &[BuildPlan],
    update_building: bool,
    credit: Option<f32>,
) {
    if let ControlledUnit::Building(position) = player.controlled_unit {
        super::build_tower::receive(world, position, player, plans, update_building, credit);
        return;
    }
    let ControlledUnit::Standard(unit_id) = player.controlled_unit else {
        return;
    };
    let Some(mut unit) = world.enemies.get_mut(&unit_id) else {
        return;
    };
    if unit_build_speed(unit.unit_type).is_none()
        || unit.authority
            != (crate::network::world::UnitAuthority::Player {
                player_id: player.id,
            })
    {
        return;
    }
    if unit.build_plans != plans {
        unit.build_plans = plans.to_vec();
    }
    unit.update_building = update_building;
}

/// BuilderComp.activelyBuilding gates the mining beam and the Incite's
/// visual mounts. An order can stay queued while paused or out of range.
pub(crate) fn active_build_target(world: &DynamicWorld, unit: &EnemyUnit) -> Option<(f32, f32)> {
    let plan = unit.build_plans.first().filter(|_| unit.update_building)?;
    if !plan.breaking
        && !super::construction::sites::unlocked(world, unit.team, plan.block)
        && !world
            .tiles
            .get(&plan.position)
            .is_some_and(|t| super::construction::is_construct_block(t.block))
    {
        return None;
    }
    let block = if plan.breaking {
        super::construction::effective_block(world, plan.position)
    } else {
        plan.block
    };
    let (x, y) = super::construction::building_world_center(plan.position, block);
    let reach = crate::game::unit_types::unit_stats(unit.unit_type)?.build_range;
    (crate::game::within(unit.x, unit.y, x, y, reach)
        || world.wave_rules.read().infinite_resources
        || world
            .game_state
            .infinite_resources
            .load(std::sync::atomic::Ordering::Relaxed)
        || matches!(
            *world.game_state.mode.read(),
            crate::state::game_state::GameMode::Editor
        ))
    .then_some((x, y))
}

/// Replication reads the controller's resolved plan. Re-scanning here
/// could disclose another team's work or point at a different building.
pub(crate) fn assist_visual_plan(world: &DynamicWorld, unit: &EnemyUnit) -> Option<BuildPlan> {
    let command = world
        .unit_orders
        .get(&unit.id)
        .map(|o| o.command)
        .unwrap_or_else(|| default_unit_command(unit.unit_type));
    if command != 3 {
        return None;
    }
    unit.build_plans.first().cloned()
}

/// A destroyed build creates a visible rebuilding plan. When construction
/// is interrupted the blueprint retains the destination block and config.
pub(crate) fn destroyed(world: &DynamicWorld, mut tile: DynamicTile) {
    let pos = tile.position;
    let target = i16::try_from(tile.stored_amount - 1)
        .ok()
        .filter(|&id| id > 0 && id < 447);
    let active = world.wave_rules.read().ghost_blocks;
    let plan = target
        .filter(|&id| active && crate::game::content::block_stats(id).rebuildable)
        .map(|block| crate::engine::typeio::TeamBlockPlan {
            x: (pos >> 16) as i16,
            y: pos as i16,
            rotation: i16::from(tile.rotation),
            block,
            config: tile.config.clone(),
        });
    if plan.is_none() {
        tile.stored_amount = 0;
    }
    let team = tile.team;
    super::construction::index_deletion(world, pos, &tile.occupied);
    world.tiles.insert(pos, tile);
    if let Some(b) = plan {
        super::construction::add_team_plan(world, team, b);
    }
}

pub(crate) fn rebuild_plan(tile: &DynamicTile) -> Option<(i16, u8, u8, Vec<u8>)> {
    let block = i16::try_from(tile.stored_amount.checked_sub(1)?).ok()?;
    (tile.block == 0 && (1..447).contains(&block) && tile.team == 1)
        .then(|| (block, tile.rotation, tile.team, tile.config.clone()))
}

/// Recover team-scoped plans from older checkpoints containing tombstones.
pub(crate) fn ai_rebuild_plan(tile: &DynamicTile) -> Option<(i16, u8, u8, Vec<u8>)> {
    let block = i16::try_from(tile.stored_amount.checked_sub(1)?).ok()?;
    (tile.block == 0 && (1..447).contains(&block))
        .then(|| (block, tile.rotation, tile.team, tile.config.clone()))
}

/// Leave a paid construction in place but retire any old checkpoint marker.
pub(super) fn clear_marker(world: &DynamicWorld, team: u8, x: i16, y: i16) {
    let pos = (i32::from(x) << 16) | i32::from(y as u16);
    if let Some(mut tile) = world
        .tiles
        .get_mut(&pos)
        .filter(|t| t.team == team && t.block == 0)
    {
        tile.stored_amount = 0;
    }
}

fn interval(anchor: i16, block: i16) -> std::ops::Range<i32> {
    let size = i32::from(crate::game::content::block_size(block));
    let start = i32::from(anchor) - (size - 1) / 2;
    start..start + size
}

/// Building completion and successful payload drops invalidate every
/// intersecting plan for that owner. Exact edge contact is harmless.
pub(crate) fn placed(world: &DynamicWorld, team: u8, pos: i32, block: i16) {
    let x = interval((pos >> 16) as i16, block);
    let y = interval(pos as i16, block);
    let mut retired = Vec::new();
    {
        let mut plans = world.team_build_plans.write();
        let Some(group) = plans.teams.iter_mut().find(|g| g.team == i32::from(team)) else {
            return;
        };
        group.plans.retain(|p| {
            let a = interval(p.x, p.block);
            let b = interval(p.y, p.block);
            let touches = x.start < a.end && a.start < x.end && y.start < b.end && b.start < y.end;
            if touches {
                retired.push((p.x, p.y));
            }
            !touches
        });
    }
    if !retired.is_empty() {
        for (x, y) in retired {
            clear_marker(world, team, x, y);
        }
        world
            .persistence_dirty
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
