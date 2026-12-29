use super::*;
use crate::network::{
    units::{
        controller::{read_saved_controller, write_unit_controller_sync},
        fresh_command_order,
    },
    wire::{max_synced_plans, write_unit_plans_queue},
    world::{EnemyUnit, UnitAuthority, UnitBuildPlan},
};
use std::io::{Read, Write};

fn controller(tag: u8, command: u8, stances: &[u8], ids: &EntityContent, out: &mut Vec<u8>) {
    let mut raw = vec![tag, 0, 1];
    raw.write_f(17.25).unwrap();
    raw.write_f(30.5).unwrap();
    raw.push(command);
    if tag >= 7 {
        raw.extend([1, 2]);
        raw.write_f(43.).unwrap();
        raw.write_f(59.).unwrap();
    }
    if tag == 9 {
        raw.push(stances.len() as u8);
    }
    raw.extend(stances);
    let mut input = Cursor::new(raw.as_slice());
    let snapshot = read_saved_controller(&mut input, 42, ids).unwrap();
    assert_eq!(input.position(), raw.len() as u64);
    let unit = EnemyUnit {
        id: 42,
        team: 1,
        unit_type: 22,
        authority: snapshot.authority,
        restored_activity: None,
        stored_order: snapshot.order.map(Box::new),
        ..Default::default()
    };
    let mut encoded = vec![];
    write_unit_controller_sync(&mut encoded, None, &unit).unwrap();
    out.extend(raw);
    out.write_s(encoded.len() as i16).unwrap();
    out.extend(encoded);
}

fn preview(index: usize, kind: usize, n: usize) -> UnitBuildPlan {
    let mut config = vec![];
    match kind {
        0 => {
            config.push(14);
            config.write_i(n as i32).unwrap();
            config.resize(n + 5, 38);
        }
        1..=3 => {
            // Stay within readObjectSafe's 1200 encoded bytes per
            // string while varying the UTF-16 count through 501.
            let text = match kind {
                1 => "a".repeat(n),
                2 => "鉛".repeat(n.min(100)) + &"a".repeat(n.saturating_sub(100)),
                _ => "🛠".repeat(n.min(49)) + &"aa".repeat(n.saturating_sub(49)),
            };
            config.push(4);
            config.write_typeio_string(Some(&text)).unwrap();
        }
        4 => {
            config.push(21);
            config.write_s(n as i16).unwrap();
            config.resize(3 + n * 4, 0);
        }
        _ => config.extend([5, 0, 0, 1]),
    }
    UnitBuildPlan {
        breaking: false,
        position: ((index as i32 + 2) << 16) | 5,
        block: 264,
        rotation: 0,
        config,
    }
}

fn queues(out: &mut Vec<u8>) {
    let mut rows = 0;
    for kind in 0..=5 {
        for n in [
            0, 1, 24, 25, 26, 124, 125, 126, 249, 250, 251, 499, 500, 501,
        ] {
            for count in [1, 19, 20, 21, 32] {
                let plans: Vec<_> = (0..count)
                    .map(|i| preview(i, kind, if i == 0 || i % 3 == 1 { n } else { 0 }))
                    .collect();
                let size = if kind == 3 {
                    n * 2
                } else if kind <= 2 {
                    n
                } else {
                    0
                };
                let mut used = 0;
                let mut consumed = 0;
                while used < count.min(20) && consumed <= 500 {
                    if used == 0 || used % 3 == 1 {
                        consumed += size;
                    }
                    used += 1;
                }
                assert_eq!(max_synced_plans(&plans), used);
                write_unit_plans_queue(out, &plans, false).unwrap();
                let mut sent = vec![];
                write_unit_plans_queue(&mut sent, &plans, true).unwrap();
                out.write_i(sent.len() as i32).unwrap();
                out.extend(sent);
                rows += 1;
            }
        }
    }
    assert_eq!(rows, 420);
}

