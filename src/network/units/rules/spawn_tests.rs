use super::*;
use crate::network::codec::Writes;
use serde_json::json;

#[test]
fn global_rule_arrays_are_validated_before_modifying_waves_or_objectives() {
    let mut rules = parse_wave_rules("{waves:true,spawns:[{type:dagger}]}");
    let graph = json!([
        {"class":"Flag","parents":[],"flag":"go"},
        {"class":"Timer","parents":[0],"duration":120.,"flagsAdded":["done"]}
    ]);
    rules.set_global_rule("objectives", &graph).unwrap();
    rules
        .set_global_rule("objectiveFlags", &json!({"values":["prepared"]}))
        .unwrap();
    let before = rules.clone();
    for (key, v) in [
        ("spawns", json!([{"type":"mace"},{"type":"no-unit"}])),
        ("spawns", json!([{"amount":0.25}])),
        ("spawns", json!([{"team":256}])),
        ("spawns", json!([{"shields":1e90}])),
        ("spawns", json!([{"effect":"invalid"}])),
        ("spawns", json!([{"items":{"item":"water","amount":1}}])),
        ("spawns", json!([{"payloads":["invalid"]}])),
        ("objectives", json!([{"class":"Flag","parents":[2]}])),
        ("objectives", json!([{"class":"Timer","duration":"bad"}])),
        ("objectives", json!([{"class":"Unknown"}])),
        ("objectives", json!([{"class":"Item","item":"unknown"}])),
        ("objectiveFlags", json!({"values":["new",5]})),
    ] {
        assert!(rules.set_global_rule(key, &v).is_err(), "{key} {v}");
        assert_eq!(rules, before);
    }
    let reloaded = parse_wave_rules(&serialize_live_rules_json("{}", &rules));
    assert_eq!(reloaded.objectives, rules.objectives);
    assert_eq!(reloaded.objective_flags, rules.objective_flags);
}

#[test]
fn stock_and_edited_wave_groups_match_counts_shields_and_rejoin() {
    let mut data = Vec::new();
    let mut stats = [0_u64; 5];
    let cases=[
        json!(null),
        json!([]),
        json!([{"type":"dagger","begin":2,"end":41,"spacing":3,"max":8,"amount":3,
            "scaling":1.25,"shields":15.,"shieldScaling":0.75,"effect":"burning","team":4},
            {"type":"flare","amount":5,"spawn":655398,"effect":"overdrive","items":{"item":"copper","amount":6}}]),
        json!([{"type":"mega","payloads":["flare","dagger"],"team":3,"effect":8,"items":{"item":"pyratite","amount":7}},
            {"type":"quad","payloads":["nova","crawler","mono"],"spawn":81991,"effect":"sapped"}]),
        json!([{"type":"draug","shields":-10.,"shieldScaling":1.},
            {"type":"phantom","shields":42.,"shieldScaling":-2.},
            {"type":"wraith","begin":18,"end":18,"effect":"none"},{"amount":0}]),
        json!([{"spacing":0,"scaling":0.,"amount":1},{"scaling":0.,"amount":0,"max":7},
            {"spacing":5,"scaling":-2.,"amount":10},{"type":"mace","scaling":0.000001,"begin":5}]),
        json!([{"type":"pulsar","spacing":2,"scaling":0.1,"max":10},
            {"type":"horizon","begin":44,"end":138,"amount":12,"max":0},
            {"type":"fortress","amount":3,"max":12,"spacing":12,"shields":55.5,"shieldScaling":0.125}]),
        json!([{"type":"dagger","begin":-5,"end":5,"spacing":2,"scaling":2.,"shieldScaling":0.5},
            {"type":"nova","begin":-12,"end":-1},
            {"type":"flare","begin":-1,"max":12,"scaling":1.,"shieldScaling":1.}]),
        serde_json::Value::Array((1..=crate::game::status::STATUS_DYNAMIC).map(|id|
            json!({"type":"dagger","begin":id,"spacing":id,"effect":crate::game::status::status_name(id)})).collect()),
    ];
    let map = r#"{"spawns":[{"type":"reign","amount":4}],"customHint":"keep"}"#;
    for rows in cases {
        let mut rules = parse_wave_rules(map);
        if rows.is_null() {
            rules = parse_wave_rules("{spawns:[]}");
            rules.apply_map_spawns();
            assert_eq!(rules.spawn_groups.len(), 28);
        } else {
            rules.set_global_rule("spawns", &rows).unwrap();
        }
        let live = serialize_live_rules_json(map, &rules);
        assert!(live.contains("customHint"));
        let restored = parse_wave_rules(&live);
        assert_eq!(restored.spawn_groups, rules.spawn_groups);
        assert!(!restored.is_default());
        data.write_typeio_string(Some(&rows.to_string())).unwrap();
        data.write_typeio_string(Some(&live)).unwrap();
        data.write_s(rules.spawn_groups.len() as i16).unwrap();
        stats[0] += 1;
        stats[1] += rules.spawn_groups.len() as u64;
        for wave in (0..720).chain([999, 2147, 2148, 100_000, 1_000_000, i32::MAX as u32]) {
            let groups = map_wave_spawns(wave, &rules);
            if rows.is_null() {
                assert_eq!(groups.len(), initial_official_wave_groups(wave).len());
            }
            stats[2] += 1;
            data.write_s(groups.len() as i16).unwrap();
            for g in groups {
                data.write_s(g.spec.unit_type).unwrap();
                data.write_i(g.amount as i32).unwrap();
                data.write_f(g.shield).unwrap();
                data.write_s(g.status_effect).unwrap();
                data.write_i(g.spawn).unwrap();
                data.write_s(g.team.map_or(-1, i16::from)).unwrap();
                let (item, amount) = g.items.first().copied().unwrap_or((-1, 0));
                data.write_s(item).unwrap();
                data.write_i(amount).unwrap();
                data.write_s(g.payloads.len() as i16).unwrap();
                for kind in g.payloads {
                    data.write_s(kind).unwrap();
                }
                stats[3] += 1;
                stats[4] += u64::from(g.amount);
            }
        }
    }
    assert_eq!(stats, [9, 68, 6534, 12621, 133875]);
    if let Some(dir) = std::env::var_os("OXIDE_SPAWN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("spawns.bin"), data).unwrap();
    }
}
