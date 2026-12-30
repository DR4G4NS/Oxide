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
