//! A dead aircraft and its disconnected pilot have distinct lifetimes.
use super::*;
use crate::{
    network::{
        combat::{aim, avatar, damage_player, mounts},
        units::{mining, respawn, test_session},
    },
    state::{administration::Administration, weapons::Armament},
};

const ORE: i32 = (12 << 16) | 20;

fn ore(w: &mut DynamicWorld, kind: i16) -> Option<i16> {
    let stats = crate::game::unit_types::unit_stats(kind).unwrap();
    if stats.mine_tier < 0 {
        return None;
    }
    let index = 20 * 40 + 12;
    if stats.mine_walls {
        w.base_blocks[index] = 92;
        w.overlays[index] = 177;
        Some(16)
    } else {
        w.overlays[index] = 167;
        Some(0)
    }
}

const WALL: i32 = (15 << 16) | 26;

struct Flight {
    world: std::sync::Arc<DynamicWorld>,
    native: Vec<u8>,
    player: crate::network::world::SessionPlayer,
    id: i32,
}

fn launch(kind: i16, mode: u8) -> Flight {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    {
        let mut r = w.wave_rules.write();
        r.unit_cap = 100;
        r.env = 1;
        r.waves_enabled = false;
        r.unit_crash_damage_multiplier = 0.;
        r.damage_explosions = false;
    }
    crate::network::combat::tests::insert_wall_at_team(&w, WALL, 216, 1, 40.);
    let material = ore(&mut w, kind);
    let native = save_msav_world(&w).unwrap();
    let w = load_msav_world(&native, "detached pilot").unwrap();
    let mut player = test_session(71);
    let owner = player.unit_id;
    let core = mode < 5;
    let id = if core {
        w.register_unit_group(owner);
        owner
    } else {
        let id = spawn_unit_world(&w, kind, 1, 120., 160., 90.).unwrap();
        crate::network::units::switch_player_unit(&w, &mut player, Some(id));
        id
    };
    if mode == 2 {
        player.last_command = Some(0);
    }
    player.last_snapshot = 1;
    player.shooting = !matches!(mode, 0 | 5);
    (player.x, player.y) = (120., 160.);
    player.rotation = 90.;
    (player.mouse_x, player.mouse_y) = (120., 264.);
    player.weapon_aim = Some((120., 264.));
    let mut state = respawn::fresh_profile(&w, 1, player.id, owner, player.uuid.clone());
    (state.x, state.y) = (player.x, player.y);
    state.core_kind = Some(if core { kind } else { 35 });
    state.health = 100.;
    state.dead = false;
    if let Some(item) = material {
        assert_eq!(
            mining::unit_mine_result(&w, crate::game::unit_types::unit_stats(kind).unwrap(), ORE)
                .unwrap()
                .0,
            item
        );
        if matches!(mode, 0 | 2 | 5 | 7) {
            player.mining_position = Some(ORE);
            player.mining_progress = 33.5;
            if !core {
                w.enemies.get_mut(&id).unwrap().mine_progress = player.mining_progress;
            }
        }
        if matches!(mode, 2 | 4 | 6 | 7) {
            w.game_state.extras.pending_mined_items.lock().push(
                crate::state::game_state::MinedItem {
                    unit_id: id,
                    remaining: mining::MINED_ITEM_DELAY,
                    item,
                    avatar: core.then_some(player.id),
                },
            );
        }
    }
    w.player_sessions.insert(owner, player.clone());
    w.players.insert(owner, state);
    mounts::accept_input(&w, id, kind, (120., 264.), player.shooting);
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(8761 + i64::from(kind));
    if mode == 3 {
        avatar::update(&w, &NOOP, &player, 1.);
    }
    if core {
        assert!(damage_player(&w, &NOOP, id, 100., -1, 0.));
    } else {
        w.enemies.get_mut(&id).unwrap().health = 0.;
        kill_enemy(&w, &NOOP, id);
        assert!(!w.enemies.contains_key(&id));
    }
    assert!(w.players.get(&owner).unwrap().dead);
    assert!(avatar::body(&w, owner).is_none());
    let world = w;
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(7812 + i64::from(kind));
    Flight {
        world,
        native,
        player,
        id,
    }
}

