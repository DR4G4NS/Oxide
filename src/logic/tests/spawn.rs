//! Run the typed world-processor instruction and capture its network side
//! effects separately from periodic unit synchronization.
use super::*;
use crate::{
    game::unit_types::UNIT_NAMES,
    network::{codec::Writes, protocol::SPAWN_EFFECT_PACKET_ID},
};

fn attempt(kind: i16, name: &str, mode: i32, data: &mut Vec<u8>) -> (usize, usize) {
    let world = logic_test_world("logic-spawn");
    let seed = 7000 + i32::from(kind) * 13 + mode;
    let team = [
        "@sharded", "@crux", "0", "255", "@sharded", "@crux", "@crux", "6", "1", "1", "-1",
        "@sharded",
    ][mode as usize];
    let kind_ref = if mode % 2 == 0 {
        format!("@{name}")
    } else {
        "kind".to_string()
    };
    let effect = mode % 3 != 1;
    let privileged = mode != 11;
    let code =
        format!("set result 91\nspawn {kind_ref} 14.5 18.53125 182.75 {team} result {effect}");
    let mut rules = world.wave_rules.write();
    rules.unit_cap_variable = false;
    rules.unit_cap = if (4..=7).contains(&mode) { 0 } else { 10 };
    rules.disable_unit_cap = false;
    rules.pvp = mode == 6;
    if mode == 8 {
        rules.banned_units = vec![kind];
    }
    rules.unit_whitelist = mode == 9;
    drop(rules);
    data.write_s(kind).unwrap();
    data.write_i(mode).unwrap();
    data.write_i(seed).unwrap();
    data.write_utf(&code).unwrap();
    let out = crate::network::outbound::capture::CapturedPackets::default();
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &out,
    };
    let program = compile_for(
        &code,
        privileged,
        false,
        world.game_state.simulation_version,
    )
    .0
    .unwrap();
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = privileged;
    if let Some(input) = state.program.var_index("kind") {
        state.vars[input] = LVar::new_obj("kind", LObject::UnitType(kind));
    }
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(i64::from(seed));
    state.run_tick(Some(&view), 2);
    let result = &state.vars[state.program.var_index("result").unwrap()];
    let live = world.active_unit_ids();
    let created = live.len();
    assert!(created <= 1);
    data.write_bool(created == 1).unwrap();
    if let Some(id) = live.first() {
        let unit = world.enemies.get(id).unwrap();
        assert_eq!(result.objval, LObject::Unit(*id));
        assert_eq!(unit.unit_type, kind);
        data.write_b(unit.team).unwrap();
        data.write_b(unit.entity_class).unwrap();
        for value in [
            unit.x,
            unit.y,
            unit.rotation,
            unit.health,
            unit.shield,
            unit.elevation,
        ] {
            data.write_f(value).unwrap();
        }
        for status in [
            crate::game::status::STATUS_UNMOVING,
            crate::game::status::STATUS_INVINCIBLE,
        ] {
            data.write_f(
                unit.statuses
                    .iter()
                    .find(|v| v.effect == status)
                    .map_or(0., |v| v.time),
            )
            .unwrap();
        }
    } else {
        assert_eq!(result.num(), 91.);
    }
    data.write_f(world.game_state.extras.destruction.lock().rand.next_float())
        .unwrap();
    let packets = out.0.into_inner();
    assert_eq!(packets.len(), usize::from(created > 0 && effect));
    data.write_b(packets.len() as u8).unwrap();
    for packet in &packets {
        data.write_s(packet.len() as i16).unwrap();
        data.extend(packet);
    }
    let effects = packets
        .iter()
        .filter(|p| p[0] == SPAWN_EFFECT_PACKET_ID)
        .count();
    assert_eq!(effects, usize::from(created > 0 && effect));
    (created, effects)
}

#[test]
fn world_processor_spawn_checks_the_cap_result_effects_and_packet_order_for_every_type() {
    let mut data = vec![];
    let (mut bodies, mut effects) = (0, 0);
    for &(id, name) in UNIT_NAMES {
        for mode in 0..12 {
            let (made, fx) = attempt(id, name, mode, &mut data);
            bodies += made;
            effects += fx;
        }
    }
    assert_eq!((bodies, effects), (434, 292));
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_SPAWNS") {
        std::fs::write(std::path::Path::new(&dir).join("spawns.bin"), data).unwrap();
    }
}
