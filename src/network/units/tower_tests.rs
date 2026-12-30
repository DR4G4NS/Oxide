use super::{builder_tests::destroyed, core_builder_tests::scenario, wave_tests::place};
use crate::network::{
    buildings::{
        base::set_liquid, build_tower as tower, construction::is_construct_block,
        snapshot::encode_build_tower_sync,
    },
    codec::{read_packet, Writes},
    economy::{items_for_team, should_consume_power, stored_liquid_amount},
    outbound::FrameEmit,
    protocol::{
        BEGIN_BREAK_PACKET_ID, BEGIN_PLACE_PACKET_ID, CONSTRUCT_FINISH_PACKET_ID,
        DECONSTRUCT_FINISH_PACKET_ID,
    },
    world::{DynamicTile, DynamicWorld},
};
use std::{cell::RefCell, collections::HashMap};

mod directions;
mod terrain;

const POS: i32 = (64 << 16) | 64;
const TARGETS: [(i16, i16); 4] = [(44, 56), (82, 73), (62, 45), (70, 94)];
const NITROGEN: i16 = 9;

#[derive(Default)]
pub(super) struct Frames(pub(super) RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Frames {
    fn broadcast(&self, bytes: Vec<u8>) {
        let packet = read_packet(&bytes[2..]).unwrap();
        if matches!(
            packet[0],
            BEGIN_PLACE_PACKET_ID
                | CONSTRUCT_FINISH_PACKET_ID
                | BEGIN_BREAK_PACKET_ID
                | DECONSTRUCT_FINISH_PACKET_ID
        ) {
            self.0.borrow_mut().push(packet);
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        true
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn tile(w: &DynamicWorld) -> DynamicTile {
    w.tiles.get(&POS).unwrap().clone()
}

#[test]
fn build_tower_rebuilds_one_plan_at_a_time_and_matches_resource_and_queue_snapshots() {
    let mut data = Vec::new();
    let mut finished = 0;
    let mut active = 0;
    let mut packets = 0;
    for mode in 0..16 {
        let w = scenario(false);
        place(&w, POS, 252, 2);
        let orders = TARGETS.map(|(x, y)| destroyed(&w, 2, x, y));
        let initial = if mode == 3 { 5 } else { 500 };
        w.game_state.team_items.get_mut(&2).unwrap()[0] = initial;
        data.write_i(initial).unwrap();
        let events = Frames::default();
        let scale = match mode {
            4 => 1.75,
            5 => 0.5,
            _ => 1.,
        };
        data.write_f(scale).unwrap();
        w.tiles.get_mut(&POS).unwrap().modifiers.time_scale = scale;
        {
            let mut r = w.wave_rules.write();
            r.team_rules.entry(2).or_default().cheat = mode == 8;
            r.build_speed_multiplier = if mode == 7 { 0.65 } else { 1. };
            r.infinite_resources = mode == 9;
        }
        // A Poly has started the site and is the only source of the
        // plan. Only tick the tower, so its contribution is measurable.
        let leader = (mode >= 12).then(|| {
            use crate::network::{
                buildings::construction::work, outbound::NOOP, world::UnitBuildPlan,
            };
            w.team_build_plans.write().teams.clear();
            let x = if mode == 14 { 125. } else { 480. };
            let id = super::spawn_unit_world(&w, 21, 2, x, 445., 137.).unwrap();
            let plan = UnitBuildPlan {
                position: orders[0],
                block: 217,
                config: vec![0],
                ..Default::default()
            };
            let u = {
                let mut unit = w.enemies.get_mut(&id).unwrap();
                unit.update_building = true;
                unit.build_plans.push(plan.clone());
                unit.clone()
            };
            assert!(matches!(
                work::advance(&w, &NOOP, &u, &plan, 0.),
                work::Progress::Building
            ));
            id
        });
        for step in 1..=480 {
            if let Some(id) = leader {
                let mut unit = w.enemies.get_mut(&id).unwrap();
                unit.update_building = !(mode == 13 && (23..85).contains(&step));
                if mode == 14 && step == 95 {
                    unit.x = 480.;
                }
                if mode == 15 && step == 28 {
                    unit.build_plans.clear();
                }
            }
            let dt = if mode == 6 || mode == 10 {
                [1., 1.5, 0.75, 0.25][step % 4]
            } else {
                1.
            };
            *w.game_state.simulation_time.write() += dt;
            let supply = match mode {
                1 if (20..135).contains(&step) => 0.,
                2 => 0.375,
                10 => [0.9375, 0.875, 0.75, 1.][step % 4],
                _ => 1.,
            };
            let enabled = !(mode == 11 && (35..129).contains(&step));
            let refill = if step == 1 || step % 80 == 0 {
                if mode == 0 && step == 1 {
                    1.25
                } else {
                    10.
                }
            } else if mode == 2 && step == 71 {
                0.00625
            } else {
                -1.
            };
            if mode == 3 && step == 127 {
                w.game_state.team_items.get_mut(&2).unwrap()[0] = 500;
            }
            {
                let mut t = w.tiles.get_mut(&POS).unwrap();
                t.enabled = enabled;
                t.power_stored = supply;
                if refill >= 0. {
                    set_liquid(&mut t, NITROGEN, refill);
                }
            }
            let power = HashMap::from([(POS, supply)]);
            data.write_f(dt).unwrap();
            data.write_f(supply).unwrap();
            data.write_bool(enabled).unwrap();
            data.write_f(refill).unwrap();
            data.write_bool(should_consume_power(&w, &tile(&w)))
                .unwrap();
            tower::advance(&w, &events, dt, &power);
            let t = tile(&w);
            let efficiency = tower::sample(&t);
            data.write_f(efficiency).unwrap();
            data.write_f(stored_liquid_amount(&t, NITROGEN)).unwrap();
            data.write_i(items_for_team(&w, 2)[0]).unwrap();
            if efficiency > 0. {
                active += 1;
            }
            for pos in orders {
                let target = w.tiles.get(&pos).unwrap().clone();
                data.write_s(target.block).unwrap();
                data.write_f(if is_construct_block(target.block) {
                    target.production_progress
                } else {
                    0.
                })
                .unwrap();
            }
            let mut tail = Vec::new();
            tower::write(&mut tail, &t).unwrap();
            data.write_us(u16::try_from(tail.len()).unwrap()).unwrap();
            data.extend_from_slice(&tail);
            if step % 60 == 0 {
                let mut sync = Vec::new();
                encode_build_tower_sync(&mut sync, &t, &power).unwrap();
                data.write_us(u16::try_from(sync.len()).unwrap()).unwrap();
                data.extend_from_slice(&sync);
            }
            let frames = events.0.take();
            data.write_b(u8::try_from(frames.len()).unwrap()).unwrap();
            for p in frames {
                packets += 1;
                let idx = if p[0] == BEGIN_PLACE_PACKET_ID { 1 } else { 7 };
                assert_eq!(p[idx], 1);
                assert_eq!(&p[idx + 1..idx + 5], &POS.to_be_bytes());
                data.write_us(u16::try_from(p.len()).unwrap()).unwrap();
                data.extend_from_slice(&p);
            }
        }
        assert_eq!(w.tiles.get(&orders[3]).unwrap().block, 0);
        if mode >= 12 {
            let result = w.tiles.get(&orders[0]).unwrap().clone();
            if mode == 15 {
                assert!(is_construct_block(result.block));
                assert!(result.production_progress > 0. && result.production_progress < 1.);
            } else {
                assert_eq!(result.block, 217, "mode {mode}");
                assert_eq!(items_for_team(&w, 2)[0], 476);
            }
        }
        finished += orders
            .iter()
            .filter(|pos| w.tiles.get(*pos).unwrap().block == 217)
            .count();
    }
    assert!(
        finished >= 12 && active > 500 && packets >= 24,
        "finished {finished}, active {active}, packets {packets}"
    );
    if let Some(dir) = std::env::var_os("OXIDE_TOWER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("build-towers.bin"), data).unwrap();
    }
}

#[test]
fn build_tower_control_validates_owner_reach_and_power_then_places_and_breaks_once() {
    use super::{authority_tests::session, builder_tests::builder_world};
    use crate::{
        network::{
            buildings::construction::{apply_build_plans, simulate_breaks, simulate_constructions},
            world::{ControlledUnit, UnitBuildPlan},
        },
        state::administration::Administration,
    };
    use std::sync::Arc;
    let w = Arc::new(builder_world());
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-tower-{}.json", std::process::id())),
    );
    let mut actor = session(7);
    let dest = (80 << 16) | 51;
    let remote = (101 << 16) | 51;
    let plan = UnitBuildPlan {
        position: dest,
        block: 217,
        config: vec![0],
        ..Default::default()
    };
    place(&w, (20 << 16) | 20, 339, 1);
    *w.game_state.core_items.write() = vec![500; 22];
    w.wave_rules.write().enemy_core_build_radius = 0.;
    let events = Frames::default();
    for (kind, team, taken) in [(252, 2, false), (349, 1, false), (252, 1, true)] {
        place(&w, POS, kind, team);
        actor.controlled_unit = ControlledUnit::Building(POS);
        w.player_sessions.insert(actor.unit_id, actor.clone());
        if taken {
            w.player_sessions.get_mut(&actor.unit_id).unwrap().id = 18;
        }
        apply_build_plans(
            &mut actor,
            std::slice::from_ref(&plan),
            &w,
            &events,
            &admin,
            true,
        )
        .unwrap();
        assert!(w.strategy.player_plans.is_empty());
        assert!(tower::plan_position(&tile(&w)).is_none());
    }
    place(&w, POS, 252, 1);
    w.player_sessions.insert(actor.unit_id, actor.clone());
    let power = HashMap::from([(POS, 1.)]);
    let empty = HashMap::new();
    let step = |powered: bool| {
        *w.game_state.simulation_time.write() += 1.;
        set_liquid(&mut w.tiles.get_mut(&POS).unwrap(), NITROGEN, 10.);
        tower::advance(&w, &events, 1., if powered { &power } else { &empty });
        simulate_constructions(&w, &events, 1.);
        simulate_breaks(&w, &events, 1.);
    };
    for position in [POS, POS + 1, remote] {
        let mut test = plan.clone();
        test.position = position;
        test.breaking = position != remote;
        apply_build_plans(&mut actor, &[test], &w, &events, &admin, true).unwrap();
        for _ in 0..15 {
            step(true);
        }
        assert_eq!(tile(&w).block, 252);
        assert!(!w.tiles.contains_key(&remote));
        assert!(w.pending_breaks.is_empty());
    }
    for breaking in [false, true] {
        let mut test = plan.clone();
        test.breaking = breaking;
        if breaking {
            test.block = -1;
        }
        apply_build_plans(&mut actor, &[test], &w, &events, &admin, true).unwrap();
        for _ in 0..32 {
            step(false);
        }
        assert_eq!(tower::plan_position(&tile(&w)), Some(dest));
        assert_eq!(
            w.tiles.get(&dest).map_or(0, |t| t.block),
            if breaking { 217 } else { 0 }
        );
        for _ in 0..200 {
            step(true);
        }
        assert_eq!(
            w.tiles.get(&dest).map_or(0, |t| t.block),
            if breaking { 0 } else { 217 }
        );
        assert_eq!(items_for_team(&w, 1)[0], if breaking { 488 } else { 476 });
        assert!(tower::plan_position(&tile(&w)).is_none());
        let frames = events.0.take();
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames[0][0],
            if breaking {
                BEGIN_BREAK_PACKET_ID
            } else {
                BEGIN_PLACE_PACKET_ID
            }
        );
        assert_eq!(
            frames[1][0],
            if breaking {
                DECONSTRUCT_FINISH_PACKET_ID
            } else {
                CONSTRUCT_FINISH_PACKET_ID
            }
        );
        for (p, index) in frames.iter().zip([1, 7]) {
            assert_eq!(p[index], 1);
            assert_eq!(&p[index + 1..index + 5], &POS.to_be_bytes());
        }
    }
}

#[test]
fn build_tower_rejects_incomplete_plans_and_preserves_queue_during_reload() {
    use crate::network::codec::Writes;
    let mut t = DynamicTile {
        block: 252,
        position: POS,
        team: 1,
        ..Default::default()
    };
    let mut tail = Vec::new();
    tail.write_f(271.75).unwrap();
    tail.write_s(2).unwrap();
    tail.write_b(0).unwrap();
    tail.write_i(POS + 5).unwrap();
    tail.write_s(430).unwrap();
    tail.write_b(2).unwrap();
    tail.write_bool(true).unwrap();
    tail.write_b(4).unwrap();
    tail.write_typeio_string(Some("detalle")).unwrap();
    tail.write_b(1).unwrap();
    tail.write_i(POS + 10).unwrap();
    for end in 0..tail.len() {
        assert!(tower::read(&mut t, &tail[..end], &Default::default()).is_err());
        assert!(t.building_data.is_none());
    }
    tower::read(&mut t, &tail, &Default::default()).unwrap();
    assert!(t.valid_building_data());
    assert_eq!(tower::plan_position(&t), Some(POS + 5));
    let restored: DynamicTile = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
    let mut bytes = Vec::new();
    tower::write(&mut bytes, &restored).unwrap();
    // BuildPlan resets the direction for a locked message block.
    tail[13] = 0;
    assert_eq!(bytes, tail);
    let mut rotated = tail.clone();
    rotated[11..13].copy_from_slice(&257i16.to_be_bytes());
    rotated[13] = 255;
    let mut belt = t.clone();
    tower::read(&mut belt, &rotated, &Default::default()).unwrap();
    let mut canonical = Vec::new();
    tower::write(&mut canonical, &belt).unwrap();
    rotated[13] = 3;
    assert_eq!(canonical, rotated);
    let mut broken = tail.clone();
    broken.extend_from_slice(&[3]);
    assert!(tower::read(&mut t, &broken, &Default::default()).is_err());
    assert!(tower::read(&mut t, &[0, 0, 0, 0, 127, 255], &Default::default()).is_err());
    let mut still_good = Vec::new();
    tower::write(&mut still_good, &t).unwrap();
    assert_eq!(still_good, tail);
}

#[test]
fn build_tower_native_save_reopens_active_construction_and_queued_configuration() {
    use crate::{
        engine::msav_roundtrip::{load_msav_world, save_msav_world},
        network::outbound::NOOP,
    };
    let w = scenario(false);
    place(&w, POS, 252, 2);
    let dest = destroyed(&w, 2, 44, 56);
    let power = HashMap::from([(POS, 1.)]);
    set_liquid(&mut w.tiles.get_mut(&POS).unwrap(), NITROGEN, 10.);
    for _ in 0..21 {
        *w.game_state.simulation_time.write() += 1.;
        tower::advance(&w, &NOOP, 1., &power);
    }
    let at = w.tiles.get(&dest).unwrap().clone();
    assert!(is_construct_block(at.block) && (0.0..1.).contains(&at.production_progress));
    let mut initial = Vec::new();
    tower::write(&mut initial, &tile(&w)).unwrap();
    let other = POS + 32;
    place(&w, other, 252, 2);
    let mut queue = Vec::new();
    queue.write_f(118.25).unwrap();
    queue.write_s(2).unwrap();
    queue.write_b(0).unwrap();
    queue.write_i(other + 6).unwrap();
    queue.write_s(430).unwrap();
    queue.write_b(1).unwrap();
    queue.write_bool(true).unwrap();
    queue.write_b(4).unwrap();
    queue.write_typeio_string(Some("obra")).unwrap();
    queue.write_b(1).unwrap();
    queue.write_i(other + 14).unwrap();
    tower::read(
        &mut w.tiles.get_mut(&other).unwrap(),
        &queue,
        &Default::default(),
    )
    .unwrap();
    queue[13] = 0;
    let save = save_msav_world(&w).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_TOWER_SAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("build-towers.msav"), &save).unwrap();
    }
    let restored = load_msav_world(&save, "oxide-build-towers").unwrap();
    for (pos, tail) in [(POS, initial), (other, queue)] {
        let mut output = Vec::new();
        tower::write(&mut output, &restored.tiles.get(&pos).unwrap()).unwrap();
        assert_eq!(output, tail);
    }
    assert_eq!(
        restored.tiles.get(&dest).unwrap().production_progress,
        at.production_progress
    );
    assert_eq!(items_for_team(&restored, 2)[0], 492);
    assert!(restored.pending_builds.contains_key(&dest));
    for _ in 0..100 {
        *restored.game_state.simulation_time.write() += 1.;
        tower::advance(&restored, &NOOP, 1., &power);
    }
    assert_eq!(restored.tiles.get(&dest).unwrap().block, 217);
    assert!(!restored.pending_builds.contains_key(&dest));
    assert_eq!(items_for_team(&restored, 2)[0], 476);
}

