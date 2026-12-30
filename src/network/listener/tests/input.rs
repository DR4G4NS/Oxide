//! Delayed RPCs race map publication, respawns and replacement sockets.
use super::{core_tile_at, legacy_weapons_test_world, player};
use crate::network::{
    session::input,
    units::respawn::joining,
    wire::{
        transfer::actions::{self, Action, Reply},
        ChatRateLimiter,
    },
    world::{DynamicWorld, SessionPlayer, WorldStore},
};
use std::sync::Arc;

const CORE: i32 = (10 << 16) | 10;

fn arena(actor: &SessionPlayer) -> DynamicWorld {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    core_tile_at(&mut world, 1, 10, 10, 339);
    *world.game_state.core_items.write() = vec![0; 22];
    world.player_sessions.insert(actor.unit_id, actor.clone());
    world
}

fn deposit_from_connection(
    store: &WorldStore,
    world: &Arc<DynamicWorld>,
    mut local: SessionPlayer,
) -> Option<i32> {
    let _turn = input::lock_for_packet(store, world, Some(&mut local), true)?;
    let reply = actions::process(
        world,
        &mut local,
        CORE,
        Action::Deposit,
        &ChatRateLimiter::new(),
        std::time::Instant::now(),
        |_, _| Ok(true),
    )
    .unwrap();
    match reply {
        Reply::Forward { moved, .. } => {
            world.player_sessions.insert(local.unit_id, local);
            Some(moved)
        }
        _ => panic!("unexpected deposit denial"),
    }
}

#[test]
fn a_decoded_deposit_cannot_reach_a_replacement_map_with_shared_core_stock() {
    let mut actor = player();
    actor.carried_item = 0;
    actor.carried_amount = 7;
    let store = WorldStore::new(arena(&actor));
    let old = store.load();
    let mut next = arena(&actor);
    // Map publication retains the inventory handle used by the console.
    next.game_state.core_items = old.game_state.core_items.clone();
    let lock = store.transition.lock();
    let (queued, pending) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let request = scope.spawn(|| {
            queued.send(()).unwrap();
            deposit_from_connection(&store, &old, actor.clone())
        });
        pending.recv().unwrap();
        store.swap(next);
        drop(lock);
        assert_eq!(request.join().unwrap(), None);
    });
    let current = store.load();
    assert_eq!(current.game_state.core_items.read()[0], 0);
    assert_eq!(deposit_from_connection(&store, &current, actor), Some(7));
    assert_eq!(current.game_state.core_items.read()[0], 7);
}

#[test]
fn a_new_unit_refreshes_the_stack_but_a_new_connection_retires_the_sender() {
    let mut live = player();
    live.carried_item = 0;
    live.carried_amount = 4;
    let store = WorldStore::new(arena(&live));
    let world = store.load();
    let mut stale = live.clone();
    stale.unit_id += 1;
    stale.carried_amount = 21;
    assert_eq!(deposit_from_connection(&store, &world, stale), Some(4));
    assert_eq!(
        world
            .player_sessions
            .get(&live.unit_id)
            .unwrap()
            .carried_amount,
        0
    );

    let mut successor = live.clone();
    successor.id += 10;
    world
        .player_sessions
        .insert(live.unit_id, successor.clone());
    assert_eq!(deposit_from_connection(&store, &world, live.clone()), None);
    assert_eq!(world.game_state.core_items.read()[0], 4);
    assert_eq!(
        world.player_sessions.get(&live.unit_id).unwrap().id,
        successor.id
    );
    // Also reject an unrelated UUID if an old connection ID was recycled.
    live.id = successor.id;
    live.uuid.push('x');
    assert_eq!(deposit_from_connection(&store, &world, live), None);
    assert_eq!(deposit_from_connection(&store, &world, successor), Some(4));
    assert_eq!(world.game_state.core_items.read()[0], 8);
}

