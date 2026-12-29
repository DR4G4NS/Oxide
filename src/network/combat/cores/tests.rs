mod stock;
use super::*;
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    logic::{LAccess, LObject, LVar, SetPropKey, WorldView},
    network::{
        codec::Writes,
        combat::{
            advance_destruction,
            checkpoint::replay::interrupt,
            damage::damage_projectile_target,
            secondary::{Owner, Shot},
            tests::test_world,
        },
        economy::inventory::items_for_owner_mut,
        outbound::NOOP,
        protocol::{BUILD_DESTROYED_PACKET_ID, SET_TILE_PACKET_ID},
        wire::persistence::tile_tests::restarted,
        world::core_team_at_position,
    },
    state::weapons::ProjectileHit,
};
use std::cell::RefCell;

const POS: i32 = (10 << 16) | 10;
const OTHER: i32 = (29 << 16) | 29;
const LETHAL: f32 = 100_000.;

#[derive(Default)]
struct Messages(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Messages {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().push(frame);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn set_zero(world: &DynamicWorld, out: &Messages, pos: i32) {
    let view = WorldView {
        world,
        processor_pos: 0,
        out,
    };
    view.set_prop(
        &SetPropKey::Access(LAccess::Health),
        &LVar::new_obj("target", LObject::Building(pos)),
        &LVar::new_num("destroy", 0.),
    );
}

fn bullet(world: &DynamicWorld, out: &Messages) {
    let kind = 30;
    let shot = Shot {
        owner: Owner::team(1),
        kind,
        at: (80., 80.),
        angle: 0.,
        speed: 1.,
        life: 1.,
        damage: Some(125.),
    }
    .projectile(
        crate::game::bullet_catalog::bullet_stats(kind).unwrap(),
        1.,
        (80., 80.),
    );
    assert!(damage_projectile_target(
        world,
        out,
        ProjectileHit::Core(2, POS),
        &shot
    ));
}

fn sample(world: &DynamicWorld, out: &Messages, trace: &mut Vec<u8>, totals: &mut [usize; 3]) {
    totals[0] += 1;
    let owner = core_team_at_position(world, POS);
    trace.write_s(owner.map_or(-1, i16::from)).unwrap();
    if let Some(team) = owner {
        let tile = world.tiles.get(&POS).unwrap().clone();
        let cores = team_core_snapshot(world, team);
        let core = cores.iter().find(|c| c.position == POS).unwrap();
        assert_eq!(
            (tile.team, tile.block, tile.health),
            (team, core.block, core.health)
        );
        if team == 1 && cores[0].position == POS {
            assert_eq!(*world.game_state.core_health.read(), core.health);
        }
        trace.write_s(core.block).unwrap();
        trace.write_f(core.health).unwrap();
        let q = world.game_state.extras.destruction.lock();
        let hit = q.core_hits.get(&POS);
        trace
            .write_b(if let Some(CoreAttacker::Team(source)) = hit {
                *source
            } else {
                0
            })
            .unwrap();
        trace
            .write_bool(hit == Some(&CoreAttacker::Captured))
            .unwrap();
    }
    for team in [0, 1, 2, 5] {
        let list = team_core_snapshot(world, team);
        trace.write_b(list.len() as u8).unwrap();
        if !list.is_empty() {
            for c in &list {
                trace.write_i(c.position).unwrap();
            }
            trace
                .write_i(items_for_owner(&world.game_state, team)[0])
                .unwrap();
        }
    }
    trace
        .write_s(crate::network::combat::overlay_at_tile(world, 10, 10))
        .unwrap();
    let markers = world.enemy_spawns.read();
    trace.write_b(markers.len() as u8).unwrap();
    for &(x, y) in markers.iter() {
        trace.write_i((i32::from(x) << 16) | i32::from(y)).unwrap();
    }
    let packets = out.0.take();
    trace.write_b(packets.len() as u8).unwrap();
    for frame in packets {
        match frame[2] {
            BUILD_DESTROYED_PACKET_ID => totals[1] += 1,
            SET_TILE_PACKET_ID => totals[2] += 1,
            id => panic!("unexpected core packet {id}"),
        }
        trace.extend(frame);
    }
}

fn record(block: i16, mode: u8, trace: &mut Vec<u8>, totals: &mut [usize; 3]) {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    *w.game_state.core_health.write() = 0.;
    let out = Messages::default();
    let capture = !matches!(mode, 3..=7);
    let planet = match mode {
        4 | 6 | 7 => "serpulo-170",
        5 => "erekir-36",
        _ => "",
    };
    let extra = match mode {
        7 | 9 => 2,
        8 => 1,
        _ => 0,
    };
    {
        let mut r = w.wave_rules.write();
        r.core_capture = capture && mode != 13;
        r.damage_explosions = false;
        r.can_game_over = false;
        r.core_destroy_clear = false;
        r.details.sector = (!planet.is_empty()).then(|| planet.to_string());
        r.block_health_multiplier = if mode == 12 { 2.5 } else { 1. };
    }
    trace.write_s(block).unwrap();
    trace.write_b(mode).unwrap();
    trace.write_utf(planet).unwrap();
    trace.write_b(extra).unwrap();
    set_network_block(&w, POS, block, 2);
    if mode == 6 {
        terrain::overlay(&w, OTHER, 1);
    }
    if extra != 0 {
        set_network_block(&w, OTHER, block, extra);
        items_for_owner_mut(&w, extra)[0] = 137;
    }
    items_for_owner_mut(&w, 2)[0] = 207;
    sample(&w, &out, trace, totals);
    if mode == 15 {
        bullet(&w, &out);
    } else if mode != 2 {
        assert!(!strike(&w, &out, 2, POS, Some(1), 125.));
    }
    sample(&w, &out, trace, totals);
    if mode == 13 {
        w.wave_rules.write().core_capture = true;
    }
    if mode != 2 {
        let source = if mode == 14 { 5 } else { 2 };
        assert!(!strike(&w, &out, 2, POS, Some(source), 10.));
    }
    interrupt(&w);
    sample(&w, &out, trace, totals);
    match mode {
        1 | 13 | 14 | 15 => assert!(environmental(&w, &out, POS, LETHAL)),
        2 | 10 => set_zero(&w, &out, POS),
        12 => assert!(strike(&w, &out, 2, POS, None, LETHAL)),
        _ => assert!(strike(&w, &out, 2, POS, Some(1), LETHAL)),
    }
    assert_eq!(
        core_team_at_position(&w, POS),
        capture.then_some(match mode {
            2 => 0,
            14 => 5,
            _ => 1,
        })
    );
    interrupt(&w);
    sample(&w, &out, trace, totals);
    if capture {
        let owner = core_team_at_position(&w, POS).unwrap();
        assert!(!strike(&w, &out, owner, POS, Some(2), LETHAL));
        if mode == 11 {
            assert!(bare(&w, &out, owner, POS, LETHAL));
        }
    }
    sample(&w, &out, trace, totals);
    advance_destruction(&w, &out, 1.);
    sample(&w, &out, trace, totals);
    if capture {
        let owner = core_team_at_position(&w, POS).unwrap();
        assert!(!strike(&w, &out, owner, POS, Some(2), 50.));
        sample(&w, &out, trace, totals);
        assert!(strike(&w, &out, owner, POS, Some(2), LETHAL));
        sample(&w, &out, trace, totals);
        advance_destruction(&w, &out, 1.);
        sample(&w, &out, trace, totals);
        assert_eq!(core_team_at_position(&w, POS), Some(2));
    }
}

#[test]
fn captured_cores_transfer_on_destruction_and_publish_at_the_next_clock_update() {
    let mut trace = Vec::new();
    let mut totals = [0; 3];
    for block in 339..=344 {
        for mode in 0..16 {
            record(block, mode, &mut trace, &mut totals);
        }
    }
    assert_eq!(totals, [774, 168, 138]);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("capture.bin"), trace).unwrap();
    }
}

