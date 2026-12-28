//! Heat exchange on a rejected pressure transfer. Passive dumping from
//! neighbours, including tanks and factories, never takes this branch.
use crate::{
    game::content::{block_stats, liquid_stats},
    network::{
        buildings::base::set_liquid,
        combat::damage_building,
        outbound::FrameEmit,
        wire::{coalesce_build_health, encode_build_destroyed_frame},
        world::{DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

pub(super) fn blocked(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    pending: &mut HashMap<i32, f32>,
    from: &DynamicTile,
    to: &DynamicTile,
    dt: f32,
) -> bool {
    let id = from.stored_liquid;
    let (Some(a), Some(b)) = (liquid_stats(id), liquid_stats(to.stored_liquid)) else {
        return false;
    };
    let src = block_stats(from.block);
    let dest = block_stats(to.block);
    if !a.block_reactive
        || !b.block_reactive
        || dest.liquid_filter & (1 << id) != 0
        || from.liquid_amount / src.liquid_capacity * src.liquid_pressure <= 0.1
        || to.liquid_amount / dest.liquid_capacity <= 0.1
    {
        return false;
    }
    if a.temperature > 0.7 && b.flammability > 0.3 || b.temperature > 0.7 && a.flammability > 0.3 {
        for pos in [from.position, to.position] {
            match damage_building(world, pos, dt) {
                Some((true, _)) => {
                    pending.remove(&pos);
                    if let Ok(frame) = encode_build_destroyed_frame(pos) {
                        out.broadcast(frame);
                    }
                }
                Some((false, hp)) => coalesce_build_health(pending, pos, hp),
                None => {}
            }
        }
    } else if a.temperature > 0.7 && b.temperature < 0.55
        || b.temperature > 0.7 && a.temperature < 0.55
    {
        let Some(mut sender) = world
            .tiles
            .get_mut(&from.position)
            .filter(|t| t.identity() == from.identity() && t.stored_liquid == id)
        else {
            return false;
        };
        let left = (sender.liquid_amount - 0.7 * dt).max(0.);
        set_liquid(&mut sender, id, left);
    } else {
        return false;
    }
    // Fire and steam have different effect rates but both sample a
    // single chance after applying damage or removing the liquid.
    world.game_state.extras.destruction.lock().rand.next_float();
    true
}
