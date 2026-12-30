//! Apply status transitions and periodic damage to both world units and
//! player avatars. StatusEntry order is significant for damage scaling.

use crate::game::status::{ActiveStatus, StatusAggregate, StatusImpact};
use crate::game::unit_types::unit_stats;
use crate::network::buildings::dummy::Counter;
use crate::network::{
    combat::{apply_unit_armor, unit_health_rule},
    world::*,
};

/// Local copy separates the mutable borrow of the effect list from updates
/// to health and shields. No event can move ahead of another effect.
struct Vitals {
    meter: Option<Counter>,
    credited: bool,
    health: f32,
    shield: f32,
    maximum: f32,
    armor: f32,
    killable: bool,
    aircraft: bool,
    lethal: bool,
    rule: f32,
}

impl Vitals {
    fn new(kind: i16, unit: &mut (impl StatusContainer + ?Sized), rule: f32) -> Self {
        let stats = unit_stats(kind);
        let meter = unit.status_meter().cloned();
        let (health, shield) = unit.status_vitals();
        let (health, shield) = (*health, *shield);
        let armor = meter
            .as_ref()
            .map_or_else(|| stats.map_or(0., |s| s.armor), |d| d.read().armor);
        Self {
            meter,
            credited: false,
            health,
            shield,
            maximum: stats.map_or(health, |s| s.health),
            armor,
            killable: stats.is_none_or(|s| s.killable),
            aircraft: stats.is_some_and(|s| s.create_wreck)
                && crate::game::content::unit_movement(kind).flying,
            lethal: false,
            rule,
        }
    }

    fn commit(self, unit: &mut (impl StatusContainer + ?Sized)) -> bool {
        let (health, shield) = unit.status_vitals();
        let changed = *health != self.health || *shield != self.shield;
        *health = self.health;
        *shield = self.shield;
        changed || self.credited
    }

    fn apply(&mut self, agg: StatusAggregate, impact: StatusImpact) {
        let raw = match impact {
            StatusImpact::Heal(amount) => {
                if self.aircraft || self.health > 0. {
                    self.health = (self.health + amount).min(self.maximum);
                }
                return;
            }
            StatusImpact::Pierce(n) => n,
            StatusImpact::Normal(n) => {
                apply_unit_armor(n, agg.armor_override.unwrap_or(self.armor))
            }
        };
        let scaled = scaled_damage(raw, agg.health, self.rule);
        if let Some(meter) = self.meter.as_mut() {
            meter.hit(scaled);
            self.credited = true;
            return;
        }
        let absorbed = self.shield.max(0.).min(scaled);
        self.shield -= absorbed;
        if self.killable && scaled > absorbed {
            self.health -= scaled - absorbed;
            self.lethal |= self.health <= 0.;
            // The remaining hull determines whether an aircraft lands
            // on this turn or keeps falling for another one.
            if !self.aircraft {
                self.health = self.health.max(0.);
            }
        }
    }
}

/// Keep the divisions separate to preserve the official f32 rounding.
pub(crate) fn scaled_damage(amount: f32, health: f32, rule: f32) -> f32 {
    if amount <= 0. || amount.is_nan() || health.is_nan() || rule.is_nan() {
        return 0.;
    }
    let damage = amount / health / rule.max(0.000_001);
    damage.max(0.)
}

/// The health at the end of a status list may be positive even if an
/// earlier entry killed the hull. The call cannot be undone by a later heal.
#[derive(Default)]
pub(crate) struct StatusUpdate {
    pub changed: bool,
    pub lethal: bool,
}

pub(crate) trait StatusContainer {
    fn status_effect(&self) -> i16;
    fn status_fields(&mut self) -> (&mut i16, &mut f32, &mut Vec<ActiveStatus>);
    fn statuses_ref(&self) -> &[ActiveStatus];
    fn unit_type_id(&self) -> i16;
    fn avatar_position(&self) -> Option<(f32, f32)> {
        None
    }
    fn status_team(&self) -> u8;
    fn status_vitals(&mut self) -> (&mut f32, &mut f32);
    fn status_meter(&self) -> Option<&Counter> {
        None
    }

