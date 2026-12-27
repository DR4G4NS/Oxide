use super::*;
use crate::game::content::block_stats;
use crate::network::world::{DynamicTile, EnemyUnit};
use std::fmt::Write;

fn encoded(value: SensorValue) -> String {
    match value {
        SensorValue::Num(n) => format!("number {n}"),
        SensorValue::Obj(obj) => match obj {
            LObject::Null => "null".to_owned(),
            LObject::Item(id) => format!("item {id}"),
            LObject::Block(id) => format!("block {id}"),
            LObject::UnitType(id) => format!("unit {id}"),
            LObject::Status(id) => format!("status {id}"),
            LObject::Weather(id) => format!("weather {id}"),
            LObject::Liquid(id) => format!("liquid {id}"),
            LObject::Team(id) => format!("team {id}"),
            LObject::Unit(_) => "self".to_owned(),
            LObject::Building(pos) => format!("building {pos}"),
            LObject::Str(s) => format!("string {s}"),
            LObject::Bullet(id) => format!("bullet {id}"),
            LObject::Query(seq) => format!("sequence {}", seq.len()),
        },
    }
}

#[test]
fn logic_sensor_values_match_initialized_entities_and_content() {
    let mut world = logic_test_world("sensors");
    let position = (14 << 16) | 14;
    world.core_position = position;
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let mut data = String::new();
    let mut cases = 0;
    let mut check = |kind: &str, id: i16, object: LObject, access: &str| {
        let var = LVar::new_obj("", object);
        for name in access.split_ascii_whitespace() {
            let value = match name {
                "copper" => view.content_sensor(&var.objval, &LObject::Item(0)),
                "lead" => view.content_sensor(&var.objval, &LObject::Item(1)),
                "water" => view.content_sensor(&var.objval, &LObject::Liquid(0)),
                _ => view.sensor(&var, LAccess::parse(name).unwrap()),
            };
            writeln!(data, "{kind}\t{id}\t{name}\t{}", encoded(value)).unwrap();
            cases += 1;
        }
    };
    for id in 0..crate::game::unit_types::UNIT_COUNT as i16 {
        let unit = EnemyUnit {
            id: 4000,
            unit_type: id,
            team: 1,
            x: 82.0,
            y: 132.0,
            velocity_x: 1.5,
            velocity_y: -2.75,
            health: 75.0,
            shield: 25.5,
            rotation: 112.5,
            flag: 987.125,
            elevation: 0.25,
            items: vec![(1, 3)],
            status_effect: -1,
            ..Default::default()
        };
        world.enemies.insert(unit.id, unit);
        world.weapon_aims.insert((false, 4000), (26.5, 35.0));
        check("entity",id,LObject::Unit(4000),
            "x y health maxHealth team dead range size totalItems itemCapacity flag shield armor rotation flying boosting speed type velocityX velocityY shootX shootY shooting mining mineX mineY buildX buildY controlled controller payloadCount totalPayload payloadCapacity payloadType firstItem id name selectedRotation building breaking copper lead");
        check(
            "unit",
            id,
            LObject::UnitType(id),
            "id name health maxHealth armor size range flying speed itemCapacity payloadCapacity",
        );
    }
    for id in 0..447 {
        check("block",id,LObject::Block(id),
            "id name health maxHealth armor size solid itemCapacity liquidCapacity powerCapacity copper lead");
        let stats = block_stats(id);
        if stats.has_building {
            let mut tile = DynamicTile {
                block: id,
                health: crate::game::content::block_health(id),
                position,
                team: 1,
                rotation: 0,
                ..Default::default()
            };
            if stats.items > 0 {
                tile.inventory = vec![(1, 2), (0, 1)];
            }
            if stats.liquids > 0.0 {
                tile.stored_liquid = 0;
                tile.liquid_amount = 1.25;
            }
            if crate::network::core_inventory::core_block_capacity(id) > 0 {
                *crate::network::economy::items_for_team_mut(&world, 1) = vec![1, 2];
            }
            world.tiles.insert(position, tile);
            check("building",id,LObject::Building(position),
                "x y team type size enabled armor range solid maxHealth health itemCapacity liquidCapacity powerCapacity timescale totalItems totalLiquids firstItem copper lead water");
        }
    }
    for id in 0..22 {
        check("item", id, LObject::Item(id), "id name");
    }
    for id in 0..11 {
        check("liquid", id, LObject::Liquid(id), "id name");
    }
    for id in 0..=255 {
        check("team", id, LObject::Team(id as u8), "id name");
    }
    assert_eq!(
        cases,
        70 * (42 + 11) + 447 * 12 + 282 * 21 + 2 * (22 + 11 + 256)
    );
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("logic-sensors.tsv"), data).unwrap();
    }
}

#[test]
fn logic_sensors_keep_objects_runtime_items_and_single_stack_capacity() {
    let world = logic_test_world("processor");
    world.enemies.insert(
        700,
        EnemyUnit {
            id: 700,
            team: 1,
            health: 120.0,
            unit_type: 0,
            x: 80.0,
            items: vec![(0, 2)],
            ..Default::default()
        },
    );
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let program = compile(
        "ubind @dagger
sensor it @unit @firstItem
sensor n @unit it
sensor m @unit @lead
sensor kind @unit @type
sensor size kind @size
print it
print n
print @unit
end",
    )
    .unwrap();
    let mut state = ExecutorState::new(program, vec![]);
    state.run_tick(Some(&view), 10);
    assert_eq!(state.text_buffer, "copper2dagger");
    assert_eq!(var_num(&state, "size"), 1.0);
    let v = &state.vars[state.program.var_index("m").unwrap()];
    assert!(v.isobj && v.objval == LObject::Null);
    let target = LVar::new_obj("", LObject::Unit(700));
    view.set_prop(&SetPropKey::Item(1), &target, &LVar::new_num("", 999.0));
    assert_eq!(
        world.enemies.get(&700).unwrap().items,
        vec![(
            1,
            crate::game::unit_types::unit_stats(0)
                .unwrap()
                .item_capacity
        )]
    );
    for (key, value) in [
        (LAccess::X, 7.5),
        (LAccess::Y, 9.5),
        (LAccess::VelocityX, 15.0),
        (LAccess::VelocityY, -22.5),
    ] {
        view.set_prop(&SetPropKey::Access(key), &target, &LVar::new_num("", value));
        assert_eq!(view.sensor(&target, key), SensorValue::Num(value));
    }
}
