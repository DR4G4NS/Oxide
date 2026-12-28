//! Live changes of a team's core network. A save can contain a copy of
//! the same module on every linked storage block. Only a newly attached,
//! previously independent storage block brings items into a running game.
use super::{
    capacity_for_owner, core_block_capacity, core_merge_storage_capacity, touches_core, ITEM_COUNT,
};
use crate::{
    compat_target::SimulationVersion,
    network::{
        economy::inventory::items_for_owner_mut,
        world::{
            register_team_core, team_core_snapshot, unregister_team_core, DynamicWorld, TeamCore,
        },
    },
};

type Stock = Vec<i32>;

fn current(world: &DynamicWorld) -> bool {
    world.game_state.simulation_version == SimulationVersion::Current
}

fn add(items: &mut [i32], extra: &[(i16, i32)]) {
    for &(item, n) in extra {
        if let Some(total) = items.get_mut(item as usize) {
            *total = total.saturating_add(n.max(0));
        }
    }
}

fn clamp(world: &DynamicWorld, team: u8) {
    let cap = capacity_for_owner(world, team);
    if cap > 0 {
        for amount in items_for_owner_mut(world, team).iter_mut() {
            *amount = (*amount).clamp(0, cap);
        }
    }
}

/// Retiring an ordinary belt or wall cannot change any core's capacity.
pub(crate) fn storage_removed(world: &DynamicWorld, team: u8, block: i16) {
    if core_merge_storage_capacity(block) > 0 {
        clamp(world, team);
    }
}

fn store(world: &DynamicWorld, pos: i32, items: Vec<(i16, i32)>) {
    if let Some(mut t) = world.tiles.get_mut(&pos) {
        t.inventory.clone_from(&items);
    }
    if let Some(mut b) = world.base_buildings.get_mut(&pos) {
        b.inventory = items;
    }
}

/// Keep the shared module in one place. This also discards a duplicated
/// inventory when the previous build links a block without importing it.
fn absorb(world: &DynamicWorld, team: u8, pos: i32) {
    let contents = world
        .tiles
        .get(&pos)
        .map(|t| t.inventory.clone())
        .or_else(|| world.base_buildings.get(&pos).map(|b| b.inventory.clone()))
        .unwrap_or_default();
    if !contents.is_empty() && current(world) {
        let mut all = items_for_owner_mut(world, team);
        all.resize(ITEM_COUNT, 0);
        add(&mut all, &contents);
    }
    store(world, pos, Vec::new());
}

/// Return neighbors that change from local to shared storage (or back)
/// when this core joins or leaves. A warehouse touching another core
/// remains linked and contributes capacity only once.
fn exclusive(world: &DynamicWorld, team: u8, core: &TeamCore) -> Vec<(i32, i32)> {
    let cores = team_core_snapshot(world, team);
    let mut links = std::collections::BTreeMap::new();
    let mut visit = |pos, owner, block, cells: &[i32]| {
        let capacity = core_merge_storage_capacity(block);
        if capacity > 0
            && owner == team
            && touches_core(cells, core)
            && !cores
                .iter()
                .any(|other| other.position != core.position && touches_core(cells, other))
        {
            links.insert(pos, capacity);
        }
    };
    for b in world.base_buildings.iter() {
        visit(b.position, b.team, b.block, &b.occupied);
    }
    for t in world.tiles.iter() {
        visit(t.position, t.team, t.block, &t.occupied);
    }
    links.into_iter().collect()
}

pub(crate) fn storage_added(world: &DynamicWorld, team: u8, pos: i32, block: i16, cells: &[i32]) {
    if core_merge_storage_capacity(block) > 0
        && team_core_snapshot(world, team)
            .iter()
            .any(|core| touches_core(cells, core))
    {
        absorb(world, team, pos);
        clamp(world, team);
    }
}

/// Called after registration for actual gameplay placements. Loading a
/// map goes through register_team_core alone and never sums saved copies.
pub(crate) fn core_added(world: &DynamicWorld, team: u8, position: i32) {
    if let Some(core) = team_core_snapshot(world, team)
        .into_iter()
        .find(|c| c.position == position)
    {
        for (pos, _) in exclusive(world, team, &core) {
            absorb(world, team, pos);
        }
        clamp(world, team);
    }
}

fn portion(snapshot: &[i32], capacity: i32, total: i32) -> Stock {
    snapshot
        .iter()
        .map(|&n| {
            if total <= 0 {
                0
            } else {
                ((n as f32 * capacity as f32 / total as f32) as i32).clamp(0, capacity)
            }
        })
        .collect()
}

fn subtract(items: &mut [i32], share: &[i32]) {
    for (n, &taken) in items.iter_mut().zip(share) {
        *n = n.saturating_sub(taken).max(0);
    }
}

/// 160.5 keeps a shared ItemModule if a core leaves a multi-core
/// team for a team without a core. Keep every alias one hop from its
/// physical module. Team 1 uses the legacy field and must stay a root.
fn legacy_link(world: &DynamicWorld, owner: u8, newcomer: u8) {
    let mut links = world.game_state.extras.legacy_core_links.write();
    let root = links.get(&owner).copied().unwrap_or(owner);
    if newcomer == 1 {
        for target in links.values_mut().filter(|t| **t == root) {
            *target = 1;
        }
        links.insert(root, 1);
    } else {
        links.insert(newcomer, root);
    }
}