fn flight(kind: i16, mode: u8, restart: bool) -> (Vec<u8>, [usize; 6]) {
    let Flight {
        mut world,
        native,
        player,
        id,
    } = launch(kind, mode);
    let owner = player.unit_id;
    let core = mode < 5;
    let mut out = Vec::new();
    let mut counts = [0; 6];
    out.write_s(kind).unwrap();
    out.write_b(mode).unwrap();
    out.write_i(id).unwrap();
    out.write_i(
        world
            .next_enemy_id
            .load(std::sync::atomic::Ordering::Relaxed),
    )
    .unwrap();
    for tick in 0..72 {
        if (matches!(mode, 2 | 7) && tick == 8) || (mode == 4 && tick == 0) {
            crate::network::session::release_player(
                &world,
                &NOOP,
                &Administration::with_file(PathBuf::from(format!(
                    "target/ship-guns-{}.json",
                    std::process::id()
                ))),
                player.id,
                owner,
            );
            assert!(!world.players.contains_key(&owner));
        }
        if restart && matches!(tick, 11 | 22 | 47) {
            world = std::sync::Arc::new(restarted(&world, "detached pilot", &native));
        }
        if tick > 0 {
            crate::network::units::collision::sample_motion(&world, 1.);
            mining::advance_mining_transfers(&world, 1.);
            mounts::advance_scheduled(&world, &NOOP, 1.);
            advance_destruction(&world, &NOOP, 1.);
        }
        // Run the normal projectile cleanup before any launch. Leave
        // rounds at the muzzle once the first projectile is created.
        if tick == 0 && world.projectiles.is_empty() {
            crate::network::combat::simulate_projectiles(&world, &NOOP, 1.);
        }
        let units = world.synced_units();
        let body = units.iter().find(|u| u.id == id);
        out.write_i(units.len() as i32).unwrap();
        out.write_bool(body.is_some()).unwrap();
        let Some(u) = body else {
            assert!(!world.game_state.extras.weapons.contains_key(&id));
            assert!(!world.weapon_aims.contains_key(&(false, id)));
            assert!(world
                .game_state
                .extras
                .pending_mined_items
                .lock()
                .is_empty());
            assert_eq!(world.projectiles.len(), counts[3]);
            out.write_i(counts[3] as i32).unwrap();
            return (out, counts);
        };
        assert_eq!((u.id, u.unit_type), (id, kind));
        assert_eq!(u.spawned_by_core, core);
        assert!(!matches!(u.authority, UnitAuthority::Player { .. }));
        out.write_bool(matches!(u.authority, UnitAuthority::Player { .. }))
            .unwrap();
        let firing = aim::firing(&world, u, None);
        let aim = aim::focus(&world, id, None);
        out.write_bool(firing).unwrap();
        for value in [u.x, u.y, u.rotation, u.elevation, aim.0, aim.1] {
            out.write_f(value).unwrap();
        }
        counts[0] += 1;
        counts[1] += usize::from(firing);
        let arm = world
            .game_state
            .extras
            .weapons
            .get(&id)
            .map(|a| a.clone())
            .unwrap_or_else(|| Armament::new(kind));
        out.write_b(arm.mounts.len() as u8).unwrap();
        for m in &arm.mounts {
            out.write_bool(m.command.shoot).unwrap();
            out.write_bool(m.command.rotate).unwrap();
            for value in [
                m.command.aim.0,
                m.command.aim.1,
                m.rotation,
                m.reload,
                m.warmup,
            ] {
                out.write_f(value).unwrap();
            }
            out.write_i(m.shots).unwrap();
            counts[2] += 1;
        }
        counts[3] = guns::launches(&world, &mut out, counts[3]);
        out.write_f(world.tiles.get(&WALL).unwrap().health).unwrap();
        out.write_i(mining::active_mine_tile(&world, u, None).unwrap_or(-1))
            .unwrap();
        out.write_f(u.mine_progress).unwrap();
        let (item, amount) = stack_record(u);
        counts[4] += usize::from(mining::active_mine_tile(&world, u, None).is_some());
        counts[5] += usize::from(amount > 0);
        out.write_s(item).unwrap();
        out.write_i(amount).unwrap();
        sync(&world, &mut out);
    }
    panic!("ship did not land")
}

#[test]
fn pilot_guns_during_descent() {
    let mut out = Vec::new();
    let mut totals = [0; 6];
    for kind in targets::TYPES {
        // The player can possess any of the 20 types (5..8).
        // Only the six core avatars have a separate body path (0..5).
        let modes = if matches!(kind, 35..=37 | 58..=60) {
            0..8
        } else {
            5..8
        };
        for mode in modes {
            let (data, counts) = flight(kind, mode, false);
            let (restored, _) = flight(kind, mode, true);
            assert_eq!(data.len(), restored.len(), "type={kind} mode={mode}");
            if let Some(i) = data.iter().zip(&restored).position(|(a, b)| a != b) {
                panic!(
                    "type={kind} mode={mode} after restart byte {i}: {} vs {}",
                    data[i], restored[i]
                );
            }
            for (v, n) in totals.iter_mut().zip(counts) {
                *v += n;
            }
            out.extend(data);
        }
    }
    assert_eq!(totals, [5040, 3584, 10416, 194, 840, 1674]);
    if let Some(dir) = std::env::var_os("OXIDE_FALL_EFFECTS") {
        fs::write(PathBuf::from(dir).join("pilot-guns.bin"), out).unwrap();
    }
}
