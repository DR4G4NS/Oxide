//! The network queue, the builder entity and the block proxy all read
//! TypeIO plans, but the block uses a short count and stores its own angle.
use super::*;
use crate::{
    compat_target::SimulationVersion::{self, Current, Previous},
    engine::{
        msav_roundtrip::{apply_msav_entities, export_msav_world},
        world_stream::{self, embedded_template, entity_content::EntityContent},
    },
    network::{
        decoders::decode_client_snapshot_for_version,
        wire::{bootstrap::fresh_world_from_template, write_unit_plans_queue},
        world::{EnemyUnit, UnitAuthority, UnitBuildPlan},
    },
    state::game_state::GameState,
};
use std::path::PathBuf;

const ID: i32 = 3_000_012;

fn source_plans() -> Vec<UnitBuildPlan> {
    (1..crate::game::content::BLOCK_COUNT as i16)
        .flat_map(|b| [0, 3, 4, 17, 127, 128, 255].map(|r| (b, r)))
        .chain(
            [257, 266]
                .into_iter()
                .flat_map(|b| (0..=255).map(move |r| (b, r))),
        )
        .enumerate()
        .map(|(i, (block, rotation))| UnitBuildPlan {
            position: ((i as i32 % 100 + 1) << 16) | (i as i32 / 100 + 1),
            block,
            rotation,
            config: vec![0],
            ..Default::default()
        })
        .collect()
}

fn snapshot_plans(
    profile: SimulationVersion,
    plans: &[UnitBuildPlan],
    trace: &mut Vec<u8>,
) -> Vec<UnitBuildPlan> {
    let mut normalized = Vec::new();
    trace.write_i(plans.len().div_ceil(20) as i32).unwrap();
    for group in plans.chunks(20) {
        let mut buffer = vec![0; 55];
        write_unit_plans_queue(&mut buffer, group, true).unwrap();
        trace.extend_from_slice(&buffer[55..]);
        buffer.extend_from_slice(&[0; 16]);
        let packet = decode_client_snapshot_for_version(&buffer, profile).unwrap();
        assert_eq!(packet.plans.len(), group.len());
        write_unit_plans_queue(trace, &packet.plans, true).unwrap();
        normalized.extend(packet.plans);
    }
    normalized
}

fn saved_world(plans: Vec<UnitBuildPlan>) -> Vec<u8> {
    let w = scenario(false);
    place(&w, POS, 252, 2);
    let mut ids = EntityContent::default();
    ids.profile = Previous;
    let mut raw = Vec::new();
    write_unit_plans_queue(&mut raw, &plans, false).unwrap();
    let mut queue = 90f32.to_be_bytes().to_vec();
    queue.extend_from_slice(&raw[2..]); // count fits in a short
    tower::read(&mut w.tiles.get_mut(&POS).unwrap(), &queue, &ids).unwrap();
    let stats = crate::game::unit_types::unit_stats(22).unwrap();
    w.enemies.insert(
        ID,
        EnemyUnit {
            id: ID,
            unit_type: 22,
            team: 2,
            x: 80.,
            y: 80.,
            entity_class: stats.entity_class,
            health: stats.health,
            authority: UnitAuthority::Command,
            build_plans: plans,
            status_effect: -1,
            ..Default::default()
        },
    );
    w.register_unit_group(ID);
    export_msav_world(&w).unwrap()
}

fn reload(bytes: &[u8], profile: SimulationVersion, plans: &[UnitBuildPlan]) -> Vec<u8> {
    let mut state = GameState::new();
    state.simulation_version = profile;
    let template = world_stream::replace_map_from_msav(embedded_template(), bytes).unwrap();
    let world =
        fresh_world_from_template(&state, template, "plans".into(), PathBuf::new()).unwrap();
    apply_msav_entities(&world, bytes).unwrap();
    {
        let unit = world.enemies.get(&ID).unwrap();
        assert_eq!(unit.build_plans.len(), plans.len());
        for (actual, expected) in unit.build_plans.iter().zip(plans) {
            assert_eq!(actual, expected);
        }
    }
    let mut unit = Vec::new();
    write_unit_plans_queue(&mut unit, plans, false).unwrap();
    let mut tail = Vec::new();
    tower::write(&mut tail, &tile(&world)).unwrap();
    assert_eq!(&tail[..4], &90f32.to_be_bytes());
    assert_eq!(tail.len(), unit.len() + 2);
    assert_eq!(
        tail[4..].iter().zip(&unit[2..]).position(|(a, b)| a != b),
        None
    );
    export_msav_world(&world).unwrap()
}

