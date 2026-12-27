//! Player item-transfer RPC frames, respawn and snapshot broadcast helpers.
//! The listener adapter re-exports these through crate::network::listener::*.

use crate::network::economy::*;
use crate::network::units::*;
use crate::network::world::*;

use std::sync::atomic::Ordering;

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
            crate::network::core_inventory::deposit_core_items(world, self.team, item, n)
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
    if !crate::game::content::block_stats(t.block).has_items {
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

pub(crate) fn player_can_transfer(
    player: &SessionPlayer,
    world: &DynamicWorld,
    target: ItemStorageTarget,
) -> bool {
    const ITEM_TRANSFER_RANGE: f32 = 220.0;
    match player.controlled_unit {
        ControlledUnit::Core => {}
        ControlledUnit::Building(_) => return false,
        ControlledUnit::Standard(id) => {
            if !world.enemies.get(&id).is_some_and(|unit| {
                unit.health > 0.0
                    && unit.authority
                        == (UnitAuthority::Player {
                            player_id: player.id,
                        })
            }) {
                return false;
            }
        }
    }
    let (x, y) = building_center(target.position(), target.block);
    (player.x - x).hypot(player.y - y) <= ITEM_TRANSFER_RANGE
        && world
            .players
            .get(&player.unit_id)
            .is_none_or(|combat| !combat.dead)
        && {
            // SOL-002: only transfer items with the owner team (or derelict).
            let owner = target.team();
            owner == 0 || owner == player_team(world, player)
        }
}

pub(crate) fn deposit_player_inventory(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
    requested: i32,
    limiter: &mut super::outbound::ChatRateLimiter,
) -> Option<(i32, i16, i32)> {
    let target = item_storage_target(world, requested)?;
    if !player_can_transfer(player, world, target)
        || !(0..22).contains(&player.carried_item)
        || player.carried_amount <= 0
        || !target.allow_deposit(world)
        // The server groups two consecutive packets to tolerate network jitter.
        || !super::outbound::ChatRateLimiter::allow(limiter, (world.wave_rules.read().item_deposit_cooldown * 2000.) as u64, 2)
    {
        return None;
    }
    let item = player.carried_item;
    let requested_amount = player.carried_amount;
    let accepted = target.deposit(world, item, requested_amount);
    if accepted <= 0 {
        return None;
    }
    player.carried_amount -= accepted;
    if player.carried_amount == 0 {
        player.carried_item = -1;
    }
    store_controlled_stack(world, player);
    Some((target.position(), item, accepted))
}

pub(crate) fn withdraw_items_to_player(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
    requested: i32,
    item: i16,
    amount: i32,
) -> Option<(i32, i32)> {
    let target = item_storage_target(world, requested)?;
    if !player_can_transfer(player, world, target)
        || (player.carried_amount > 0 && player.carried_item != item)
    {
        return None;
    }
    let content = match player.controlled_unit {
        ControlledUnit::Core => {
            crate::network::combat::avatar::session_kind(world, player, player_team(world, player))
        }
        ControlledUnit::Standard(id) => world.enemies.get(&id)?.unit_type,
        ControlledUnit::Building(_) => return None,
    };
    let capacity = crate::game::unit_types::unit_stats(content)?
        .item_capacity
        .saturating_sub(player.carried_amount);
    let wanted = amount.min(capacity);
    if wanted <= 0 {
        return None;
    }
    let taken = withdraw_storage_items(world, target, item, wanted)?;
    player.carried_item = item;
    player.carried_amount += taken;
    store_controlled_stack(world, player);
    Some((target.position(), taken))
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
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(15);
    payload.write_i(building)?;
    payload.write_s(item)?;
    payload.write_i(amount)?;
    payload.write_b(2)?; // TypeIO.writeUnit: standard unit reference
    payload.write_i(unit)?;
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

/// Official `InputHandler.unitClear`: if the possessed unit carries a
/// `dockedType` with `coreUnitDock`, spawn that core ship at the left unit
/// instead of `playerSpawn` at the core. Serpulo alpha/beta/gamma do not
/// dock and fall through to [`respawn_session_player`] (ASTRA C07).
pub(crate) fn unit_clear_session_player(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
) -> Option<i32> {
    let team = world
        .players
        .get(&player.unit_id)
        .map(|combat| combat.team)
        .unwrap_or(1);
    let possessing = matches!(player.controlled_unit, ControlledUnit::Standard(_));
    let docked = player
        .docked_type
        .unwrap_or_else(|| crate::network::combat::avatar::session_kind(world, player, team));
    if possessing && crate::game::unit_types::core_unit_dock(docked) {
        let (x, y, rotation) = match player.controlled_unit {
            ControlledUnit::Standard(id) => world
                .enemies
                .get(&id)
                .map(|unit| (unit.x, unit.y, unit.rotation))
                .unwrap_or((player.x, player.y, player.rotation)),
            _ => (player.x, player.y, player.rotation),
        };
        switch_player_unit(world, player, None);
        player.controlled_unit = ControlledUnit::Core;
        player.x = x;
        player.y = y;
        player.rotation = rotation;
        player.docked_type = None;
        if let Some(mut combat) = world.players.get_mut(&player.unit_id) {
            combat.x = x;
            combat.y = y;
            combat.flag = 0.;
            combat.core_kind = Some(docked);
            combat.payloads.clear();
            combat.shield = 0.;
            crate::network::units::StatusContainer::clear_statuses(&mut *combat);
            combat.health = enemy_spec(docked)
                .map(|spec| spec.health)
                .unwrap_or(combat.health);
            combat.dead = false;
        }
        world.player_sessions.insert(player.unit_id, player.clone());
        return None;
    }
    player.docked_type = None;
    respawn_session_player(player, world)
}

pub(crate) fn respawn_session_player(
    player: &mut SessionPlayer,
    world: &DynamicWorld,
) -> Option<i32> {
    let old_unit_id = player.unit_id;
    let (_, mut combat) = world.players.remove(&old_unit_id)?;
    let new_unit_id = world
        .next_player_unit_id
        .fetch_add(1, Ordering::Relaxed)
        .max(2_500_000);
    let (core_x, core_y) = core_world_for_team(world, combat.team);
    combat.unit_id = new_unit_id;
    combat.core_kind = Some(
        crate::network::wire::unit_control::player_core_unit_content_id(
            world,
            combat.team,
            core_x,
            core_y,
        ),
    );
    combat.flag = 0.;
    combat.x = core_x;
    combat.y = core_y;
    world.game_state.extras.weapons.remove(&old_unit_id);
    combat.health =
        crate::network::combat::avatar::spawn_health(world, combat.team, core_x, core_y);
    combat.shield = 0.0;
    combat.status_effect = -1;
    combat.statuses.clear();
    combat.payloads.clear();
    crate::network::units::StatusContainer::clear_statuses(&mut combat);
    combat.status_duration = 0.0;
    combat.dead = false;
    combat.respawn_timer = 0.0;
    world.players.insert(new_unit_id, combat.clone());
    world
        .player_profiles
        .insert(combat.uuid.clone(), combat.clone());

    world.player_sessions.remove(&old_unit_id);
    // Respawning at the core is Player.clearUnit().
    switch_player_unit(world, player, None);
    player.unit_id = new_unit_id;
    player.x = core_x;
    player.y = core_y;
    player.shooting = false;
    player.weapon_aim = None;
    player.boosting = false;
    player.mining_position = None;
    player.mining_progress = 0.0;
    player.carried_item = -1;
    player.carried_amount = 0;
    world.player_sessions.insert(new_unit_id, player.clone());
    Some(old_unit_id)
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
    spawn.write_i(core_position_for_team(world, team))?;
    spawn.write_i(player.id)?;
    out.broadcast(frame_generated_packet(
        PLAYER_SPAWN_PACKET_ID,
        &spawn,
        false,
    )?);
    broadcast_player_snapshot(player, world, out)
}
