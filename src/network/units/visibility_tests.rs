use super::{authority_tests::session, builder_tests::builder_world};
use crate::{
    game::unit_types::unit_stats,
    network::{
        codec::Writes,
        fog,
        outbound::FrameEmit,
        protocol::{ENTITY_SNAPSHOT_PACKET_ID, HIDDEN_SNAPSHOT_PACKET_ID},
        wire::visibility::{emit, frames, Scope},
        world::{DynamicWorld, EnemyUnit, PlayerCombatState, SessionPlayer},
    },
    state::weapons::Armament,
};
use std::cell::RefCell;

fn arena() -> DynamicWorld {
    let w = builder_world();
    {
        let mut r = w.wave_rules.write();
        r.fog = true;
        r.static_fog = true;
        r.waves_enabled = false;
        r.pvp = true;
    }
    w
}

fn scout(w: &DynamicWorld, id: i32, kind: i16, team: u8, x: f32, y: f32, shooting: bool) {
    let stats = unit_stats(kind).unwrap();
    w.enemies.insert(
        id,
        EnemyUnit {
            id,
            team,
            x,
            y,
            health: stats.health,
            unit_type: kind,
            entity_class: stats.entity_class,
            status_effect: -1,
            ..Default::default()
        },
    );
    let mut arm = Armament::new(kind);
    arm.mounts[0].command.shoot = shooting;
    w.game_state.extras.weapons.insert(id, arm);
}

fn avatar(w: &DynamicWorld, connection: i32, team: u8, x: f32, shooting: bool) -> SessionPlayer {
    let mut p = session(1_000_000 + connection);
    p.x = x;
    p.y = 480.;
    p.shooting = shooting;
    w.players.insert(
        p.unit_id,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: p.uuid.clone(),
            player_id: p.id,
            unit_id: p.unit_id,
            x,
            y: p.y,
            team,
            health: 100.,
            shield: 0.,
            status_effect: -1,
            status_duration: 0.,
            statuses: vec![],
            dead: false,
            respawn_timer: 0.,
        },
    );
    w.player_sessions.insert(p.unit_id, p.clone());
    p
}

#[test]
fn fog_wire_scouts_and_player_cross_sight_and_shoot_in_darkness() {
    let w = arena();
    let mut trace = Vec::new();
    let mut hidden = 0;
    let mut loaded = 0;
    for tick in 0i32..180 {
        let x = 480. + (45 - (tick % 90 - 45).abs()) as f32 * 8.;
        let units = [
            (701, 0, 1, 480., 480., false),
            (702, 0, 2, x, 484., (39..43).contains(&(tick % 90))),
            (703, 4, 2, x, 500., (44..48).contains(&(tick % 90))),
        ];
        for (id, kind, team, x, y, shoot) in units {
            scout(&w, id, kind, team, x, y, shoot);
        }
        let pilot = avatar(&w, 2, 2, x, (48..54).contains(&(tick % 90)));
        fog::update(&w, 3.);
        let mut actors = units.to_vec();
        actors.push((pilot.unit_id, -1, 2, pilot.x, pilot.y, pilot.shooting));
        for (id, kind, team, x, y, shoot) in actors {
            trace.write_i(id).unwrap();
            trace.write_s(kind).unwrap();
            trace.write_b(team).unwrap();
            trace.write_f(x).unwrap();
            trace.write_f(y).unwrap();
            trace.write_bool(shoot).unwrap();
        }
        let stream = crate::engine::save_io::network_world_entities(&w, 1).unwrap();
        loaded += i32::from_be_bytes(stream[..4].try_into().unwrap());
        trace.write_i(stream.len() as i32).unwrap();
        trace.extend(stream);
        let packets = frames(&w, Some(1), Scope::All).unwrap();
        trace.write_b(packets.len() as u8).unwrap();
        for (kind, bytes) in packets {
            if kind == HIDDEN_SNAPSHOT_PACKET_ID {
                hidden += i32::from_be_bytes(bytes[..4].try_into().unwrap());
            }
            trace.write_b(kind).unwrap();
            trace.write_s(bytes.len() as i16).unwrap();
            trace.extend(bytes);
        }
    }
    assert_eq!((hidden, loaded), (246, 446));
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        std::fs::write(format!("{dir}/fog-wire.bin"), trace).unwrap();
    }
}

