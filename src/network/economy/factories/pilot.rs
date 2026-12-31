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
    let unit = world
        .enemies
        .get(&id)
        .map(|u| u.clone())
        .or_else(|| world.descending_controller(id))?;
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
    let falling = body.health <= 0.;
    if (falling && (pilot.is_some() || !matches!(driver, UnitAuthority::Logic { .. })))
        || !can_enter(world, t, &body)
    {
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
    let same_body = |u: &EnemyUnit| {
        u.id == id
            && u.authority == driver
            && u.team == team
            && u.unit_type == kind
            && u.x == x
            && u.y == y
            && !u.spawned_by_core
    };
    let mut suspended = None;
    let mut original = if falling {
        let mut queue = world.game_state.extras.destruction.lock();
        let Some(index) = queue.wrecks.iter().position(|f| {
            f.controller_active && !f.orphan && f.elevation == elevation && same_body(&f.unit)
        }) else {
            return false;
        };
        let flight = queue.wrecks.remove(index);
        let body = flight.snapshot();
        suspended = Some((index, flight));
        body
    } else {
        let Some((_, active)) = world.enemies.remove_if(&id, |_, u| {
            same_body(u) && u.health > 0. && u.elevation == elevation
        }) else {
            return false;
        };
        active
    };
    let previous = original.restored_activity.clone();
    original.pack_activity(world, pilot);
    if let Some((_, flight)) = &suspended {
        original.store_descent(flight.drag);
    }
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
        if let Some((index, flight)) = suspended {
            let mut queue = world.game_state.extras.destruction.lock();
            let slot = index.min(queue.wrecks.len());
            queue.wrecks.insert(slot, flight);
        } else {
            original.restored_activity = previous;
            world.enemies.insert(id, original);
        }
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

#[test]
fn stale_receivers_restore_the_descent_slot_before_a_retry() {
    use crate::network::economy::tests::{erekir_test_world, erekir_tile};
    let mut w = erekir_test_world();
    w.floors.fill(33);
    let pos = (15 << 16) | 20;
    let mut lane = erekir_tile(pos, 400, 0);
    lane.generation = 41;
    w.tiles.insert(pos, lane.clone());
    let mut ids = vec![];
    for kind in [15, 20, 21] {
        let id = spawn_unit_world(&w, kind, 1, 120., 160., 90.).unwrap();
        let mut u = w.enemies.get_mut(&id).unwrap();
        u.elevation = 0.875;
        u.health = -11.5;
        u.authority = UnitAuthority::Logic {
            processor_pos: 0,
            processor_generation: 0,
            remaining_ticks: 412.,
        };
        ids.push(id);
    }
    crate::network::combat::restore_falls(&w, None);
    let order = || {
        w.game_state
            .extras
            .destruction
            .lock()
            .wrecks
            .iter()
            .map(|f| f.unit.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(), ids);
    let id = ids[1];
    let body = w.descending_controller(id).unwrap();
    let mut retired = lane.clone();
    retired.generation -= 1;
    assert!(can_enter(&w, &retired, &body));
    assert!(!select(&w, &retired, body.clone(), None));
    assert_eq!(order(), ids);
    assert_eq!(w.synced_units().len(), 3);
    assert!(w.tiles.get(&pos).unwrap().payload.is_none());
    assert!(select(&w, &lane, body, None));
    assert_eq!(order(), [ids[0], ids[2]]);
    assert!(!w.enemies.contains_key(&id));
    assert!(w.descending_controller(id).is_none());
    let live = w.tiles.get(&pos).unwrap();
    let Some(CarriedPayload::Unit(held)) = live.payload.as_deref() else {
        panic!()
    };
    assert_ne!(held.id, id);
    assert!(held.has_saved_descent());
    assert!(held.valid_activity(true));
}