fn placements(profile: SimulationVersion, plans: &[UnitBuildPlan], trace: &mut Vec<u8>) {
    use super::super::{authority_tests::session, builder_tests::builder_world};
    use crate::network::buildings::construction::{apply_build_plans, simulate_constructions};
    use crate::state::administration::Administration;
    use std::sync::Arc;
    let mut world = builder_world();
    world.game_state.simulation_version = profile;
    let world = Arc::new(world);
    {
        let mut r = world.wave_rules.write();
        r.infinite_resources = true;
        r.instant_build = true;
        r.waves_enabled = false;
        r.enemy_core_build_radius = 0.;
    }
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("directions-{}.json", std::process::id())),
    );
    let events = Frames::default();
    let mut actor = session(7);
    world.player_sessions.insert(actor.unit_id, actor.clone());
    for (i, plan) in plans.iter().enumerate() {
        assert_eq!(plan.block, 257);
        for turn in 0..3 {
            if turn == 2 {
                world.tiles.get_mut(&plan.position).unwrap().team = 0;
            }
            apply_build_plans(
                &mut actor,
                std::slice::from_ref(plan),
                &world,
                &events,
                &admin,
                true,
            )
            .unwrap();
            simulate_constructions(&world, &events, 1.);
            let mut frames = events.0.take();
            frames.retain(|packet| packet[0] == BEGIN_PLACE_PACKET_ID);
            let expected = turn != 1 || profile == Previous && i >= 4;
            assert_eq!(
                frames.len(),
                usize::from(expected),
                "{profile:?} {i} attempt={turn}"
            );
            let t = world.tiles.get(&plan.position).unwrap();
            let actual = if turn == 2 && profile == Previous {
                i as u8
            } else {
                i as u8 % 4
            };
            assert_eq!((t.block, t.team, t.rotation), (257, 1, actual));
            trace.write_b(t.rotation).unwrap();
            let frame = frames.pop().unwrap_or_default();
            trace.write_us(frame.len() as u16).unwrap();
            trace.extend_from_slice(&frame);
            drop(t);
            let stats = world.game_state.game_stats.read();
            let total = stats.buildings_built;
            assert_eq!(stats.placed_block_count, [(257, total)]);
            trace.write_i(total as i32).unwrap();
        }
    }
    assert_eq!(world.game_state.game_stats.read().buildings_built, 512);
}

#[test]
fn build_plan_directions_match_the_selected_profile_in_snapshots_units_and_towers() {
    let plans = source_plans();
    assert_eq!(plans.len(), 3634);
    let raw = saved_world(plans.clone());
    for profile in [Current, Previous] {
        let mut trace = Vec::new();
        let normalized = snapshot_plans(profile, &plans, &mut trace);
        for (p, original) in normalized.iter().zip(&plans) {
            let expected = match (p.block, profile) {
                (257, Previous) => original.rotation,
                (257, Current) => original.rotation % 4,
                (266, _) => 0,
                _ => continue,
            };
            assert_eq!(p.rotation, expected);
        }
        placements(
            profile,
            &normalized[normalized.len() - 512..normalized.len() - 256],
            &mut trace,
        );
        let saved = reload(&raw, profile, &normalized);
        reload(&saved, profile, &normalized);
        if let Some(dir) = std::env::var_os("OXIDE_PLAN_DIRECTION_FIXTURES") {
            let dir = PathBuf::from(dir);
            std::fs::write(dir.join("directions.msav"), &raw).unwrap();
            let stem = format!("directions-{}", profile.name());
            std::fs::write(dir.join(format!("{stem}.msav")), saved).unwrap();
            std::fs::write(dir.join(format!("{stem}.bin")), trace).unwrap();
        }
    }
}
