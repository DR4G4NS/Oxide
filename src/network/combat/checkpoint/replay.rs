//! Interrupt only the combat state inside a JAR trace. The complete JSON
//! startup test below also exercises the world reader and group installation.
use super::{bolts, DynamicWorld, Saved};
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    network::{
        buildings::driver::Load,
        combat::{
            projectiles::{spawn_unit_projectile_for_team, FLARE_BOLT},
            simulate_projectiles,
            tests::test_world,
        },
        outbound::{FrameEmit, NOOP},
        units::spawn_unit_world,
        wire::persistence::{
            load_tiles,
            tile_tests::{checkpoint, restarted},
        },
    },
};
use std::cell::RefCell;

fn snapshot(w: &DynamicWorld) -> Vec<u8> {
    let orders: Vec<_> = w.unit_orders.iter().map(|e| e.value().clone()).collect();
    let bodies = w.synced_units();
    let mut record = Saved::capture(&w.game_state, &bodies, &orders, &w.tiles);
    let cargo = record.capture_world(w, &bodies);
    serde_json::to_vec(&(record, cargo)).unwrap()
}

pub(crate) fn reload_body(world: &DynamicWorld, id: i32) {
    let original = world.enemies.get(&id).unwrap().value().clone();
    let raw = serde_json::to_vec(&original).unwrap();
    let read = serde_json::from_slice(&raw).unwrap();
    world.enemies.insert(id, read);
}

pub(crate) fn interrupt(w: &DynamicWorld) {
    let raw = snapshot(w);
    let (record, cargo): (Saved, Vec<bolts::Saved>) = serde_json::from_slice(&raw).unwrap();
    let orders: Vec<_> = w.unit_orders.iter().map(|e| e.value().clone()).collect();
    record
        .validate_world(
            &w.synced_units(),
            &orders,
            cargo.len(),
            &w.tiles,
            (w.width, w.height),
        )
        .unwrap();
    let extras = &w.game_state.extras;
    w.projectiles.clear();
    w.pending_projectiles.clear();
    w.weapon_aims.clear();
    extras.projectile_order.lock().clear();
    extras.rounds.lock().clear();
    extras.weapons.clear();
    *extras.physics.lock() = Default::default();
    extras.unit_motion.lock().clear();
    extras.formation_slots.clear();
    extras.path_requests.clear();
    *w.toward_navigation.lock() = Default::default();
    extras.builders.clear();
    extras.logic_controls.clear();
    extras.logic_transfer_times.clear();
    w.mono_mining_targets.clear();
    extras.pending_mined_items.lock().clear();
    extras.pending_regen.lock().clear();
    w.heal_suppression.clear();
    extras.entry_targets.clear();
    extras.payload_transfers.clear();
    {
        let mut queue = extras.destruction.lock();
        queue.effects.clear();
        queue.lost_cores.clear();
        queue.core_hits.clear();
        queue.final_positions = Default::default();
        queue.timers = Default::default();
        queue.rand.set_seed(100);
    }
    record.restore_world(w, cargo);
    assert_eq!(snapshot(w), raw);
}

#[derive(Default)]
struct Messages(RefCell<Vec<Vec<u8>>>);

