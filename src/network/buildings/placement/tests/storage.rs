#[test]
fn adjacent_storage_matches_unindexed_capacity_through_team_changes() {
    use crate::network::core_inventory::capacity_for_owner;
    use crate::{
        game::block_names::block_id_from_name,
        network::{
            buildings::{
                construction::{self, replacement::set_network_block},
                placement::change_building_team,
            },
            world::BaseBuildingState,
        },
    };
    let mut world = super::test_world();
    world.core_position = -1;
    world.floors.fill(33);
    construction::index_world(&mut world);
    construction::initialize_proximity(&world);
    let p = |x, y| (x << 16) | y;
    let place = |pos, name, team| {
        set_network_block(&world, pos, block_id_from_name(name).unwrap(), team);
    };
    let capacity = |team| {
        let indexed = capacity_for_owner(&world, team);
        let sites = world.strategy.target_sites.write().take();
        assert!(sites.is_some());
        let full = capacity_for_owner(&world, team);
        *world.strategy.target_sites.write() = sites;
        assert_eq!(indexed, full);
        indexed
    };
    place(p(10, 10), "core-shard", 1);
    place(p(16, 10), "core-shard", 1);
    let base = capacity(1);
    assert_eq!(base, 8000);
    let vault = p(13, 10);
    place(vault, "vault", 1);
    let tile = world.tiles.get(&vault).unwrap().clone();
    world.base_buildings.insert(
        vault,
        BaseBuildingState {
            position: vault,
            block: tile.block,
            team: tile.team,
            occupied: tile.occupied.clone(),
            health: tile.health,
            inventory: vec![],
        },
    );
    let extra = crate::game::content::block_stats(tile.block).item_capacity;
    assert!(extra > 0);
    assert_eq!(capacity(1), base + extra);
    place(p(7, 7), "container", 1);
    assert_eq!(capacity(1), base + extra);
    place(p(7, 10), "container", 1);
    let with_container = base
        + crate::game::content::block_stats(block_id_from_name("container").unwrap()).item_capacity;
    assert_eq!(capacity(1), with_container + extra);
    assert!(change_building_team(&world, vault, 2));
    assert_eq!(capacity(1), with_container);
    assert_eq!(capacity(2), 0);
    assert!(change_building_team(&world, vault, 1));
    assert_eq!(capacity(1), with_container + extra);
    place(vault, "air", 0);
    assert_eq!(capacity(1), with_container);
}

#[test]
fn filling_an_outlet_after_selection_cannot_redirect_the_item_or_spend_the_tie() {
    use crate::network::buildings::{
        construction::{self, replacement::set_network_block},
        router::Delivery,
    };
    let mut world = super::test_world();
    world.core_position = -1;
    world.floors.fill(33);
    construction::index_world(&mut world);
    construction::initialize_proximity(&world);
    let pos = |x, y| (x << 16) | y;
    let (tap, gate, store, outlet) = (pos(16, 16), pos(16, 17), pos(14, 16), pos(17, 17));
    for (at, block) in [(tap, 270), (store, 345), (gate, 269), (outlet, 266)] {
        set_network_block(&world, at, block, 1);
    }
    let stock = |n| world.tiles.get_mut(&store).unwrap().inventory = vec![(9, n)];
    stock(299);
    let transfer = Delivery::plan(&world, tap, gate, 269, 9).unwrap();
    stock(300);
    assert!(!transfer.send(&world, 9));
    assert_eq!(world.tiles.get(&gate).unwrap().rotation, 0);
    assert_eq!(world.tiles.get(&outlet).unwrap().stored_amount, 0);
    assert_eq!(world.tiles.get(&store).unwrap().inventory, [(9, 300)]);
    // A new offer can now take the only available outlet.
    assert!(Delivery::plan(&world, tap, gate, 269, 9)
        .unwrap()
        .send(&world, 9));
    assert_eq!(world.tiles.get(&gate).unwrap().rotation, 0);
    assert_eq!(world.tiles.get(&outlet).unwrap().stored_item, 9);
}

#[test]
fn power_contacts_retire_with_the_building_without_losing_independent_links() {
    use crate::{
        game::block_names::block_id_from_name,
        network::buildings::{
            construction::{self, replacement::set_network_block},
            placement::{
                change_building_team, detach_building_from_world, remove_building_from_world,
            },
        },
    };

    let mut world = super::test_world();
    world.core_position = -1;
    world.floors.fill(33);
    construction::index_world(&mut world);
    construction::initialize_proximity(&world);
    let p = |x, y| (x << 16) | y;
    let bridge = p(8, 24);
    let other = p(12, 24);
    let origin = p(31, 24);
    let edge = p(32, 25);
    let drill = block_id_from_name("blast-drill").unwrap();
    set_network_block(&world, bridge, 263, 1);
    set_network_block(&world, other, drill, 1);
    set_network_block(&world, origin, drill, 1);
    assert_eq!(
        construction::project_at(&world, edge, |tile| tile.position),
        Some(origin)
    );
    let link = || world.tiles.get_mut(&bridge).unwrap().power_links = vec![edge, other, origin];
    let check = || assert_eq!(world.tiles.get(&bridge).unwrap().power_links, [other]);

    link();
    assert!(change_building_team(&world, origin, 2));
    check();
    assert!(change_building_team(&world, origin, 1));
    link();
    detach_building_from_world(&world, edge).unwrap();
    check();
    set_network_block(&world, origin, drill, 1);
    check();
    link();
    remove_building_from_world(&world, origin).unwrap();
    check();
}