#[derive(Default)]
struct Mail {
    global: RefCell<Vec<Vec<u8>>>,
    direct: RefCell<Vec<(i32, Vec<u8>)>>,
}
impl FrameEmit for Mail {
    fn broadcast(&self, frame: Vec<u8>) {
        self.global.borrow_mut().push(frame);
    }
    fn enqueue_to(&self, connection_id: i32, frame: Vec<u8>, critical: bool) -> bool {
        assert!(!critical);
        self.direct.borrow_mut().push((connection_id, frame));
        true
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {
        panic!("use the live player teams");
    }
}

#[test]
fn fog_wire_immediate_player_control_and_team_routing() {
    let w = arena();
    let blue = avatar(&w, 42, 1, 128., false);
    avatar(&w, 52, 1, 128., false);
    avatar(&w, 112, 2, 880., false);
    let combat = w.players.get(&blue.unit_id).unwrap().clone();
    let scope = Scope::Single(&blue, Some(&combat));
    let mail = Mail::default();
    emit(&w, &mail, scope).unwrap();
    assert!(mail.global.borrow().is_empty());
    let to = |id| {
        mail.direct
            .borrow()
            .iter()
            .filter(|p| p.0 == id)
            .map(|p| p.1.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(to(42), to(52));
    assert_eq!(to(42).len(), 1);
    assert_eq!(to(112).len(), 2);
    let enemy = frames(&w, Some(2), scope).unwrap();
    assert_eq!(enemy[0].0, ENTITY_SNAPSHOT_PACKET_ID);
    assert_eq!(&enemy[0].1[..2], &1i16.to_be_bytes());
    assert_eq!(enemy[1].0, HIDDEN_SNAPSHOT_PACKET_ID);
    assert_eq!(&enemy[1].1[4..], &blue.unit_id.to_be_bytes());
    {
        let mut r = w.wave_rules.write();
        r.pvp = false;
        r.waves_enabled = true;
    }
    assert_eq!(
        frames(&w, Some(2), scope).unwrap(),
        frames(&w, None, scope).unwrap()
    );
    w.wave_rules.write().fog = false;
    emit(&w, &mail, scope).unwrap();
    assert_eq!(mail.global.borrow().as_slice(), to(42));
}

#[test]
fn fog_wire_full_armies_split_removal_packets_without_losing_ids() {
    let w = arena();
    for id in 401..811 {
        scout(&w, id, 0, 2, 552., 484., false);
    }
    let batches = frames(&w, Some(1), Scope::Units).unwrap();
    assert_eq!(batches.len(), 3);
    let mut all = vec![];
    for (kind, data) in batches {
        assert_eq!(kind, HIDDEN_SNAPSHOT_PACKET_ID);
        assert!(data.len() <= 800);
        assert_eq!(
            data.len(),
            (1 + i32::from_be_bytes(data[..4].try_into().unwrap()) as usize) * 4
        );
        all.extend(
            data[4..]
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(i32::from_be_bytes),
        );
    }
    assert_eq!(all, (401..811).collect::<Vec<_>>());
}

#[test]
fn periodic_sync_shares_a_batch_only_for_one_world_deadline_and_visibility() {
    use crate::network::world::WorldStore;
    use std::sync::Arc;
    use tokio::time::Instant;
    let store = WorldStore::new(arena());
    let w = store.load();
    avatar(&w, 1, 1, 480., false);
    avatar(&w, 2, 2, 912., false);
    fog::update(&w, 3.);
    let sync = &store.snapshots;
    let now = Instant::now();
    let blue = sync.for_view(&w, Some(1), now).unwrap();
    assert!(Arc::ptr_eq(
        &blue,
        &sync.for_view(&w, Some(1), now).unwrap()
    ));
    assert_ne!(blue, sync.for_view(&w, Some(2), now).unwrap());
    w.wave_rules.write().fog = false;
    let all = sync.for_view(&w, Some(1), now).unwrap();
    assert_ne!(all, blue);
    assert!(Arc::ptr_eq(&all, &sync.for_view(&w, Some(2), now).unwrap()));
    let later = now + std::time::Duration::from_millis(50);
    let next = sync.for_view(&w, Some(1), later).unwrap();
    assert!(!Arc::ptr_eq(&all, &next));
    store.swap(arena());
    let reset = sync.for_view(&store.load(), Some(1), later).unwrap();
    assert_eq!(reset.frames.len(), 1);
    assert!(next.frames.len() > 1);
}

#[test]
fn periodic_sync_retires_cached_and_in_flight_control_on_turret_release() {
    use crate::network::{
        outbound::NOOP,
        world::{ControlledUnit, WorldStore},
    };
    use tokio::time::Instant;

    let store = WorldStore::new(arena());
    let w = store.load();
    w.wave_rules.write().fog = false;
    let mut pilot = avatar(&w, 1, 1, 480., false);
    let due = Instant::now();
    let periodic = || store.snapshots.for_view(&w, Some(1), due).unwrap();
    {
        let mut state = w.players.get_mut(&pilot.unit_id).unwrap();
        state.dead = true;
        state.health = 0.;
    }
    pilot.controlled_unit = ControlledUnit::Building(42 << 16 | 100);
    w.player_sessions.insert(pilot.unit_id, pilot.clone());
    let old = periodic();
    assert_eq!(old.if_current(&w, || true), Some(true));

    pilot.controlled_unit = ControlledUnit::Core;
    w.player_sessions.insert(pilot.unit_id, pilot.clone());
    crate::network::wire::transfer::broadcast_player_snapshot(&pilot, &w, &NOOP).unwrap();
    assert_eq!(old.if_current(&w, || panic!("late turret")), None::<()>);
    let released = periodic();
    assert_ne!(old.frames, released.frames);
    assert_eq!(released.if_current(&w, || true), Some(true));
    assert!(std::sync::Arc::ptr_eq(&released, &periodic()));

    w.player_sessions.remove(&pilot.unit_id);
    crate::network::wire::snapshots::retire(&w);
    assert_eq!(released.if_current(&w, || true), None);
    assert_eq!(periodic().frames.len(), 1);
}

#[test]
fn periodic_sync_chunks_complete_entities_and_keeps_arcnet_lengths() {
    use crate::network::world::WorldStore;
    use tokio::time::Instant;
    let mut trace = vec![];
    for n in [1i32, 2, 5, 6, 7, 8, 16, 32, 64, 100] {
        let store = WorldStore::new(arena());
        let world = store.load();
        world.wave_rules.write().fog = false;
        for i in 1..=n {
            let p = avatar(&world, i, 1, 480., false);
            crate::network::simulation::teams::assignment::confirmed(&world, p.id);
            world.register_unit_group(p.unit_id);
            world.player_sessions.get_mut(&p.unit_id).unwrap().name =
                format!("replica-{}-{i}", "a".repeat((i % 12) as usize));
        }
        let packets = store
            .snapshots
            .for_view(&world, Some(1), Instant::now())
            .unwrap();
        let packets = &packets.frames;
        assert!(packets.len() >= 2);
        if n == 2 {
            assert_eq!(packets.len(), 2);
        }
        trace.write_i(n).unwrap();
        trace.write_i(packets.len() as i32).unwrap();
        for packet in packets.iter() {
            assert_eq!(
                u16::from_be_bytes([packet[0], packet[1]]) as usize,
                packet.len() - 2
            );
            trace.extend_from_slice(packet);
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        std::fs::write(format!("{dir}/replication.bin"), trace).unwrap();
    }
}

#[test]
fn empty_server_owns_its_pause_until_a_player_confirms_or_the_operator_takes_over() {
    use crate::{
        network::wire::persistence::PersistenceWorker, state::administration::hosting::Policy,
    };
    use std::sync::atomic::Ordering;
    let w = arena();
    let state = &w.game_state;
    state.is_hosting.store(true, Ordering::Relaxed);
    let worker = PersistenceWorker::spawn();
    let policy = Policy {
        auto_pause: true,
        ..Policy::default()
    };
    let paused = || state.is_paused.load(Ordering::Relaxed);
    let pilot = avatar(&w, 1, 1, 480., false);
    w.player_sessions.remove(&pilot.unit_id);
    worker.update_hosting(&w, policy).unwrap();
    assert!(paused());
    w.player_sessions.insert(pilot.unit_id, pilot.clone());
    worker.update_hosting(&w, policy).unwrap();
    assert!(!paused());
    state.is_paused.store(true, Ordering::Relaxed);
    worker.update_hosting(&w, policy).unwrap();
    worker.update_hosting(&w, Policy::default()).unwrap();
    assert!(paused());
    w.player_sessions.remove(&pilot.unit_id);
    worker.update_hosting(&w, policy).unwrap();
    assert!(paused());
    worker.update_hosting(&w, Policy::default()).unwrap();
    assert!(!paused());
}

#[test]
fn simulation_publishes_latest_batch_by_team_and_never_crosses_worlds() {
    use crate::network::world::WorldStore;
    use std::sync::Arc;
    use tokio::time::Instant;
    let store = WorldStore::new(arena());
    let w = store.load();
    avatar(&w, 1, 1, 480., false);
    avatar(&w, 2, 2, 912., false);
    fog::update(&w, 3.);
    let clock = &store.snapshots;
    let mut fast = clock.subscribe();
    let mut stalled = clock.subscribe();
    let first = Instant::now();
    clock.publish(&w, first).unwrap();
    assert!(fast.has_changed().unwrap());
    assert_eq!(*fast.borrow_and_update(), first);
    let blue = clock.current(&w, Some(1), first).unwrap();
    let red = clock.current(&w, Some(2), first).unwrap();
    assert_ne!(blue, red);
    let second = first + std::time::Duration::from_millis(50);
    w.wave_rules.write().fog = false;
    clock.publish(&w, second).unwrap();
    assert_eq!(*stalled.borrow_and_update(), second);
    assert!(!stalled.has_changed().unwrap());
    assert!(clock.current(&w, Some(1), first).is_none());
    let current = clock.current(&w, Some(1), second).unwrap();
    assert!(Arc::ptr_eq(
        &current,
        &clock.current(&w, Some(2), second).unwrap()
    ));
    crate::network::wire::snapshots::retire(&w);
    assert!(current.if_current(&w, || ()).is_none());
    store.swap(arena());
    assert!(clock.current(&store.load(), Some(1), second).is_none());
}

/// HiddenSnapshot uses an IntSeq per team, with the same group order as
/// visible records. Crossing the visible packet limit need not split it.
#[test]
fn periodic_sync_hides_armies_in_group_order_and_respects_the_client_buffer() {
    use crate::network::{codec::MAX_PACKET_SIZE, wire::encode::frame_generated_packet};
    let mut trace = vec![];
    let mut changes = 0;
    for count in [
        1, 198, 199, 200, 410, 1_024, 4_096, 6_000, 6_220, 7_000, 8_190, 8_191,
    ] {
        let w = arena();
        // All IDs are unique. Shifting the second range by a byte creates
        // a compressible list near PacketSerializer's decoded limit.
        let id = |i| {
            if count == 8190 && i >= 4095 {
                (200_000 - (i - 4095) * 7) << 8
            } else {
                200_000 - i * 7
            }
        };
        let mut wanted = Vec::new();
        for i in 0..count {
            scout(&w, id(i), 0, 2, 1040., 1040., false);
            w.register_unit_group(id(i));
            wanted.push(id(i));
        }
        for stage in 0..2 {
            if stage == 1 {
                for victim in (0..count).step_by(9) {
                    w.enemies.remove(&id(victim)).unwrap();
                    w.unregister_unit_group(id(victim));
                    let index = wanted
                        .iter()
                        .position(|&actor| actor == id(victim))
                        .unwrap();
                    wanted.swap_remove(index);
                }
            }
            let batches = frames(&w, Some(1), Scope::All).unwrap();
            let mut observed = Vec::new();
            let compare = count <= 6220 || count == 8190;
            let one_packet = compare || count == 7000 && stage == 1;
            let expected = if one_packet {
                usize::from(!wanted.is_empty())
            } else {
                2
            };
            assert_eq!(batches.len(), expected, "{count}/{stage}");
            if compare {
                trace.write_i(count).unwrap();
                trace.write_b(stage).unwrap();
                trace.write_i(batches.len() as i32).unwrap();
                changes += 1;
            }
            for (kind, data) in batches {
                assert_eq!(kind, HIDDEN_SNAPSHOT_PACKET_ID);
                let length = i32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
                assert_eq!(data.len(), 4 + length * 4);
                observed.extend(
                    data[4..]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .copied()
                        .map(i32::from_be_bytes),
                );
                let encoded = frame_generated_packet(kind, &data, true).unwrap();
                assert!(encoded.len() - 2 <= MAX_PACKET_SIZE);
                if compare {
                    trace.extend(encoded);
                }
            }
            assert_eq!(observed, wanted);
        }
    }
    assert_eq!(changes, 20);
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        std::fs::write(format!("{dir}/hidden-sync.bin"), trace).unwrap();
    }
}