pub(super) fn permuted(names: &[(usize, usize, usize)]) -> Vec<u8> {
    let mut tables = NAMES.clone();
    for &(kind, a, b) in names {
        tables[kind].swap(a, b);
    }
    let mut header = vec![10];
    for (kind, entries) in tables.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
        header.push(kind as u8);
        header.write_s(entries.len() as i16).unwrap();
        for name in entries {
            header.write_utf(name).unwrap();
        }
    }
    header
}

pub(super) fn remap_header(save: &[u8], names: &[(usize, usize, usize)]) -> Vec<u8> {
    use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
    let mut bytes = vec![];
    ZlibDecoder::new(save).read_to_end(&mut bytes).unwrap();
    let header = permuted(names);
    let mut start = 8;
    for _ in 0..2 {
        // V12+ writes metadata and patches before content.
        start += 4 + u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap()) as usize;
    }
    start += 4;
    let region = &mut bytes[start..start + header.len()];
    assert_eq!(region, &write_msav_content_region().unwrap());
    region.copy_from_slice(&header);
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(&bytes).unwrap();
    z.finish().unwrap()
}

fn remapped_save() -> (Vec<u8>, Vec<u8>) {
    let start = |template| {
        fresh_world_from_template(&GameState::new(), template, "orders".into(), PathBuf::new())
            .unwrap()
    };
    let world = start(embedded_map_template().unwrap());
    let id = 3_000_012;
    let stats = crate::game::unit_types::unit_stats(22).unwrap();
    let body = EnemyUnit {
        id,
        unit_type: 22,
        team: 1,
        x: 80.,
        y: 80.,
        entity_class: stats.entity_class,
        health: stats.health,
        authority: UnitAuthority::Command,
        build_plans: vec![preview(0, 5, 0)],
        status_effect: -1,
        ..Default::default()
    };
    let mut order = fresh_command_order(id, 0);
    order.stances = (1 << 1) | (1 << 2) | (1 << 3);
    world.unit_orders.insert(id, order);
    world.enemies.insert(id, body);
    world.register_unit_group(id);
    let bytes = remap_header(
        &export_msav_world(&world).unwrap(),
        &[
            (0, 1, 9),
            (1, 264, 265),
            (16, 0, 4),
            (17, 1, 7),
            (17, 2, 8),
            (17, 3, 9),
        ],
    );
    let loaded = start(world_stream::replace_map_from_msav(embedded_template(), &bytes).unwrap());
    apply_msav_entities(&loaded, &bytes).unwrap();
    {
        let body = loaded.enemies.get(&id).unwrap();
        assert_eq!(body.build_plans.len(), 1);
        assert_eq!(body.build_plans[0].block, 265);
        assert_eq!(body.build_plans[0].config, [5, 0, 0, 9]);
    }
    {
        let order = loaded.unit_orders.get(&id).unwrap();
        assert_eq!((order.command, order.stances), (4, (1 << 8) | (1 << 9)));
    }
    (bytes, export_msav_world(&loaded).unwrap())
}

#[test]
fn saved_orders_rebind_commands_and_apply_stances_in_stream_order() {
    let mut trace = vec![];
    for header in [write_msav_content_region().unwrap(), reverse_names()] {
        let ids = EntityContent::read(&header).unwrap();
        trace.extend(header);
        trace.write_i(1924).unwrap();
        for id in 0..=255 {
            controller(6, id, &[], &ids, &mut trace);
            controller(7, id, &[], &ids, &mut trace);
            controller(8, id, &[id], &ids, &mut trace);
            controller(9, id, &[2, 3, 7, 9, 10, id], &ids, &mut trace);
        }
        for a in 0..30 {
            for b in 0..30 {
                controller(9, 4, &[a, b], &ids, &mut trace);
            }
        }
    }
    trace.write_i(420).unwrap();
    queues(&mut trace);
    let (original, normalized) = remapped_save();
    if let Some(dir) = std::env::var_os("OXIDE_SAVED_PLANS") {
        let dir = PathBuf::from(dir);
        fs::write(dir.join("orders.bin"), trace).unwrap();
        fs::write(dir.join("orders.msav"), original).unwrap();
        fs::write(dir.join("orders-current.msav"), normalized).unwrap();
    }
}
