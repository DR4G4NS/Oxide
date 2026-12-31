use super::{authority_tests::authority_world, *};
use crate::network::{
    codec::Writes,
    decoders::{apply_player_commands, CommandUnitsRequest},
};

fn command(ids: &[i32], x: f32, y: f32, done: bool) -> CommandUnitsRequest {
    CommandUnitsRequest {
        unit_ids: ids.to_vec(),
        build_target: -1,
        unit_target_type: 0,
        unit_target_id: 0,
        pos_x: x,
        pos_y: y,
        queue_command: false,
        final_batch: done,
    }
}

#[test]
fn formation_batches_separate_players_deduplicate_and_clear_slots() {
    let world = authority_world();
    let ids = (0..6)
        .map(|i| spawn_unit_world(&world, 0, 1, 60. + i as f32 * 12., 120., 0.).unwrap())
        .collect::<Vec<_>>();
    assert!(apply_player_commands(
        &world,
        12,
        1,
        &command(&ids[..2], 240., 96., false)
    ));
    assert!(!apply_player_commands(
        &world,
        12,
        1,
        &command(&ids[..2], 240., 96., false)
    ));
    assert!(apply_player_commands(
        &world,
        17,
        1,
        &command(&ids[2..4], 240., 96., false)
    ));
    let extras = &world.game_state.extras;
    assert_eq!(extras.command_batches.lock().len(), 2);
    assert!(extras.formation_slots.is_empty());
    assert!(apply_player_commands(
        &world,
        12,
        1,
        &command(&ids[4..], 240., 96., true)
    ));
    assert_eq!(extras.formation_slots.len(), 4);
    assert!(!extras.formation_slots.contains_key(&ids[2]));
    assert!(apply_player_commands(
        &world,
        17,
        1,
        &command(&ids[3..4], 210., 90., false)
    ));
    assert_eq!(
        extras.command_batches.lock().get(&(17, 1)).unwrap().members,
        vec![ids[3]]
    );
    formation::disconnected(&world, 17);
    assert!(extras.command_batches.lock().is_empty());
    let goal = (240., 96.);
    let before = formation::destination(&world, ids[0], goal);
    assert_ne!(before, goal);
    let mut request = command(&ids[..2], 190., 90., true);
    request.queue_command = true;
    assert!(apply_player_commands(&world, 12, 1, &request));
    assert_eq!(formation::destination(&world, ids[0], goal), before);
    advance_unit_order(&world, ids[0]);
    assert_eq!(formation::destination(&world, ids[0], goal), before);
    advance_unit_order(&world, ids[0]);
    assert!(!extras.formation_slots.contains_key(&ids[0]));
    assert!(apply_player_commands(
        &world,
        12,
        1,
        &command(&ids[1..2], 200., 100., true)
    ));
    assert!(!extras.formation_slots.contains_key(&ids[1]));
    world.unregister_unit_group(ids[4]);
    assert!(!extras.formation_slots.contains_key(&ids[4]));
}

#[test]
fn formations_match_collision_layers_compression_and_obstacle_rays() {
    use crate::compat_target::SimulationVersion;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        compare(version);
    }
}

