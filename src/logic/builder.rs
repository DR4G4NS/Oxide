//! A processor updates a unit's build queue independently of movement,
//! mining and aiming. Only accepted requests replace the previous order.
use super::{
    executor::{ExecutorState, LObject, LVar},
    view::WorldView,
};
use crate::{
    game::content::{block_size, plan_rotation},
    network::{
        buildings::{
            construction::{dynamic_at, replacement::break_allowed, sites},
            data::Object,
        },
        combat::{effective_unit_build_speed, world_to_tile},
        world::UnitBuildPlan,
    },
};

fn config(value: &LVar) -> Vec<u8> {
    if value.isobj
        && matches!(
            value.objval,
            LObject::Building(_)
                | LObject::Item(_)
                | LObject::Block(_)
                | LObject::Liquid(_)
                | LObject::Status(_)
                | LObject::UnitType(_)
                | LObject::Weather(_)
        )
    {
        if let Ok(raw) = Object::encode(&value.objval) {
            return raw.bytes().to_vec();
        }
    }
    vec![0]
}

impl WorldView<'_> {
    fn plan_position(&self, x: f64, y: f64, offset: f32) -> Option<i32> {
        // Logic coordinates are in tiles. Even-sized blocks apply the
        // half-tile adjustment after conversion to world units.
        let tx = world_to_tile(x as f32 * 8. - offset);
        let ty = world_to_tile(y as f32 * 8. - offset);
        ((0..self.world.width).contains(&tx) && (0..self.world.height).contains(&ty))
            .then_some((tx << 16) | ty)
    }

    fn builder_team(&self, id: i32) -> Option<u8> {
        self.world
            .enemies
            .get(&id)
            .filter(|u| effective_unit_build_speed(u).is_some_and(|speed| speed > 0.))
            .map(|u| u.team)
    }

    fn replace_build(&self, id: i32, plan: Option<UnitBuildPlan>) {
        if let Some(mut unit) = self.world.enemies.get_mut(&id) {
            unit.build_plans.clear();
            if let Some(p) = plan {
                unit.update_building = true;
                unit.build_plans.push(p);
            }
        }
    }

    pub fn ucontrol_build(
        &self,
        state: &ExecutorState,
        x: f64,
        y: f64,
        block: i16,
        rotation: f64,
        value: &LVar,
    ) {
        let Some(id) = state.bound_unit else {
            return;
        };
        let Some(team) = self.builder_team(id) else {
            return;
        };
        {
            let rules = self.world.wave_rules.read();
            if !(state.privileged || rules.logic_unit_build)
                || crate::game::environment::environment(block).visibility == 0
                || (rules.details.sector.is_some()
                    && !rules.is_ai_team(team)
                    && !sites::researched(self.world, block))
            {
                return;
            }
        }
        let offset = if block_size(block).is_multiple_of(2) {
            0.5
        } else {
            0.
        };
        let rotation = (rotation as i32).rem_euclid(4) as u8;
        let position = self.plan_position(x, y, offset);
        let plan = UnitBuildPlan {
            position: position.unwrap_or(-1),
            breaking: false,
            block,
            rotation: plan_rotation(block, rotation),
            config: config(value),
        };
        // Even a legal request outside the map updates LogicAI's reusable plan.
        if let Some(mut ai) = self.world.game_state.extras.logic_controls.get_mut(&id) {
            ai.last_plan = Some(plan.clone());
        }
        let queue = position.is_some_and(|p| {
            !dynamic_at(self.world, p).is_some_and(|t| t.block == block && t.rotation == rotation)
        });
        self.replace_build(id, queue.then_some(plan));
    }

    pub fn ucontrol_deconstruct(&self, state: &ExecutorState, x: f64, y: f64) {
        let Some(id) = state.bound_unit else {
            return;
        };
        if !(state.privileged || self.world.wave_rules.read().logic_unit_deconstruct) {
            return;
        }
        let Some(team) = self.builder_team(id) else {
            return;
        };
        let plan = self.plan_position(x, y, 0.).and_then(|position| {
            if !break_allowed(self.world, team, position) {
                return None;
            }
            let mut plan = self
                .world
                .game_state
                .extras
                .logic_controls
                .get(&id)
                .and_then(|ai| ai.last_plan.clone())
                .unwrap_or_else(|| UnitBuildPlan {
                    config: vec![0],
                    ..Default::default()
                });
            plan.position = position;
            plan.breaking = true;
            Some(plan)
        });
        self.replace_build(id, plan);
    }
}
