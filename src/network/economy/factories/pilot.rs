//! A player entering a payload block relinquishes control. Unlike a
//! commanded entry, onControlSelect does not call handlePayload.
use super::*;

pub(crate) fn embark(world: &DynamicWorld, p: &mut SessionPlayer, t: &DynamicTile) -> bool {
    let ControlledUnit::Standard(id) = p.controlled_unit else {
        return false;
    };
    let Some(body) = world.enemies.get(&id).map(|u| u.clone()) else {
        return false;
    };
    if body.authority != (UnitAuthority::Player { player_id: p.id })
        || !select(world, t, body, Some(p))
    {
        return false;
    }
    if let Some(current) = world
        .player_sessions
        .get(&p.unit_id)
        .filter(|v| v.id == p.id)
    {
        *p = current.clone();
    }
    true
}

/// A processor issues the same control selection as a pilot. Its LogicAI
/// stays attached to the passenger. The call refers to the outgoing ID.
pub(crate) fn logic_enter(world: &DynamicWorld, id: i32) -> Option<Vec<u8>> {
    let unit = world.enemies.get(&id)?.clone();
    if !matches!(unit.authority, UnitAuthority::Logic { .. }) {
        return None;
    }
    let target = dynamic_at(world, unit_tile_position(&unit))?;
    if !select(world, &target, unit, None) {
        return None;
    }
    entry_frame(UNIT_BUILDING_CONTROL_SELECT_PACKET_ID, id, target.position).ok()
}

fn select(
    world: &DynamicWorld,
    t: &DynamicTile,
    body: EnemyUnit,
    pilot: Option<&SessionPlayer>,
) -> bool {
    let id = body.id;
    let driver = body.authority;
    if body.health <= 0. || !can_enter(world, t, &body) {
        return false;
    }
    let authority = if pilot.is_some() {
        default_unit_authority(world, &body)
    } else {
        driver
    };
    let (team, kind, x, y, elevation) = (body.team, body.unit_type, body.x, body.y, body.elevation);
    if !front_accepts_payload(world, t, t, &CarriedPayload::Unit(body)) {
        return false;
    }
    // Keep the old ID for the call being broadcast. The payload has its
    // own identity before it can be dumped back into the entity group.
    let Some((_, mut original)) = world.enemies.remove_if(&id, |_, u| {
        u.authority == driver
            && u.health > 0.
            && u.team == team
            && u.unit_type == kind
            && u.x == x
            && u.y == y
            && u.elevation == elevation
            && !u.spawned_by_core
    }) else {
        return false;
    };
    let previous = original.restored_activity.clone();
    original.pack_activity(world, pilot);
    let movement = if matches!(driver, UnitAuthority::Logic { .. }) {
        world.unit_orders.get(&id).map(|o| o.clone())
    } else {
        None
    };
    let Some(mut target) = world.tiles.get_mut(&t.position).filter(|v| {
        v.identity() == t.identity()
            && v.team == t.team
            && v.block == t.block
            && v.payload.is_none()
    }) else {
        original.restored_activity = previous;
        world.enemies.insert(id, original);
        return false;
    };
    // Use the live body so a concurrent damage or inventory update
    // between admission and removal cannot be undone by an old snapshot.
    let mut held = original;
    held.authority = authority;
    held.id = world.next_entity_id();
    let passenger = held.id;
    if let Some(mut order) = movement {
        order.unit_id = passenger;
        held.stored_order = Some(Box::new(order));
    } else if held.authority == UnitAuthority::Command {
        let command = pilot
            .and_then(|p| p.last_command)
            .filter(|&c| crate::network::decoders::unit_allows_command(held.unit_type, c))
            .unwrap_or_else(|| default_unit_command(held.unit_type));
        held.stored_order = Some(Box::new(fresh_command_order(held.id, command)));
    }
    let angle = held.rotation;
    target.payload = Some(Box::new(held.into_passenger()));
    if matches!(t.block, 398..=401) {
        if matches!(t.block, 399 | 401) {
            target.stored_amount = i32::from(target.rotation) + 1;
        }
    } else {
        let (cx, cy) = building_center(target.position, target.block);
        let half = unit_block_half(t.block);
        set_pay_vector(
            &mut target,
            (x - cx).clamp(-half, half),
            (y - cy).clamp(-half, half),
        );
        target.payload_rotation = angle;
        if is_unit_payload_block(target.block) {
            target.stored_amount = i32::from(kind) + 1;
        } else if matches!(t.block, 404 | 405) {
            let mut motion = Motion::get(&target);
            motion.inbound = true;
            motion.store(&mut target);
        }
    }
    drop(target);
    crate::network::combat::guidance::carried(world, kind, id, passenger, pilot);
    world.unregister_unit_group(id);
    detach_unit_control(world, id);
    true
}