#[test]
fn json_keeps_the_attacker_and_delayed_packet_while_msav_keeps_only_the_current_building() {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    w.wave_rules.write().core_capture = true;
    w.wave_rules.write().can_game_over = false;
    set_network_block(&w, POS, 339, 2);
    let source = save_msav_world(&w).unwrap();
    let world = load_msav_world(&source, "captured").unwrap();
    world.wave_rules.write().core_capture = true;
    world.wave_rules.write().can_game_over = false;
    assert!(!strike(&world, &NOOP, 2, POS, Some(5), 25.));
    let first = restarted(&world, "attacker", &source);
    let out = Messages::default();
    set_zero(&first, &out, POS);
    assert_eq!(core_team_at_position(&first, POS), Some(5));
    assert_eq!(out.0.take().len(), 1);
    let second = restarted(&first, "captured", &source);
    assert!(!strike(&second, &out, 5, POS, Some(2), LETHAL));
    assert!(out.0.borrow().is_empty());
    let captured = save_msav_world(&second).unwrap();
    let cold = load_msav_world(&captured, "retaken").unwrap();
    assert_eq!(core_team_at_position(&cold, POS), Some(5));
    assert!(strike(&cold, &NOOP, 5, POS, Some(2), LETHAL));
    for _ in 0..2 {
        advance_destruction(&second, &out, 1.);
    }
    let messages = out.0.take();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0][2], SET_TILE_PACKET_ID);
    assert!(strike(&second, &out, 5, POS, Some(2), LETHAL));
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("captured.msav"),
            captured,
        )
        .unwrap();
    }
}
