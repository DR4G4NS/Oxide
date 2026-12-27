use super::{
    authority_tests::{authority_world, session, unit},
    StatusContainer,
};
use crate::network::{
    combat::{damage_player, simulate_player_combat},
    outbound::NOOP,
    simulation::simulate_enemy_statuses,
    world::{ControlledUnit, DynamicWorld, PlayerCombatState, UnitAuthority},
};

fn joined() -> (DynamicWorld, i32) {
    let world = authority_world();
    let actor = session(71);
    let id = actor.unit_id;
    world.players.insert(
        id,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: actor.uuid.clone(),
            player_id: actor.id,
            unit_id: id,
            x: 8.,
            y: 8.,
            health: 100.,
            shield: 3.,
            status_effect: -1,
            status_duration: 0.,
            statuses: vec![],
            dead: false,
            respawn_timer: 0.,
            team: 1,
        },
    );
    world.player_sessions.insert(id, actor);
    (world, id)
}

#[test]
fn periodic_damage_on_avatar_uses_shield_team_scale_and_resets_after_respawn() {
    let (world, id) = joined();
    crate::network::world::register_team_core(
        &world,
        1,
        crate::network::world::TeamCore {
            position: world.core_position,
            block: 339,
            health: 4000.,
            max_health: 4000.,
        },
    );
    world.wave_rules.write().unit_health_multiplier = 2.;
    world.players.get_mut(&id).unwrap().apply_status(19, 60.);
    for _ in 0..14 {
        simulate_player_combat(&world, &NOOP, 1.);
    }
    assert_eq!(world.players.get(&id).unwrap().health, 100.);
    simulate_player_combat(&world, &NOOP, 1.);
    {
        let mut avatar = world.players.get_mut(&id).unwrap();
        assert_eq!((avatar.health, avatar.shield), (93., 0.));
        avatar.health = 0.05;
        avatar.apply_status(1, 3.);
    }
    simulate_player_combat(&world, &NOOP, 1.);
    assert!(world.players.get(&id).unwrap().dead);
    for _ in 0..60 {
        simulate_player_combat(&world, &NOOP, 1.);
    }
    assert!(!world.players.contains_key(&id));
    let new_id = world
        .player_profiles
        .get("authority-uuid-71")
        .unwrap()
        .unit_id;
    let respawned = world.players.get(&new_id).unwrap();
    assert!(!respawned.dead);
    assert_eq!((respawned.health, respawned.shield), (150., 0.));
    assert!(respawned.statuses.is_empty());
    assert_eq!(respawned.status_effect, -1);
    assert!(world.player_sessions.contains_key(&new_id));
}

#[test]
fn possession_does_not_duplicate_dot_or_bypass_the_controlled_units_shield() {
    let (world, id) = joined();
    world.player_sessions.get_mut(&id).unwrap().controlled_unit = ControlledUnit::Standard(888);
    world.players.get_mut(&id).unwrap().apply_status(1, 60.);
    let mut body = unit(888, 1, UnitAuthority::Player { player_id: 71 });
    body.shield = 10.;
    world.enemies.insert(888, body);
    assert!(damage_player(&world, &NOOP, id, 3., 1, 60.));
    simulate_enemy_statuses(&world, &NOOP, 1.);
    simulate_player_combat(&world, &NOOP, 1.);
    let controlled = world.enemies.get(&888).unwrap();
    assert_eq!(controlled.health, 100.);
    assert_eq!(controlled.shield, 7. - 0.167);
    assert_eq!(controlled.status_duration, 59.);
    let avatar = world.players.get(&id).unwrap();
    assert_eq!((avatar.health, avatar.shield), (100., 3.));
    assert_eq!(avatar.status_duration, 60.);
}
