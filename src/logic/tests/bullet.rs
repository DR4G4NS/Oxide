use super::*;
use crate::game::{
    block_names::block_name_from_id, bullet_catalog::bullet_stats, mounts::weapon_mounts,
    turrets::ORDNANCE,
};
use crate::logic::ops::{item_name_from_id, liquid_name_from_id, unit_name_from_id};
use crate::network::{
    codec::Writes,
    outbound::NOOP,
    world::{DynamicTile, DynamicWorld},
};

const WALL: i32 = (1 << 16) | 1;
const PROPERTIES: [&str; 19] = [
    "health",
    "maxHealth",
    "rotation",
    "x",
    "y",
    "velocityX",
    "velocityY",
    "dead",
    "team",
    "range",
    "shootX",
    "shootY",
    "speed",
    "size",
    "color",
    "bulletLifetime",
    "bulletTime",
    "shield",
    "copper",
];

pub(super) fn execute(
    world: &DynamicWorld,
    code: &str,
    privileged: bool,
    owner: LObject,
) -> ExecutorState {
    let (program, diagnostics) = compile_report(code);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let program = program.unwrap();
    let count = program.instructions.len();
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = privileged;
    if let Some(slot) = state.program.var_index("shooter") {
        state.vars[slot] = LVar::new_obj("shooter", owner);
    }
    state.run_tick(
        Some(&WorldView {
            world,
            processor_pos: 0,
            out: &NOOP,
        }),
        count,
    );
    state
}

fn value<'a>(state: &'a ExecutorState, name: &str) -> &'a LVar {
    &state.vars[state.program.var_index(name).unwrap()]
}

fn observe(code: &mut String, phase: i32) {
    for (i, key) in PROPERTIES.iter().enumerate() {
        code.push_str(&format!("\nsensor s{phase}_{i} result @{key}"));
    }
}

fn catalogue() -> Vec<(String, String, i16, bool)> {
    let mut entries = vec![];
    for kind in 0..70 {
        let name = unit_name_from_id(kind).unwrap();
        for weapon in weapon_mounts(kind) {
            entries.push((
                format!("@{name}"),
                weapon.index.to_string(),
                weapon.bullet,
                weapon.kills_owner,
            ));
        }
    }
    for a in ORDNANCE {
        let block = block_name_from_id(a.block).unwrap();
        let key = if a.item >= 0 {
            format!("@{}", item_name_from_id(a.item).unwrap())
        } else if a.liquid >= 0 {
            format!("@{}", liquid_name_from_id(a.liquid).unwrap())
        } else {
            "null".to_owned()
        };
        entries.push((format!("@{block}"), key, a.bullet, false));
    }
    entries
}

