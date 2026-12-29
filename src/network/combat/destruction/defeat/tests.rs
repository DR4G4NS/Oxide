use super::*;
use crate::network::{
    buildings::placement::after_placement,
    codec::{read_tcp_packet, Writes},
    combat::{
        advance_destruction,
        damage::damage_core_at,
        tests::{insert_wall_at_team, test_world},
    },
    outbound::NOOP,
    protocol::SET_TEAMS_PACKET_ID,
    units::spawn_unit_world,
    world::{register_team_core, TeamCore},
};
use std::cell::RefCell;

#[derive(Default)]
struct Frames(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Frames {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0
            .borrow_mut()
            .push(read_tcp_packet(&frame[..]).unwrap());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn world(pvp: bool) -> DynamicWorld {
    let (mut w, _) = test_world();
    w.width = 100;
    w.height = 100;
    w.floors = vec![33; 10000];
    w.overlays = vec![0; 10000];
    w.base_blocks = vec![0; 10000];
    w.base_centers = vec![false; 10000];
    w.wave_rules.write().unit_cap = 1000;
    {
        let mut r = w.wave_rules.write();
        r.attack_mode = true;
        r.pvp = pvp;
        r.can_game_over = false;
        r.enemy_core_build_radius = 210.;
        r.core_destroy_clear = true;
    }
    w
}

const LOST: i32 = (38 << 16) | 35;
const OTHER: i32 = (63 << 16) | 50;
fn core(w: &DynamicWorld, pos: i32) {
    register_team_core(
        w,
        2,
        TeamCore {
            position: pos,
            block: 339,
            health: 1100.,
            max_health: 1100.,
        },
    );
}
fn wall(w: &DynamicWorld, pos: i32) {
    insert_wall_at_team(w, pos, 216, 2, 320.);
    let generation = crate::network::world::assign_new_building_generation(w, pos);
    w.tiles.get_mut(&pos).unwrap().generation = generation;
    after_placement(w, pos, &[0]);
}

#[test]
fn core_loss_converts_the_right_buildings_and_schedules_only_eligible_units() {
    let mut trace = Vec::new();
    let mut stats = [0usize; 5];
    for layout in 0..18 {
        let campaign = layout >= 12;
        let pvp = layout < 6;
        let survivor = !pvp && !campaign && layout % 2 != 0;
        let mut w = world(pvp);
        let out = Frames::default();
        let seed = 8123 + 17 * layout as i64;
        trace.write_l(seed).unwrap();
        trace.write_bool(pvp).unwrap();
        trace.write_bool(survivor).unwrap();
        let mut walls = Vec::new();
        for i in 0..40 {
            let j = (i * [1, 39, 7, 13, 17, 23][layout % 6] + layout as i32 * 3) % 40;
            let pos = ((13 + j % 8 * 10) << 16) | (15 + j / 8 * 14);
            wall(&w, pos);
            walls.push(pos);
            trace.write_i(pos).unwrap();
        }
        let mut units = Vec::new();
        for i in 0..12 {
            let id = spawn_unit_world(&w, 0, 2, 446. + i as f32 * 9., 712., 0.).unwrap();
            units.push(id);
            trace.write_i(id).unwrap();
        }
        if !campaign {
            core(&w, LOST);
            if survivor {
                core(&w, OTHER);
            }
            assert!(damage_core_at(&w, &out, 2, LOST, 1400.));
        }
        assert!(walls.iter().all(|pos| w.tiles.get(pos).unwrap().team == 2));
        w.game_state.extras.destruction.lock().rand.set_seed(seed);
        // Interrupt between losing the last core and the posted callback.
        crate::network::combat::checkpoint::replay::interrupt(&w);
        if campaign {
            let ore = (1 << 16) | 1;
            let alt = (1 << 16) | 2;
            let keep = (1 << 16) | 3;
            w.floors[101] = 154;
            w.floors[301] = 148;
            w.overlays[101] = 167;
            w.game_state.extras.floor_overrides.insert(alt, 148);
            w.game_state.extras.floor_overrides.insert(keep, 33);
            register_team_core(
                &w,
                1,
                TeamCore {
                    position: (4 << 16) | 4,
                    block: 339,
                    health: 1100.,
                    max_health: 1100.,
                },
            );
            let mut rules = w.wave_rules.write();
            rules.can_game_over = true;
            rules.waves_enabled = false;
            rules.details.sector = Some("serpulo-170".into());
            drop(rules);
            crate::network::simulation::outcome::check(&w, &out, Some(12));
            assert!(w.wave_rules.read().disable_world_processors);
            for pos in [ore, alt, keep] {
                let (x, y) = (pos >> 16, pos & 65535);
                trace
                    .write_s(crate::network::combat::floor_at_tile(&w, x, y))
                    .unwrap();
                trace
                    .write_s(crate::network::combat::overlay_at_tile(&w, x, y))
                    .unwrap();
            }
        } else {
            assert!(apply_losses(&w, &out));
        }
        let mut planned = Vec::new();
        if let Some(t) = w.team_build_plans.read().teams.iter().find(|t| t.team == 2) {
            for p in &t.plans {
                assert_eq!(p.block, 216);
                planned.push((i32::from(p.x) << 16) | i32::from(p.y));
            }
        }
        let captured = walls
            .iter()
            .filter(|pos| w.tiles.get(*pos).unwrap().team == 0)
            .count();
        assert_eq!(planned.len(), captured);
        if pvp || campaign {
            assert_eq!(captured, 40);
        } else {
            assert!((1..40).contains(&captured));
        }
        stats[0] += captured;
        trace.write_i(captured as i32).unwrap();
        for pos in &planned {
            trace.write_i(*pos).unwrap();
        }
        let frames = out.0.borrow();
        let packets = frames
            .iter()
            .filter(|p| p[0] == SET_TEAMS_PACKET_ID)
            .collect::<Vec<_>>();
        assert_eq!(packets.len(), 1);
        trace.write_i(packets[0].len() as i32).unwrap();
        trace.extend_from_slice(packets[0]);
        drop(frames);
        trace
            .write_l(
                w.game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .clone()
                    .next_long(),
            )
            .unwrap();
        let mut destroyed = 0i64;
        let mut killed = 0i16;
        for tick in 0..=360 {
            if matches!(tick, 0 | 30 | 113 | 290) {
                crate::network::combat::checkpoint::replay::interrupt(&w);
            }
            if tick > 0 {
                *w.game_state.simulation_time.write() = 1000. + tick as f32;
                advance_destruction(&w, &out, 1.);
            }
            for (i, pos) in walls.iter().enumerate() {
                if w.tiles.get(pos).is_none_or(|t| t.block == 0) {
                    destroyed |= 1 << i;
                }
            }
            for (i, id) in units.iter().enumerate() {
                if !w.enemies.contains_key(id) {
                    killed |= 1 << i;
                }
            }
            trace.write_l(destroyed).unwrap();
            trace.write_s(killed).unwrap();
            stats[1] += destroyed.count_ones() as usize;
            stats[2] += killed.count_ones() as usize;
        }
        assert_eq!(killed, if pvp || campaign { 4095 } else { 0 });
        stats[3] += destroyed.count_ones() as usize;
        stats[4] += killed.count_ones() as usize;
    }
    assert_eq!(stats, [570, 21189, 30467, 115, 144]);
    if let Some(dir) = std::env::var_os("OXIDE_DEFEAT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("defeat.bin"), trace).unwrap();
    }
}

#[test]
fn core_callbacks_use_current_topology_and_the_pvp_override() {
    use crate::network::units::{parse_wave_rules, serialize_live_rules_json};
    let mut rules = parse_wave_rules("{}");
    assert!(rules.cleanup_dead_teams);
    rules
        .set_global_rule("cleanupDeadTeams", &serde_json::json!(false))
        .unwrap();
    assert!(!parse_wave_rules(&serialize_live_rules_json("{}", &rules)).cleanup_dead_teams);
    assert!(rules
        .set_global_rule("cleanupDeadTeams", &serde_json::json!(0))
        .is_err());
    assert!(!rules.cleanup_dead_teams);
    for condition in 0..5 {
        let w = world(true);
        let pos = (39 << 16) | 43;
        wall(&w, pos);
        core(&w, LOST);
        if condition == 0 {
            w.wave_rules.write().cleanup_dead_teams = false;
        }
        if condition == 1 {
            core(&w, OTHER);
        }
        if condition == 4 {
            w.wave_rules.write().pvp = false;
            w.wave_rules.write().core_destroy_clear = false;
        }
        let rng = w.game_state.extras.destruction.lock();
        let initial = rng.rand.clone().next_long();
        drop(rng);
        assert!(damage_core_at(&w, &NOOP, 2, LOST, 1400.));
        if condition == 2 {
            core(&w, LOST);
        }
        if condition == 3 {
            core(&w, OTHER);
        }
        advance_destruction(&w, &NOOP, 360.);
        assert_eq!(w.tiles.get(&pos).unwrap().team, 2);
        assert_eq!(
            initial,
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .clone()
                .next_long()
        );
    }
}

#[test]
fn scheduled_elimination_does_not_retire_replacements_or_new_allies() {
    let w = world(true);
    let pos = (42 << 16) | 32;
    wall(&w, pos);
    let generation = w.tiles.get(&pos).unwrap().generation;
    let id = spawn_unit_world(&w, 0, 2, 500., 570., 0.).unwrap();
    let mut state = w.game_state.extras.destruction.lock();
    for action in [
        DeathEffect::RetireBuilding {
            position: pos,
            generation,
        },
        DeathEffect::RetireUnit { team: 2, id },
    ] {
        state.effects.push(TimedEffect {
            x: 0.,
            y: 0.,
            delay: 2.,
            action,
        });
    }
    drop(state);
    advance_destruction(&w, &NOOP, 1.);
    crate::network::buildings::placement::remove_building_from_world(&w, pos).unwrap();
    wall(&w, pos);
    assert_ne!(w.tiles.get(&pos).unwrap().generation, generation);
    w.enemies.get_mut(&id).unwrap().team = 3;
    crate::network::combat::checkpoint::replay::interrupt(&w);
    assert_eq!(w.game_state.extras.destruction.lock().effects.len(), 1);
    advance_destruction(&w, &NOOP, 1.);
    assert_eq!(w.tiles.get(&pos).unwrap().block, 216);
    assert_eq!(w.enemies.get(&id).unwrap().team, 3);
}

#[test]
fn neutralization_preserves_internal_wires_and_splits_packets_at_a_thousand() {
    let w = world(true);
    let sink = Frames::default();
    let protected = crate::game::block_names::block_id_from_name("world-processor").unwrap();
    let exempt = (95 << 16) | 95;
    insert_wall_at_team(&w, exempt, protected, 2, 100.);
    let other = (96 << 16) | 96;
    insert_wall_at_team(&w, other, 216, 3, 320.);
    let first = (4 << 16) | 6;
    let second = (5 << 16) | 6;
    let node = crate::game::block_names::block_id_from_name("power-node").unwrap();
    for i in 0..1003 {
        let pos = ((4 + i % 50) << 16) | (6 + i / 50);
        let block = if i < 2 { node } else { 216 };
        insert_wall_at_team(&w, pos, block, 2, 320.);
        w.tiles.get_mut(&pos).unwrap().generation = (i + 1) as u64;
    }
    w.tiles.get_mut(&first).unwrap().power_links = vec![second, other];
    w.tiles.get_mut(&second).unwrap().power_links = vec![first];
    w.tiles.get_mut(&other).unwrap().power_links = vec![first];
    core(&w, LOST);
    assert!(damage_core_at(&w, &sink, 2, LOST, 1400.));
    assert!(apply_losses(&w, &sink));
    assert_eq!(w.tiles.get(&exempt).unwrap().team, 2);
    assert_eq!(w.tiles.get(&other).unwrap().team, 3);
    assert!(w.tiles.get(&other).unwrap().power_links.is_empty());
    assert_eq!(w.tiles.get(&first).unwrap().power_links, vec![second]);
    assert_eq!(w.tiles.get(&second).unwrap().power_links, vec![first]);
    let mut counts = Vec::new();
    let mut keys = std::collections::HashSet::new();
    for body in sink
        .0
        .borrow()
        .iter()
        .filter(|p| p[0] == SET_TEAMS_PACKET_ID)
    {
        let n = u16::from_be_bytes([body[1], body[2]]) as usize;
        assert_eq!(body.len(), n * 4 + 4);
        assert_eq!(body[body.len() - 1], 0);
        counts.push(n);
        let (positions, trailing) = body[3..body.len() - 1].as_chunks::<4>();
        assert!(trailing.is_empty());
        for &bytes in positions {
            let key = i32::from_be_bytes(bytes);
            assert!(keys.insert(key));
            assert_eq!(w.tiles.get(&key).unwrap().team, 0);
        }
    }
    assert_eq!(counts, vec![1000, 3]);
    assert_eq!(keys.len(), 1003);
    assert!(encode_set_teams_frame(&vec![0; 32768], 0).is_err());
}

#[test]
fn eliminated_conveyors_destroy_passengers_but_keep_carried_buildings() {
    use crate::network::{
        protocol::{DESTROY_PAYLOAD_PACKET_ID, UNIT_SPAWN_PACKET_ID},
        world::CarriedBuildPayload,
    };
    let mut data = Vec::new();
    let mut falls = 0;
    let mut kills = 0;
    let mut announced = 0;
    for layout in 0..64 {
        let w = world(true);
        let kind = [0, 11, 15, 24][layout as usize / 16];
        if layout % 16 >= 8 {
            w.wave_rules.write().unit_cap_variable = false;
            w.wave_rules.write().unit_cap = 0;
        }
        let out = Frames::default();
        let pos = (18 << 16) | 18;
        let other = (62 << 16) | 72;
        for origin in [pos, other] {
            insert_wall_at_team(&w, origin, 398, 2, 400.);
            let generation = crate::network::world::assign_new_building_generation(&w, origin);
            w.tiles.get_mut(&origin).unwrap().generation = generation;
            after_placement(&w, origin, &[0]);
        }
        let block = w.tiles.get(&pos).unwrap().clone();
        let mut passenger =
            crate::network::economy::create_unit_for_block(&w, &block, kind).unwrap();
        passenger.id = 801;
        passenger.rotation = 0.;
        passenger.x = 164.;
        passenger.y = 144.;
        if layout % 2 != 0 {
            wall(&w, (21 << 16) | 18);
        }
        w.tiles.get_mut(&pos).unwrap().payload = Some(Box::new(CarriedPayload::Unit(passenger)));
        let crate_tile = crate::network::world::DynamicTile {
            block: 216,
            team: 2,
            health: 320.,
            ..Default::default()
        };
        let cargo = CarriedBuildPayload {
            tile: crate_tile,
            version: 0,
            sync: Vec::new(),
        };
        w.tiles.get_mut(&other).unwrap().payload = Some(Box::new(CarriedPayload::Build(cargo)));
        core(&w, LOST);
        let seed = 4400 + layout;
        w.game_state.extras.destruction.lock().rand.set_seed(seed);
        assert!(damage_core_at(&w, &out, 2, LOST, 1400.));
        assert!(apply_losses(&w, &out));
        assert!(w.tiles.get(&pos).unwrap().payload.is_none());
        assert!(!w.enemies.contains_key(&801));
        assert!(matches!(
            w.tiles.get(&other).unwrap().payload.as_deref(),
            Some(CarriedPayload::Build(_))
        ));
        let packets = out.0.borrow();
        let cargo = packets
            .iter()
            .position(|p| p[0] == DESTROY_PAYLOAD_PACKET_ID)
            .unwrap();
        let teams = packets
            .iter()
            .position(|p| p[0] == SET_TEAMS_PACKET_ID)
            .unwrap();
        assert!(cargo < teams);
        assert_eq!(
            packets
                .iter()
                .filter(|p| p[0] == DESTROY_PAYLOAD_PACKET_ID)
                .count(),
            1
        );
        data.write_l(seed).unwrap();
        data.write_i(packets[cargo].len() as i32).unwrap();
        data.extend_from_slice(&packets[cargo]);
        data.write_s(kind).unwrap();
        let events: Vec<_> = packets
            .iter()
            .filter(|p| matches!(p[0], DESTROY_PAYLOAD_PACKET_ID | UNIT_SPAWN_PACKET_ID))
            .collect();
        data.write_b(events.len() as u8).unwrap();
        for packet in &events {
            if packet[0] == UNIT_SPAWN_PACKET_ID {
                announced += 1;
            }
            data.write_s(packet.len() as i16).unwrap();
            data.extend_from_slice(packet);
        }
        let falling = w
            .game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .any(|body| body.unit.id == 801);
        let destroyed = w.game_state.game_stats.read().enemy_units_destroyed;
        assert_eq!(w.unit_group_order.lock().contains(&801), falling);
        assert_eq!(events.len(), 1 + usize::from(falling || destroyed != 0));
        assert_eq!(events.last().unwrap()[0], DESTROY_PAYLOAD_PACKET_ID);
        data.write_bool(falling).unwrap();
        data.write_i(destroyed as i32).unwrap();
        falls += i32::from(falling);
        kills += destroyed;
        data.write_l(
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .clone()
                .next_long(),
        )
        .unwrap();
    }
    assert_eq!((announced, falls, kills), (28, 16, 12));
    if let Some(dir) = std::env::var_os("OXIDE_DEFEAT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("defeat-cargo.bin"), data).unwrap();
    }
}

mod terrain;
