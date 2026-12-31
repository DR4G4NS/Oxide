use super::*;
use crate::network::{
    buildings::construction::replacement::set_network_block,
    codec::Writes,
    combat::tests::{enemy_unit, test_world},
    units::mining::nearest_mining_core,
};

fn pos(x: i32, y: i32) -> i32 {
    (x << 16) | y
}

fn target(s: Option<Sight>) -> i32 {
    match s.map(|s| s.lock.hit) {
        None => -1,
        Some(ProjectileHit::Building(p) | ProjectileHit::Core(_, p)) => p,
        _ => panic!("unexpected unit target"),
    }
}

// The active team list, block index and per-team core list each have a
// different tie break. Mirror the same edits with and without core capture.
#[test]
fn core_and_flagged_targets_follow_registration_and_disappear_with_their_building() {
    let layouts = [
        [3, 1, 2, 0],
        [1, 2, 3, 3],
        [2, 2, 1, 3],
        [3, 3, 1, 0],
        [0, 1, 3, 2],
        [1, 1, 1, 1],
        [0, 3, 0, 1],
        [255, 3, 1, 2],
    ];
    let cores = [pos(28, 20), pos(12, 20), pos(20, 28), pos(20, 12)];
    let drills = [pos(31, 20), pos(8, 20), pos(20, 31), pos(20, 8)];
    let observer = pos(20, 37);
    let mut data = Vec::new();
    let mut records = 0;
    let mut missing = 0;
    data.write_b(layouts.len() as u8).unwrap();
    for owners in layouts {
        let (mut w, _) = test_world();
        w.strategy.map_has_cores = true;
        *w.game_state.core_health.write() = 0.;
        w.floors.fill(33);
        w.core_position = owners.iter().position(|&t| t == 3).map_or(0, |i| cores[i]);
        {
            let mut r = w.wave_rules.write();
            r.waves_enabled = true;
            r.wave_team = 2;
            r.default_team = 3;
        }
        let mut edits = vec![(observer, 339, 5)];
        for i in 0..4 {
            edits.push((cores[i], 339, owners[i]));
            edits.push((drills[i], 325, owners[i]));
        }
        for p in cores.into_iter().chain(drills) {
            edits.push((p, 0, 0));
        }
        for i in (0..4).rev() {
            edits.push((drills[i], 325, owners[i]));
            edits.push((cores[i], 339, owners[i]));
        }
        for p in drills.into_iter().chain(cores).chain([observer]) {
            edits.push((p, 0, 0));
        }
        data.write_b(edits.len() as u8).unwrap();
        for (p, block, owner) in edits {
            set_network_block(&w, p, block, owner);
            if block == 325 {
                w.tiles.get_mut(&p).unwrap().enabled = false;
            }
            data.write_i(p).unwrap();
            data.write_s(block).unwrap();
            data.write_b(owner).unwrap();
            for choice in choices(&w) {
                records += 1;
                missing += usize::from(choice < 0);
                data.write_i(choice).unwrap();
            }
        }
    }
    assert_eq!(records, layouts.len() * 34 * 20);
    assert_eq!(missing, 1636);
    if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("wave-choices.bin"), data).unwrap();
    }
}

fn choices(w: &DynamicWorld) -> Vec<i32> {
    let mut out = Vec::new();
    for capture in [false, true] {
        w.wave_rules.write().core_capture = capture;
        let lanes = Lanes::new(w);
        for side in [2, 5] {
            let mut u = enemy_unit(7);
            u.team = side;
            u.x = 160.;
            u.y = 160.;
            let search = Search {
                world: w,
                unit: &u,
                attack: None,
                building: true,
                flying_ai: true,
                dt: 1.,
            };
            let at = (u.x, u.y);
            for s in [
                lanes.core(&u, false),
                lanes.core(&u, true),
                flagged(&search, at, 0, false),
                flagged(&search, at, 9, true),
            ] {
                out.push(target(s));
            }
        }
        for team in [1, 3] {
            let mut u = enemy_unit(9);
            u.team = team;
            u.x = 160.;
            u.y = 160.;
            out.push(nearest_mining_core(w, &u).map_or(-1, |c| c.0));
        }
    }
    out
}

#[test]
fn registered_targets_keep_live_order_in_checkpoints_and_reindex_msav_in_tile_order() {
    use crate::{
        engine::msav_roundtrip::{load_msav_world, save_msav_world},
        network::wire::persistence::tile_tests::restarted,
    };
    let layouts = [[3, 1, 2, 0], [3, 3, 1, 2], [1, 1, 1, 1], [255, 3, 1, 2]];
    let mut data = Vec::new();
    let dir = std::env::var_os("OXIDE_CORE_FIXTURES");
    let mut changes = 0;
    for (i, teams) in layouts.into_iter().enumerate() {
        let (mut w, _) = test_world();
        w.floors.fill(33);
        w.strategy.map_has_cores = true;
        w.core_position = pos(28, 20);
        {
            let mut r = w.wave_rules.write();
            r.waves_enabled = true;
            r.default_team = teams[0];
            r.wave_team = 2;
        }
        set_network_block(&w, pos(20, 37), 339, 5);
        let original = save_msav_world(&w).unwrap();
        let w = load_msav_world(&original, "flag index").unwrap();
        for ((core, drill), owner) in [
            (pos(28, 20), pos(31, 20)),
            (pos(12, 20), pos(8, 20)),
            (pos(20, 28), pos(20, 31)),
            (pos(20, 12), pos(20, 8)),
        ]
        .into_iter()
        .zip(teams)
        {
            set_network_block(&w, core, 339, owner);
            set_network_block(&w, drill, 325, owner);
            w.tiles.get_mut(&drill).unwrap().enabled = false;
        }
        let live = choices(&w);
        let raw = save_msav_world(&w).unwrap();
        let json = restarted(&w, "flag index", &original);
        assert_eq!(choices(&json), live);
        let restored = load_msav_world(&raw, "flag index").unwrap();
        let cold = choices(&restored);
        assert_eq!(
            choices(&restarted(&restored, "cold flag index", &raw)),
            cold
        );
        for (a, b) in live.into_iter().zip(cold) {
            changes += usize::from(a != b);
            data.write_i(b).unwrap();
        }
        if let Some(dir) = &dir {
            std::fs::write(
                std::path::Path::new(dir).join(format!("choices-{i}.msav")),
                raw,
            )
            .unwrap();
        }
    }
    assert!(changes > 0);
    if let Some(dir) = dir {
        std::fs::write(std::path::Path::new(&dir).join("saved-choices.bin"), data).unwrap();
    }
}
