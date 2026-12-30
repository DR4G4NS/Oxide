//! Privileged property writes share one set of limits for autonomous units,
//! possessed units and the separate core ship. Publish only the changed field
//! to the pilot so a concurrent input or inventory transfer is preserved.
use super::{LAccess, LObject, LVar, SetPropKey, WorldView};
use crate::network::{
    combat::{avatar, damage_player, kill_enemy},
    units::{controller::controlling_session_for_unit, unit_fields::stack_record},
    world::{ControlledUnit, EnemyUnit, UnitAuthority},
};
use std::sync::atomic::Ordering;

impl WorldView<'_> {
    /// Official ApplyEffectI: apply or unapply a status object on a unit object.
    /// Duration is seconds (`* 60` ticks). Unknown effects no-op.
    pub fn apply_effect(&self, clear: bool, status: i16, unit: &LVar, duration_seconds: f64) {
        let LObject::Unit(id) = unit.objval else {
            return;
        };
        if status <= 0 {
            return;
        }
        let apply_to = |target: &mut dyn crate::network::units::StatusContainer| {
            if clear {
                let (effect_field, duration_field, statuses) = target.status_fields();
                if statuses.is_empty() && *effect_field != status {
                    return;
                }
                statuses.retain(|entry| entry.effect != status);
                let (legacy, time) = crate::game::status::sync_legacy_view(statuses);
                *effect_field = legacy;
                *duration_field = time;
            } else {
                crate::network::units::apply_status_in_world(
                    target,
                    self.world,
                    status,
                    (duration_seconds as f32) * 60.0,
                );
            }
        };
        if let Some(mut enemy) = self.world.enemies.get_mut(&id) {
            enemy.status_agg.get_or_insert_default();
            apply_to(&mut *enemy);
            let dead = enemy.health <= 0.;
            drop(enemy);
            if dead {
                kill_enemy(self.world, self.out, id);
            }
        } else if !self.world.edit_falling_unit(id, self.out, false, |body| {
            body.status_agg.get_or_insert_default();
            apply_to(body);
            true
        }) {
            let Some(mut player) = self.world.players.get_mut(&id).filter(|p| !p.dead) else {
                return;
            };
            apply_to(&mut *player);
            let dead = player.health <= 0.;
            drop(player);
            if dead {
                damage_player(self.world, self.out, id, 0., -1, 0.);
            }
        }
        self.world.persistence_dirty.store(true, Ordering::Relaxed);
    }

    pub(super) fn set_unit_prop(&self, id: i32, key: &SetPropKey, value: &LVar) {
        if matches!(key, SetPropKey::Access(LAccess::PayloadType)) && value.isobj {
            crate::network::economy::payload::set_cargo(self.world, id, &value.objval);
            return;
        }

        if let Some(mut live) = self.world.enemies.get_mut(&id) {
            if !self.write_property(&mut live, key, value) {
                return;
            }
            let dead = live.health <= 0.;
            let controlled =
                matches!(live.authority, UnitAuthority::Player { .. }).then(|| live.clone());
            drop(live);
            if dead {
                // A later instruction in the same program can write to
                // the dead body, but cannot undo the first lethal hit.
                kill_enemy(self.world, self.out, id);
            } else if let Some(body) = controlled {
                if let Some(pilot) = controlling_session_for_unit(self.world, id) {
                    self.publish_property(pilot.unit_id, &body, key, false);
                }
            }
            self.world.persistence_dirty.store(true, Ordering::Relaxed);
            return;
        }
        if let Some(mut body) = avatar::body(self.world, id) {
            if self.write_property(&mut body, key, value) {
                self.publish_property(id, &body, key, true);
            }
        } else if self.world.edit_falling_unit(
            id,
            self.out,
            matches!(key, SetPropKey::Access(LAccess::Health)),
            |unit| self.write_property(unit, key, value),
        ) {
            self.world.persistence_dirty.store(true, Ordering::Relaxed);
        }
    }

    fn write_property(&self, unit: &mut EnemyUnit, key: &SetPropKey, value: &LVar) -> bool {
        // Before a body's first turn the status multipliers are still
        // neutral. Later writes preserve the previous pass's cached values.
        if matches!(
            key,
            SetPropKey::Status(_) | SetPropKey::Access(LAccess::Armor | LAccess::Speed)
        ) {
            unit.status_agg.get_or_insert_default();
        }
        match key {
            SetPropKey::Access(LAccess::Health) => {
                let max = crate::game::unit_types::unit_stats(unit.unit_type)
                    .map(|spec| spec.health)
                    .unwrap_or(unit.health.max(1.0));
                unit.health = (value.num() as f32).clamp(0.0, max);
            }
            SetPropKey::Access(LAccess::Shield) => {
                unit.shield = (value.num() as f32).max(0.0);
            }
            SetPropKey::Access(LAccess::X) => unit.x = value.num() as f32 * 8.0,
            SetPropKey::Access(LAccess::Y) => unit.y = value.num() as f32 * 8.0,
            SetPropKey::Access(LAccess::Team) => {
                if let Some(team) = crate::logic::executor::lvar_team(value) {
                    unit.team = team;
                } else {
                    unit.team = value.num() as i32 as u8;
                }
            }
            SetPropKey::Access(LAccess::VelocityX) => {
                unit.velocity_x = (value.num() * 8.0 / 60.0) as f32
            }
            SetPropKey::Access(LAccess::VelocityY) => {
                unit.velocity_y = (value.num() * 8.0 / 60.0) as f32
            }
            SetPropKey::Access(LAccess::Speed) => {
                let speed = crate::game::unit_types::unit_stats(unit.unit_type)
                    .map_or(0., |s| s.speed * 60. / 8.);
                let requested = (value.num() as f32).clamp(0., 1000.);
                let data = crate::network::units::dynamic_status(unit);
                if speed > 0. {
                    data.speed = requested / speed;
                    data.stationary_speed = None;
                } else {
                    use crate::game::status::StationarySpeed;
                    data.speed = 1.;
                    data.stationary_speed = Some(if requested > 0. {
                        StationarySpeed::Infinite
                    } else {
                        StationarySpeed::Undefined
                    });
                }
            }
            SetPropKey::Access(LAccess::Armor) => {
                crate::network::units::dynamic_status(unit).armor_override =
                    Some((value.num() as f32).clamp(0., f32::MAX));
            }
            SetPropKey::Status(status) => {
                crate::network::units::set_status_duration_in_world(
                    unit,
                    self.world,
                    *status,
                    value.num() as f32,
                );
            }
            SetPropKey::Access(LAccess::Flag) => unit.flag = value.num(),
            SetPropKey::Access(LAccess::Rotation) => unit.rotation = value.num() as f32,
            SetPropKey::Item(item) => {
                let capacity = crate::game::unit_types::unit_stats(unit.unit_type)
                    .map_or(0, |spec| spec.item_capacity);
                let amount = (value.num() as i32).clamp(0, capacity);
                unit.set_stack(*item, amount);
            }
            _ => return false,
        }
        true
    }

    fn publish_property(&self, id: i32, body: &EnemyUnit, key: &SetPropKey, core: bool) {
        let UnitAuthority::Player { player_id } = body.authority else {
            return;
        };
        let expected = if core {
            ControlledUnit::Core
        } else {
            ControlledUnit::Standard(body.id)
        };
        {
            let Some(mut session) = self
                .world
                .player_sessions
                .get_mut(&id)
                .filter(|s| s.id == player_id && s.controlled_unit == expected)
            else {
                return;
            };
            match key {
                SetPropKey::Access(LAccess::X) => session.x = body.x,
                SetPropKey::Access(LAccess::Y) => session.y = body.y,
                SetPropKey::Access(LAccess::VelocityX) => session.velocity_x = body.velocity_x,
                SetPropKey::Access(LAccess::VelocityY) => session.velocity_y = body.velocity_y,
                SetPropKey::Access(LAccess::Rotation) => session.rotation = body.rotation,
                SetPropKey::Item(_) => {
                    let (item, count) = stack_record(body);
                    session.carried_item = item;
                    session.carried_amount = count;
                }
                _ => {}
            }
        }
        if !core && !matches!(key, SetPropKey::Access(LAccess::Team)) {
            return;
        }
        let Some(mut player) = self
            .world
            .players
            .get_mut(&id)
            .filter(|p| p.player_id == player_id && !p.dead)
        else {
            return;
        };
        if core {
            player.core_kind = Some(body.unit_type);
        }
        match key {
            SetPropKey::Access(LAccess::Team) => player.team = body.team,
            SetPropKey::Access(LAccess::X) => player.x = body.x,
            SetPropKey::Access(LAccess::Y) => player.y = body.y,
            SetPropKey::Access(LAccess::Health) => player.health = body.health,
            SetPropKey::Access(LAccess::Shield) => player.shield = body.shield,
            SetPropKey::Access(LAccess::Flag) => player.flag = body.flag,
            SetPropKey::Status(_) | SetPropKey::Access(LAccess::Speed | LAccess::Armor) => {
                player.health = body.health;
                player.shield = body.shield;
                player.status_effect = body.status_effect;
                player.status_duration = body.status_duration;
                player.statuses.clone_from(&body.statuses);
            }
            _ => return,
        }
        let profile = player.clone();
        drop(player);
        if profile.health <= 0. {
            damage_player(self.world, self.out, id, 0., -1, 0.);
        } else {
            self.world
                .player_profiles
                .insert(profile.uuid.clone(), profile);
            self.world.persistence_dirty.store(true, Ordering::Relaxed);
        }
    }
}
