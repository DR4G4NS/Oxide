use super::*;
use crate::{
    game::content::{block_health, block_stats},
    network::{
        codec::Writes,
        world::{DynamicTile, TeamCore},
    },
};

fn property_tile(position: i32, block: i16) -> DynamicTile {
    DynamicTile {
        position,
        block,
        team: 1,
        occupied: vec![position],
        health: block_health(block),
        enabled: true,
        ..Default::default()
    }
}

fn read_number(value: SensorValue) -> f32 {
    match value {
        SensorValue::Num(x) => x as f32,
        _ => 0.,
    }
}

#[test]
fn building_properties_use_live_stacks_fluids_shields_and_batteries() {
    use crate::network::{core_inventory::core_block_capacity, economy::items_for_team_mut};
    let world = logic_test_world("properties");
    let pos = (16 << 16) | 16;
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let target = LVar::new_obj("", LObject::Building(pos));
    let mut data = vec![];
    let mut count = 0;
    let set = |prop, amount| view.set_prop(&prop, &target, &LVar::new_num("", amount));
    let read = |id| read_number(view.content_sensor(&target.objval, &id));
    for block in 0..447 {
        let stats = block_stats(block);
        if !stats.has_building {
            continue;
        }
        world.cores.clear();
        if core_block_capacity(block) > 0 {
            world.cores.insert(
                1,
                TeamCore {
                    position: pos,
                    block,
                    health: block_health(block),
                    max_health: block_health(block),
                },
            );
        }
        let mut tile = property_tile(pos, block);
        if block == 249 {
            crate::network::combat::force::set_force_broken(&mut tile, true);
            tile.output_liquid_amount = 0.375;
        }
        world.tiles.insert(pos, tile);
        data.write_s(block).unwrap();
        set(SetPropKey::Access(LAccess::Enabled), 0.);
        assert!(world.tiles.get(&pos).unwrap().enabled);
        data.write_bool(world.tiles.get(&pos).unwrap().enabled)
            .unwrap();
        for n in [-2., 3.625, 100000000.] {
            set(SetPropKey::Access(LAccess::TotalPower), n);
            let power = read_number(view.sensor(&target, LAccess::TotalPower));
            assert!(power >= 0. && power <= stats.power_capacity.max(0.));
            data.write_f(power).unwrap();
        }
        if block == 249 {
            for n in [-25., 0., 4.5, 50000.] {
                set(SetPropKey::Access(LAccess::Shield), n);
                data.write_f(world.tiles.get(&pos).unwrap().production_progress)
                    .unwrap();
                data.write_f(read_number(view.sensor(&target, LAccess::Shield)))
                    .unwrap();
            }
        }
        for item in 0..22i16 {
            *items_for_team_mut(&world, 1) = vec![0; 22];
            world.tiles.insert(pos, property_tile(pos, block));
            for n in [3.9, 20000., -1., 2., 0., 1.] {
                set(SetPropKey::Item(item), n);
                let stored = read(LObject::Item(item)) as i32;
                let total = read_number(view.sensor(&target, LAccess::TotalItems)) as i32;
                let ammo = world.tiles.get(&pos).unwrap().ammo_units;
                if crate::game::turrets::turret(block).is_some_and(|t| t.item_turret()) {
                    assert_eq!((stored, total), (0, 0));
                }
                if !stats.has_items {
                    assert_eq!((stored, total), (0, 0));
                }
                data.write_i(stored).unwrap();
                data.write_i(total).unwrap();
                data.write_f(ammo).unwrap();
            }
        }
        for liquid in 0..11i16 {
            let next = (liquid + 1) % 11;
            world.tiles.insert(pos, property_tile(pos, block));
            for (i, n) in [3.625, 20000., 2., 0.09375, 1.25, -1., 0.]
                .into_iter()
                .enumerate()
            {
                set(
                    SetPropKey::Liquid(if matches!(i, 2 | 4 | 6) { next } else { liquid }),
                    n,
                );
                data.write_f(read(LObject::Liquid(liquid))).unwrap();
                data.write_f(read(LObject::Liquid(next))).unwrap();
                data.write_f(world.tiles.get(&pos).unwrap().liquid_amount)
                    .unwrap();
            }
        }
        count += 1;
    }
    assert_eq!(count, 282);
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("properties.bin"), data).unwrap();
    }
}

#[test]
fn shared_setprop_reads_one_inventory_through_cores_and_linked_storage() {
    use crate::network::{
        buildings::construction::block_footprint, economy::inventory::items_for_owner_mut,
    };
    let mut data = vec![];
    let mut cases = 0;
    for team in [1u8, 2, 0] {
        for block in 339..=344 {
            for storage in 345..=348 {
                for burn in [false, true] {
                    let world = logic_test_world("shared-setprop");
                    world.wave_rules.write().core_incinerates = burn;
                    world.wave_rules.write().only_deposit_core = true;
                    let center = (12 << 16) | 12;
                    let x = 12
                        + i32::from(block_stats(block).size) / 2
                        + 1
                        + (i32::from(block_stats(storage).size) - 1) / 2;
                    let neighbor = (x << 16) | 12;
                    let core = TeamCore {
                        position: center,
                        block,
                        health: block_health(block),
                        max_health: block_health(block),
                    };
                    world.cores.insert(team, core);
                    for (p, id) in [(center, block), (neighbor, storage)] {
                        let mut t = property_tile(p, id);
                        t.team = team;
                        t.occupied = block_footprint(&world, p, id).unwrap();
                        for cell in &t.occupied {
                            world.tile_footprint.insert(*cell, p);
                        }
                        world.tiles.insert(p, t);
                    }
                    let view = WorldView {
                        world: &world,
                        processor_pos: 0,
                        out: &crate::network::outbound::NOOP,
                    };
                    *items_for_owner_mut(&world, team) = vec![0; 22];
                    data.write_b(team).unwrap();
                    data.write_s(block).unwrap();
                    data.write_s(storage).unwrap();
                    data.write_bool(burn).unwrap();
                    for id in 0..22i16 {
                        let key = SetPropKey::Item(id);
                        for (p, value) in [
                            (center, 30.),
                            (neighbor, 30000.),
                            (center, 31000.),
                            (neighbor, 7.),
                            (center, -1.),
                            (center, 0.),
                            (neighbor, 0.),
                        ] {
                            view.set_prop(
                                &key,
                                &LVar::new_obj("", LObject::Building(p)),
                                &LVar::new_num("", value),
                            );
                            let mut stock = [0; 2];
                            for (i, address) in [center, neighbor].into_iter().enumerate() {
                                let amount = read_number(view.content_sensor(
                                    &LObject::Building(address),
                                    &LObject::Item(id),
                                )) as i32;
                                data.write_i(amount).unwrap();
                                stock[i] = amount;
                            }
                            if storage <= 346 {
                                assert_eq!(stock[0], stock[1]);
                            }
                            cases += 1;
                        }
                    }
                    assert!(items_for_owner_mut(&world, team).iter().all(|&n| n == 0));
                }
            }
        }
    }
    assert_eq!(cases, 22176);
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&path).join("shared-properties.bin"),
            data,
        )
        .unwrap();
    }
}
