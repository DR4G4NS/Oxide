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

#[test]
fn status_deaths_retire_core_ships_once_even_after_a_later_heal() {
    use crate::game::status::{sync_legacy_view, ActiveStatus};
    use crate::network::{
        codec::Writes, combat, outbound::capture::CapturedPackets, simulation::waves,
    };
    let mut data = vec![];
    let (mut cases, mut deaths, mut removed, mut present) = (0, 0, 0, 0);
    for kind in [35, 36, 37, 58, 59, 60] {
        for mode in 0..10 {
            let (mut w, id) = joined();
            w.floors.fill(33);
            w.register_unit_group(id);
            {
                let mut s = w.player_sessions.get_mut(&id).unwrap();
                (s.x, s.y) = (120., 160.);
            }
            {
                let mut r = w.wave_rules.write();
                r.env = 1;
                r.waves_enabled = false;
                r.unit_crash_damage_multiplier = 0.;
                r.damage_explosions = false;
            }
            {
                let mut p = w.players.get_mut(&id).unwrap();
                p.core_kind = Some(kind);
                (p.x, p.y) = (120., 160.);
                p.health = 0.166;
                p.shield = match mode {
                    3 => 0.01,
                    4 => 0.34,
                    8 => 30.,
                    _ => 0.,
                };
                if mode < 5 || mode == 6 {
                    p.statuses = vec![ActiveStatus::simple(1, if mode == 4 { 5. } else { 2. })];
                }
                if matches!(mode, 1 | 2) {
                    p.statuses
                        .insert(usize::from(mode == 1), ActiveStatus::simple(13, 50.));
                }
                (p.status_effect, p.status_duration) = sync_legacy_view(&p.statuses);
                data.write_s(kind).unwrap();
                data.write_b(mode).unwrap();
                data.write_i(id).unwrap();
            }
            let mut seen = false;
            for tick in 1..=60 {
                let out = CapturedPackets::default();
                *w.game_state.simulation_time.write() = tick as f32;
                if tick == 1 && matches!(mode, 5 | 6 | 9) {
                    assert!(damage_player(&w, &out, id, 0.666, -1, 0.));
                }
                if mode >= 7 {
                    use crate::game::status::{STATUS_SHOCKED, STATUS_WET};
                    use crate::logic::{LObject, LVar, WorldView};
                    let view = WorldView {
                        world: &w,
                        processor_pos: 0,
                        out: &out,
                    };
                    let target = LVar::new_obj("plane", LObject::Unit(id));
                    if tick == 1 + i32::from(mode == 9) {
                        view.apply_effect(false, STATUS_WET, &target, 2.);
                        view.apply_effect(false, STATUS_SHOCKED, &target, 1.);
                    }
                    if tick == 5 {
                        view.apply_effect(true, STATUS_WET, &target, 0.);
                    }
                }
                combat::begin_unit_frame(&w, &out, 1.);
                waves::live(&w, &out, 1.);
                let sequence = out.death_sequence(id);
                data.write_b(sequence).unwrap();
                deaths += i32::from(sequence == 1);
                removed += i32::from(sequence == 2);
                let dead = w.players.get(&id).unwrap().dead;
                let expected = match mode {
                    2 | 3 | 8 => false,
                    4 => tick >= 4,
                    _ => true,
                };
                assert_eq!(dead, expected, "kind {kind}, mode {mode}, tick {tick}");
                if dead && !seen {
                    let profile = w.player_profiles.get("authority-uuid-71").unwrap();
                    assert!(profile.dead);
                    assert_eq!(profile.health, 0.);
                }
                seen = dead;
                data.write_bool(dead).unwrap();
                let core = combat::avatar::body(&w, id);
                let actors = w.synced_with_avatars(core.into_iter().collect());
                assert!(
                    actors.len() <= 1,
                    "duplicate core ship {kind} mode {mode} tick {tick}"
                );
                data.write_bool(!actors.is_empty()).unwrap();
                if let Some(u) = actors.first() {
                    present += 1;
                    assert_eq!((u.id, u.unit_type), (id, kind));
                    assert!(u.spawned_by_core);
                    if tick == 1 {
                        match mode {
                            0 | 5 | 6 => assert!(u.health < 0.),
                            1 => assert!(u.health > 0. && dead),
                            2 => assert!(u.health > 0. && !dead),
                            _ => {}
                        }
                    }
                    for x in [u.health, u.shield, u.elevation] {
                        data.write_f(x).unwrap();
                    }
                    for effect in [1, 13, 6] {
                        data.write_f(
                            u.statuses
                                .iter()
                                .find(|s| s.effect == effect)
                                .map_or(0., |s| s.time),
                        )
                        .unwrap();
                    }
                }
            }
            cases += 1;
        }
    }
    eprintln!("Core effects cases={cases} deaths={deaths} removed={removed} present={present}");
    assert_eq!((cases, deaths, removed, present), (60, 42, 42, 3408));
    if let Some(dir) = std::env::var_os("OXIDE_FALL_EFFECTS") {
        std::fs::write(std::path::Path::new(&dir).join("core-effects.bin"), data).unwrap();
    }
}
