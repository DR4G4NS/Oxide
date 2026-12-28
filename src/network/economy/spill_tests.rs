use super::erekir_test_world;
use crate::game::content::block_navigation;
use crate::network::buildings::spills::deposit;
use crate::network::codec::Writes;
use crate::network::outbound::NOOP;
use crate::network::units::{parse_wave_rules, serialize_live_rules_json};
use crate::network::world::DynamicWorld;

const POS: i32 = (16 << 16) | 16;
fn sample(data: &mut Vec<u8>, world: &DynamicWorld, first: Option<i16>, liquid: i16, amount: f32) {
    world.puddles.clear();
    world.projectiles.clear();
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    if let Some(other) = first {
        deposit(world, &NOOP, POS, POS, other, 30.0);
    }
    deposit(world, &NOOP, POS, POS - (1 << 16), liquid, amount);
    let puddle = world.puddles.puddles.get(&POS);
    data.write_bool(puddle.is_some()).unwrap();
    if let Some(p) = puddle {
        data.write_s(p.liquid).unwrap();
        for f in [p.amount, p.accepting, p.center.0, p.center.1] {
            data.write_f(f).unwrap();
        }
    }
    data.write_bool(world.puddles.has_fire(POS)).unwrap();
    data.write_i(world.projectiles.len() as i32).unwrap();
    data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
        .unwrap();
}

#[test]
fn liquid_deposits_on_all_floors_and_contact_pairs_match_jar() {
    let mut world = erekir_test_world();
    let index = 16 * world.width as usize + 16;
    let floors: Vec<_> = (0..447).filter(|id| block_navigation(*id).floor).collect();
    assert_eq!(floors.len(), 107);
    let mut data = Vec::new();
    for mode in 0..6 {
        let heat = [0.0, 0.5, 0.65, 2.0, 0.0, 0.0][mode];
        {
            let mut rules = world.wave_rules.write();
            rules
                .set_global_rule("attributes", &serde_json::json!({"heat":heat}))
                .unwrap();
            rules.env = if mode == 4 { 2 } else { 233 };
            rules.fires_enabled = mode != 5;
        }
        for &floor in &floors {
            world.floors[index] = floor;
            data.write_s(floor).unwrap();
            for liquid in 0..11 {
                sample(&mut data, &world, None, liquid, 10.0);
            }
        }
    }
    world.floors[index] = 33;
    world.wave_rules.write().fires_enabled = true;
    for first in 0..11 {
        for other in 0..11 {
            for amount in [0.5, 8.0, 180.0] {
                sample(&mut data, &world, Some(first), other, amount);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_SPILL_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("spills.bin"), data).unwrap();
    }
}

#[test]
fn map_attributes_validate_and_roundtrip_after_operator_edits() {
    let mut rules = parse_wave_rules(r#"{"attributes":{"heat":0.75,"spores":1.0,"water":-0.3}}"#);
    assert_eq!(rules.attribute("heat"), 0.75);
    assert_eq!(rules.attribute("water"), -0.3);
    let edits = serde_json::json!({"heat":0.4,"spores":0.2,"water":0.25,"oil":0.5,"light":-0.8,"steam":1.0,"sand":0.5});
    rules.set_global_rule("attributes", &edits).unwrap();
    let raw = serialize_live_rules_json("{}", &rules);
    assert_eq!(parse_wave_rules(&raw).attributes, rules.attributes);
    for invalid in [
        serde_json::json!({"water":"hot"}),
        serde_json::json!({"unknown":4}),
        serde_json::json!([0]),
    ] {
        assert!(rules.set_global_rule("attributes", &invalid).is_err());
        assert_eq!(rules.attributes.len(), 7);
    }
}

#[test]
fn neoplasm_converts_water_puddles_and_building_liquid_over_480_ticks() {
    use crate::network::buildings::spills::tick;
    use crate::network::world::DynamicTile;
    let mut data = vec![];
    for mode in 0..6 {
        let mut world = erekir_test_world();
        world.floors.fill(33);
        let tank = if mode == 1 { POS + 1 } else { POS };
        world.wave_rules.write().fires_enabled = mode != 5;
        if matches!(mode, 0 | 1 | 4 | 5) {
            world.tiles.insert(
                tank,
                DynamicTile {
                    position: tank,
                    block: 289,
                    team: 1,
                    health: crate::game::content::block_health(289),
                    stored_liquid: 0,
                    liquid_amount: 100.0,
                    ..Default::default()
                },
            );
        }
        deposit(&world, &NOOP, POS, POS, 4, 15.0);
        if mode >= 2 {
            let east = POS + (1 << 16);
            deposit(
                &world,
                &NOOP,
                east,
                east,
                0,
                if mode == 2 { 20.0 } else { 45.0 },
            );
        }
        for step in 1..=480 {
            tick(&world, &NOOP, 1.0);
            if step == 360 {
                if let Some(t) = world.tiles.get(&tank).map(|t| t.clone()) {
                    let frame = crate::network::wire::encode_block_snapshot(
                        &world,
                        &t,
                        &Default::default(),
                    )
                    .unwrap()
                    .unwrap();
                    let packet = crate::network::codec::read_tcp_packet(frame.as_slice()).unwrap();
                    assert_eq!(&packet[5..9], &tank.to_be_bytes());
                    assert_eq!(&packet[9..11], &289i16.to_be_bytes());
                    data.write_i((packet.len() - 11) as i32).unwrap();
                    data.extend_from_slice(&packet[11..]);
                    if mode != 5 {
                        assert!(crate::network::buildings::health::take_updates(&world)
                            .contains(&(tank, t.health)));
                    }
                }
            }
            let target = world.tiles.get(&tank);
            data.write_f(target.as_ref().map_or(-1.0, |t| t.liquid_amount))
                .unwrap();
            data.write_f(target.as_ref().map_or(-1.0, |t| t.health))
                .unwrap();
            drop(target);
            let mut pools: Vec<_> = world
                .puddles
                .puddles
                .iter()
                .map(|p| (*p.key(), p.value().clone()))
                .collect();
            pools.sort_unstable_by_key(|(pos, _)| *pos);
            data.write_i(pools.len() as i32).unwrap();
            for (pos, p) in pools {
                data.write_i(pos).unwrap();
                data.write_s(p.liquid).unwrap();
                for f in [p.amount, p.accepting, p.center.0, p.center.1] {
                    data.write_f(f).unwrap();
                }
            }
        }
        if mode == 5 {
            assert_eq!(world.tiles.get(&tank).unwrap().liquid_amount, 100.0);
        } else if let Some(t) = world.tiles.get(&tank) {
            assert!(t.liquid_amount < 100.0);
            assert!(t.health < crate::game::content::block_health(289));
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_SPILL_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cells.bin"), data).unwrap();
    }
}
