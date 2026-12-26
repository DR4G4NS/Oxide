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
                    crate::network::wire::unit_control::player_core_unit_content_id(
                        world, team, player.x, player.y,
                    )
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
            ControlledUnit::Building(_) => return None,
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
