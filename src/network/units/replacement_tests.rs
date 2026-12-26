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
