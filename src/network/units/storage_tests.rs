//! Containers and vaults enter, leave and transfer between live networks.
use super::{builder_tests::builder_world, wave_tests::place};
use crate::{
    compat_target::SimulationVersion,
    game::content::block_size,
    network::{
        buildings::{
            construction::cores,
            placement::{after_placement, change_building_team},
            snapshot::encode_dynamic_tile_sync,
        },
        codec::Writes,
        combat::{damage_team_core, enemy::damage_building},
        core_inventory::{core_item_capacity, ITEM_COUNT},
        economy::{items_for_team, items_for_team_mut, storage_linked_to_core},
        outbound::NOOP,
        world::{team_core_snapshot, DynamicWorld},
    },
};

const CENTER: i32 = (40 << 16) | 40;
const ALLY: i32 = (85 << 16) | 83;
const RIVAL: i32 = (26 << 16) | 45;

fn core(w: &DynamicWorld, pos: i32, block: i16, team: u8) {
    place(w, pos, block, team);
    cores::register(w, team, pos, block);
    after_placement(w, pos, &[]);
}

fn snapshot(w: &DynamicWorld, stores: &[i32], data: &mut Vec<u8>) {
    for team in [1, 2] {
        let cores = team_core_snapshot(w, team);
        data.write_i(cores.len() as i32).unwrap();
        data.write_i(cores.first().map_or(-1, |c| c.position))
            .unwrap();
        data.write_i(core_item_capacity(w, team)).unwrap();
        let items = items_for_team(w, team);
        assert_eq!(items.len(), ITEM_COUNT);
        for count in items {
            data.write_i(count).unwrap();
        }
    }
    for &pos in stores {
        let t = w.tiles.get(&pos).unwrap().clone();
        data.write_bool(storage_linked_to_core(w, &t)).unwrap();
        let mut payload = vec![];
        encode_dynamic_tile_sync(&mut payload, &t, &Default::default(), Some(w)).unwrap();
        data.write_i(payload.len() as i32).unwrap();
        data.extend(payload);
    }
}

fn run(version: SimulationVersion, block: i16, team: u8, mode: u8, data: &mut Vec<u8>) {
    let mut w = builder_world();
    w.game_state.simulation_version = version;
    *w.game_state.core_health.write() = 0.;
    w.game_state.core_items.write().fill(0);
    {
        let mut rules = w.wave_rules.write();
        rules.core_destroy_clear = false;
        rules.waves_enabled = false;
        rules.can_game_over = false;
    }
    data.write_s(block).unwrap();
    data.write_b(team).unwrap();
    data.write_b(mode).unwrap();
    let other = 3 - team;
    let backup = mode & 1 != 0;
    let destination = mode & 2 != 0;
    let moving = mode & 4 != 0;
    let loaded = mode & 8 != 0;
    let first = mode & 16 != 0;
    let size = i32::from(block_size(block));
    let stores = [
        CENTER + ((size / 2 + 1) << 16),
        CENTER - ((size - 1) / 2 + 2),
        CENTER + (size / 2 + 2),
    ];
    if backup && !first {
        core(&w, ALLY, 339, team);
    }
    if destination {
        core(&w, RIVAL, 340, other);
    }
    for (i, (&pos, b)) in stores.iter().zip([345, 346, 346]).enumerate() {
        let owner = if i == 2 { other } else { team };
        place(&w, pos, b, owner);
        let mut t = w.tiles.get_mut(&pos).unwrap();
        for item in 0..ITEM_COUNT {
            let cap = if i == 0 { 300 } else { 1000 };
            let amount = ((item * (97 + i * 7) + i * 211) % cap) as i32;
            data.write_i(amount).unwrap();
            if amount > 0 {
                t.inventory.push((item as i16, amount));
            }
        }
        drop(t);
        after_placement(&w, pos, &[]);
    }
    for (owner, active) in [(team, backup && !first), (other, destination)] {
        if !active {
            continue;
        }
        let cap = core_item_capacity(&w, owner);
        let mut items = items_for_team_mut(&w, owner);
        for (item, n) in items.iter_mut().enumerate() {
            *n = if loaded {
                cap - item as i32
            } else {
                101 + item as i32 * 7
            };
            data.write_i(*n).unwrap();
        }
    }
    core(&w, CENTER, block, team);
    if backup && first {
        core(&w, ALLY, 339, team);
    }
    snapshot(&w, &stores, data);
    let cap = core_item_capacity(&w, team);
    for (i, n) in items_for_team_mut(&w, team).iter_mut().enumerate() {
        *n = if loaded {
            cap - (i as i32 * 3)
        } else {
            (i as i32 * 317) % 2379
        };
        data.write_i(*n).unwrap();
    }
    if moving {
        assert!(change_building_team(&w, CENTER, other));
        assert!(!change_building_team(&w, CENTER, other));
    } else if first {
        damage_team_core(&w, &NOOP, team, 1_000_000.);
    } else {
        assert!(damage_building(&w, CENTER, 1_000_000.).unwrap().0);
    }
    snapshot(&w, &stores, data);
    if moving {
        // Touch every slot after the transition, not just the initial copy.
        for n in items_for_team_mut(&w, other).iter_mut() {
            *n = (*n - 117).max(0);
        }
        snapshot(&w, &stores, data);
    }
    for owner in [1, 2] {
        let cap = core_item_capacity(&w, owner);
        assert!(items_for_team(&w, owner)
            .iter()
            .all(|n| (0..=cap).contains(n)));
    }
}

