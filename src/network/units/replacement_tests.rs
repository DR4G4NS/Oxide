//! Placement when one or more cells already belong to another building.
use super::{builder_tests::builder_world, wave_tests::place};
use crate::{
    game::content::block_can_replace,
    network::{
        buildings::construction::{replacement, work},
        codec::Writes,
        world::{DynamicWorld, UnitBuildPlan},
    },
};

const CENTER: i32 = (68 << 16) | 68;

fn plan(world: &DynamicWorld, pos: i32, block: i16, rotation: u8) -> bool {
    work::valid(
        world,
        1,
        &UnitBuildPlan {
            position: pos,
            block,
            rotation,
            breaking: false,
            config: vec![0],
        },
    )
}

fn fixture(name: &str, data: &[u8]) {
    if let Ok(dir) = std::env::var("OXIDE_PLACEMENT_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/{name}.bin"), data).unwrap();
    }
}

#[test]
fn initialized_replacement_groups_and_live_footprints_obey_ownership() {
    let mut data = Vec::new();
    let mut pairs = 0;
    for a in 0..447 {
        for b in 0..447 {
            let valid = block_can_replace(a, b);
            pairs += usize::from(valid);
            data.write_b(u8::from(valid)).unwrap();
        }
    }
    let mut allowed = 0;
    let mut total = 0;
    let mut breaks = 0;
    for old in [
        80, 107, 112, 216, 217, 218, 219, 220, 221, 232, 239, 242, 252, 253, 257, 258, 259, 260,
        261, 264, 267, 271, 279, 280, 281, 286, 289, 293, 305, 308, 325, 330, 339, 340, 341, 342,
        343, 344, 349, 352, 361, 393, 396, 420, 432, 443, 444, 445, 446,
    ] {
        for owner in 0..=2 {
            if old < 181 && owner != 0 {
                continue;
            }
            let w = builder_world();
            place(&w, CENTER, old, owner);
            data.write_s(old).unwrap();
            data.write_b(owner).unwrap();
            for mode in 0..5 {
                {
                    let mut rules = w.wave_rules.write();
                    rules.editor = mode == 1;
                    rules.allow_environment_deconstruct = mode == 2;
                    rules.core_build_and_config = mode == 3;
                    rules.allow_edit_world_processors = mode == 4;
                }
                let can_break = replacement::break_allowed(&w, 1, CENTER);
                data.write_b(u8::from(can_break)).unwrap();
                breaks += usize::from(can_break);
            }
            {
                let mut r = w.wave_rules.write();
                r.editor = true;
                r.allow_edit_world_processors = false;
                r.waves_enabled = false;
            }
            for repair in [false, true] {
                w.wave_rules.write().derelict_repair = repair;
                for new in [
                    old, 216, 217, 218, 219, 222, 223, 234, 242, 257, 258, 259, 260, 264, 267, 271,
                    279, 280, 286, 287, 293, 305, 308, 339, 340, 341, 342, 343, 344, 349, 352, 361,
                    393, 432, 443,
                ] {
                    if new < 181 {
                        continue;
                    }
                    for (dx, dy, rot) in [(0, 0, 0), (0, 0, 1), (1, 0, 2), (-1, -1, 3), (2, 1, 0)] {
                        let valid = plan(&w, CENTER + (dx << 16) + dy, new, rot);
                        data.write_s(new).unwrap();
                        data.write_b(dx as u8).unwrap();
                        data.write_b(dy as u8).unwrap();
                        data.write_b(rot).unwrap();
                        data.write_b(u8::from(valid)).unwrap();
                        allowed += usize::from(valid);
                        total += 1;
                    }
                }
                data.write_s(-1).unwrap();
            }
        }
    }
    fixture("replace", &data);
    assert_eq!((pairs, total, allowed, breaks), (13479, 49320, 17113, 399));
}

