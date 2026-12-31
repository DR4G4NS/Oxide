use super::*;
use crate::network::{
    buildings::data::{read_memory, write_memory, Object},
    codec::Writes,
    world::{DynamicTile, PersistedWorldCompat},
};

const CELL: i32 = (14 << 16) | 14;
const TEXT: &str = "á\0😀+";

fn write_value(out: &mut Vec<u8>, value: &LVar) {
    if value.isobj {
        out.extend_from_slice(Object::encode(&value.objval).unwrap().bytes());
    } else {
        out.write_b(11).unwrap();
        out.write_l(value.numval.to_bits() as i64).unwrap();
    }
}

fn sample(tick: i32) -> LVar {
    LVar::new_obj(
        "",
        match tick % 10 {
            0 => LObject::Str(TEXT.into()),
            1 => LObject::Team(2),
            2 => LObject::Building(CELL),
            3 => LObject::Unit(890),
            4 => LObject::UnitType(0),
            5 => LObject::Liquid(0),
            6 => LObject::Item(1),
            7 => LObject::Block(259),
            8 => LObject::Null,
            _ => return LVar::new_num("", f64::from(tick) * -1.25),
        },
    )
}

#[test]
fn typed_memory_preserves_objects_numbers_and_permissions_across_480_ticks() {
    let (world, processor_pos) = ubind_world(1);
    ubind_insert_unit(&world, 890, 1, 0, 0.0);
    let out = dashmap::DashMap::new();
    let view = WorldView {
        world: &world,
        processor_pos,
        out: &out,
    };
    let mut data = Vec::new();
    for block in [435, 436, 444] {
        let mut tile = DynamicTile {
            position: CELL,
            block,
            team: 1,
            ..Default::default()
        };
        let mut old = Vec::new();
        old.write_i(72).unwrap();
        for index in 0..72 {
            old.write_l((f64::from(index) + 0.25).to_bits() as i64)
                .unwrap();
        }
        read_memory(&mut tile, &old, 0, &Default::default()).unwrap();
        assert_eq!(tile.memory[42], 42.25);
        world.tiles.insert(CELL, tile);
        let p = compile("write value cell addr\nread observed cell addr\nread other cell slot\nread char text index").unwrap();
        let [value, cell, addr, observed, other, slot, text, index, char_idx] = [
            "value", "cell", "addr", "observed", "other", "slot", "text", "index", "char",
        ]
        .map(|n| p.var_index(n).unwrap());
        let mut state = ExecutorState::new(p, vec![]);
        state.vars[cell] = LVar::new_obj("", LObject::Building(CELL));
        state.vars[text] = LVar::new_obj("", LObject::Str(TEXT.into()));
        for tick in 0i32..480 {
            state.privileged = tick % 7 >= 3;
            let team = if tick % 13 < 3 { 2 } else { 1 };
            world.tiles.get_mut(&CELL).unwrap().team = team;
            state.counter = 0;
            let address = match tick % 29 {
                0 => -1,
                1 => 64,
                2 => 511,
                3 => 512,
                _ => tick % 57,
            };
            state.vars[value] = sample(tick);
            state.vars[addr] = LVar::new_num("", f64::from(address));
            state.vars[slot] = LVar::new_num("", f64::from((tick + 12) % 69));
            state.vars[index] = LVar::new_num("", f64::from(tick % 8 - 1));
            state.run_tick(Some(&view), 4);
            let output = &state.vars[observed];
            let capacity = if block == 435 { 64 } else { 512 };
            if !(0..capacity).contains(&address) || !state.privileged && (team != 1 || block == 444)
            {
                assert!(output.isobj && output.objval == LObject::Null);
            } else {
                assert_eq!(output.isobj, state.vars[value].isobj);
                assert_eq!(output.objval, state.vars[value].objval);
                assert_eq!(output.num(), state.vars[value].num());
            }
            for i in [observed, other, char_idx] {
                write_value(&mut data, &state.vars[i]);
            }
            if (tick + 1) % 60 == 0 {
                let mut bytes = vec![];
                write_memory(&mut bytes, &world.tiles.get(&CELL).unwrap()).unwrap();
                data.write_i(bytes.len() as i32).unwrap();
                data.extend_from_slice(&bytes);
                if tick == 359 {
                    let mut tile = world.tiles.remove(&CELL).unwrap().1;
                    tile.memory.clear();
                    tile.building_data = None;
                    read_memory(&mut tile, &bytes, 1, &Default::default()).unwrap();
                    assert!(tile.valid_building_data());
                    let saved = serde_json::to_vec(&[tile]).unwrap();
                    let PersistedWorldCompat::Legacy(mut restored) =
                        serde_json::from_slice(&saved).unwrap()
                    else {
                        panic!("expected dynamic tiles");
                    };
                    let tile = restored.remove(0);
                    let mut saved_bytes = vec![];
                    write_memory(&mut saved_bytes, &tile).unwrap();
                    assert_eq!(bytes, saved_bytes);
                    world.tiles.insert(CELL, tile);
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-memory.bin"), data).unwrap();
    }
}

#[test]
fn invalid_memory_does_not_partially_replace_live_data() {
    let mut cell = DynamicTile {
        block: 435,
        memory: vec![83.0],
        ..Default::default()
    };
    for (revision, bytes) in [
        (1, &[0, 0, 0, 1, 4, 1, 0, 2, 97][..]),
        (1, &[0, 0, 2, 1]),
        (1, &[0, 0, 0, 1, 24]),
        (0, &[0xff; 4]),
        (2, &[0; 4]),
        (1, &[0, 0, 0, 1, 0, 1]),
    ] {
        assert!(read_memory(&mut cell, bytes, revision, &Default::default()).is_err());
        assert_eq!(cell.memory, [83.0]);
    }
    assert!(cell.set_memory_value(7, &sample(0)));
    cell.block = 436;
    assert!(cell.set_memory_value(110, &sample(3)));
    cell.block = 435;
    assert!(!cell.valid_building_data());
    assert!(serde_json::from_str::<Object>("[4,1,0,5,0]").is_err());
    assert!(serde_json::from_str::<Object>("[17,1,0,5,0,23]").is_err());
}
