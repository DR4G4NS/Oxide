//! The selected body sets both the reach and the work per update. A
//! possessed builder contributes once, in place of the player's core ship.
use super::*;
use crate::game::unit_types::unit_stats;

#[derive(Clone, Copy)]
pub(super) struct Builder {
    x: f32,
    y: f32,
    reach: f32,
    speed: f32,
    boost: f32,
}

impl Builder {
    pub fn resolve(world: &DynamicWorld, player: &SessionPlayer, team: u8) -> Option<Self> {
        let (x, y, kind, boost) = match player.controlled_unit {
            ControlledUnit::Core => {
                let kind = player.docked_type.unwrap_or_else(|| {
                    crate::network::combat::avatar::session_kind(world, player, team)
                });
                let boost = world
                    .players
                    .get(&player.unit_id)
                    .map_or(1., |u| u.status_aggregate().build_speed);
                (player.x, player.y, kind, boost)
            }
            ControlledUnit::Standard(id) => {
                let body = world.enemies.get(&id)?;
                if body.health <= 0.
                    || body.team != team
                    || body.authority
                        != (UnitAuthority::Player {
                            player_id: player.id,
                        })
                {
                    return None;
                }
                (
                    body.x,
                    body.y,
                    body.unit_type,
                    body.status_aggregate().build_speed,
                )
            }
            ControlledUnit::Building(pos) => {
                let t = crate::network::buildings::build_tower::pilot(world, pos, player)?;
                if t.team != team {
                    return None;
                }
                let (x, y) = building_world_center(t.position, t.block);
                (
                    x,
                    y,
                    69,
                    crate::network::buildings::build_tower::multiplier(&t),
                )
            }
        };
        let stats = unit_stats(kind)?;
        (stats.build_speed > 0. && boost > 0.).then_some(Self {
            x,
            y,
            reach: stats.build_range,
            speed: stats.build_speed,
            boost,
        })
    }

    pub fn reaches(self, position: i32) -> bool {
        let (x, y) = unit_plan_world(position);
        crate::game::within(self.x, self.y, x, y, self.reach)
    }

    pub fn distance(self, plan: &BuildPlan) -> (f32, bool) {
        let (x, y) = if plan.breaking {
            unit_plan_world(plan.position)
        } else {
            building_world_center(plan.position, plan.block)
        };
        let d = (self.x - x) * (self.x - x) + (self.y - y) * (self.y - y);
        (d, d <= self.reach * self.reach)
    }

    /// The assisting worker already validated its reach before taking
    /// this turn. Preserve the exact order of the speed multiplications.
    pub(super) fn helper(speed: f32, boost: f32) -> Self {
        Self {
            speed,
            boost,
            x: 0.,
            y: 0.,
            reach: 0.,
        }
    }

    pub fn rate(self) -> f32 {
        self.speed * self.boost / 0.5
    }

    pub fn increment(self, cost: f32, rate: f32) -> f32 {
        if cost <= 0. {
            1.
        } else {
            1. / cost * self.speed * self.boost * rate
        }
    }
}

/// Check the live stock before replacing a block with a construction site.
/// Once a site exists, material shortages pause its progress in place.
pub(super) fn stocked(world: &DynamicWorld, team: u8, block: i16, rules: &WaveRules) -> bool {
    if rules.team_rule(team).infinite_resources
        || rules.infinite_resources
        || world.game_state.infinite_resources.load(Ordering::Relaxed)
    {
        return true;
    }
    let inventory = items_for_team(world, team);
    crate::game::content::block_requirements(block)
        .iter()
        .all(|&(item, n)| {
            (n as f32 * rules.build_cost_multiplier).round() <= 0.
                || inventory.get(item).copied().unwrap_or(0) > 0
        })
}

/// Adopt a site left by a previous worker or loaded from a checkpoint.
/// The client already has a ConstructBuild at this origin.
pub(super) fn resume(
    world: &DynamicWorld,
    player: &SessionPlayer,
    team: u8,
    plan: &BuildPlan,
) -> bool {
    let Some(tile) = world
        .tiles
        .get(&plan.position)
        .filter(|t| {
            is_construct_block(t.block)
                && t.team == team
                && t.stored_amount == i32::from(plan.block)
        })
        .map(|tile| tile.clone())
    else {
        return false;
    };
    world.pending_breaks.remove(&plan.position);
    if let Some(mut t) = world.tiles.get_mut(&plan.position) {
        t.rotation = plan.rotation % 4;
        t.config = plan.config.clone();
    }
    let multiplier = tile
        .modifiers
        .site_cost_multiplier
        .unwrap_or_else(|| world.wave_rules.read().build_cost_multiplier);
    let total = construction_ticks(plan.block, multiplier);
    world.pending_builds.insert(
        plan.position,
        PendingBuild {
            position: plan.position,
            block: plan.block,
            previous_block: tile.stored_item.max(0),
            rotation: plan.rotation % 4,
            team,
            config: plan.config.clone(),
            occupied: tile.occupied,
            builder: player.clone(),
            last_seen: Instant::now(),
            remaining_ticks: total * (1. - tile.production_progress),
            assist_progress: 0.,
            applied_assist: 0.,
            activity: BuildActivity::Place,
        },
    );
    true
}
