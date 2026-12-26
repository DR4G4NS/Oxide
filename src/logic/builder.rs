//! LExecutor addresses a builder's own queue. Its current movement, mining
//! and aiming instructions are independent of construction requests.
use super::{
    executor::{ExecutorState, LObject, LVar},
    view::WorldView,
};
use crate::{
    game::content::{block_size, is_player_buildable},
    network::{
        buildings::construction::{
            dynamic_at, effective_block, effective_building_team, is_construct_block,
        },
        combat::{effective_unit_build_speed, world_to_tile},
        world::UnitBuildPlan,
    },
};

fn config(value: &LVar) -> Vec<u8> {
    if value.isobj {
        if let LObject::Building(pos) = value.objval {
            let mut bytes = vec![12];
            bytes.extend_from_slice(&pos.to_be_bytes());
            return bytes;
        }
        if let Some(bytes) = super::control::selection(0xf, &value.objval) {
            return bytes;
        }
    }
    vec![0]
}

impl WorldView<'_> {
    fn plan_position(&self, x: f64, y: f64, offset: f32) -> Option<i32> {
        // The logic coordinates are in tiles. LExecutor applies the
        // offset of an even-sized block after converting to world units.
        let tx = world_to_tile(x as f32 * 8. - offset);
        let ty = world_to_tile(y as f32 * 8. - offset);
        ((0..self.world.width).contains(&tx) && (0..self.world.height).contains(&ty))
            .then_some((tx << 16) | ty)
    }

    fn replace_build(&self, id: i32, plan: Option<UnitBuildPlan>) {
        if let Some(mut unit) = self.world.enemies.get_mut(&id) {
            if !effective_unit_build_speed(&unit).is_some_and(|speed| speed > 0.) {
                return;
            }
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
        if !(state.privileged || self.world.wave_rules.read().logic_unit_build)
            || crate::game::environment::environment(block).visibility == 0
        {
            return;
        }
        if let Some(mut ai) = self.world.game_state.extras.logic_controls.get_mut(&id) {
            ai.last_plan_block = block;
        }
        let offset = if block_size(block).is_multiple_of(2) {
            0.5
        } else {
            0.
        };
        let rotation = (rotation as i32).rem_euclid(4) as u8;
        let plan = self.plan_position(x, y, offset).and_then(|position| {
            if dynamic_at(self.world, position)
                .is_some_and(|t| t.block == block && t.rotation == rotation)
            {
                return None;
            }
            Some(UnitBuildPlan {
                position,
                breaking: false,
                block,
                rotation,
                config: config(value),
            })
        });
        self.replace_build(id, plan);
    }

    pub fn ucontrol_deconstruct(&self, state: &ExecutorState, x: f64, y: f64) {
        let Some(id) = state.bound_unit else {
            return;
        };
        if !(state.privileged || self.world.wave_rules.read().logic_unit_deconstruct) {
            return;
        }
        let Some(team) = self.world.enemies.get(&id).map(|u| u.team) else {
            return;
        };
        let plan = self.plan_position(x, y, 0.).and_then(|position| {
            let mut block = effective_block(self.world, position);
            let owner = effective_building_team(self.world, position);
            if owner != team && owner != 0 {
                return None;
            }
            if is_construct_block(block) {
                block = dynamic_at(self.world, position)?
                    .stored_amount
                    .try_into()
                    .ok()?;
            }
            if !is_player_buildable(block, true) || matches!(block, 339..=344) {
                return None;
            }
            Some(UnitBuildPlan {
                position,
                breaking: true,
                block: self
                    .world
                    .game_state
                    .extras
                    .logic_controls
                    .get(&id)
                    .map_or(0, |ai| ai.last_plan_block),
                rotation: 0,
                config: vec![0],
            })
        });
        self.replace_build(id, plan);
    }
}
