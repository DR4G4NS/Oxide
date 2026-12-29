//! Random ground waves add one category of strategic destinations to
//! the ordinary core field. Every qualifying building in that category
//! is a source. The path cost decides which one a unit approaches.
use super::*;
use crate::{engine::arc_rand::ArcRand, network::combat::enemy::navigation_index};
use std::sync::atomic::Ordering;

pub(super) fn extend(
    lanes: &Lanes,
    world: &DynamicWorld,
    team: u8,
    class: NavigationClass,
    goals: &mut Vec<usize>,
) {
    let seed = if lanes.waves {
        world.game_state.wave.load(Ordering::Relaxed) as i32
    } else {
        // A JVM uses the identity hash of its cached flow field. It is
        // absent from saves. Use the cache key as a stable local identity.
        let field_id = i32::from(team) * 4 + class as i32;
        field_id.wrapping_add((*world.game_state.simulation_time.read() / 5400.) as i32)
    };
    // BlockFlag ordinals for storage, generator, launch pad, factory,
    // repair, battery, reactor and drill. The same flag can be drawn twice.
    const FLAGS: [u8; 8] = [1, 2, 11, 4, 5, 6, 7, 9];
    let mut rng = ArcRand::new(i64::from(seed));
    let tries: [u32; 5] = std::array::from_fn(|_| 1 << FLAGS[rng.below(8) as usize]);
    let mut options = Vec::new();
    targeting::visit_structures(world, |b| {
        if b.team != team && (b.team != 0 || lanes.capture) && b.health > 0. {
            let flags = block_stats(b.block).flags;
            if let Some(rank) = tries.iter().position(|mask| flags & mask != 0) {
                options.push((rank, b));
            }
        }
    });
    // Do not inspect an inventory under a tile iterator. Select after
    // availability checks, since a whole category can be out of inputs.
    let start = goals.len();
    let mut best = tries.len();
    for (rank, b) in options {
        if rank > best || !flight::available(world, b) {
            continue;
        }
        let Some(cell) = navigation_index(world, b.pos >> 16, i32::from(b.pos as i16)) else {
            continue;
        };
        if rank < best {
            goals.truncate(start);
            best = rank;
        }
        goals.push(cell);
    }
    // A cache comparison must not depend on DashMap shard iteration.
    goals[start..].sort_unstable();
}
