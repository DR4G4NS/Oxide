//! Inventory, campaign rates and objective counts are separate observations.
//! An incoming belt item calls handleItem. A miner or player calls handleStack,
//! even when the unit is carrying only one item.
use super::{capacity_for_owner, team_core_snapshot, DynamicWorld, ITEM_COUNT};
use crate::{
    game::content::{block_stats, is_core, item_stats},
    network::{
        buildings::construction::base_block, economy::inventory::items_for_owner_mut,
        simulation::campaign::core_delta,
    },
    state::game_state::GameStats,
};

fn non_buildable(block: i16, item: i16) -> bool {
    block_stats(block).incinerate_non_buildable && item_stats(item).is_some_and(|s| !s.buildable)
}

fn limit(burn: bool, capacity: impl FnOnce() -> i32) -> i32 {
    if burn {
        i32::MAX / 2
    } else {
        capacity()
    }
}

/// CoreBuild.getMaximumAccepted is also the inventory level used by
/// infinite-resource teams. At that level acceptStack returns zero even
/// when the core can still burn single items offered by a conveyor.
pub(crate) fn max_accepted(w: &DynamicWorld, team: u8) -> i32 {
    let burn = w.wave_rules.read_recursive().core_incinerates;
    limit(burn, || super::core_item_capacity(w, team))
}

/// A linked storage building forwards single items to its particular core.
/// Its own full-storage effect suppresses the core's effect. A successful
/// forwarding can leave that flag set until the next incineration.
pub(crate) fn offer(
    w: &DynamicWorld,
    team: u8,
    core: (i32, i16),
    linked: bool,
    item: i16,
    send: bool,
) -> bool {
    let r = w.wave_rules.read_recursive();
    let (burn, owner) = (r.core_incinerates, r.default_team == team);
    drop(r);
    let cap = capacity_for_owner(w, team);
    if cap <= 0 {
        return false;
    }
    if !send {
        return burn
            || crate::network::economy::inventory::items_for_owner(&w.game_state, team)
                .get(item as usize)
                .copied()
                .unwrap_or(0)
                < cap;
    }
    let state = &w.game_state;
    let (pos, block) = core;
    let reject = non_buildable(block, item);
    let mut items = items_for_owner_mut(w, team);
    items.resize(ITEM_COUNT, 0);
    let stored = &mut items[item as usize];
    let full = *stored >= cap;
    if full && !burn {
        return false;
    }
    if !full && !reject {
        *stored = (*stored).max(0) + 1;
    }
    drop(items);

    if owner {
        GameStats::bump_amount(&mut state.game_stats.write().core_item_count, item, 1);
        if !reject {
            core_delta(w, team, item, 1);
        }
    }
    if full || reject {
        let quiet = state.extras.suppressed_core_effects.lock().remove(&pos);
        if (linked && full) || (!linked && !quiet) {
            // The effect is graphical but its chance roll advances the shared RNG.
            state.extras.destruction.lock().rand.next_float();
        }
    } else if linked {
        state.extras.suppressed_core_effects.lock().insert(pos);
    }
    true
}

enum Operation {
    Offered,
    WholeStack,
    Set,
}

pub(crate) fn set(w: &DynamicWorld, team: u8, block: i16, item: i16, amount: i32) {
    deposit(w, team, block, item, amount, Operation::Set);
}

/// Return the number removed from the source. Linked storage uses its
/// core's acceptance limit but adds directly to the shared module.
pub(crate) fn stack(w: &DynamicWorld, team: u8, block: i16, item: i16, amount: i32) -> i32 {
    deposit(w, team, block, item, amount, Operation::Offered)
}

fn deposit(w: &DynamicWorld, team: u8, block: i16, item: i16, amount: i32, op: Operation) -> i32 {
    if !(0..ITEM_COUNT as i16).contains(&item) || amount < 0 {
        return 0;
    }
    let cap = capacity_for_owner(w, team);
    if cap <= 0 {
        return 0;
    }
    let burn = w.wave_rules.read_recursive().core_incinerates;
    let mut items = items_for_owner_mut(w, team);
    items.resize(ITEM_COUNT, 0);
    let stored = &mut items[item as usize];
    *stored = (*stored).max(0);
    let room = limit(burn, || cap).saturating_sub(*stored).max(0);
    let accepted = match op {
        // SetPropI uses removeStack for both the core and linked storage.
        Operation::Set if amount <= *stored => {
            let delta = amount - *stored;
            *stored = amount;
            drop(items);
            core_delta(w, team, item, delta);
            return 0;
        }
        Operation::Set => (amount - *stored).min(room),
        _ if room == 0 || amount == 0 => return 0,
        Operation::WholeStack => amount,
        Operation::Offered => amount.min(room),
    };
    if !is_core(block) {
        *stored = stored.saturating_add(accepted);
    } else if !non_buildable(block, item) {
        *stored = stored.saturating_add(accepted).min(cap);
        drop(items);
        core_delta(w, team, item, accepted);
    }
    accepted
}

/// Unit AI may hand over the entire stack when even one item fits. Resolve
/// the receiving core itself in mixed networks, independent of team order.
pub(crate) fn at_core(
    w: &DynamicWorld,
    team: u8,
    pos: i32,
    item: i16,
    amount: i32,
    all_if_accepted: bool,
) -> i32 {
    let block = team_core_snapshot(w, team)
        .into_iter()
        .find(|c| c.position == pos)
        .map(|c| c.block)
        .or_else(|| w.tiles.get(&pos).map(|t| t.block))
        .unwrap_or_else(|| base_block(w, pos));
    let block = if is_core(block) { block } else { 339 };
    deposit(
        w,
        team,
        block,
        item,
        amount,
        if all_if_accepted {
            Operation::WholeStack
        } else {
            Operation::Offered
        },
    )
}
