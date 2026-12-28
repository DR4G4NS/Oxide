//! Player item-transfer RPC frames, respawn and snapshot broadcast helpers.
//! The listener adapter re-exports these through crate::network::listener::*.

pub(crate) mod actions;

use crate::network::economy::*;
use crate::network::world::*;

use crate::network::protocol::*;

use crate::network::buildings::construction::{base_block, base_origin, dynamic_at};
use crate::network::economy::inventory::items_for_team_mut;

use crate::network::wire::auth::player_team;
use crate::network::wire::encode::{encode_initial_entity_snapshot_in, frame_generated_packet};

pub(crate) fn nearest_opposing_unit(
    world: &DynamicWorld,
    team: u8,
    x: f32,
    y: f32,
) -> Option<(i32, f32, f32)> {
    world
        .enemies
        .iter()
        .filter(|unit| unit.team != team)
        .map(|unit| ((unit.x - x).hypot(unit.y - y), unit.id, unit.x, unit.y))
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, id, x, y)| (id, x, y))
}

pub(crate) fn enemy_weapon_mount_count(unit_type: i16) -> u8 {
    crate::game::unit_types::unit_stats(unit_type).map_or(1, |stats| stats.mounts)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ItemStorageTarget {
    identity: BuildingIdentity,
    team: u8,
    block: i16,
    shared: bool,
}

impl ItemStorageTarget {
    fn has_items(self) -> bool {
        self.shared || crate::game::content::block_stats(self.block).has_items
    }
    pub(crate) fn team(self) -> u8 {
        self.team
    }
    pub(crate) fn position(self) -> i32 {
        self.identity.position
    }
    pub(crate) fn shared_inventory(self) -> bool {
        self.shared
    }
    pub(crate) fn allow_deposit(self, world: &DynamicWorld) -> bool {
        self.shared
            || crate::game::content::block_stats(self.block).always_allow_deposit
            || !world.wave_rules.read().only_deposit_core
    }
    pub(crate) fn deposit(self, world: &DynamicWorld, item: i16, n: i32) -> i32 {
        if n <= 0 || !self.allow_deposit(world) {
            return 0;
        }
        if self.shared {
            if item_storage_target(world, self.position()) != Some(self) {
                return 0;
            }
            crate::network::core_inventory::delivery::stack(world, self.team, self.block, item, n)
        } else {
            crate::network::buildings::cargo::deposit(
                world,
                self.identity,
                self.block,
                self.team,
                item,
                n,
            )
        }
    }
}

pub(crate) fn item_storage_target(
    world: &DynamicWorld,
    requested: i32,
) -> Option<ItemStorageTarget> {
    resolve(world, requested).filter(|target| target.has_items())
}

fn resolve(world: &DynamicWorld, requested: i32) -> Option<ItemStorageTarget> {
    let origin = base_origin(world, requested);
    let block = base_block(world, origin);
    if matches!(block, 339..=344) && !world.tiles.contains_key(&origin) {
        let team = crate::network::world::core_team_at_position(world, origin)
            .or_else(|| world.base_buildings.get(&origin).map(|b| b.team))
            .unwrap_or(1);
        return Some(ItemStorageTarget {
            identity: BuildingIdentity {
                position: origin,
                generation: 0,
            },
            team,
            block,
            shared: true,
        });
    }
    let t = dynamic_at(world, requested)?;
    if t.block == 0 {
        return None;
    }
    Some(ItemStorageTarget {
        identity: t.identity(),
        team: t.team,
        block: t.block,
        shared: matches!(t.block, 339..=344) || storage_linked_to_core(world, &t),
    })
}

/// Session fields mirror the selected unit while it is controlled by a
/// player. Commit mutations to that unit before publishing the next frame.
pub(crate) fn store_controlled_stack(world: &DynamicWorld, player: &SessionPlayer) {
    let Some(id) = player.controlled_unit.standard_id() else {
        return;
    };
    if let Some(mut unit) = world.enemies.get_mut(&id) {
        if unit.authority
            != (UnitAuthority::Player {
                player_id: player.id,
            })
        {
            return;
        }
        unit.items.clear();
        if player.carried_amount > 0 {
            unit.items
                .push((player.carried_item, player.carried_amount));
        }
    }
}

// Small entry points for the existing direct-call regression tests.
// They use the same admission and mutation path as a connected client.
#[cfg(test)]
pub(crate) fn deposit_player_inventory(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
    requested: i32,
    limiter: &mut super::ChatRateLimiter,
) -> Option<(i32, i16, i32)> {
    let item = player.carried_item;
    match actions::process(
        world,
        player,
        requested,
        actions::Action::Deposit,
        limiter,
        |_, _| Ok(true),
    )
    .ok()?
    {
        actions::Reply::Forward { origin, moved, .. } if moved > 0 => Some((origin, item, moved)),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn withdraw_items_to_player(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
    requested: i32,
    item: i16,
    amount: i32,
) -> Option<(i32, i32)> {
    match actions::process(
        world,
        player,
        requested,
        actions::Action::Withdraw(item, amount),
        &mut super::ChatRateLimiter::new(),
        |_, _| Ok(true),
    )
    .ok()?
    {
        actions::Reply::Forward { origin, moved, .. } if moved > 0 => Some((origin, moved)),
        _ => None,
    }
}

/// Withdraw a prevalidated quantity from the same inventory used by
/// player transfers, including merged vaults and conveyor stacks.
pub(crate) fn withdraw_storage_items(
    world: &DynamicWorld,
    target: ItemStorageTarget,
    item: i16,
    wanted: i32,
) -> Option<i32> {
    if !(0..crate::network::core_inventory::ITEM_COUNT as i16).contains(&item) || wanted <= 0 {
        return None;
    }
    let taken = if target.shared_inventory() {
        if item_storage_target(world, target.position()) != Some(target) {
            return None;
        }
        let mut items = items_for_team_mut(world, target.team());
        let stored = items.get_mut(item as usize)?;
        let n = wanted.min(*stored);
        *stored -= n;
        drop(items);
        crate::network::simulation::campaign::core_delta(world, target.team(), item, -n);
        n
    } else {
        let mut t = world.tiles.get_mut(&target.position()).filter(|t| {
            t.identity() == target.identity && t.team == target.team && t.block == target.block
        })?;
        crate::network::buildings::cargo::withdraw(&mut t, item, wanted)
    };
    (taken > 0).then_some(taken)
}

pub(crate) fn encode_take_items_frame(
    building: i32,
    item: i16,
    amount: i32,
    unit: i32,
) -> std::io::Result<Vec<u8>> {
    take_items_frame(building, item, amount, unit, None)
}

fn take_items_frame(
    building: i32,
    item: i16,
    amount: i32,
    unit: i32,
    proxy: Option<i32>,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(15);
    payload.write_i(building)?;
    payload.write_s(item)?;
    payload.write_i(amount)?;
    payload.write_b(if proxy.is_some() { 1 } else { 2 })?;
    payload.write_i(proxy.unwrap_or(unit))?;
    frame_generated_packet(TAKE_ITEMS_PACKET_ID, &payload, false)
}

pub(crate) fn encode_transfer_item_to_frame(
    unit: i32,
    item: i16,
    amount: i32,
    x: f32,
    y: f32,
    building: i32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(23);
    payload.write_b(2)?; // TypeIO.writeUnit: standard unit reference
    payload.write_i(unit)?;
    payload.write_s(item)?;
    payload.write_i(amount)?;
    payload.write_f(x)?;
    payload.write_f(y)?;
    payload.write_i(building)?;
    frame_generated_packet(TRANSFER_ITEM_TO_PACKET_ID, &payload, false)
}

pub(crate) fn broadcast_player_snapshot(
    player: &SessionPlayer,
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
) -> std::io::Result<()> {
    let combat = world
        .players
        .get(&player.unit_id)
        .map(|entry| entry.clone());
    use super::visibility::{emit, Scope};
    emit(world, out, Scope::Single(player, combat.as_ref()))
}

pub(crate) fn unit_clear_session_player(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
) -> Option<i32> {
    crate::network::units::respawn::clear(world, player)
}

pub(crate) fn respawn_session_player(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
) -> Option<i32> {
    crate::network::units::respawn::request(world, player)
}

pub(crate) fn broadcast_respawn(
    out: &dyn crate::network::outbound::FrameEmit,
    player: &SessionPlayer,
    world: &DynamicWorld,
    old_unit_id: Option<i32>,
) -> std::io::Result<()> {
    use crate::network::codec::Writes;

    if let Some(old_unit_id) = old_unit_id {
        let mut despawn = Vec::with_capacity(5);
        despawn.write_b(2)?; // TypeIO standard unit reference
        despawn.write_i(old_unit_id)?;
        out.broadcast(frame_generated_packet(
            UNIT_DESPAWN_PACKET_ID,
            &despawn,
            false,
        )?);
    }
    let mut spawn = Vec::with_capacity(8);
    let team = world
        .players
        .get(&player.unit_id)
        .map(|state| state.team)
        .unwrap_or(1);
    let Some(core) = crate::network::units::respawn::ready_core(world, team, player.x, player.y)
    else {
        return Ok(());
    };
    spawn.write_i(core.position)?;
    spawn.write_i(player.id)?;
    out.broadcast(frame_generated_packet(
        PLAYER_SPAWN_PACKET_ID,
        &spawn,
        false,
    )?);
    broadcast_player_snapshot(player, world, out)
}