#[test]
fn world_processor_rounds_resolve_every_mount_and_turret_ammunition() {
    let entries = catalogue();
    assert_eq!(entries.len(), 216);
    let mut data = vec![];
    let mut rounds = 0;
    let mut missiles = 0;
    let mut sensors = 0;
    for (from, selector, kind, kills) in entries {
        for pass in 0..3 {
            let world = logic_test_world("logic-round");
            let (owner, parameters) = match pass {
                0 => (LObject::Null, "45 null shooter -1 1 1 -1 -1"),
                1 => {
                    ubind_insert_unit(&world, 800, 2, 0, 0.);
                    let mut unit = world.enemies.get_mut(&800).unwrap();
                    unit.velocity_x = 1.25;
                    unit.velocity_y = -0.75;
                    (
                        LObject::Unit(800),
                        "-35.5 null shooter 13.25 0.875 1.5 30 29.25",
                    )
                }
                _ => {
                    world.tiles.insert(
                        WALL,
                        DynamicTile {
                            block: 216,
                            team: 1,
                            position: WALL,
                            health: 320.,
                            ..Default::default()
                        },
                    );
                    (
                        LObject::Building(WALL),
                        "312.75 @crux shooter 0 1.375 0.75 15.5 14.5",
                    )
                }
            };
            world.wave_rules.write().block_damage_multiplier = 0.625;
            world.wave_rules.write().unit_damage_multiplier = 1.25;
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(9141);
            let mut code=format!("set result 88\nset ty {from}\nset key {selector}\nbullet result ty key 16 16 {parameters}\nprint result");
            let missile = bullet_stats(kind).unwrap().spawn_unit >= 0;
            if !missile {
                observe(&mut code, 0);
                code.push_str("\nsetprop @x result 4.75\nsetprop @y result 23.625\nsetprop @velocityX result 1.25\nsetprop @velocityY result -8.5\nsetprop @health result 321.125\nsetprop @rotation result 372.25\nsetprop @team result @sharded\nsetprop @bulletLifetime result 70.5\nsetprop @bulletTime result 9.25");
                observe(&mut code, 1);
                code.push_str("\nsetprop @speed result 3.25\nsetprop @team result 258\nsetprop @health result @lead");
                observe(&mut code, 2);
            }
            let state = execute(&world, &code, true, owner);
            let result = value(&state, "result");
            assert!(
                result.isobj,
                "missing {from} {selector} {pass} bullet={kind}"
            );
            data.write_utf(&code).unwrap();
            data.write_b(pass).unwrap();
            data.write_s(kind).unwrap();
            data.write_bool(missile).unwrap();
            if missile {
                assert_eq!(result.objval, LObject::Null);
                assert_eq!(state.text_buffer, "null");
                assert!(world
                    .enemies
                    .iter()
                    .any(|u| u.unit_type == bullet_stats(kind).unwrap().spawn_unit));
                missiles += 1;
            } else {
                let LObject::Bullet(id) = result.objval else {
                    panic!("no bullet {kind}")
                };
                assert_eq!(world.projectiles.get(&id).unwrap().bullet_id, kind);
                assert_eq!(state.text_buffer, "[object]");
                for phase in 0..3 {
                    for i in 0..PROPERTIES.len() {
                        let v = value(&state, &format!("s{phase}_{i}"));
                        if v.isobj {
                            assert_eq!(v.objval, LObject::Null);
                        }
                        data.write_bool(v.isobj).unwrap();
                        data.write_l(v.num().to_bits() as i64).unwrap();
                        sensors += 1;
                    }
                }
                rounds += 1;
            }
            if pass == 1 && kills {
                assert!(world.enemies.get(&800).is_none_or(|u| u.health <= 0.));
            }
        }
    }
    assert_eq!((rounds, missiles, sensors), (627, 21, 35739));
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("logic-rounds.bin"), data).unwrap();
    }
}

#[test]
fn invalid_ammunition_and_unprivileged_shots_do_not_change_the_destination() {
    let world = logic_test_world("blocked");
    for ammo in [
        "@duo 0",
        "@duo @water",
        "@wave @lead",
        "@dagger -1",
        "@dagger 2",
        "@copper-wall 0",
        "@lead 1",
        "null 0",
        "\"dagger\" 0",
    ] {
        let state = execute(
            &world,
            &format!("set kept 77\nbullet kept {ammo} 16 16 0 1"),
            true,
            LObject::Null,
        );
        assert_eq!(var_num(&state, "kept"), 77., "{ammo}");
    }
    let state = execute(
        &world,
        "set kept 77\nbullet kept @dagger 0 12 13 90 @crux",
        false,
        LObject::Null,
    );
    assert_eq!(var_num(&state, "kept"), 77.);
    assert!(world.projectiles.is_empty());
}

#[test]
fn processor_bullets_can_own_another_round_and_expire_in_the_live_simulation() {
    let world = logic_test_world("logic-movement");
    let state=execute(&world,"bullet a @dagger 0 10 16 0 @crux null 12 1 1\nbullet b @duo @copper 11 12 180 null a\nsensor team b @team\nsetprop @bulletLifetime a 3\nsetprop @bulletTime a 1",true,LObject::Null);
    assert_eq!(var_num(&state, "team"), 2.);
    let a = value(&state, "a").clone();
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &NOOP,
    };
    assert_eq!(view.sensor(&a, LAccess::Dead), SensorValue::Num(0.));
    for _ in 0..2 {
        crate::network::combat::simulate_projectiles(&world, &NOOP, 1.);
    }
    assert_eq!(view.sensor(&a, LAccess::Dead), SensorValue::Num(1.));
    assert_eq!(world.projectiles.len(), 1);
}