    #[cfg(test)]
    fn apply_status(&mut self, status: i16, duration: f32) {
        self.change_status_scaled(status, duration, self.unit_type_id(), 1., false);
    }

    fn change_status_scaled(
        &mut self,
        status: i16,
        duration: f32,
        kind: i16,
        rule: f32,
        shorten: bool,
    ) -> bool {
        if !(1..=crate::game::status::STATUS_DYNAMIC).contains(&status)
            || immune_to_status(kind, status)
        {
            return false;
        }
        let reaction = {
            let (effect, time, statuses) = self.status_fields();
            if statuses.is_empty() && *effect >= 0 {
                statuses.push(ActiveStatus::simple(*effect, *time));
            }
            let reaction = crate::game::status::change_status(statuses, status, duration, shorten);
            (*effect, *time) = crate::game::status::sync_legacy_view(statuses);
            reaction
        };
        if reaction.pierce_damage > 0. || reaction.damage > 0. {
            let agg = self.status_aggregate_cached().unwrap_or_default();
            let mut vitals = Vitals::new(kind, self, rule);
            if reaction.pierce_damage > 0. {
                vitals.apply(agg, StatusImpact::Pierce(reaction.pierce_damage));
            }
            if reaction.damage > 0. {
                vitals.apply(agg, StatusImpact::Normal(reaction.damage));
            }
            vitals.commit(self);
        }
        // StatusComp unlocks the incoming effect even when a transition
        // consumes it immediately. Explicit removals do not unlock it.
        !shorten || duration != 0.
    }

    fn clear_statuses(&mut self) {
        let (effect, time, statuses) = self.status_fields();
        statuses.clear();
        *effect = -1;
        *time = 0.;
        self.set_status_aggregate_cache(StatusAggregate::default());
    }

    #[cfg(test)]
    fn tick_statuses(&mut self, delta: f32) -> bool {
        self.tick_statuses_scaled(delta, self.unit_type_id(), 1.)
    }

    #[cfg(test)]
    fn tick_statuses_scaled(&mut self, delta: f32, kind: i16, rule: f32) -> bool {
        self.tick_status_damage(delta, kind, rule).changed
    }

    /// A negative-health native restore has a controller until the first
    /// damaging effect penetrates its shield. Expiry alone is not a kill.
    fn tick_status_damage(&mut self, delta: f32, kind: i16, rule: f32) -> StatusUpdate {
        if self.status_effect() < 0 && self.statuses_ref().is_empty() {
            self.set_status_aggregate_cache(StatusAggregate::default());
            return StatusUpdate::default();
        }
        let mut vitals = Vitals::new(kind, self, rule);
        let (effect, time, statuses) = self.status_fields();
        if statuses.is_empty() && *effect >= 0 {
            statuses.push(ActiveStatus::simple(*effect, *time));
        }
        let (agg, changed) =
            crate::game::status::advance_statuses(statuses, delta, |agg, event| {
                vitals.apply(agg, event)
            });
        (*effect, *time) = crate::game::status::sync_legacy_view(statuses);
        self.set_status_aggregate_cache(agg);
        let lethal = vitals.lethal;
        StatusUpdate {
            changed: vitals.commit(self) || changed,
            lethal,
        }
    }

    fn status_multipliers_composite(&self) -> (f32, f32, f32) {
        crate::game::status::status_multipliers_composite(self.status_effect(), self.statuses_ref())
    }

    fn computed_status_aggregate(&self) -> crate::game::status::StatusAggregate {
        if self.statuses_ref().is_empty() && self.status_effect() >= 0 {
            crate::game::status::aggregate_statuses(&[crate::game::status::ActiveStatus::simple(
                self.status_effect(),
                1.0,
            )])
        } else {
            crate::game::status::aggregate_statuses(self.statuses_ref())
        }
    }

    fn status_aggregate_cached(&self) -> Option<crate::game::status::StatusAggregate> {
        None
    }

    fn set_status_aggregate_cache(&mut self, _agg: crate::game::status::StatusAggregate) {}

