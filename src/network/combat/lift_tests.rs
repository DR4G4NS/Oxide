use super::{
    aim, damage, homing,
    lightning::{self, LightningTarget},
    targeting,
    tests::{enemy_unit, lightning_test_projectile, test_world},
};
use crate::{
    game::{
        bullet_catalog::bullet_collision,
        unit_types::{unit_stats, UNIT_COUNT},
    },
    logic::{LObject, LVar, RadarSort, RadarTarget, WorldView},
    network::{
        codec::Writes,
        outbound::NOOP,
        units::{unit_is_flying, unit_is_grounded},
        world::{DynamicTile, DynamicWorld, ProjectileHit},
    },
};

const GUN: i32 = (16 << 16) | 16;
const AIM: (f32, f32) = (128., 128.);
const ID: i32 = 741;
const HEIGHTS: [f32; 10] = [
    0.,
    0.0001,
    0.0009999999,
    0.001,
    0.0125,
    0.05,
    0.089999996,
    0.09,
    0.5,
    1.,
];

fn radar(w: &DynamicWorld, mask: RadarTarget) -> bool {
    let view = WorldView {
        world: w,
        processor_pos: GUN,
        out: &NOOP,
    };
    let obj = LVar::new_obj("gun", LObject::Building(GUN));
    view.radar_find(
        &obj,
        &[RadarTarget::Enemy, mask, RadarTarget::Any],
        RadarSort::Distance,
        1.,
    ) == Some(ID)
}

fn exercise(w: &DynamicWorld, air: bool, ground: bool, data: &mut Vec<u8>) {
    let target = Some(ProjectileHit::Unit(ID));
    let mut p = lightning_test_projectile(10, 0, 136.);
    p.collides_air = air;
    p.collides_ground = ground;
    p.aim_x = AIM.0;
    p.aim_y = AIM.1;
    p.homing_range = 64.;
    p.homing_power = 0.5;
    let mut collision = bullet_collision(0);
    collision.air = air;
    collision.ground = ground;
    let ray = |physical| {
        let expected = ProjectileHit::Unit(ID);
        if physical {
            super::sweep::Frame::new(w)
                .contacts(1, (136., 128.), (144., 128.), collision)
                .iter()
                .any(|(_, hit)| *hit == expected)
        } else {
            damage::unit_line_targets(w, 1, (136., 128.), (144., 128.), collision)
                .iter()
                .any(|(_, hit)| *hit == expected)
        }
    };
    let mode = match (air, ground) {
        (true, true) => LightningTarget::All,
        (true, false) => LightningTarget::Air,
        _ => LightningTarget::Ground,
    };
    let targets = super::sweep::Frame::new(w);
    let chain =
        |mask| lightning::furthest_chain_enemy(&targets, 1, AIM.0, AIM.1, &[], mask).is_some();
    let best = targeting::enemy_unit(w, 1, air, ground, |_, _, _| Some(0.)) == target;
    let turret = targeting::turret_unit(w, 1, air, ground, |_, _, _| Some(0.)) == target;
    let auto = aim::acquire_at(w, 1, AIM, 64., air, ground).is_some();
    let lock = homing::aim(w, &Default::default(), &p, 1.) == Some((136., 128.));
    assert!(chain(LightningTarget::Unrestricted));
    let u = w.enemies.get(&ID).unwrap().clone();
    let eligible = aim::Target::unit(&u).matches(air, ground);
    for f in [best, auto, lock, ray(true), ray(false), chain(mode)] {
        assert_eq!(
            f, eligible,
            "type {} elevation {} air {air} ground {ground}",
            u.unit_type, u.elevation
        );
        data.write_bool(f).unwrap();
    }
    assert_eq!(
        turret,
        if unit_is_grounded(u.elevation) {
            ground
        } else {
            air
        }
    );
    data.write_bool(turret).unwrap();
}

#[test]
fn elevation_gap_separates_turret_scan_from_radar_homing_beams_and_contacts() {
    let (w, _) = test_world();
    w.tiles.insert(
        GUN,
        DynamicTile {
            block: 349,
            team: 1,
            position: GUN,
            health: 300.,
            ..Default::default()
        },
    );
    let mut data = Vec::new();
    let mut counts = [0; 4];
    for kind in 0..UNIT_COUNT as i16 {
        let stats = unit_stats(kind).unwrap();
        let live = [0, 1, 3, 5, 6, 7, 8, 9, 11, 15, 16, 25, 26, 38, 39, 41].contains(&kind);
        data.write_bool(live).unwrap();
        for elevation in HEIGHTS {
            let mut unit = enemy_unit(ID);
            unit.unit_type = kind;
            unit.entity_class = stats.entity_class;
            unit.x = 136.;
            unit.y = 128.;
            unit.elevation = elevation;
            let t = aim::Target::unit(&unit);
            w.enemies.insert(ID, unit);
            w.register_unit_group(ID);
            data.write_f(elevation).unwrap();
            let down = unit_is_grounded(elevation);
            let up = unit_is_flying(elevation);
            assert!(!(down && up));
            counts[0] += usize::from(down);
            counts[1] += usize::from(up);
            for b in [down, up] {
                data.write_bool(b).unwrap();
            }
            if live {
                for mask in [RadarTarget::Ground, RadarTarget::Flying] {
                    data.write_bool(radar(&w, mask)).unwrap();
                }
            }
            for (air, ground) in [(true, false), (false, true), (true, true)] {
                data.write_bool(t.matches(air, ground)).unwrap();
                counts[2] += usize::from(t.matches(air, ground));
                if live {
                    exercise(&w, air, ground, &mut data);
                    counts[3] += 1;
                }
            }
        }
    }
    assert_eq!(counts, [210, 210, 840, 480]);
    if let Some(dir) = std::env::var_os("OXIDE_LIFT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("elevations.bin"), data).unwrap();
    }
}
