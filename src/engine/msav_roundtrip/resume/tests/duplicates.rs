//! The first occurrence keeps its ID even if an earlier collision could
//! have consumed it. Reassignment follows every unambiguous entity.
use super::{load_msav_world, prepared, save_msav_world, GameMode};
use crate::network::{
    units::{enemy_spec, new_body},
    wire::persistence::tile_tests::reboot,
};
use std::{fs, path::PathBuf};

#[test]
fn duplicate_native_ids_do_not_claim_the_id_of_a_later_unique_unit() {
    let root = std::env::var_os("OXIDE_MOTION_FIXTURES").map(PathBuf::from);
    let high = 77_000_000;
    let start = 4_000_000;
    let expected = [
        (0, start + 4),
        (2, start + 5),
        (3, start + 12),
        (5, start + 13),
        (7, high),
        (1, high + 1),
        (4, high + 2),
        (6, high + 3),
    ];
    let verify = |bytes: &[u8]| {
        let loaded = load_msav_world(bytes, "duplicates").unwrap();
        let actual: Vec<_> = loaded
            .active_unit_ids()
            .into_iter()
            .map(|id| {
                let unit = loaded.enemies.get(&id).unwrap();
                (unit.unit_type, unit.id)
            })
            .collect();
        assert_eq!(actual, expected);
        loaded
    };
    if let Some(dir) = std::env::var_os("OXIDE_MOTION_READBACK") {
        verify(&fs::read(PathBuf::from(dir).join("duplicates-official.msav")).unwrap());
        return;
    }
    let w = prepared(GameMode::Sandbox);
    // Group keys stay unique in the generator. The on-disk IDs have
    // collisions, including two bodies following the same original four.
    for (k, id) in [
        start + 4,
        start + 4,
        start + 5,
        start + 12,
        start + 4,
        start + 13,
        start + 12,
        high,
    ]
    .into_iter()
    .enumerate()
    {
        let mut body = new_body(
            &w,
            enemy_spec(k as i16).unwrap(),
            1,
            (480., 480.),
            113.,
            false,
        );
        let key = body.id;
        body.id = id;
        w.register_unit_group(key);
        w.enemies.insert(key, body);
    }
    let bytes = save_msav_world(&w).unwrap();
    if let Some(dir) = &root {
        fs::write(dir.join("duplicates.msav"), &bytes).unwrap();
    }
    let live = verify(&bytes);
    let clean = save_msav_world(&live).unwrap();
    let recovered = reboot(&live, "duplicates", &clean);
    verify(&recovered);
    if let Some(dir) = root {
        let mut out = Vec::new();
        for (kind, id) in expected {
            out.extend(kind.to_be_bytes());
            out.extend(id.to_be_bytes());
        }
        fs::write(dir.join("duplicates.bin"), out).unwrap();
        fs::write(dir.join("duplicates-restored.msav"), recovered).unwrap();
    }
}

// In a cold JVM even a record that keeps its saved ID first constructs
// a new entity. Put the high ID in different positions, then include two
// deferred assignments. Use increasing ranges so the previous JAR case
// cannot affect the next one via EntityGroup's process-wide counter.
#[test]
fn native_actor_ids_follow_constructor_order_before_the_next_flight() {
    let official = std::env::var_os("OXIDE_MOTION_READBACK").map(PathBuf::from);
    let root = std::env::var_os("OXIDE_MOTION_FIXTURES")
        .map(PathBuf::from)
        .filter(|_| official.is_none());
    let mut trace = Vec::new();
    for (case, (offsets, next)) in [
        ([0, -1, -2, -3, -4, -5], 6),
        ([-11, -12, 0, -3, -4, -5], 4),
        ([-11, -12, -13, -14, -15, 0], 1),
        // The first allocation sets a floor. A later maximum below the
        // advanced counter must not roll it back.
        ([-1, -2, -3, -4, -5, 0], 5),
        ([0, -1, -1, -2, 0, -3], 8),
    ]
    .into_iter()
    .enumerate()
    {
        let high = 150_000_000 + 1_000_000 * case as i32;
        let bytes = if let Some(dir) = &official {
            fs::read(dir.join(format!("allocation-{case}-official.msav"))).unwrap()
        } else {
            let w = prepared(GameMode::Sandbox);
            for (k, offset) in offsets.into_iter().enumerate() {
                let mut body = new_body(
                    &w,
                    enemy_spec(15 + k as i16).unwrap(),
                    1,
                    (480., 480.),
                    113.,
                    false,
                );
                let key = body.id;
                body.id = high + offset;
                w.register_unit_group(key);
                w.enemies.insert(key, body);
            }
            save_msav_world(&w).unwrap()
        };
        if let Some(dir) = &root {
            fs::write(dir.join(format!("allocation-{case}.msav")), &bytes).unwrap();
        }
        let loaded = load_msav_world(&bytes, "allocation").unwrap();
        let ids = loaded.active_unit_ids();
        assert_eq!(ids.len(), offsets.len());
        for id in ids {
            let unit = loaded.enemies.get(&id).unwrap();
            trace.extend(unit.unit_type.to_be_bytes());
            trace.extend(id.to_be_bytes());
        }
        let mut oct = new_body(&loaded, enemy_spec(24).unwrap(), 1, (480., 480.), 0., false);
        assert_eq!(oct.id, high + next, "case {case}");
        trace.extend(oct.id.to_be_bytes());
        for t in 1..=420 {
            crate::network::units::update_flight_wobble(&mut oct, t as f32, 1.);
            trace.extend(oct.x.to_be_bytes());
            trace.extend(oct.y.to_be_bytes());
        }
        assert_ne!((oct.x, oct.y), (480., 480.));
    }
    if let Some(dir) = root {
        fs::write(dir.join("allocation.bin"), trace).unwrap();
    } else if let Some(dir) = official {
        assert!(
            trace == fs::read(dir.join("allocation.bin")).unwrap(),
            "official resave changed allocation or flight"
        );
    }
}
