//! A player can have a persistent profile, a core ship and a possessed
//! builder. An assistant follows the physical unit that received the plan.
use super::*;
use crate::network::{
    buildings::build_tower, combat::avatar, simulation::teams::assignment::ordered_sessions,
    units::nearby, world::ControlledUnit,
};

pub(crate) struct Leader {
    pub lead: BuilderLead,
    at: (f32, f32),
    kind: i16,
    pub plan: Option<UnitBuildPlan>,
    can_build: bool,
}

impl Leader {
    pub fn move_toward(&self, world: &DynamicWorld, u: &mut EnemyUnit, dt: f32) -> bool {
        // Follow spacing uses the type, whose hit size for the tower
        // proxy is zero even though its physical block has a footprint.
        let leader_size = crate::game::content::unit_movement(self.kind).hit_size;
        let distance = leader_size + unit_hit_size(u.unit_type) / 2. + 60.;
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
        let plan = reachable(world, at, kind, plan);
        Some(Self {
            lead: BuilderLead::Unit(id),
            at,
            kind,
            plan,
            can_build,
        })
    }

    fn tower(
        world: &DynamicWorld,
        team: u8,
        t: &crate::network::world::DynamicTile,
    ) -> Option<Self> {
        if t.team != team {
            return None;
        }
        let (kind, plan) = build_tower::builder_plan(t)?;
        let at = building_world_center(t.position, t.block);
        Some(Self {
            lead: BuilderLead::Tower {
                position: t.position,
                generation: t.generation,
            },
            at,
            kind,
            plan: reachable(world, at, kind, plan),
            can_build: build_tower::multiplier(t) > 0.,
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

fn reachable(
    world: &DynamicWorld,
    at: (f32, f32),
    kind: i16,
    plan: Option<UnitBuildPlan>,
) -> Option<UnitBuildPlan> {
    normalize(world, plan).filter(|p| {
        let center = building_world_center(p.position, p.block);
        work::unrestricted(world) || within(at.0, at.1, center.0, center.1, unit_build_range(kind))
    })
}

/// Break plans arrive without a block ID. The assisted unit needs the
/// live block's offset for heading and the hold-position check.
fn normalize(world: &DynamicWorld, mut plan: Option<UnitBuildPlan>) -> Option<UnitBuildPlan> {
    if let Some(p) = plan.as_mut().filter(|p| p.breaking) {
        p.block = effective_block(world, p.position);
    }
    plan
}

pub(crate) fn lookup(world: &DynamicWorld, team: u8, lead: BuilderLead) -> Option<Leader> {
    match lead {
        BuilderLead::Player(id) => Leader::player(world, team, id),
        BuilderLead::Unit(id) => Leader::unit(world, team, id),
        BuilderLead::Tower {
            position,
            generation,
        } => {
            let tile = world
                .tiles
                .get(&position)
                .filter(|t| t.generation == generation)?
                .clone();
            Leader::tower(world, team, &tile)
        }
    }
}

pub(super) fn nearest_player(world: &DynamicWorld, u: &EnemyUnit) -> Option<BuilderLead> {
    // Ties keep the first player in the player group.
    ordered_sessions(world)
        .into_iter()
        .filter_map(|pilot| {
            let leader = match pilot.controlled_unit {
                ControlledUnit::Core => Leader::player(world, u.team, pilot.unit_id),
                ControlledUnit::Standard(id) => Leader::unit(world, u.team, id),
                ControlledUnit::Building(pos) => {
                    let tile = build_tower::pilot(world, pos, &pilot)?;
                    Leader::tower(world, u.team, &tile)
                }
            }
            .filter(|l| l.can_build)?;
            let dx = leader.at.0 - u.x;
            let dy = leader.at.1 - u.y;
            Some((dx * dx + dy * dy, leader.lead))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// Acquire a leader at a real construction site. The first eligible
/// builder in the team tree wins, independently of the site's distance.
pub(super) fn acquire(world: &DynamicWorld, u: &EnemyUnit) -> Option<BuilderLead> {
    at_site(world, u.team, (u.x, u.y), 1500., Some(u.id), |site| {
        // Inside the work radius, the approach time is negative, even
        // for a parked unit. At the rim or beyond it, a stationary unit
        // has no usable speed and a zero-time project cannot be joined.
        let (x, y) = building_world_center(site.position, site.block);
        if within(u.x, u.y, x, y, unit_build_range(u.unit_type)) {
            return true;
        }
        let multiplier = site
            .modifiers
            .site_cost_multiplier
            .unwrap_or_else(|| world.wave_rules.read().build_cost_multiplier);
        crate::network::combat::terrain_speed(world, u) > 0.
            && multiplier > 0.
            && i16::try_from(site.stored_amount)
                .is_ok_and(|b| crate::game::content::block_build_time(b) > 0.)
    })
}

/// A stationary builder also checks that the site itself is in reach.
pub(crate) fn at_site(
    world: &DynamicWorld,
    team: u8,
    (x, y): (f32, f32),
    range: f32,
    exclude: Option<i32>,
    accepts: impl Fn(&crate::network::world::DynamicTile) -> bool,
) -> Option<BuilderLead> {
    let mut members = nearby::allied_health(world, team);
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
    let area = [x - range, y - range, 2. * range, 2. * range];
    nearby::visit_allies(world, &members, area, |m| {
        if selected.is_some()
            || Some(m.value.id) == exclude
            || !within(m.x, m.y, x, y, range + m.size / 2.)
        {
            return;
        }
        let key = if m.value.core {
            BuilderLead::Player(m.value.id)
        } else {
            BuilderLead::Unit(m.value.id)
        };
        let Some(builder) = lookup(world, team, key).filter(|v| v.can_build) else {
            return;
        };
        let Some(plan) = builder.plan else {
            return;
        };
        if dynamic_at(world, plan.position)
            .is_some_and(|b| construction::is_construct_block(b.block) && accepts(&b))
        {
            selected = Some(key);
        }
    });
    selected
}