    fn status_aggregate(&self) -> crate::game::status::StatusAggregate {
        self.status_aggregate_cached()
            .unwrap_or_else(|| self.computed_status_aggregate())
    }

    fn refresh_status_aggregate(&mut self) {
        let agg = self.computed_status_aggregate();
        self.set_status_aggregate_cache(agg);
    }
}

/// The concrete world lookups are separate from the trait's local updates.
/// Neither lookup needs a second handle to the unit or player map.
pub(crate) fn status_kind(unit: &(impl StatusContainer + ?Sized), world: &DynamicWorld) -> i16 {
    if let Some((x, y)) = unit.avatar_position() {
        crate::network::wire::unit_control::player_core_unit_content_id(
            world,
            unit.status_team(),
            x,
            y,
        )
    } else {
        unit.unit_type_id()
    }
}

pub(crate) fn set_status_duration_in_world(
    unit: &mut (impl StatusContainer + ?Sized),
    world: &DynamicWorld,
    status: i16,
    seconds: f32,
) {
    let ticks = (seconds * 60.).clamp(-f32::MAX, f32::MAX);
    change_in_world(unit, world, status, ticks, true);
}

/// Keep permanent durations finite in JSON and translate the sentinel at
/// the TypeIO boundary. Multiple overrides share the same StatusEntry.
pub(crate) fn dynamic_status(
    unit: &mut impl StatusContainer,
) -> &mut crate::game::status::DynamicStatus {
    use crate::game::status::{sync_legacy_view, STATUS_DYNAMIC};
    let (effect, time, statuses) = unit.status_fields();
    if statuses.is_empty() && *effect > 0 {
        statuses.push(ActiveStatus::simple(*effect, *time));
    }
    let index = statuses
        .iter()
        .position(|s| s.effect == STATUS_DYNAMIC)
        .unwrap_or_else(|| {
            statuses.push(ActiveStatus::simple(STATUS_DYNAMIC, f32::MAX));
            statuses.len() - 1
        });
    (*effect, *time) = sync_legacy_view(statuses);
    statuses[index].dynamic.get_or_insert_default()
}

pub(crate) fn apply_status_in_world(
    unit: &mut (impl StatusContainer + ?Sized),
    world: &DynamicWorld,
    status: i16,
    duration: f32,
) {
    change_in_world(unit, world, status, duration, false);
}

fn change_in_world(
    unit: &mut (impl StatusContainer + ?Sized),
    world: &DynamicWorld,
    status: i16,
    duration: f32,
    shorten: bool,
) {
    if unit.change_status_scaled(
        status,
        duration,
        status_kind(unit, world),
        unit_health_rule(world, unit.status_team()),
        shorten,
    ) {
        crate::network::simulation::campaign::observed_status(world, status);
    }
}

pub(crate) fn status_multipliers_composite(
    legacy_effect: i16,
    statuses: &[crate::game::status::ActiveStatus],
) -> (f32, f32, f32) {
    crate::game::status::status_multipliers_composite(legacy_effect, statuses)
}

/// Official `UnitComp.isGrounded()` (`elevation < 0.001f`).
pub(crate) fn unit_is_grounded(elevation: f32) -> bool {
    elevation < 0.001
}

pub(crate) fn unit_is_flying(elevation: f32) -> bool {
    elevation >= 0.09
}

/// Unit.checkTarget uses two separate tests. During part of a boost,
/// neither ground nor air projectiles can hit the body.
pub(crate) fn unit_check_target(elevation: f32, air: bool, ground: bool) -> bool {
    (ground && unit_is_grounded(elevation)) || (air && unit_is_flying(elevation))
}

/// Official `StatusComp.update` floor gate: grounded and not hovering.
pub(crate) fn unit_receives_floor_status(unit_type: i16, elevation: f32) -> bool {
    if !unit_is_grounded(elevation) {
        return false;
    }
    !crate::game::content::unit_hovering(unit_type)
}

