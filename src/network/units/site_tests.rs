//! Compare actual plan acceptance on independent initialized worlds.
use super::builder_tests::builder_world;
use crate::{
    game::{environment::environment, unit_types::RULES_ENV_DEFAULT},
    network::{
        buildings::construction::work,
        codec::Writes,
        world::{DynamicWorld, UnitBuildPlan},
    },
};
use std::sync::atomic::Ordering;

const WIDTH: i32 = 36;
const C: i32 = WIDTH / 2;

#[derive(Default)]
struct Samples {
    data: Vec<u8>,
    cases: usize,
    allowed: usize,
    maps: usize,
}

impl Samples {
    fn map(
        &mut self,
        profile: u8,
        floor: i16,
        origin: (i32, i32),
        patches: &[(i32, i32, i16, i16, i16)],
    ) {
        let mut world = builder_world();
        world.width = WIDTH;
        world.height = WIDTH;
        let n = (WIDTH * WIDTH) as usize;
        world.floors = vec![floor; n];
        world.overlays = vec![0; n];
        world.base_blocks = vec![0; n];
        world.base_centers = vec![false; n];
        world
            .game_state
            .infinite_resources
            .store(false, Ordering::Relaxed);
        let team = if matches!(profile, 5 | 6) { 2 } else { 1 };
        {
            let mut r = world.wave_rules.write();
            r.enemy_core_build_radius = 0.;
            r.waves_enabled = team == 2;
            r.planet = if matches!(profile, 1 | 3 | 9) {
                "erekir"
            } else {
                "serpulo"
            }
            .to_owned();
            r.env = if matches!(profile, 1 | 3 | 9) {
                17
            } else {
                RULES_ENV_DEFAULT
            };
            r.editor = profile == 4;
            r.infinite_resources = matches!(profile, 2 | 3);
            r.hide_banned_blocks = profile == 6;
            r.lighting = profile == 7;
            r.fog = profile == 7;
            r.static_fog = false;
            r.allow_edit_world_processors = profile == 7;
            r.core_build_and_config = matches!(profile, 8 | 9);
            r.border_darkness = profile != 10;
            if matches!(profile, 5..=7) {
                r.banned_blocks = vec![216, 217, 264, 325];
            }
            if profile == 8 {
                r.revealed_blocks = vec![251, 339, 410, 420, 427, 429];
            }
            if profile == 11 {
                r.limit_map_area = true;
                r.limit_x = C - 5;
                r.limit_y = C - 6;
                r.limit_width = 7;
                r.limit_height = 9;
            }
        }
        let (x, y) = origin;
        self.data.write_b(profile).unwrap();
        self.data.write_s(floor).unwrap();
        self.data.write_b(x as u8).unwrap();
        self.data.write_b(y as u8).unwrap();
        self.data.write_s(patches.len() as i16).unwrap();
        for &(dx, dy, ground, overlay, wall) in patches {
            let cell = ((y + dy) * WIDTH + x + dx) as usize;
            world.floors[cell] = ground;
            world.overlays[cell] = overlay;
            world.base_blocks[cell] = wall;
            self.data.write_b((x + dx) as u8).unwrap();
            self.data.write_b((y + dy) as u8).unwrap();
            self.data.write_s(ground).unwrap();
            self.data.write_s(overlay).unwrap();
            self.data.write_s(wall).unwrap();
        }
        let before = self.cases;
        for block in 0..447 {
            let spec = environment(block);
            if spec.visibility == 0 {
                continue;
            }
            let directional = spec.wall_attribute >= 0 || matches!(block, 335 | 336 | 393..=396);
            for rotation in 0..if directional { 4 } else { 1 } {
                let allow = valid(&world, team, x, y, block, rotation);
                self.data.write_s(block).unwrap();
                self.data.write_b(rotation).unwrap();
                self.data.write_b(u8::from(allow)).unwrap();
                self.cases += 1;
                self.allowed += usize::from(allow);
            }
        }
        assert!(self.cases - before > 250);
        self.data.write_s(-1).unwrap();
        self.maps += 1;
    }
}
fn valid(w: &DynamicWorld, team: u8, x: i32, y: i32, block: i16, rotation: u8) -> bool {
    work::valid(
        w,
        team,
        &UnitBuildPlan {
            position: (x << 16) | y,
            block,
            rotation,
            breaking: false,
            config: vec![0],
        },
    )
}

#[test]
fn placement_on_every_floor_respects_shorelines_resources_borders_and_visibility() {
    let mut samples = Samples::default();
    for id in 0..447 {
        let props = environment(id);
        if props.ground {
            for planet in [0, 1] {
                samples.map(planet, id, (C, C), &[]);
            }
        }
    }
    for profile in 0..12 {
        samples.map(profile, 33, (C, C), &[]);
        samples.map(profile, 33, (0, C), &[]);
        samples.map(profile, 33, (WIDTH - 2, WIDTH - 2), &[]);
    }
    for overlay in 167..=175 {
        for profile in [0, 1] {
            samples.map(profile, 33, (C, C), &[(0, 0, 33, overlay, 0)]);
        }
    }
    for (dx, dy) in [(0, 1), (-1, 0), (2, 0), (0, -3), (3, 1), (4, 4)] {
        for ground in [22, 30, 33, 59, 78] {
            samples.map(0, 21, (C, C), &[(dx, dy, ground, 0, 0)]);
            samples.map(1, 22, (C, C), &[(dx, dy, ground, 0, 0)]);
        }
    }
    for wall in [80, 84, 89, 94] {
        for overlay in [0, 176, 177, 179, 180] {
            samples.map(
                1,
                33,
                (C, C),
                &[
                    (2, 0, 33, overlay, wall),
                    (-3, 1, 33, overlay, wall),
                    (0, 7, 33, overlay, wall),
                ],
            );
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_PLACEMENT_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/sites.bin"), samples.data).unwrap();
    }
    assert_eq!(
        (samples.maps, samples.cases, samples.allowed),
        (304, 86032, 25605)
    );
}

#[test]
fn revealed_blocks_and_wave_visibility_survive_operator_edits_and_save_reload() {
    use crate::network::units::rules::{parse_wave_rules, serialize_live_rules_json};
    let world = builder_world();
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    let mut rules = parse_wave_rules(
        r#"{"waves":true,"waveTeam":"crux","bannedBlocks":["copper-wall"],"hideBannedBlocks":true}"#,
    );
    rules
        .set_global_rule("revealedBlocks", &serde_json::json!(["power-source"]))
        .unwrap();
    let raw = serialize_live_rules_json("{}", &rules);
    *world.wave_rules.write() = parse_wave_rules(&raw);
    assert!(valid(&world, 1, 20, 20, 410, 0));
    assert!(!valid(&world, 2, 20, 20, 216, 0));
    world
        .wave_rules
        .write()
        .set_global_rule("hideBannedBlocks", &serde_json::json!(false))
        .unwrap();
    assert!(valid(&world, 2, 20, 20, 216, 0));
    assert!(!valid(&world, 1, 20, 20, 216, 0));
    world
        .wave_rules
        .write()
        .set_global_rule("revealedBlocks", &serde_json::json!([]))
        .unwrap();
    assert!(!valid(&world, 1, 20, 20, 410, 0));
}
