//! A derelict core still owns an ItemModule. Compare the legacy sharded
//! store with a separate owner through the same edits and two cold reads.
use super::*;
use crate::network::{
    buildings::snapshot::encode_dynamic_tile_sync,
    core_inventory::{core_item_capacity, initialize_loadout},
    economy::items_for_team,
    simulation::teams,
};

const VAULT: i32 = (13 << 16) | 10;

fn modules(w: &DynamicWorld, data: &mut Vec<u8>, team: u8) {
    for side in [team, 1] {
        let items = items_for_owner(&w.game_state, side);
        assert_eq!(items_for_team(w, side), items);
        data.write_i(core_item_capacity(w, side)).unwrap();
        for n in items {
            data.write_i(n).unwrap();
        }
    }
    for pos in [POS, VAULT, OTHER] {
        let tile = w.tiles.get(&pos).unwrap().clone();
        let mut body = Vec::new();
        encode_dynamic_tile_sync(&mut body, &tile, &Default::default(), Some(w)).unwrap();
        data.write_i(body.len() as i32).unwrap();
        data.extend_from_slice(&body);
    }
}

#[test]
fn neutral_cores_keep_their_module_on_replay_refill_and_both_save_paths() {
    let mut data = Vec::new();
    let dir = std::env::var_os("OXIDE_CORE_FIXTURES");
    for team in [0u8, 2, 255] {
        let (mut w, _) = test_world();
        w.floors.fill(33);
        w.strategy.map_has_cores = true;
        set_network_block(&w, POS, 339, team);
        set_network_block(&w, VAULT, 346, team);
        set_network_block(&w, OTHER, 341, 1);
        assert_eq!(core_team_at_position(&w, POS), Some(team));
        w.wave_rules.write().loadout = vec![(0, 15000), (1, 102)];
        initialize_loadout(&w);
        assert_eq!(items_for_owner(&w.game_state, team)[0], 5000);
        assert_eq!(items_for_owner(&w.game_state, 1)[0], 13000);
        data.write_b(team).unwrap();
        let native = save_msav_world(&w).unwrap();
        if let Some(dir) = &dir {
            std::fs::write(
                std::path::Path::new(dir).join(format!("owner-{team}.msav")),
                &native,
            )
            .unwrap();
        }
        let live = load_msav_world(&native, "stock").unwrap();
        modules(&live, &mut data, team);
        modules(&w, &mut data, team);
        items_for_owner_mut(&live, team)[0] = 179;
        items_for_owner_mut(&live, 1)[1] = 431;
        let restart = restarted(&live, "inventory", &native);
        assert_eq!(items_for_owner(&restart.game_state, team)[0], 179);
        assert_eq!(items_for_owner(&restart.game_state, 1)[1], 431);
        modules(&restart, &mut data, team);
        {
            let mut r = restart.wave_rules.write();
            r.team_rules.entry(team).or_default().fill_items = true;
            r.core_incinerates = false;
            r.planet = "serpulo".into();
        }
        teams::update(&restart, &NOOP);
        assert_eq!(items_for_owner(&restart.game_state, team)[0], 5000);
        assert_eq!(items_for_owner(&restart.game_state, 1)[1], 431);
        modules(&restart, &mut data, team);
    }
    if let Some(dir) = dir {
        std::fs::write(std::path::Path::new(&dir).join("stock-owners.bin"), data).unwrap();
    }
}
