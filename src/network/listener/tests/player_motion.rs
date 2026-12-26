use super::*;
use crate::{
    game::{content::unit_movement, unit_types::unit_stats, within},
    network::{
        codec::Writes,
        combat::unit_combat::player_speed,
        wire::{apply_controlled_client_snapshot, encode::write_unit_sync},
    },
};

#[test]
fn controlled_snapshots_limit_velocity_slide_against_walls_and_keep_mech_headings() {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    world.width = 136;
    world.height = 136;
    world.floors = vec![33; 136 * 136];
    world.base_blocks = vec![0; 136 * 136];
    world.base_centers = vec![false; 136 * 136];
    world.overlays = vec![0; 136 * 136];
    for y in 56..=76 {
        world.base_blocks[y * 136 + 68] = 216;
    }
    let mut data = Vec::new();
    let mut count = 0;
    let mut corrections = 0;
    let mut mechs = 0;
    for kind in 0..70 {
        let stats = unit_stats(kind).unwrap();
        if !stats.player_controllable || stats.internal {
            continue;
        }
        let spec = enemy_spec(kind).unwrap();
        let id = 3000 + i32::from(kind);
        let mut session = player();
        session.controlled_unit = ControlledUnit::Standard(id);
        data.write_s(kind).unwrap();
        for tick in 0..96 {
            let strict = tick % 3 != 0;
            let mut u = legacy_weapons_make_enemy(id, spec, 512., 512., spec.health);
            u.team = 1;
            u.elevation = if stats.can_boost {
                [0., 0.002, 0.09, 0.3, 1.][tick % 5]
            } else {
                f32::from(unit_movement(kind).flying)
            };
            u.rotation = (tick * 29 % 360) as f32;
            u.velocity_x = (tick * 3 % 7) as f32 - 3.;
            u.velocity_y = (tick * 7 % 5) as f32 - 2.;
            let speed = player_speed(&world, &u);
            let mut snapshot = snapshot_with_break(1 + tick as i32, id, 0);
            snapshot.plans.clear();
            let distance = [6., 86., 113., 200., 350., 500.][tick / 16];
            let (sin, cos) = ((tick % 16 * 22) as f32).to_radians().sin_cos();
            snapshot.x = u.x + cos * distance;
            snapshot.y = u.y + sin * distance;
            snapshot.base_rotation = (tick * 39 % 360) as f32;
            snapshot.rotation = (tick * 83 % 360) as f32;
            snapshot.velocity_x = (tick % 9) as f32 - 3.;
            snapshot.velocity_y = (tick % 13) as f32 - 7.;
            snapshot.boosting = true;
            snapshot.shooting = true;
            data.write_bool(strict).unwrap();
            for v in [
                u.elevation,
                u.rotation,
                u.velocity_x,
                u.velocity_y,
                snapshot.x,
                snapshot.y,
                snapshot.rotation,
                snapshot.base_rotation,
                snapshot.velocity_x,
                snapshot.velocity_y,
                speed,
            ] {
                data.write_f(v).unwrap();
            }
            world.enemies.insert(id, u);
            let corrected =
                apply_controlled_client_snapshot(&mut session, &snapshot, &world, strict, 3000);
            let (_, u) = world.enemies.remove(&id).unwrap();
            let expected = strict && !within(snapshot.x, snapshot.y, u.x, u.y, 112.);
            assert_eq!(corrected, expected.then_some((u.x, u.y)));
            corrections += usize::from(expected);
            assert_eq!((session.x, session.y), (u.x, u.y));
            assert_eq!(
                (session.velocity_x, session.velocity_y),
                (u.velocity_x, u.velocity_y)
            );
            for v in [u.x, u.y, u.rotation, u.velocity_x, u.velocity_y] {
                data.write_f(v).unwrap();
            }
            if stats.mech {
                let mut sync = vec![];
                write_unit_sync(&mut sync, None, &u, 25., 30., None, None).unwrap();
                let offset = 9 + usize::from(sync[0]) * 4;
                let base = f32::from_be_bytes(sync[offset..offset + 4].try_into().unwrap());
                assert_eq!(Some(base), u.mech_base_rotation);
                data.write_f(base).unwrap();
                mechs += 1;
            }
            data.write_bool(session.shooting).unwrap();
            data.write_bool(session.boosting).unwrap();
            data.write_bool(expected).unwrap();
            count += 1;
        }
    }
    eprintln!("snapshots={count} mechs={mechs} corrections={corrections}");
    assert!(count > 5000 && mechs > 500 && corrections > 600);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("controlled.bin"), data).unwrap();
    }
}