#[test]
fn pending_login_creates_no_target_and_only_the_current_owner_can_confirm_once() {
    let mut actor = player();
    let store = WorldStore::new(arena(&actor));
    let world = store.load();
    world.player_sessions.clear();
    world.players.clear();
    world.player_profiles.clear();
    joining::reserve_stream(&world, &actor, 1);
    assert!(input::lock_for_packet(&store, &world, Some(&mut actor), false).is_some());
    assert!(input::lock_for_packet(&store, &world, Some(&mut actor), true).is_none());
    assert!(world.players.is_empty());
    assert!(world.player_profiles.is_empty());
    let mut other = actor.clone();
    other.id += 1;
    assert!(input::lock_for_packet(&store, &world, Some(&mut other), false).is_none());
    assert!(joining::activate_profile(&world, &mut other).is_err());
    assert!(world.players.is_empty());
    joining::activate_profile(&world, &mut actor).unwrap();
    assert_eq!(
        world.players.get(&actor.unit_id).unwrap().player_id,
        actor.id
    );
    assert!(world.player_profiles.contains_key(&actor.uuid));
    assert!(input::lock_for_packet(&store, &world, Some(&mut actor), false).is_none());
    assert!(joining::activate_profile(&world, &mut actor).is_err());
}

#[test]
fn a_handoff_can_retire_a_pending_stream_without_tearing_down_the_new_one() {
    use crate::{
        network::session::{release_player, replace_stale_uuid_session},
        state::administration::Administration,
    };
    let mut actor = player();
    actor.id = 1_000_007;
    actor.unit_id = 2_000_007;
    let (world, connections, _, _) = legacy_weapons_test_world();
    let admin = Administration::new();
    joining::reserve_stream(&world, &actor, 1);
    replace_stale_uuid_session(&world, &connections, &admin, &actor.uuid, 99);
    assert!(world.strategy.joining.lock().is_empty());
    assert!(joining::activate_profile(&world, &mut actor).is_err());
    assert!(!world.players.contains_key(&actor.unit_id));
    assert!(!world.player_profiles.contains_key(&actor.uuid));

    let old = actor.clone();
    actor.id = 1_000_099;
    actor.unit_id = 2_000_099;
    joining::reserve_stream(&world, &actor, 1);
    release_player(&world, &connections, &admin, old.id, old.unit_id);
    assert_eq!(world.strategy.joining.lock().len(), 1);
    release_player(&world, &connections, &admin, actor.id, actor.unit_id);
    assert!(world.strategy.joining.lock().is_empty());
}

#[test]
fn only_the_departing_controller_can_release_a_workers_build_queue() {
    use crate::{
        network::{
            buildings::construction::{apply_build_plans, player_turn},
            session::release_player,
            units::{spawn_unit_world, switch_player_unit},
            world::{UnitAuthority, UnitBuildPlan},
        },
        state::administration::Administration,
    };

    let admin = Administration::new();
    for kind in [21, 58, 59, 60] {
        let (world, connections, _, _) = legacy_weapons_test_world();
        let world = Arc::new(world);
        let mut pilot = player();
        pilot.x = 352.;
        pilot.y = 832.;
        let worker = spawn_unit_world(&world, kind, 1, pilot.x, pilot.y, 90.).unwrap();
        switch_player_unit(&world, &mut pilot, Some(worker));
        let unit = pilot.unit_id;
        world.player_sessions.insert(unit, pilot.clone());
        let plan = UnitBuildPlan {
            position: (44 << 16) | 104,
            block: 216,
            config: vec![0],
            ..Default::default()
        };
        apply_build_plans(&mut pilot, &[plan], &world, &connections, &admin, true).unwrap();
        player_turn(&world, &connections, &pilot, 0.625);
        release_player(&world, &connections, &admin, pilot.id + 1, unit);
        assert!(world.player_sessions.contains_key(&unit));
        assert_eq!(
            world.strategy.player_plans.get(&unit).unwrap().credit,
            0.625
        );
        assert_eq!(world.enemies.get(&worker).unwrap().build_plans.len(), 1);

        release_player(&world, &connections, &admin, pilot.id, unit);
        assert!(!world.player_sessions.contains_key(&unit));
        assert!(!world.strategy.player_plans.contains_key(&unit));
        assert_eq!(
            world
                .game_state
                .extras
                .builders
                .get(&worker)
                .unwrap()
                .credit,
            0.625
        );
        let body = world.enemies.get(&worker).unwrap();
        if kind == 21 {
            assert_eq!(body.authority, UnitAuthority::Command);
            assert!(body.build_plans.is_empty());
        } else {
            assert_eq!(body.authority, UnitAuthority::DefaultAi);
            assert_eq!(body.build_plans.len(), 1);
        }
    }
}
