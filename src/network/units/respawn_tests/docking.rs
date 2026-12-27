//! Compare an immediate UnitClear after possession. No simulation step occurs
//! between undocking and observing the newly created ship.
use super::*;
use crate::network::{
    buildings::turret::TurretState, wire::transfer::unit_clear_session_player, world::UnitAuthority,
};

#[test]
fn docking_replaces_the_erekir_pilot_without_requesting_a_core_launch() {
    let mut data = Vec::new();
    for kind in 58..=60 {
        for angle in [0., 23.687, 45., 90., 155.5, 180., 270., 359.99] {
            // Ground, air, either side of isFlying, a chained possession,
            // direct and chained block control, no core, fallback, bigger core.
            for (mode, (target, elevation)) in [
                (0, 0.),
                (15, 1.),
                (5, 0.089),
                (5, 0.09),
                (54, 1.),
                (-1, 0.),
                (-1, 0.),
                (52, 1.),
                (0, 0.),
                (15, 1.),
            ]
            .into_iter()
            .enumerate()
            {
                check(&mut data, kind, angle, mode as u8, target, elevation);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_RESPAWN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("docking.bin"), data).unwrap();
    }
}

fn check(data: &mut Vec<u8>, kind: i16, angle: f32, mode: u8, target: i16, elevation: f32) {
    let mut world = authority_world();
    world.floors.fill(33);
    world.wave_rules.write().env = 1;
    let team = 1;
    let block = kind + 284;
    core(&world, team, MAIN, block);
    let mut actor = session(1);
    let old = actor.unit_id;
    world.next_player_unit_id.store(old, Ordering::Relaxed);
    register_pilot(&world, &actor, team, kind);
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    data.write_s(target).unwrap();
    data.write_f(angle).unwrap();
    data.write_f(elevation).unwrap();
    if matches!(mode, 4 | 6) {
        let id = spawn_unit_world(&world, 0, team, 80., 80., 0.).unwrap();
        apply_unit_control(&world, &mut actor, 2, id).unwrap();
    }
    if target < 0 {
        world.tiles.insert(
            SITE,
            DynamicTile {
                position: SITE,
                team,
                block: 349,
                health: 200.,
                occupied: vec![SITE],
                turret: Some(Box::new(TurretState {
                    rotation: angle,
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        apply_unit_control(&world, &mut actor, 1, SITE).unwrap();
    } else {
        let id = spawn_unit_world(&world, target, team, 160., 168., angle).unwrap();
        let mut u = world.enemies.get_mut(&id).unwrap();
        u.elevation = elevation;
        u.rotation = angle;
        drop(u);
        apply_unit_control(&world, &mut actor, 2, id).unwrap();
    }
    assert_eq!(actor.docked_type, Some(kind));
    if mode == 7 || mode == 5 {
        unregister_team_core(&world, team, MAIN).unwrap();
    }
    if mode == 8 || mode == 9 {
        unregister_team_core(&world, team, MAIN).unwrap();
        core(&world, team, SECOND, 342 + (kind - 57) % 3);
    }
    if mode == 8 {
        actor.docked_type = None;
    }
    actor.carried_item = 1;
    actor.carried_amount = 2;
    actor.velocity_x = 2.;
    actor.velocity_y = -1.;
    actor.shooting = true;
    assert_eq!(unit_clear_session_player(&mut actor, &world), None);
    assert_ne!(actor.unit_id, old);
    assert_eq!(actor.controlled_unit, ControlledUnit::Core);
    assert_eq!(actor.docked_type, None);
    assert_eq!(actor.carried_amount, 0);
    assert!(!actor.shooting);
    assert!(world
        .enemies
        .iter()
        .all(|u| !matches!(u.authority, UnitAuthority::Player { .. })));
    assert!(!world.players.contains_key(&old));
    assert!(!world.player_sessions.contains_key(&old));
    assert_eq!(world.player_sessions.len(), 1);
    assert_eq!(world.players.len(), 1);
    assert_eq!(
        world.player_profiles.get(&actor.uuid).unwrap().unit_id,
        actor.unit_id
    );
    let body = world.players.get(&actor.unit_id).unwrap().clone();
    assert_eq!(
        body.core_kind,
        Some(if mode == 8 {
            58 + (kind - 57) % 3
        } else {
            kind
        })
    );
    assert_eq!((body.x, body.y), (actor.x, actor.y));
    assert_eq!((body.shield, body.flag), (0., 0.));
    assert!(!body.dead);
    data.write_s(body.core_kind.unwrap()).unwrap();
    for value in [
        actor.x,
        actor.y,
        actor.rotation,
        body.health,
        actor.velocity_x,
        actor.velocity_y,
    ] {
        data.write_f(value).unwrap();
    }
    let guns = world.game_state.extras.weapons.get(&actor.unit_id).unwrap();
    data.write_b(guns.mounts.len() as u8).unwrap();
    for mount in &guns.mounts {
        data.write_f(mount.reload).unwrap();
    }
}
