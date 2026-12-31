//! A pilot can leave a queue and a stack on a dying aircraft. Check the
//! physical builder through impact, independently of its old session.
use super::*;
use crate::{
    network::{
        buildings::construction::{
            apply_build_plans, dynamic_at, is_construct_block, player_turn, replacement::set_block,
        },
        combat::{avatar, damage_player},
        economy::items_for_team,
        units::{respawn, switch_player_unit, test_session},
        world::UnitBuildPlan,
    },
    state::administration::Administration,
};

const CORE: i32 = (15 << 16) | 20;
const SITE: i32 = (20 << 16) | 20;

fn arena(breaking: bool) -> Vec<u8> {
    let (mut world, _) = test_world();
    world.floors.fill(33);
    {
        let mut rules = world.wave_rules.write();
        rules.unit_cap = 100;
        rules.unit_cap_variable = false;
        rules.env = 1;
        rules.waves_enabled = false;
        rules.enemy_core_build_radius = 0.;
        rules.unit_crash_damage_multiplier = 0.;
        rules.damage_explosions = false;
    }
    set_block(&world, CORE, 339, 1, 0).unwrap();
    if breaking {
        set_block(&world, SITE, 216, 1, 0).unwrap();
    }
    *world.game_state.core_items.write() = vec![120; 22];
    save_msav_world(&world).unwrap()
}

fn flight(admin: &Administration, native: &[u8], kind: i16, mode: u8, resume: bool) -> Vec<u8> {
    let mut world = load_msav_world(native, "pilot work").unwrap();
    // Three jobs (banked, dismantling, paused) on four controller
    // transitions. A supported order clears plans when reapplied.
    let core = mode < 6;
    let mut pilot = test_session(71);
    let owner = pilot.unit_id;
    let id = if core {
        world.register_unit_group(owner);
        owner
    } else {
        let id = spawn_unit_world(&world, kind, 1, 80., 160., 90.).unwrap();
        switch_player_unit(&world, &mut pilot, Some(id));
        world.enemies.get_mut(&id).unwrap().set_stack(1, 3);
        id
    };
    if (3..6).contains(&mode) {
        pilot.last_command = Some(0);
    } else if mode >= 9 {
        pilot.last_command = None;
    }
    pilot.last_snapshot = 1;
    pilot.rotation = 90.;
    pilot.mouse_x = 80.;
    pilot.mouse_y = 232.;
    pilot.weapon_aim = Some((80., 232.));
    (pilot.x, pilot.y) = (80., 160.);
    pilot.carried_item = 1;
    pilot.carried_amount = 3;
    let mut state = respawn::fresh_profile(&world, 1, pilot.id, owner, pilot.uuid.clone());
    (state.x, state.y) = (pilot.x, pilot.y);
    state.core_kind = Some(if core { kind } else { 35 });
    state.health = 100.;
    state.dead = false;
    world.player_sessions.insert(owner, pilot.clone());
    world.players.insert(owner, state);

    let plan = UnitBuildPlan {
        position: SITE,
        breaking: mode % 3 == 1,
        block: 216,
        config: vec![0],
        ..Default::default()
    };
    if mode.is_multiple_of(3) {
        apply_build_plans(&mut pilot, &[], &world, &NOOP, admin, true).unwrap();
        player_turn(&world, &NOOP, &pilot, 6.625);
    }
    apply_build_plans(&mut pilot, &[plan], &world, &NOOP, admin, mode % 3 != 2).unwrap();
    if mode % 3 == 1 {
        player_turn(&world, &NOOP, &pilot, 4.625);
    }
    if core {
        assert!(damage_player(&world, &NOOP, id, 100., -1, 0.));
        assert!(!world.strategy.player_plans.contains_key(&owner));
        let session = world.player_sessions.get(&owner).unwrap();
        assert_eq!((session.carried_item, session.carried_amount), (-1, 0));
    } else {
        world.enemies.get_mut(&id).unwrap().health = 0.;
        kill_enemy(&world, &NOOP, id);
    }
    assert!(world.players.get(&owner).unwrap().dead);
    assert!(avatar::body(&world, owner).is_none());
    let mut out = Vec::new();
    out.write_s(kind).unwrap();
    out.write_b(mode).unwrap();
    out.write_i(id).unwrap();
    for tick in 0..=56 {
        if tick == 8 {
            crate::network::session::release_player(&world, &NOOP, admin, pilot.id, owner);
            assert!(!world.players.contains_key(&owner));
        }
        if resume && matches!(tick, 1 | 19 | 47) {
            world = std::sync::Arc::new(restarted(&world, "pilot work", native));
        }
        if tick > 0 {
            let dt = match tick {
                1 => 0.375,
                2 => 1.625,
                _ => 1.,
            };
            advance_destruction(&world, &NOOP, dt);
        }
        let body = world.synced_units().into_iter().find(|u| u.id == id);
        assert_eq!(body.is_some(), tick < 56, "{kind}/{mode} tick={tick}");
        if let Some(body) = body {
            let (item, amount) = stack_record(&body);
            assert_eq!((item, amount), (1, 3), "{kind}/{mode} tick={tick}");
            if mode == 2 {
                assert!(!body.update_building);
                assert_eq!(body.build_plans[0].position, SITE);
            }
            out.write_s(item).unwrap();
            out.write_i(amount).unwrap();
            out.write_bool(body.update_building).unwrap();
            out.write_i(body.build_plans.first().map_or(-1, |p| p.position))
                .unwrap();
            out.write_bool(body.build_plans.first().is_some_and(|p| p.breaking))
                .unwrap();
            out.write_f(body.elevation).unwrap();
        } else {
            assert!(!world.game_state.extras.builders.contains_key(&id));
        }
        sync(&world, &mut out);
        let site = dynamic_at(&world, SITE).unwrap_or_default();
        out.write_i(items_for_team(&world, 1)[0]).unwrap();
        out.write_s(site.block).unwrap();
        out.write_f(if is_construct_block(site.block) {
            site.production_progress
        } else {
            0.
        })
        .unwrap();
    }
    out
}

#[test]
fn pilot_work_after_a_lethal_hit() {
    let dir = std::env::var_os("OXIDE_PILOT_WORK").map(PathBuf::from);
    let admin = Administration::with_file(PathBuf::from(format!(
        "target/pilot-work-{}.json",
        std::process::id()
    )));
    let maps = [arena(false), arena(true)];
    let mut trace = Vec::new();
    let mut cases = 0;
    for kind in [21, 22, 23, 24, 35, 36, 37, 58, 59, 60] {
        let start = if kind < 35 { 6 } else { 0 };
        for mode in start..12 {
            let native = &maps[usize::from(mode % 3 == 1)];
            let base = flight(&admin, native, kind, mode, false);
            let restored = flight(&admin, native, kind, mode, true);
            assert_eq!(base.len(), restored.len());
            if let Some(i) = base.iter().zip(restored).position(|(a, b)| *a != b) {
                panic!("{kind}/{mode} restart at byte {i}");
            }
            trace.extend(base);
            cases += 1;
        }
    }
    assert_eq!(cases, 96);
    if let Some(path) = dir {
        fs::write(path.join("pilot-work.bin"), trace).unwrap();
        for (i, map) in maps.iter().enumerate() {
            fs::write(path.join(format!("pilot-work-{i}.msav")), map).unwrap();
        }
    }
}
