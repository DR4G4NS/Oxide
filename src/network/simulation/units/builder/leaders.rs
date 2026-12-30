//! A player can have a persistent profile, a core ship and a possessed
//! builder. An assistant follows the physical unit that received the plan.
use super::*;
use crate::network::{
    combat::avatar, simulation::teams::assignment::ordered_sessions, units::nearby,
    world::ControlledUnit,
};

pub(super) struct Leader {
    pub lead: BuilderLead,
    at: (f32, f32),
    kind: i16,
    pub plan: Option<UnitBuildPlan>,
    can_build: bool,
}

impl Leader {
    pub fn move_toward(&self, world: &DynamicWorld, u: &mut EnemyUnit, dt: f32) -> bool {
        let distance = unit_hit_size(self.kind) + unit_hit_size(u.unit_type) / 2. + 60.;
        steering::approach(world, u, self.at, distance, 100., u.elevation >= 0.09, dt);
        !within(u.x, u.y, self.at.0, self.at.1, distance + 5.)
    }

    fn unit(world: &DynamicWorld, team: u8, id: i32) -> Option<Self> {
        let (at, kind, can_build, plan) = {
            let body = world.enemies.get(&id)?;
            if body.team != team || body.health <= 0. {
                return None;
            }
            (
                (body.x, body.y),
                body.unit_type,
                effective_unit_build_speed(&body).is_some_and(|speed| speed > 0.),
                body.build_plans
                    .first()
                    .filter(|_| body.update_building)
                    .cloned(),
            )
        };
        let plan = normalize(world, plan).filter(|p| {
            let center = building_world_center(p.position, p.block);
            work::unrestricted(world)
                || within(at.0, at.1, center.0, center.1, unit_build_range(kind))
        });
        Some(Self {
            lead: BuilderLead::Unit(id),
            at,
            kind,
            plan,
            can_build,
        })
    }

    fn player(world: &DynamicWorld, team: u8, id: i32) -> Option<Self> {
        let body = avatar::body(world, id).filter(|u| u.team == team)?;
        let plan = if world.strategy.player_plans.contains_key(&id) {
            let pilot = world.player_sessions.get(&id)?.clone();
            construction::active_player_plan(world, team, &pilot)
        } else {
            None
        };
        Some(Self {
            lead: BuilderLead::Player(id),
            at: (body.x, body.y),
            kind: body.unit_type,
            plan: normalize(world, plan),
            can_build: effective_unit_build_speed(&body).is_some_and(|speed| speed > 0.),
        })
    }
}

/// Break plans arrive without a block ID. The assisted unit needs the
/// live block's offset for heading and the hold-position check.
fn normalize(world: &DynamicWorld, mut plan: Option<UnitBuildPlan>) -> Option<UnitBuildPlan> {
    if let Some(p) = plan.as_mut().filter(|p| p.breaking) {
        p.block = effective_block(world, p.position);
    }
    plan
}

pub(super) fn lookup(world: &DynamicWorld, team: u8, lead: BuilderLead) -> Option<Leader> {
    match lead {
        BuilderLead::Player(id) => Leader::player(world, team, id),
        BuilderLead::Unit(id) => Leader::unit(world, team, id),
    }
}

pub(super) fn tracked(world: &DynamicWorld, team: u8, id: i32) -> Option<Leader> {
    Leader::unit(world, team, id).or_else(|| Leader::player(world, team, id))
}

pub(super) fn nearest_player(world: &DynamicWorld, u: &EnemyUnit) -> Option<i32> {
    // Ties keep the first player in the player group.
    ordered_sessions(world)
        .into_iter()
        .filter_map(|pilot| {
            let id = match pilot.controlled_unit {
                ControlledUnit::Core => pilot.unit_id,
                ControlledUnit::Standard(id) => id,
                ControlledUnit::Building(_) => return None,
            };
            let leader = tracked(world, u.team, id).filter(|l| l.can_build)?;
            let dx = leader.at.0 - u.x;
            let dy = leader.at.1 - u.y;
            Some((dx * dx + dy * dy, id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// Acquire a leader at a real construction site. The first eligible
/// builder in the team tree wins, independently of the site's distance.
pub(super) fn acquire(world: &DynamicWorld, u: &EnemyUnit) -> Option<BuilderLead> {
    const RANGE: f32 = 1500.;
    let mut members = nearby::allied_health(world, u.team);
    if members.iter().any(|m| m.value.core) {
        // The core ships are stored separately from the other units.
        let slots: HashMap<_, _> = world
            .unit_group_order
            .lock()
            .iter()
            .copied()
            .enumerate()
            .map(|(slot, id)| (id, slot))
            .collect();
        members.sort_by_key(|m| slots.get(&m.value.id).copied().unwrap_or(usize::MAX));
    }
    let mut selected = None;
    let area = [u.x - RANGE, u.y - RANGE, 2. * RANGE, 2. * RANGE];
    nearby::visit_allies(world, &members, area, |m| {
        if selected.is_some()
            || m.value.id == u.id
            || !within(m.x, m.y, u.x, u.y, RANGE + m.size / 2.)
        {
            return;
        }
        let key = if m.value.core {
            BuilderLead::Player(m.value.id)
        } else {
            BuilderLead::Unit(m.value.id)
        };
        let Some(builder) = lookup(world, u.team, key).filter(|v| v.can_build) else {
            return;
        };
        let Some(plan) = builder.plan else {
            return;
        };
        if dynamic_at(world, plan.position)
            .is_some_and(|b| construction::is_construct_block(b.block))
        {
            selected = Some(key);
        }
    });
    selected
}
