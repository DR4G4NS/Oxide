//! Follow four processor references through the projectile and controller
//! passes. Run every order of expiry with and without JSON interruptions.
use super::*;
use crate::logic::SetPropKey;
use crate::network::combat::{
    checkpoint::replay,
    contacts,
    secondary::{Owner, Shot},
    simulate_projectiles,
};

const FIELDS: [LAccess; 12] = [
    LAccess::X,
    LAccess::Y,
    LAccess::Dead,
    LAccess::Health,
    LAccess::Rotation,
    LAccess::VelocityX,
    LAccess::VelocityY,
    LAccess::Team,
    LAccess::ShootX,
    LAccess::ShootY,
    LAccess::BulletTime,
    LAccess::BulletLifetime,
];

fn launch(view: &WorldView, index: i32, life: usize, moving: bool) -> LVar {
    let speed = if moving { 0.75 } else { 0. };
    let angle = if moving { 45 * index } else { 0 };
    let x = 13 + index;
    let y = 15 + index;
    let team = if index % 2 == 0 { "@crux" } else { "@sharded" };
    let text = format!(
        "bullet b @dagger 0 {x} {y} {angle} {team} null {} {speed} 1 2 3\nsetprop @bulletLifetime b {life}",
        12 + index
    );
    let state = super::super::bullet::execute(view.world, &text, true, LObject::Null);
    let result = state.vars[state.program.var_index("b").unwrap()].clone();
    assert!(matches!(result.objval, LObject::Bullet(_)));
    result
}

fn sample_objects(view: &WorldView, refs: &[LVar], data: &mut Vec<u8>) {
    for reference in refs {
        for field in FIELDS {
            let value = match view.sensor(reference, field) {
                SensorValue::Num(x) => x as f32,
                _ => f32::NAN,
            };
            data.write_f(value).unwrap();
        }
    }
}

fn trial(
    data: &mut Vec<u8>,
    order: [usize; 4],
    resume: bool,
    watched: usize,
    moving: bool,
) -> [usize; 3] {
    let world = controller_tests::processor_world();
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    ubind_insert_unit(&world, SHOOTER, 1, 0, 0.);
    world.register_unit_group(SHOOTER);
    let mut arm = crate::state::weapons::Armament::new(0);
    for m in &mut arm.mounts {
        m.reload = 60.;
    }
    world.game_state.extras.weapons.insert(SHOOTER, arm);
    data.write_bool(moving).unwrap();
    data.write_b(watched as u8).unwrap();
    let mut refs = vec![];
    for (i, duration) in order.into_iter().enumerate() {
        data.write_b(duration as u8).unwrap();
        refs.push(launch(&view, i as i32, duration, moving));
    }
    issue(&view, refs[watched].objval.clone(), true);
    let mut totals = [0; 3];
    for frame in 0..=10 {
        if frame > 0 {
            simulate_projectiles(&world, &NOOP, 1.);
        }
        if resume && matches!(frame, 1 | 3 | 5 | 8) {
            replay::interrupt(&world);
            totals[2] += 1;
        }
        sample_objects(&view, &refs, data);
        contacts::begin(&world);
        if frame == 4 {
            // The reset object has no content type. A missing measurement
            // is safe for scripts even when the JAR cannot evaluate it.
            for field in [
                LAccess::MaxHealth,
                LAccess::Range,
                LAccess::Speed,
                LAccess::Size,
            ] {
                assert_eq!(
                    view.sensor(&refs[watched], field),
                    SensorValue::Obj(LObject::Null)
                );
            }
        }
        if frame == 5 {
            // A normal shot can reuse an object the processor still sees.
            let shot = Shot {
                owner: Owner::team(2),
                kind: crate::game::mounts::weapon_mounts(0)[0].bullet,
                at: (136., 152.),
                angle: 0.,
                damage: Some(16.),
                speed: if moving { 0.75 } else { 0. },
                life: 1.,
            };
            shot.launch_scripted(&world, &NOOP, None, (16., 24.), None)
                .unwrap();
        }
        if (6..=9).contains(&frame) {
            let new = launch(&view, frame - 1, 60, moving);
            let slot = refs.iter().position(|v| v.objval == new.objval);
            data.write_b(slot.map_or(u8::MAX, |i| i as u8)).unwrap();
            totals[0] += usize::from(slot.is_some());
            // Modify the new round through the old reference.
            if let Some(i) = slot {
                view.set_prop(
                    &SetPropKey::Access(LAccess::Health),
                    &refs[i],
                    &LVar::new_num("v", 70. + i as f64),
                );
            }
        }
        if resume && matches!(frame, 2 | 4 | 6 | 9) {
            replay::interrupt(&world);
            totals[2] += 1;
        }
        sample_objects(&view, &refs, data);
        let shooter = world.enemies.get(&SHOOTER).unwrap().clone();
        simulate_logic_fire(&world, &NOOP, &shooter, 1.);
        sample(&view, data);
        let arm = world.game_state.extras.weapons.get(&SHOOTER).unwrap();
        let cmd = arm.mounts[0].command;
        data.write_f(cmd.aim.0).unwrap();
        data.write_f(cmd.aim.1).unwrap();
        data.write_bool(cmd.rotate).unwrap();
        totals[1] += usize::from(cmd.rotate);
    }
    totals
}