/// Official `Posc.floorOn()` for a world tile (air when a building occupies it).
/// Uses `World.toTile` (`Math.round(coord / 8)`).
pub(crate) fn floor_id_under_unit(
    world: &crate::network::world::DynamicWorld,
    x: f32,
    y: f32,
) -> i16 {
    use crate::network::combat::world_to_tile;
    let (tx, ty) = (world_to_tile(x), world_to_tile(y));
    if super::terrain::exposed(world, tx, ty) {
        crate::network::combat::floor_at_tile(world, tx, ty)
    } else {
        0
    }
}

/// Reapply the tile floor's status through the normal `apply_status` path.
pub(crate) fn reapply_floor_status<T: StatusContainer>(
    unit: &mut T,
    world: &crate::network::world::DynamicWorld,
    x: f32,
    y: f32,
    unit_type: i16,
    elevation: f32,
) -> bool {
    if !unit_receives_floor_status(unit_type, elevation) {
        return false;
    }
    use crate::network::combat::{floor_at_tile, world_to_tile};
    let (tx, ty) = (world_to_tile(x), world_to_tile(y));
    let (status, duration) = crate::game::content::floor_status(floor_at_tile(world, tx, ty));
    if status < 0 || duration <= 0.0 || !super::terrain::exposed(world, tx, ty) {
        return false;
    }
    apply_status_in_world(unit, world, status, duration);
    true
}

pub(crate) fn tick_unit_statuses_with_floor(
    unit: &mut crate::network::world::EnemyUnit,
    world: &crate::network::world::DynamicWorld,
    delta_ticks: f32,
) -> bool {
    tick_at(unit, world, delta_ticks, (unit.x, unit.y)).changed
}

/// A controller integrates velocity before steering. StatusComp observes
/// the tile reached by that same slide. Do not move the body twice or
/// sample the other side of a wall. A remote unit keeps its network pose.
pub(crate) fn tick_after_motion(
    unit: &mut EnemyUnit,
    world: &DynamicWorld,
    dt: f32,
    live: bool,
) -> (StatusUpdate, (f32, f32)) {
    use crate::network::combat::world_to_tile;
    let chassis = unit_stats(unit.unit_type).is_some_and(|s| s.tank || s.crawl || s.leg_count > 0);
    // A released or reloaded mining beam checks its radius against the
    // exact position reached by velocity, even on the same floor tile.
    let precise = chassis
        || unit
            .restored_activity
            .as_ref()
            .is_some_and(|a| a.mine.is_some());
    if !live
        || (!precise && !unit_receives_floor_status(unit.unit_type, unit.elevation))
        || matches!(unit.authority, UnitAuthority::Player { .. })
    {
        return (tick_at(unit, world, dt, (unit.x, unit.y)), (unit.x, unit.y));
    }
    let (dx, dy) = (unit.velocity_x * dt, unit.velocity_y * dt);
    let limited = world.wave_rules.read().limit_map_area;
    let mut at = (unit.x, unit.y);
    if limited
        || (precise && (dx != 0. || dy != 0.))
        || world_to_tile(unit.x) != world_to_tile(unit.x + dx)
        || world_to_tile(unit.y) != world_to_tile(unit.y + dy)
    {
        at = super::collision::slide(world, unit, dx, dy);
        if limited && unit_stats(unit.unit_type).is_some_and(|s| s.bounded) {
            let mut view = unit.clone();
            (view.x, view.y) = at;
            super::bound_chassis(world, &mut view, dt);
            at = (view.x, view.y);
        }
    }
    (tick_at(unit, world, dt, at), at)
}

fn tick_at(
    unit: &mut EnemyUnit,
    world: &DynamicWorld,
    delta_ticks: f32,
    at: (f32, f32),
) -> StatusUpdate {
    reapply_floor_status(unit, world, at.0, at.1, unit.unit_type, unit.elevation);
    unit.tick_status_damage(
        delta_ticks,
        unit.unit_type,
        unit_health_rule(world, unit.team),
    )
}

pub(crate) fn immune_to_status(unit_type: i16, status_effect: i16) -> bool {
    (0..32).contains(&status_effect)
        && crate::game::unit_types::unit_stats(unit_type)
            .is_some_and(|s| s.immunities & (1 << status_effect) != 0)
}