fn compare(version: crate::compat_target::SimulationVersion) {
    let mut data = vec![];
    let mut total = 0;
    let mut clipped = 0;
    for layout in 0..6 {
        for n in [2, 3, 5, 6, 8, 13, 24, 50, 99, 201, 412] {
            let mut world = authority_world();
            world.game_state.simulation_version = version;
            let floor = if layout == 4 { 22 } else { 33 };
            world.floors.fill(floor);
            let obstacles = layout == 1 || layout == 4 || layout == 5;
            if obstacles {
                for y in 0..40 {
                    if y % 7 != 0 {
                        world.base_blocks[22 + y * 40] = 80;
                        world.base_blocks[13 + y * 40] = 80;
                    }
                }
            }
            data.write_s(floor).unwrap();
            data.write_bool(obstacles).unwrap();
            data.write_i(n).unwrap();
            let mut ids = Vec::new();
            for j in 0..n {
                let choices: &[i16] = match layout {
                    0 => &[0],
                    1 => &[0, 3, 1, 4, 5, 6, 38, 40, 41, 42],
                    2 => &[10, 11, 14, 43, 44, 45, 47, 48],
                    3 => &[15, 16, 17, 18, 19, 21, 23, 24],
                    4 => &[25, 26, 27, 28, 29, 30, 31, 32, 33, 34],
                    _ => &[0, 10, 15, 43, 21, 4, 8, 17, 14, 27],
                };
                let kind = choices[j as usize % choices.len()];
                let x = 24. + ((j * 53 + j * j * 11 + n * 13) % 1065) as f32 * 0.25;
                let y = 24. + ((j * 17 + j * j * 73 + n * 7) % 1077) as f32 * 0.25;
                let id = spawn_unit_world(&world, kind, 1, x, y, 0.).unwrap();
                ids.push(id);
                data.write_s(kind).unwrap();
                data.write_i(id).unwrap();
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
                let falling = layout == 3 && j % 5 == 0;
                if falling {
                    world.enemies.get_mut(&id).unwrap().health = -1.;
                }
                data.write_bool(falling).unwrap();
            }
            crate::network::combat::restore_falls(&world, None);
            let chunks = ids.chunks(96);
            data.write_i(chunks.len() as i32).unwrap();
            for (i, chunk) in chunks.enumerate() {
                let mut part = chunk.to_vec();
                part.push(ids[0]);
                part.push(chunk[0]);
                let done = (i + 1) * 96 >= ids.len();
                data.write_i(part.len() as i32).unwrap();
                for id in &part {
                    data.write_i(*id).unwrap();
                }
                assert!(apply_player_commands(
                    &world,
                    7,
                    1,
                    &command(&part, 156.5, 151.25, done)
                ));
            }
            // Restore the JSON controller state before comparing each
            // offset and retarget with the uninterrupted official game.
            crate::network::combat::checkpoint::replay::interrupt(&world);
            assert_eq!(world.game_state.extras.formation_slots.len(), ids.len());
            let mut queued = command(&[], 123.5, 120.25, true);
            queued.queue_command = true;
            for &id in &ids {
                let slot = *world.game_state.extras.formation_slots.get(&id).unwrap();
                clipped += usize::from(slot.offset != slot.original);
                total += 1;
                let order = world.unit_orders.get(&id).unwrap().clone();
                assert_eq!(
                    (order.target_x, order.target_y),
                    (Some(156.5), Some(151.25))
                );
                let hull = world
                    .enemies
                    .get(&id)
                    .map(|u| u.clone())
                    .or_else(|| world.descending_controller(id))
                    .unwrap();
                let layer = crate::network::combat::unit_collision_layer(&hull);
                data.write_b(layer).unwrap();
                queued.unit_ids = vec![id];
                assert!(apply_player_commands(&world, 7, 1, &queued));
                let mut controller = Vec::new();
                write_unit_controller_sync(&mut controller, Some(&world), &hull).unwrap();
                data.write_s(i16::try_from(controller.len()).unwrap())
                    .unwrap();
                data.extend_from_slice(&controller);
                advance_unit_order(&world, id);
                let next = world
                    .game_state
                    .extras
                    .formation_slots
                    .get(&id)
                    .unwrap()
                    .offset;
                for value in [
                    slot.original.0,
                    slot.original.1,
                    slot.offset.0,
                    slot.offset.1,
                    next.0,
                    next.1,
                ] {
                    data.write_f(value).unwrap();
                }
                queued.pos_x = 222.;
                assert!(apply_player_commands(&world, 7, 1, &queued));
                queued.pos_x = 123.5;
                assert_eq!(world.unit_orders.get(&id).unwrap().queue.len(), 1);
                if let Some(mut u) = world.enemies.get_mut(&id) {
                    u.velocity_x = 0.625;
                    u.velocity_y = -0.375;
                }
                assert!(crate::network::decoders::apply_set_unit_stance(
                    &world,
                    &[id],
                    0,
                    id % 2 == 0
                ));
                let stopped = world.unit_orders.get(&id).unwrap();
                assert!(stopped.queue.is_empty() && !unit_order_has_active_rts_target(&stopped));
                assert!(!world.game_state.extras.formation_slots.contains_key(&id));
                drop(stopped);
                let velocity = world
                    .enemies
                    .get(&id)
                    .map(|u| (u.velocity_x, u.velocity_y))
                    .unwrap_or_else(|| {
                        let u = world.descending_controller(id).unwrap();
                        (u.velocity_x, u.velocity_y)
                    });
                assert_eq!(
                    velocity,
                    if hull.health > 0. {
                        (0.625, -0.375)
                    } else {
                        (0., 0.)
                    }
                );
                data.write_f(velocity.0).unwrap();
                data.write_f(velocity.1).unwrap();
            }
        }
    }
    eprintln!("formation total={total} clipped={clipped}");
    assert!(total > 4500 && clipped > 300);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("formation-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}

#[test]
fn large_stance_and_command_chunks_keep_movement_at_two_hundred() {
    use crate::network::decoders::{
        decode_command_units, decode_set_unit_command, decode_set_unit_stance,
    };
    for n in [200, 201, 999, 1000, 1001] {
        let mut bytes = vec![];
        bytes.write_s(n).unwrap();
        for i in 0..n {
            bytes.write_i(i.into()).unwrap();
        }
        let mut cmd = bytes.clone();
        cmd.write_b(0).unwrap();
        assert_eq!(decode_set_unit_command(&cmd).is_ok(), n <= 1000);
        cmd.write_bool(true).unwrap();
        assert_eq!(decode_set_unit_stance(&cmd).is_ok(), n <= 1000);
        bytes.write_i(-1).unwrap();
        bytes.write_b(0).unwrap();
        bytes.write_i(0).unwrap();
        bytes.write_f(10.).unwrap();
        bytes.write_f(20.).unwrap();
        bytes.write_bool(false).unwrap();
        bytes.write_bool(true).unwrap();
        assert_eq!(decode_command_units(&bytes).is_ok(), n <= 200);
    }
}

#[test]
fn mixed_command_filters_hostility_and_target_layer_per_member() {
    let world = authority_world();
    let dagger = spawn_unit_world(&world, 0, 1, 32., 64., 0.).unwrap();
    let fortress = spawn_unit_world(&world, 2, 1, 48., 64., 0.).unwrap();
    let enemy = spawn_unit_world(&world, 15, 2, 155., 119., 0.).unwrap();
    let mut attack = command(&[dagger, fortress, enemy], 123., 98., true);
    attack.unit_target_type = 2;
    attack.unit_target_id = enemy;
    assert!(apply_player_commands(&world, 5, 1, &attack));
    assert_eq!(world.unit_orders.get(&dagger).unwrap().target_id, enemy);
    assert!(!world.unit_orders.contains_key(&enemy));
    let fallback = world.unit_orders.get(&fortress).unwrap().clone();
    assert_eq!(
        (fallback.target_kind, fallback.target_x, fallback.target_y),
        (0, Some(123.), Some(98.))
    );
    attack.unit_target_id = fortress;
    assert!(apply_player_commands(&world, 5, 1, &attack));
    for id in [dagger, fortress] {
        let order = world.unit_orders.get(&id).unwrap();
        assert_eq!(
            (order.target_kind, order.target_x, order.target_y),
            (0, Some(123.), Some(98.))
        );
    }
}