#[test]
fn core_upgrades_finish_at_begin_place_and_remove_exactly_one_price() {
    use super::spawn_unit_world;
    use crate::{
        game::{content::block_health, unit_types::RULES_ENV_DEFAULT},
        network::{
            core_inventory::core_item_capacity,
            economy::{items_for_team, items_for_team_mut},
            outbound::NOOP,
            world::team_core_snapshot,
        },
    };
    let mut data = Vec::new();
    let mut granted = 0;
    let mut can_break = 0;
    for (base, next) in [
        (339, 340),
        (339, 341),
        (340, 341),
        (342, 343),
        (342, 344),
        (343, 344),
    ] {
        for team in [1, 2] {
            for mode in 0..11 {
                let mut world = builder_world();
                let erekir = base >= 342;
                let zone = erekir && mode != 5;
                world.floors.fill(if zone { 78 } else { 33 });
                {
                    let mut r = world.wave_rules.write();
                    r.waves_enabled = false;
                    r.enemy_core_build_radius = 0.;
                    r.planet = if erekir { "erekir" } else { "serpulo" }.into();
                    r.env = if erekir { 17 } else { RULES_ENV_DEFAULT };
                    r.build_cost_multiplier = match mode {
                        3 => 1.25,
                        9 => 0.25,
                        _ => 1.,
                    };
                    r.infinite_resources = mode == 4;
                    r.core_build_and_config = matches!(mode, 2 | 6 | 8);
                }
                place(&world, CENTER, base, team);
                if matches!(mode, 6 | 7 | 9) {
                    place(&world, (110 << 16) | 100, base, team);
                }
                let starting = if matches!(mode, 1 | 2 | 4 | 7) {
                    20
                } else if mode >= 9 {
                    core_item_capacity(&world, team)
                } else {
                    11000
                };
                *items_for_team_mut(&world, team) = vec![starting; 22];
                let u = spawn_unit_world(&world, 35, team, 480., 480., 130.).unwrap();
                let unit = world.enemies.get(&u).unwrap().clone();
                let allowed = plan_for_team(&world, CENTER, team, next);
                let plan = UnitBuildPlan {
                    block: next,
                    position: CENTER,
                    breaking: false,
                    rotation: 0,
                    config: vec![0],
                };
                let response = work::advance(&world, &NOOP, &unit, &plan, 0.5);
                assert_eq!(allowed, matches!(response, work::Progress::Building));
                let block = if allowed { next } else { base };
                granted += usize::from(allowed);
                let tile = world.tiles.get(&CENTER).unwrap().clone();
                assert_eq!(
                    (tile.block, tile.team, tile.health),
                    (block, team, block_health(block))
                );
                assert!(!world.pending_builds.contains_key(&CENTER));
                let cores = team_core_snapshot(&world, team);
                assert_eq!(
                    cores.iter().find(|c| c.position == CENTER).unwrap().block,
                    block
                );
                data.write_s(base).unwrap();
                data.write_s(next).unwrap();
                data.write_b(team).unwrap();
                data.write_b(mode).unwrap();
                data.write_i(starting).unwrap();
                data.write_b(u8::from(allowed)).unwrap();
                data.write_s(block).unwrap();
                data.write_f(tile.health).unwrap();
                data.write_i(cores.len() as i32).unwrap();
                data.write_i(cores[0].position).unwrap();
                data.write_i(core_item_capacity(&world, team)).unwrap();
                let permitted = replacement::break_allowed(&world, team, CENTER);
                data.write_b(u8::from(permitted)).unwrap();
                can_break += usize::from(permitted);
                for item in items_for_team(&world, team) {
                    data.write_i(item).unwrap();
                }
            }
        }
    }
    assert_eq!((granted, can_break), (94, 12));
    fixture("upgrades", &data);
}

fn plan_for_team(world: &DynamicWorld, position: i32, team: u8, block: i16) -> bool {
    work::valid(
        world,
        team,
        &UnitBuildPlan {
            position,
            block,
            rotation: 0,
            breaking: false,
            config: vec![0],
        },
    )
}