#[test]
fn build_tower_assists_a_player_at_the_site_and_preserves_the_participating_pilot() {
    let mut data = Vec::new();
    for (rate, local) in [(1., 1.), (0., 1.), (1., 0.)] {
        tower_helper(rate, local, &mut data);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("tower-helper.bin"), data).unwrap();
    }
}

fn tower_helper(rate: f32, local: f32, data: &mut Vec<u8>) {
    use super::{authority_tests::session, builder_tests::builder_world};
    use crate::{
        network::{
            buildings::construction::{apply_build_plans, simulate_breaks, simulate_constructions},
            world::UnitBuildPlan,
        },
        state::administration::Administration,
    };
    use std::sync::Arc;
    let w = Arc::new(builder_world());
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-assist-{}.json", std::process::id())),
    );
    let mut actor = session(9);
    actor.x = 480.;
    actor.y = 445.;
    let dest = (44 << 16) | 56;
    place(&w, (20 << 16) | 20, 339, 1);
    place(&w, POS, 252, 1);
    *w.game_state.core_items.write() = vec![500; 22];
    w.wave_rules.write().enemy_core_build_radius = 0.;
    let mut avatar =
        super::respawn::fresh_profile(&w, 1, actor.id, actor.unit_id, actor.uuid.clone());
    avatar.x = actor.x;
    avatar.y = actor.y;
    avatar.core_kind = Some(35);
    w.players.insert(actor.unit_id, avatar);
    w.register_unit_group(actor.unit_id);
    w.player_sessions.insert(actor.unit_id, actor.clone());
    let events = Frames::default();
    let power = HashMap::from([(POS, 1.)]);
    data.write_i(actor.unit_id).unwrap();
    for breaking in [false, true] {
        let plan = UnitBuildPlan {
            position: dest,
            breaking,
            block: if breaking { -1 } else { 217 },
            config: vec![0],
            ..Default::default()
        };
        apply_build_plans(&mut actor, &[plan], &w, &events, &admin, true).unwrap();
        // Let the player materialize the site, then hold their clock still
        // while the assisting tower does all the remaining work.
        let speeds = |world, team| {
            let mut rules = w.wave_rules.write();
            rules.build_speed_multiplier = world;
            rules
                .team_rules
                .entry(1)
                .or_default()
                .build_speed_multiplier = team;
        };
        speeds(rate, local);
        simulate_constructions(&w, &events, 1.);
        simulate_breaks(&w, &events, 1.);
        speeds(1., 1.);
        {
            let site = w.tiles.get(&dest).unwrap();
            assert!(is_construct_block(site.block));
            if rate * local == 0. {
                assert_eq!(site.production_progress, if breaking { 1. } else { 0. });
            }
            data.write_f(f32::from(site.block)).unwrap();
            data.write_f(site.production_progress).unwrap();
        }
        data.write_f(items_for_team(&w, 1)[0] as f32).unwrap();
        let mut turns = Vec::new();
        for _ in 0..120 {
            *w.game_state.simulation_time.write() += 1.;
            set_liquid(&mut w.tiles.get_mut(&POS).unwrap(), NITROGEN, 10.);
            tower::advance(&w, &events, 1., &power);
            let (block, progress) = w
                .tiles
                .get(&dest)
                .map_or((0, 0.), |t| (t.block, t.production_progress));
            let active = is_construct_block(block);
            turns.push((
                block,
                if active { progress } else { 0. },
                items_for_team(&w, 1)[0],
            ));
            if !active {
                break;
            }
        }
        assert_eq!(
            w.tiles.get(&dest).map_or(0, |t| t.block),
            if breaking { 0 } else { 217 }
        );
        assert_eq!(items_for_team(&w, 1)[0], if breaking { 488 } else { 476 });
        assert!(w.pending_builds.is_empty() && w.pending_breaks.is_empty());
        let frames = events.0.take();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0][1], 2);
        data.write_us(turns.len() as u16).unwrap();
        for (block, progress, stock) in turns {
            data.write_f(f32::from(block)).unwrap();
            data.write_f(progress).unwrap();
            data.write_f(stock as f32).unwrap();
        }
        data.write_us(frames[1].len() as u16).unwrap();
        data.extend_from_slice(&frames[1]);
        assert_eq!(frames[1][7], 2);
        assert_eq!(&frames[1][8..12], &actor.unit_id.to_be_bytes()[..]);
        apply_build_plans(&mut actor, &[], &w, &events, &admin, true).unwrap();
        tower::advance(&w, &events, 1., &power);
    }
}
