//! Player and builder queues shared by construction and replication.

use crate::network::decoders::BuildPlan;
use crate::network::economy::default_unit_command;
use crate::network::world::{
    ControlledUnit, DynamicTile, DynamicWorld, EnemyUnit, SessionPlayer, UnitBuildPlan,
};

use crate::network::units::unit_orders::unit_build_speed;

pub(crate) fn pause_player_build_queue(world: &DynamicWorld, session: &SessionPlayer) {
    if let ControlledUnit::Standard(unit_id) = session.controlled_unit {
        if let Some(mut unit) = world.enemies.get_mut(&unit_id) {
            unit.update_building = false;
        }
    }
    let stale = std::time::Instant::now() - std::time::Duration::from_secs(6);
    for mut build in world.pending_builds.iter_mut() {
        if build.builder.id == session.id {
            build.last_seen = stale;
        }
    }
}

pub(crate) fn sync_unit_build_plans(
    world: &DynamicWorld,
    player: &SessionPlayer,
    plans: &[BuildPlan],
    update_building: bool,
) {
    let unit_id = player
        .controlled_unit
        .standard_id()
        .unwrap_or(player.unit_id);
    let Some(mut unit) = world.enemies.get_mut(&unit_id) else {
        return;
    };
    if unit_build_speed(unit.unit_type).is_none() {
        return;
    }
    unit.build_plans = plans
        .iter()
        .map(|plan| crate::network::world::UnitBuildPlan {
            breaking: plan.breaking,
            position: plan.position,
            block: plan.block,
            rotation: plan.rotation,
            config: plan.config.clone(),
        })
        .collect();
    unit.update_building = update_building;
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
    let p = unit.build_plans.first()?;
    Some(BuildPlan {
        breaking: p.breaking,
        position: p.position,
        block: p.block,
        rotation: p.rotation,
        config: p.config.clone(),
    })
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