#[test]
fn targetp_follows_projectile_objects_through_expiry_pooling_and_reuse() {
    let mut data = vec![];
    let mut total = [0; 3];
    let mut n = 0;
    for a in 1..=4 {
        for b in (1..=4).filter(|&x| x != a) {
            for c in (1..=4).filter(|&x| x != a && x != b) {
                for moving in [false, true] {
                    for resume in [false, true] {
                        let t = trial(&mut data, [a, b, c, 10 - a - b - c], resume, n % 4, moving);
                        for (sum, v) in total.iter_mut().zip(t) {
                            *sum += v;
                        }
                    }
                }
                n += 1;
            }
        }
    }
    assert_eq!(total, [288, 1056, 384]);
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-reuse.bin"), data).unwrap();
    }
}

// The firing instruction returns a reference to the object. The Arc pool
// caps reusable slots at 5,000 even if more objects are released together.
fn spill(data: &mut Vec<u8>, fillers: i32, earlier: bool, moving: bool, resume: bool) {
    let world = controller_tests::processor_world();
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    let refs: Vec<_> = (0..4).map(|i| launch(&view, i, 1, moving)).collect();
    // Keep all four objects reachable by a processor after the group
    // has removed their flights and the timer slots have filled up.
    let mut state = super::super::bullet::execute(
        &world,
        "set a null\nset b null\nset c null\nset d null",
        true,
        LObject::Null,
    );
    for (key, v) in ["a", "b", "c", "d"].into_iter().zip(&refs) {
        state.vars[state.program.var_index(key).unwrap()] = v.clone();
    }
    world.logic_executors.insert(view.processor_pos, state);
    {
        let mut effects = world.game_state.extras.destruction.lock();
        for i in 0..fillers {
            effects.timers.retire(-1 - i, [0.; 3], || unreachable!());
        }
    }
    if earlier {
        contacts::begin(&world);
    }
    simulate_projectiles(&world, &NOOP, 1.);
    assert!(world.projectiles.is_empty());
    if resume {
        replay::interrupt(&world);
    }
    sample_objects(&view, &refs, data);
    contacts::begin(&world);
    if resume {
        replay::interrupt(&world);
    }
    sample_objects(&view, &refs, data);
    for (i, reference) in refs.iter().enumerate() {
        view.set_prop(
            &SetPropKey::Access(LAccess::Health),
            reference,
            &LVar::new_num("value", 101. + i as f64),
        );
    }
    contacts::begin(&world);
    if resume {
        replay::interrupt(&world);
    }
    sample_objects(&view, &refs, data);
    for i in 0..4 {
        let next = launch(&view, i + 4, 120, moving);
        let slot = refs.iter().position(|v| v.objval == next.objval);
        data.write_b(slot.map_or(u8::MAX, |n| n as u8)).unwrap();
    }
    sample_objects(&view, &refs, data);
}

#[test]
fn projectile_pool_overflow_preserves_script_references() {
    let mut data = vec![];
    for fillers in 4996..=5001 {
        for earlier in [false, true] {
            for moving in [false, true] {
                let mut restored = vec![];
                let start = data.len();
                spill(&mut data, fillers, earlier, moving, false);
                spill(&mut restored, fillers, earlier, moving, true);
                assert_eq!(&data[start..], restored);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-spill.bin"), data).unwrap();
    }
}

#[test]
fn live_and_carried_controllers_keep_discarded_targets_until_the_last_owner_leaves() {
    use crate::state::weapons::Armament;
    let world = controller_tests::processor_world();
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    let extras = &world.game_state.extras;
    let refs: Vec<_> = (0..4).map(|i| launch(&view, i, 1, true)).collect();
    for (i, unit) in [(0, SHOOTER), (2, TARGET)] {
        ubind_insert_unit(&world, unit, 1, 0, 0.);
        let mut arm = Armament::new(0);
        let LObject::Bullet(id) = refs[i + 1].objval else {
            unreachable!()
        };
        arm.mounts[0].logic_bullet = Some(id);
        extras.weapons.insert(unit, arm);
    }
    world.register_unit_group(SHOOTER);
    issue(&view, refs[0].objval.clone(), true);
    let mut ai = extras.logic_controls.get(&SHOOTER).unwrap().clone();
    let LObject::Bullet(id) = refs[2].objval else {
        unreachable!()
    };
    ai.aim.as_mut().unwrap().bullet = Some(id);
    extras.logic_controls.insert(TARGET, ai);
    let (_, mut passenger) = world.enemies.remove(&TARGET).unwrap();
    passenger.authority = world.enemies.get(&SHOOTER).unwrap().authority;
    passenger.pack_activity(&world, None);
    extras.weapons.remove(&TARGET);
    extras.logic_controls.remove(&TARGET);
    world
        .enemies
        .get_mut(&SHOOTER)
        .unwrap()
        .payloads
        .push(passenger.into_passenger());
    {
        let mut effects = extras.destruction.lock();
        for i in 0..5000 {
            effects.timers.retire(-1 - i, [0.; 3], || unreachable!());
        }
    }
    simulate_projectiles(&world, &NOOP, 1.);
    contacts::begin(&world);
    let seen = || {
        refs.iter()
            .map(|v| match v.objval {
                LObject::Bullet(key) => extras
                    .destruction
                    .lock()
                    .timers
                    .references
                    .sample(key)
                    .is_some(),
                _ => unreachable!(),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(seen(), [true; 4]);
    extras.weapons.remove(&SHOOTER);
    extras.logic_controls.remove(&SHOOTER);
    for _ in 0..60 {
        contacts::begin(&world);
    }
    assert_eq!(seen(), [false, false, true, true]);
    world.enemies.get_mut(&SHOOTER).unwrap().payloads.clear();
    for _ in 0..60 {
        contacts::begin(&world);
    }
    assert_eq!(seen(), [false; 4]);
}