/// Detach an eliminated team before clearing its old module. If it was
/// the physical owner, hand the stock to a surviving team first.
fn legacy_unlink(world: &DynamicWorld, team: u8, stock: &[i32]) -> Option<u8> {
    let mut links = world.game_state.extras.legacy_core_links.write();
    if let Some(owner) = links.remove(&team) {
        return Some(owner);
    }
    let next = links
        .iter()
        .filter_map(|(&key, &root)| (root == team).then_some(key))
        .min()?;
    links.remove(&next);
    for target in links.values_mut().filter(|t| **t == team) {
        *target = next;
    }
    drop(links);
    *items_for_owner_mut(world, next) = stock.to_vec();
    Some(next)
}

struct Transfer {
    core: TeamCore,
    stock: Stock,
    legacy_owner: Option<u8>,
}

fn unbind(world: &DynamicWorld, team: u8, position: i32, moving: bool) -> Option<Transfer> {
    let registered = team_core_snapshot(world, team);
    let core = *registered.iter().find(|c| c.position == position)?;
    let shared = registered.len() > 1;
    let storage = exclusive(world, team, &core);
    let divide = current(world) && (shared || moving);
    let capacity = if divide {
        capacity_for_owner(world, team)
    } else {
        storage.iter().map(|v| v.1).sum()
    };
    let mut snapshot = items_for_owner_mut(world, team).to_vec();
    snapshot.resize(ITEM_COUNT, 0);
    let mut remaining = snapshot.clone();
    // Every fraction is computed from the same snapshot, including the
    // core itself. Using a decreasing balance makes order observable.
    for (pos, limit) in storage {
        let share = portion(&snapshot, limit, capacity);
        if divide {
            subtract(&mut remaining, &share);
        }
        store(
            world,
            pos,
            share
                .into_iter()
                .enumerate()
                .filter_map(|(i, n)| (n > 0).then_some((i as i16, n)))
                .collect(),
        );
    }
    let carried = if moving && shared && current(world) {
        let share = portion(&snapshot, core_block_capacity(core.block), capacity);
        subtract(&mut remaining, &share);
        share
    } else {
        remaining.clone()
    };
    unregister_team_core(world, team, position);
    if team == 1 {
        *world.game_state.core_health.write() = team_core_snapshot(world, team)
            .first()
            .map_or(0., |c| c.health);
    }
    let legacy_owner = if current(world) {
        None
    } else if shared {
        Some(team)
    } else {
        legacy_unlink(world, team, &remaining)
    };
    if !shared {
        remaining.fill(0);
    }
    *items_for_owner_mut(world, team) = remaining;
    if shared {
        clamp(world, team);
    }
    Some(Transfer {
        core,
        stock: carried,
        legacy_owner,
    })
}

pub(crate) fn core_removed(world: &DynamicWorld, team: u8, position: i32) {
    removed(world, team, position, false);
}

pub(crate) fn core_destroyed(world: &DynamicWorld, team: u8, position: i32) {
    removed(world, team, position, true);
}

fn removed(world: &DynamicWorld, team: u8, position: i32, destroyed: bool) {
    world
        .game_state
        .extras
        .destruction
        .lock()
        .core_hits
        .remove(&position);
    world
        .game_state
        .extras
        .suppressed_core_effects
        .lock()
        .remove(&position);
    let Some(transfer) = unbind(world, team, position, false) else {
        return;
    };
    if team != 0 {
        let block = transfer.core.block;
        world.game_state.extras.destruction.lock().lost_cores.push(
            crate::state::destruction::CoreLoss {
                team,
                position,
                block,
                destroyed,
            },
        );
    }
}

pub(crate) fn change_owner(
    world: &DynamicWorld,
    position: i32,
    block: i16,
    previous: u8,
    team: u8,
) {
    if core_block_capacity(block) == 0 {
        storage_removed(world, previous, block);
        return;
    }
    let Some(Transfer {
        core,
        stock,
        legacy_owner,
    }) = unbind(world, previous, position, true)
    else {
        return;
    };
    let joining = !team_core_snapshot(world, team).is_empty();
    let legacy_owner = legacy_owner.filter(|_| !joining);
    let stock = legacy_owner.map_or(stock, |owner| items_for_owner_mut(world, owner).to_vec());
    {
        let mut next = items_for_owner_mut(world, team);
        if !joining {
            *next = stock;
        } else if current(world) {
            next.resize(ITEM_COUNT, 0);
            for (amount, share) in next.iter_mut().zip(stock) {
                *amount = amount.saturating_add(share);
            }
        }
    }
    register_team_core(world, team, core);
    if !joining && team == 1 {
        *world.game_state.core_health.write() = core.health;
    }
    core_added(world, team, position);
    if let Some(owner) = legacy_owner {
        let limited = items_for_owner_mut(world, team).to_vec();
        legacy_link(world, owner, team);
        *items_for_owner_mut(world, team) = limited;
    }
}