#[test]
fn attached_storage_joins_and_splits_when_cores_leave_or_switch_teams() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        for block in 339..=344 {
            for team in [1, 2] {
                for mode in 0..32 {
                    run(version, block, team, mode, &mut data);
                }
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_STORAGE_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("storage-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

fn ingress(version: SimulationVersion, block: i16, team: u8, data: &mut Vec<u8>) {
    use crate::{
        network::{
            economy::spec::{accept_logistics_item, can_receive},
            wire::transfer::item_storage_target,
        },
        state::campaign::Base,
    };
    let mut w = builder_world();
    w.game_state.simulation_version = version;
    let sector = "serpulo-170";
    w.wave_rules.write().details.sector = Some(sector.to_owned());
    {
        let mut c = w.game_state.extras.campaign.lock();
        c.active = Some(sector.to_owned());
        c.bases.insert(
            sector.to_owned(),
            Base {
                has_core: true,
                ..Default::default()
            },
        );
    }
    core(&w, CENTER, block, team);
    let container = CENTER + ((i32::from(block_size(block)) / 2 + 1) << 16);
    place(&w, container, 345, team);
    after_placement(&w, container, &[]);
    assert!(item_storage_target(&w, container)
        .unwrap()
        .shared_inventory());
    let cap = core_item_capacity(&w, team);
    data.write_i(cap).unwrap();
    w.game_state.extras.destruction.lock().rand.set_seed(7123);
    for burn in [false, true] {
        w.wave_rules.write().core_incinerates = burn;
        for initial in [0, cap - 1, cap, cap + 3] {
            for item in 0..ITEM_COUNT as i16 {
                for pos in [CENTER, container] {
                    for stack in [false, true] {
                        items_for_team_mut(&w, team)[item as usize] = initial;
                        let accepted = if stack {
                            item_storage_target(&w, pos).unwrap().deposit(&w, item, 7)
                        } else {
                            let can = can_receive(&w, pos, item, None, 0);
                            assert_eq!(can, accept_logistics_item(&w, pos, item));
                            i32::from(can)
                        };
                        let count = w
                            .game_state
                            .game_stats
                            .read()
                            .core_item_count
                            .iter()
                            .find(|&&(i, _)| i == item)
                            .map_or(0, |&(_, n)| n);
                        let delta = w.game_state.extras.campaign.lock().bases[sector]
                            .freight
                            .core_delta(item as usize);
                        data.write_i(accepted).unwrap();
                        data.write_i(items_for_team(&w, team)[item as usize])
                            .unwrap();
                        data.write_i(count as i32).unwrap();
                        data.write_i(delta).unwrap();
                        data.write_f(w.game_state.extras.destruction.lock().rand.next_float())
                            .unwrap();
                    }
                }
            }
        }
    }
}

#[test]
fn logistics_and_stack_transfers_distinguish_shared_storage_and_incineration() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = vec![];
        for block in 339..=344 {
            for team in [1, 2] {
                ingress(version, block, team, &mut data);
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_STORAGE_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("ingress-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn mixed_core_network_counts_belt_items_and_burns_at_the_receiving_building() {
    use crate::network::{economy::accept_logistics_item, wire::transfer::item_storage_target};
    let w = builder_world();
    core(&w, CENTER, 342, 1);
    core(&w, ALLY, 339, 1);
    let container = CENTER + ((i32::from(block_size(342)) / 2 + 1) << 16);
    place(&w, container, 345, 1);
    after_placement(&w, container, &[]);
    let stack = |pos| item_storage_target(&w, pos).unwrap().deposit(&w, 4, 7);
    assert_eq!(stack(CENTER), 7);
    assert_eq!(items_for_team(&w, 1)[4], 0);
    assert!(accept_logistics_item(&w, container, 4));
    assert_eq!(items_for_team(&w, 1)[4], 0);
    assert_eq!(stack(ALLY), 7);
    assert!(accept_logistics_item(&w, ALLY, 4));
    assert_eq!(items_for_team(&w, 1)[4], 8);
    let cap = core_item_capacity(&w, 1);
    items_for_team_mut(&w, 1)[4] = cap;
    w.wave_rules.write().core_incinerates = true;
    assert_eq!(stack(container), 7);
    assert_eq!(items_for_team(&w, 1)[4], cap + 7);
    assert!(accept_logistics_item(&w, CENTER, 4));
    assert_eq!(w.game_state.game_stats.read().core_item_count, [(4, 3)]);
    w.wave_rules.write().core_incinerates = false;
    assert!(!accept_logistics_item(&w, container, 4));
    assert_eq!(stack(ALLY), 0);
    assert_eq!(w.game_state.game_stats.read().core_item_count, [(4, 3)]);
}

#[test]
fn changing_the_primary_core_preserves_each_versions_live_item_ownership() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        for team in [1, 2] {
            let mut w = builder_world();
            w.game_state.simulation_version = version;
            let other = 3 - team;
            core(&w, CENTER, 339, team);
            core(&w, ALLY, 339, team);
            items_for_team_mut(&w, team)[0] = 217;
            assert!(change_building_team(&w, CENTER, other));
            let previous = version == SimulationVersion::Previous;
            assert_eq!(
                items_for_team(&w, team)[0],
                if previous { 217 } else { 109 }
            );
            assert_eq!(
                items_for_team(&w, other)[0],
                if previous { 217 } else { 108 }
            );
            items_for_team_mut(&w, other)[0] = 44;
            assert_eq!(items_for_team(&w, team)[0], if previous { 44 } else { 109 });
            assert!(damage_building(&w, ALLY, 1_000_000.).unwrap().0);
            assert_eq!(items_for_team(&w, other)[0], 44);
            assert_eq!(items_for_team(&w, team)[0], 0);
            assert_eq!(w.game_state.core_item_owner(team), team);
            assert_eq!(w.game_state.core_item_owner(other), other);
            core(&w, RIVAL, 339, team);
            items_for_team_mut(&w, team)[0] = 10;
            assert_eq!(items_for_team(&w, other)[0], 44);
        }
    }
}