#[test]
fn no_build_regions_use_actual_turret_range_team_flags_and_nearest_protected_core() {
    use crate::game::unit_types::RULES_ENV_DEFAULT;
    let mut data = Vec::new();
    let mut count = 0;
    let mut accepted = 0;
    for mode in 0..14 {
        let world = builder_world();
        let (team, enemy) = match mode {
            8 | 9 => (2, 1),
            12 => (3, 1),
            13 => (1, 3),
            _ => (1, 2),
        };
        {
            let mut r = world.wave_rules.write();
            r.enemy_core_build_radius = if mode == 0 { 0. } else { 88. };
            r.waves_enabled = mode == 8;
            r.pvp = mode == 9;
            r.polygon_core_protection = matches!(mode, 1 | 2 | 11..=13);
            r.place_range_check = matches!(mode, 3..=7 | 10 | 11);
            r.core_capture = mode == 10;
            r.block_limits.insert(216, 1);
            let f = r.team_rules.entry(enemy).or_default();
            f.protect_cores = !matches!(mode, 2 | 5 | 6);
            f.check_placement = !matches!(mode, 4 | 6);
            f.extra_core_build_radius = if mode == 7 { 68. } else { 0. };
        }
        for (x, y, block, owner) in [
            (
                if mode == 13 { 104 } else { 32 },
                64,
                339,
                if mode == 13 { enemy } else { team },
            ),
            (
                if mode == 13 { 32 } else { 104 },
                64,
                339,
                if mode == 13 { team } else { enemy },
            ),
            (10, 10, 216, team),
            (84, 38, 217, enemy),
            (91, 90, 219, enemy),
            (53, 90, 217, 0),
        ] {
            place(&world, (x << 16) | y, block, owner);
        }
        data.write_b(mode).unwrap();
        for block in [216, 217, 257, 252, 349, 353, 354, 364, 374] {
            let erekir = matches!(block, 252 | 374);
            {
                let mut r = world.wave_rules.write();
                r.planet = if erekir { "erekir" } else { "serpulo" }.into();
                r.env = if erekir { 17 } else { RULES_ENV_DEFAULT };
            }
            for x in (8..137).step_by(4) {
                for y in [28, 38, 48, 64, 67, 73, 90, 105] {
                    let allowed = plan_for_team(&world, (x << 16) | y, team, block);
                    count += 1;
                    accepted += usize::from(allowed);
                    data.write_s(block).unwrap();
                    data.write_b(x as u8).unwrap();
                    data.write_b(y as u8).unwrap();
                    data.write_b(u8::from(allowed)).unwrap();
                }
            }
        }
        data.write_s(-1).unwrap();
    }
    fixture("core-regions", &data);
    assert_eq!((count, accepted), (33264, 20216));
}

#[test]
fn tile_overlap_distinguishes_leg_walkers_lift_off_and_exact_edge_contact() {
    use crate::{
        game::{
            content::{block_size, unit_movement},
            unit_types::UNIT_COUNT,
        },
        network::{buildings::construction::building_world_center, world::EnemyUnit},
    };
    let world = builder_world();
    let mut data = Vec::new();
    let mut count = 0;
    let mut collisions = 0;
    let mut check = |kind: i16, team: u8, block: i16, elevation: f32, x: f32, y: f32| {
        world.enemies.insert(
            140,
            EnemyUnit {
                id: 140,
                unit_type: kind,
                team,
                elevation,
                x,
                y,
                health: 100.,
                ..Default::default()
            },
        );
        let blocked = work::occupied_by_ground_unit(&world, CENTER, block);
        count += 1;
        collisions += usize::from(blocked);
        data.write_s(kind).unwrap();
        data.write_b(team).unwrap();
        data.write_s(block).unwrap();
        for f in [elevation, x, y] {
            data.write_f(f).unwrap();
        }
        data.write_b(u8::from(blocked)).unwrap();
    };
    for block in 0..447 {
        let (x, y) = building_world_center(CENTER, block);
        check(0, 1, block, 0., x, y);
    }
    for kind in 0..UNIT_COUNT as i16 {
        for block in [216, 217, 228, 229, 239, 252, 257, 339, 374] {
            let (x, y) = building_world_center(CENTER, block);
            let edge = f32::from(block_size(block)) * 4.
                + (unit_movement(kind).hit_size * 0.66).min(7.8) * 0.5;
            for (dx, dy) in [
                (0., 0.),
                (0., edge),
                (-edge, 0.),
                (edge - 0.02, edge - 0.02),
                (-edge - 0.02, 0.),
                (edge + 0.02, 0.),
                (-edge + 0.02, -edge + 0.02),
                (0., -edge),
            ] {
                for elevation in [0., 0.00099, 0.001, 0.089, 0.09, 1.] {
                    check(
                        kind,
                        if dx < 0. { 2 } else { 1 },
                        block,
                        elevation,
                        x + dx,
                        y + dy,
                    );
                }
            }
        }
    }
    fixture("ground-contact", &data);
    assert_eq!((count, collisions), (30687, 3380));
}
