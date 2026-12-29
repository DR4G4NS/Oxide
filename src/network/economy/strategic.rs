//! Both the ground flow field and airborne strategic scans consider
//! the current consumer state, even between production intervals.
use super::{crafting, drilling, generators};
use crate::{
    game::{content::block_stats, production::recipe},
    network::world::{DynamicTile, DynamicWorld},
};

pub(crate) fn active(world: &DynamicWorld, t: &DynamicTile) -> bool {
    let stats = block_stats(t.block);
    if stats.flags & (1 << 6) != 0 && stats.power_capacity > 0. {
        return t.power_stored / stats.power_capacity > 0.001;
    }
    if matches!(t.block, 384 | 385 | 397) {
        return super::stations::targetable(t, world.game_state.simulation_time.tick());
    }
    if !t.enabled || t.stored_amount > 0 || t.inventory.iter().any(|&(_, n)| n > 0) {
        return true;
    }
    // A full output is still a strategic target. Only the no-input
    // interval of the last sampled consumption cycle disqualifies it.
    let phase = (world.game_state.simulation_time.tick() / 30.).fract();
    let supplied = |efficiency: f32| f64::from(efficiency) > phase;
    if matches!(t.block, 426 | 427) {
        // A fully charged pad stops drawing power until the next launch.
        // It remains a target while waiting for the rest of its cargo.
        return crate::game::building::pad(t.block)
            .is_some_and(|s| t.production_progress >= s.duration)
            || supplied(crate::network::buildings::landing::sample(
                t,
                t.power_stored,
            ));
    }
    if drilling::handles(t.block) {
        return drilling::Cycle::get(t).is_some_and(|c| supplied(c.efficiency))
            || !drilling::wants_output(world, t);
    }
    if crafting::handles(t.block) {
        let cycle = crafting::Craft::get(t).unwrap_or_default();
        if recipe(t.block).is_some_and(|r| r.heat > 0.) && cycle.heat <= 0. {
            return false;
        }
        return supplied(cycle.efficiency) || !crafting::wants_output(world, t);
    }
    if generators::handles(t.block) {
        return generators::Run::get(t).is_some_and(|run| supplied(run.efficiency));
    }
    true
}