impl FrameEmit for Messages {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().push(frame);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn scenario() -> (std::sync::Arc<DynamicWorld>, Vec<u8>, i32) {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 100;
    let shooter = spawn_unit_world(&base, 15, 1, 64., 80., 0.).unwrap();
    let foe = spawn_unit_world(&base, 0, 2, 124., 80., 180.).unwrap();
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world(&native, "test volley").unwrap();
    w.game_state.extras.destruction.lock().rand.set_seed(199);
    for index in 0..3 {
        spawn_unit_projectile_for_team(
            &w, &NOOP, shooter, foe, None, FLARE_BOLT, 64., 80., 124., 80., 0., index, 1,
        );
    }
    let mut items = [0; 22];
    items[0] = 35;
    bolts::launch(
        &w,
        (5 << 16) | 26,
        1,
        1.,
        Load {
            target: (27 << 16) | 26,
            generation: 19,
            items,
        },
    );
    *w.game_state.simulation_time.write() = 1.;
    simulate_projectiles(&w, &NOOP, 1.);
    assert_eq!((w.projectiles.len(), w.pending_projectiles.len()), (2, 2));
    (w, native, foe)
}

#[test]
fn json_resumes_a_volley_alongside_a_driver_without_rebroadcasting_the_first_round() {
    let (w, native, foe) = scenario();
    let initial = w.enemies.get(&foe).unwrap().health;
    let mut other = restarted(&w, "volley", &native);
    assert_eq!(snapshot(&w), snapshot(&other));
    let mut released = 0usize;
    // There is deliberately no receiving barrel. The driver keeps the
    // cargo in flight until the full initialized lifetime elapses.
    let life = crate::game::building::driver(271).unwrap().bullet_lifetime as i32;
    for tick in 2..=life + 2 {
        if tick == 5 || tick == 22 {
            other = restarted(&other, "second volley", &native);
        }
        let remaining = other.pending_projectiles.len();
        let trace = |world: &DynamicWorld| {
            let messages = Messages::default();
            *world.game_state.simulation_time.write() = tick as f32;
            simulate_projectiles(world, &messages, 1.);
            (
                messages.0.take(),
                snapshot(world),
                world.enemies.get(&foe).unwrap().health,
            )
        };
        let step = trace(&w);
        assert_eq!(step, trace(&other), "tick {tick}");
        if tick == 100 {
            assert_eq!(other.projectiles.len(), 1);
            let last = other.projectiles.iter().next().unwrap().value().clone();
            assert_eq!(last.bullet_id, bolts::ID);
            assert_eq!(last.remaining_ticks, (life - tick) as f32);
        }
        released += remaining - other.pending_projectiles.len();
        assert!(step
            .0
            .iter()
            .all(|m| m[2] != crate::network::protocol::CREATE_BULLET_PACKET_ID));
    }
    assert_eq!(released, 2);
    assert!(other.enemies.get(&foe).unwrap().health < initial);
    assert!(other.pending_projectiles.is_empty());
    assert!(other.projectiles.is_empty());
}

#[test]
fn reject_unknown_projectiles_duplicate_slots_and_nonphysical_bursts() {
    use serde_json::{json, Value};
    let (world, _, _) = scenario();
    let path = checkpoint(&world);
    let original: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let read = || load_tiles(&path, Some((world.width, world.height)));
    assert!(read().is_ok());
    for case in 0..10 {
        let mut changed = original.clone();
        let f = &mut changed["combat"]["flights"];
        let id = f["slots"][0][0].clone();
        match case {
            0 => f["slots"][1][0] = id,
            1 => f["pending"][0][0] = id,
            2 => f["slots"][0][1]["bullet_id"] = json!(-1),
            3 => f["slots"][0][1]["motion"]["age"] = json!(-0.5),
            4 => f["slots"][0][1]["damage_interval"] = json!(0),
            5 => f["next"] = id,
            6 => f["pending"][0][1]["remaining_ticks"] = json!(1000),
            7 => f["slots"][0][1] = Value::Null,
            8 => f["pending"][0][1]["projectile"]["bullet_id"] = json!(73),
            _ => f["slots"][0][1]["status_effect"] = json!(255),
        }
        std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(read().is_err(), "accepted case {case}");
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_turret_an_aircraft_and_a_laser_keep_callback_order_in_one_world() {
    use crate::{
        game::turrets::{ammunition, turret},
        network::{
            buildings::{block_footprint, turret as store},
            combat::{
                mounts::advance_scheduled,
                secondary::{Owner, Shot},
                tests::insert_wall_at_team,
            },
        },
        state::weapons::{Armament, ScheduledBarrel, ScheduledRound, ScheduledShot},
    };
    let (w, native, _) = scenario();
    let id = w.enemies.iter().find(|u| u.unit_type == 15).unwrap().id;
    let position = (8 << 16) | 17;
    let stats = turret(350).unwrap();
    let ammo = &ammunition(350)[0];
    insert_wall_at_team(
        &w,
        position,
        350,
        1,
        crate::game::content::block_health(350),
    );
    let footprint = block_footprint(&w, position, 350).unwrap();
    {
        let mut t = w.tiles.get_mut(&position).unwrap();
        t.generation = 71;
        t.occupied = footprint;
        let s = store::ensure(&mut t, stats);
        s.control.pending = 1;
        s.control.aim = (224., 136.);
    }
    let extras = &w.game_state.extras;
    extras
        .rounds
        .lock()
        .push(ScheduledShot::Turret(ScheduledBarrel {
            position,
            generation: 71,
            ammo,
            barrel: stats.volley(0)[1],
        }));
    Shot {
        owner: Owner::team(1),
        kind: 20,
        at: (64., 168.),
        angle: 0.,
        speed: 1.,
        life: 1.,
        damage: None,
    }
    .create(&w, &NOOP)
    .unwrap();
    assert!(extras
        .rounds
        .lock()
        .iter()
        .any(|s| matches!(s, ScheduledShot::Arc(_))));
    let mut guns = Armament::new(15);
    guns.mounts[0].command.aim = (124., 80.);
    extras.weapons.insert(id, guns);
    extras
        .rounds
        .lock()
        .push(ScheduledShot::Unit(ScheduledRound {
            unit: id,
            kind: 15,
            delay: 5.,
            ..Default::default()
        }));
    // A saved callback must never fire through a different barrel,
    // replacement building, foreign parent or unregistered ammunition.
    let path = checkpoint(&w);
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let read = || load_tiles(&path, Some((w.width, w.height)));
    read().unwrap();
    for case in 0..8 {
        let mut changed = raw.clone();
        let queue = &mut changed["combat"]["rounds"];
        match case {
            0 => queue[0]["generation"] = serde_json::json!(72),
            1 => queue[0]["barrel"]["phase"] = serde_json::json!(37),
            2 => queue[0]["barrel"]["delay"] = serde_json::json!(6.),
            3 => queue[0]["barrel"]["angle"] = serde_json::json!(3.),
            4 => queue[0]["ammo"][3] = serde_json::json!(200),
            5 => queue[1]["parent"] = serde_json::json!(-1),
            6 => queue[1]["kind"] = serde_json::json!(18),
            _ => queue[1]["delay"] = serde_json::json!(-1.),
        }
        std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(read().is_err(), "accepted callback case {case}");
    }
    std::fs::remove_file(path).unwrap();
    let other = restarted(&w, "interleaved callbacks", &native);
    assert_eq!(snapshot(&w), snapshot(&other));
    let count = |world: &DynamicWorld| {
        world
            .tiles
            .get(&position)
            .unwrap()
            .turret
            .as_ref()
            .unwrap()
            .control
            .pending
    };
    assert_eq!(count(&other), 1);
    for tick in 1..=22 {
        let step = |world: &DynamicWorld| {
            let frames = Messages::default();
            *world.game_state.simulation_time.write() = tick as f32 + 1.;
            advance_scheduled(world, &frames, 1.);
            simulate_projectiles(world, &frames, 1.);
            (frames.0.take(), snapshot(world))
        };
        assert_eq!(
            step(&w),
            step(&other),
            "interleaved callbacks at tick {tick}"
        );
        assert_eq!(count(&other), usize::from(tick < 5));
    }
    assert!(other.game_state.extras.rounds.lock().is_empty());
}

#[test]
fn startup_preserves_delayed_damage_spills_and_team_cleanup_once() {
    use crate::{
        network::combat::{advance_destruction, tests::insert_wall_at_team},
        state::destruction::{DeathEffect as Action, TimedEffect},
    };
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 100;
    let id = spawn_unit_world(&base, 0, 2, 133., 128., 0.).unwrap();
    let native = save_msav_world(&base).unwrap();
    let world = load_msav_world(&native, "aftermath").unwrap();
    let pos = (17 << 16) | 16;
    insert_wall_at_team(&world, pos, 216, 2, 320.);
    world.tiles.get_mut(&pos).unwrap().generation = 137;
    {
        let mut queue = world.game_state.extras.destruction.lock();
        queue.rand.set_seed(1111);
        queue.final_positions[0].insert(42, (48., 88.));
        for (delay, action) in [
            (
                0.,
                Action::TileDamage {
                    team: Some(1),
                    damage: 20.,
                    radius: 24.,
                },
            ),
            (
                1.5,
                Action::Wave {
                    ignore: Some(1),
                    damage: 8.,
                    radius: 30.,
                },
            ),
            (
                2.5,
                Action::Spill {
                    liquid: 0,
                    amount: 3.75,
                    radius: 4,
                },
            ),
            (
                4.5,
                Action::RetireBuilding {
                    position: pos,
                    generation: 137,
                },
            ),
            (6., Action::RetireUnit { team: 2, id }),
        ] {
            queue.effects.push(TimedEffect {
                x: 128.,
                y: 128.,
                delay,
                action,
            });
        }
    }
    reject_invalid_effects(&world);
    let mut backup = restarted(&world, "aftermath", &native);
    let hp = world.enemies.get(&id).unwrap().health;
    for tick in 1..=10 {
        if matches!(tick, 2 | 4 | 6 | 7) {
            backup = restarted(&backup, "aftermath", &native);
        }
        assert_eq!(snapshot(&world), snapshot(&backup), "queue before {tick}");
        let trace = |w: &DynamicWorld| {
            let messages = Messages::default();
            *w.game_state.simulation_time.write() = tick as f32;
            advance_destruction(w, &messages, 1.);
            let wall = w.tiles.get(&pos).map(|t| (t.block, t.health));
            let unit = w
                .enemies
                .get(&id)
                .map(|u| (u.health, u.velocity_x, u.velocity_y));
            let puddle = w
                .puddles
                .puddles
                .iter()
                .next()
                .map(|p| (*p.key(), p.amount));
            (snapshot(w), messages.0.take(), wall, unit, puddle)
        };
        let step = trace(&world);
        assert_eq!(step, trace(&backup), "state after {tick}");
        if tick == 1 {
            assert!(step.2.unwrap().1 < 320.);
        }
        if tick == 2 {
            assert!(step.3.unwrap().0 < hp);
        }
        assert_eq!(step.4.is_some(), tick >= 3);
        assert_eq!(step.2.is_some_and(|(block, _)| block == 216), tick < 5);
        assert_eq!(step.3.is_some(), tick < 6);
    }
    assert!(backup
        .game_state
        .extras
        .destruction
        .lock()
        .effects
        .is_empty());
}

fn reject_invalid_effects(world: &DynamicWorld) {
    use serde_json::{json, Value};
    let path = checkpoint(world);
    let initial: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for case in 0..12 {
        let mut raw = initial.clone();
        let group = &mut raw["combat"]["effects"];
        let pending = &mut group["pending"];
        match case {
            0 => pending[0]["delay"] = json!(-1.),
            1 => pending[1]["action"]["wave"]["radius"] = json!(51.),
            2 => pending[2]["action"]["spill"]["liquid"] = json!(-1),
            3 => pending[2]["action"]["spill"]["radius"] = json!(i32::MAX),
            4 => pending[3]["action"]["retire_building"]["generation"] = json!(516),
            5 => pending[4]["action"]["retire_unit"]["id"] = json!(-445),
            6 => pending[0]["action"] = json!({"reactor":216}),
            7 => pending[0]["action"] = json!({"ignite":-1}),
            8 => pending[0]["action"] = json!({"bolt":{"damage":7.,"length":i32::MAX}}),
            9 => pending[0]["x"] = json!(f32::MAX),
            10 => group["last"][0] = json!([[4, [5., 6.]], [4, [6., 5.]]]),
            _ => group["cores"] = json!([{"team":1,"position":0,"block":216,"destroyed":true}]),
        }
        std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(
            load_tiles(&path, Some((world.width, world.height))).is_err(),
            "accepted invalid effect {case}"
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn restart_during_a_logic_lease_restores_orders_until_the_same_expiry_tick() {
    use crate::{
        logic::{compile, ExecutorState, WorldView},
        network::{
            simulation::{logic::simulate_logic_fire, simulate_logic_control_leases},
            world::{DynamicTile, UnitAuthority},
        },
    };
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.overlays[10 * 40 + 12] = 167;
    let pos = (2 << 16) | 2;
    base.tiles.insert(
        pos,
        DynamicTile {
            position: pos,
            team: 1,
            block: 432,
            health: 100.,
            ..Default::default()
        },
    );
    let id = spawn_unit_world(&base, 6, 1, 80., 80., 0.).unwrap();
    let bytes = save_msav_world(&base).unwrap();
    let original = load_msav_world(&bytes, "logic").unwrap();
    let view = WorldView {
        world: &original,
        processor_pos: pos,
        out: &NOOP,
    };
    for text in [
        "move 12 11 0",
        "mine 12 10 0",
        "target 14 14 1",
        "boost 1 0 0",
    ] {
        let program = compile(&format!("ucontrol {text} 0 0")).unwrap();
        let mut state = ExecutorState::new(program, vec![]);
        state.bound_unit = Some(id);
        state.run_tick(Some(&view), 1);
    }
    *original.game_state.simulation_time.write() = 300.;
    original
        .game_state
        .extras
        .logic_transfer_times
        .insert(id, 240.);
    simulate_logic_control_leases(&original, 107.);
    let body = original.enemies.get(&id).unwrap().clone();
    assert!(matches!(body.authority, UnitAuthority::Logic { .. }));
    simulate_logic_fire(&original, &NOOP, &body, 1.);
    let other = restarted(&original, "logic", &bytes);
    let read = |world: &DynamicWorld| {
        let control = world
            .game_state
            .extras
            .logic_controls
            .get(&id)
            .expect("active lease without controller");
        assert!(control.boost);
        assert_eq!(control.mine_tile, Some((12 << 16) | 10));
        assert_eq!(control.aim.unwrap().target.unwrap().point, (112., 112.));
        assert!(control.aim.unwrap().shoot);
        assert!(!control.shooting);
        assert_eq!(control.target_timer, 40.);
        assert_eq!(
            *world
                .game_state
                .extras
                .logic_transfer_times
                .get(&id)
                .unwrap(),
            240.
        );
        assert_eq!(world.unit_orders.get(&id).unwrap().target_x, Some(96.));
    };
    read(&original);
    read(&other);
    let continued = restarted(&other, "second logic", &bytes);
    read(&continued);
    for current in [original.as_ref(), &other, &continued] {
        assert_eq!(current.enemies.get(&id).unwrap().authority, body.authority);
        simulate_logic_control_leases(current, 493.);
        assert!(current.game_state.extras.logic_controls.contains_key(&id));
        simulate_logic_control_leases(current, 1.);
        assert!(!current.game_state.extras.logic_controls.contains_key(&id));
        assert!(!matches!(
            current.enemies.get(&id).unwrap().authority,
            UnitAuthority::Logic { .. }
        ));
    }
}

mod contacts;
mod formation;
mod routes;
mod transport;
