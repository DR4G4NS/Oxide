//! Revision zero omits itemsLeft after each pair of floats. Read the old
//! record, then write a modern save and a normal synchronization body.
use super::*;
use crate::{
    engine::save_io::{apply_msav_building_tail_revision, write_building_all_body},
    game::content::{block_health, block_requirements, block_size, block_stats},
    network::{
        buildings::snapshot::{encode_construct_build_sync, encode_simple_wall_sync},
        codec::Writes,
    },
};

fn site_version_bytes(input: &[u8], rev: u8, size: i16, data: &mut Vec<u8>) {
    let mut tile = DynamicTile {
        block: 4 + size,
        position: ORIGIN,
        team: 1,
        enabled: true,
        health: block_health(4 + size),
        ..Default::default()
    };
    apply_msav_building_tail_revision(&mut tile, input, rev).unwrap();
    let save = write_building_all_body(&tile).unwrap();
    let mut sync = Vec::new();
    encode_construct_build_sync(&mut sync, &tile).unwrap();
    assert_eq!(save, sync);
    assert_eq!(
        tile.stored_item,
        i16::from_be_bytes([input[4], input[5]]).max(0)
    );
    if rev == 0 {
        for row in tile.payload_accum.as_chunks::<3>().0 {
            assert_eq!(row[2], 0.);
        }
    }
    let mut base = Vec::new();
    encode_simple_wall_sync(&mut base, &tile).unwrap();
    assert_eq!(save[base.len() + 8], input[8]);
    data.write_b(rev).unwrap();
    data.write_b(size as u8).unwrap();
    for bytes in [input, &save[base.len()..], &sync[base.len()..]] {
        data.write_s(bytes.len() as i16).unwrap();
        data.extend_from_slice(bytes);
    }
}

#[test]
fn construction_versions_preserve_each_fraction_and_distinguish_null_from_empty_arrays() {
    let mut data = Vec::new();
    for rev in 0..=1 {
        for block in (1..447).filter(|&b| block_stats(b).has_building && !(5..=20).contains(&b)) {
            let size = i16::from(block_size(block));
            let requirements = block_requirements(block);
            for previous in [-1, 0, block] {
                let mut input = Vec::new();
                input.write_f(0.625).unwrap();
                input.write_s(previous).unwrap();
                input.write_s(block).unwrap();
                if previous < 0 {
                    input.write_b(255).unwrap();
                } else {
                    input.write_b(requirements.len() as u8).unwrap();
                    for (index, &(_, amount)) in requirements.iter().enumerate() {
                        input.write_f(0.125 * index as f32 + 0.0625).unwrap();
                        input.write_f(amount as f32 * 0.375).unwrap();
                        if rev == 1 {
                            input.write_i(amount / 2 - 1).unwrap();
                        }
                    }
                }
                site_version_bytes(&input, rev, size, &mut data);
            }
        }
    }
    fixture("site-versions.bin", &data);
}

#[test]
fn null_ledgers_wait_for_initialization_and_truncated_balances_leave_the_site_intact() {
    use crate::{
        network::buildings::construction::{block_footprint, rebuild_footprints, work},
        state::strategy::UnitBuildPlan,
    };
    let (world, owner, _, _) = setup();
    let mut t = DynamicTile {
        position: ORIGIN,
        block: 6,
        team: 1,
        enabled: true,
        health: block_health(6),
        occupied: block_footprint(&world, ORIGIN, 6).unwrap(),
        ..Default::default()
    };
    let mut tail = Vec::new();
    tail.write_f(0.625).unwrap();
    tail.write_s(-1).unwrap();
    tail.write_s(WALL).unwrap();
    tail.write_b(255).unwrap();
    apply_msav_building_tail_revision(&mut t, &tail, 0).unwrap();
    let before = write_building_all_body(&t).unwrap();
    tail[0] = 0;
    tail[8] = 2;
    for i in 0..2 {
        tail.write_f(i as f32 + 0.25).unwrap();
        tail.write_f(2.).unwrap();
        tail.write_i(4).unwrap();
    }
    for n in 0..tail.len() {
        assert!(apply_msav_building_tail_revision(&mut t, &tail[..n], 1).is_err());
    }
    assert!(apply_msav_building_tail_revision(&mut t, &tail, 0).is_err());
    assert_eq!(write_building_all_body(&t).unwrap(), before);
    world.tiles.insert(ORIGIN, t);
    rebuild_footprints(&world);
    let worker = EnemyUnit {
        team: 1,
        id: 432011,
        unit_type: 0,
        x: owner.x,
        y: owner.y,
        ..Default::default()
    };
    for breaking in [false, true] {
        let plan = UnitBuildPlan {
            breaking,
            position: ORIGIN,
            block: WALL,
            rotation: 0,
            config: vec![0],
        };
        assert!(matches!(
            work::advance(&world, &Events::default(), &worker, &plan, 0.5),
            work::Progress::Blocked
        ));
    }
    let restored = checkpoint_roundtrip(&world, "waiting-site");
    let body = write_building_all_body(&restored.tiles.get(&ORIGIN).unwrap()).unwrap();
    assert_eq!(body, before);
    assert_eq!(restored.core_items.unwrap(), vec![100; 22]);
}
