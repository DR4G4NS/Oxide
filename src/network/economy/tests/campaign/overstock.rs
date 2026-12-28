//! Compare departing, frozen, supplied and resumed sectors. A container
//! linked to a burning core accepts stacks beyond the normal capacity.
use super::{erekir_test_world, routes::place};
use crate::{
    game::content::block_size,
    network::{
        codec::Writes, core_inventory::core_item_capacity, simulation::campaign,
        wire::transfer::item_storage_target,
    },
    state::{
        campaign::{Base, Campaign, Stock},
        launch::Flight,
    },
};

const HOME: &str = "serpulo-170";
const AWAY: &str = "serpulo-64";

fn record(bytes: &mut Vec<u8>, amounts: Stock) {
    for n in amounts {
        bytes.write_i(n).unwrap();
    }
}

fn travel(bytes: &mut Vec<u8>, id: i16, mode: u8) {
    let w = erekir_test_world();
    campaign::test_base(&w, HOME);
    let frozen = mode & 1 != 0;
    let sampled = mode & 2 != 0;
    let restart = mode & 4 != 0;
    {
        let mut r = w.wave_rules.write();
        r.waves_enabled = frozen;
        r.attack_mode = false;
        r.core_incinerates = true;
    }
    let core = (12 << 16) | 12;
    let store = core + ((i32::from(block_size(id)) / 2 + 1) << 16);
    place(&w, core, id, 1);
    place(&w, store, 345, 2);
    let cap = core_item_capacity(&w, 1);
    let target = item_storage_target(&w, store).unwrap();
    *w.game_state.core_items.write() = vec![cap; 22];
    w.game_state.core_items.write()[0] -= 1;
    for (item, n) in [102, 64, 15, 8, 25].into_iter().enumerate() {
        assert_eq!(target.deposit(&w, item as i16, n), n);
    }
    if sampled {
        for _ in 0..61 {
            w.game_state.extras.campaign.lock().advance(1.);
        }
    }
    let mut c = campaign::snapshot(&w);
    assert_eq!(c.bases[HOME].amount(0), cap + 101);
    assert_eq!(c.bases[HOME].capacity, cap);
    c.active = Some(AWAY.to_owned());
    c.legacy_pads = true;
    c.bases.insert(
        AWAY.to_owned(),
        Base {
            has_core: true,
            archive: Some(2),
            capacity: 155,
            ..Default::default()
        },
    );
    c.set_destination(AWAY, HOME).unwrap();
    bytes.write_s(id).unwrap();
    bytes.write_b(mode).unwrap();
    bytes.write_i(cap).unwrap();
    record(bytes, c.bases[HOME].stock());
    if restart {
        c = serde_json::from_slice::<Campaign>(&serde_json::to_vec(&c).unwrap()).unwrap();
        c.validate().unwrap();
        c.restart_freight(true);
    }
    record(bytes, c.bases[HOME].stock());
    c.settle_launches(
        1,
        &[Flight {
            id: 1,
            team: 1,
            at: (0., 0.),
            elapsed: 0.,
            lifetime: 120.,
            smoke_at: 0.,
            cargo: vec![(1, 10)],
        }],
    );
    assert_eq!(c.bases[HOME].amount(1), cap);
    assert_eq!(c.bases[HOME].amount(0), cap + 101);
    record(bytes, c.bases[HOME].stock());

    if !frozen {
        assert_eq!(c.research(AWAY, "conveyor").unwrap().spent[0], 5);
        let mut cost = Stock::default();
        let mut cargo = Stock::default();
        cost[2] = 2;
        cargo[2] = 8;
        cargo[3] = 14;
        let b = c.bases.get_mut(HOME).unwrap();
        let original = b.stock();
        let mut invalid = cargo;
        invalid[20] = cap + 1;
        assert!(!b.pay_launch(&cost, &invalid));
        assert_eq!(original, b.stock());
        assert!(b.pay_launch(&cost, &cargo));
        assert_eq!(b.amount(2), cap - 8);
    }
    record(bytes, c.bases[HOME].stock());
    c.turn_time = 7199.;
    assert!(c.advance(1.).1);
    let home = c.bases.get_mut(HOME).unwrap();
    record(bytes, home.stock());
    let restored = home.on_return(cap);
    home.update_storage(cap, &restored);
    assert!(home.overflow.iter().all(|&n| n == 0));
    record(bytes, restored);
    c.validate().unwrap();
}

#[test]
fn linked_storage_excess_survives_sector_departure_until_a_specific_item_changes() {
    let mut bytes = Vec::new();
    for id in 339..=344 {
        for mode in 0..8 {
            travel(&mut bytes, id, mode);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("sector-stock.bin"),
            bytes,
        )
        .unwrap();
    }
}

#[test]
fn active_research_clamps_only_the_spent_material_in_the_shared_module() {
    use crate::{network::outbound::NOOP, state::CampaignCommand};
    let w = erekir_test_world();
    campaign::test_base(&w, HOME);
    w.wave_rules.write().core_incinerates = true;
    let core = (12 << 16) | 12;
    let store = (14 << 16) | 12;
    place(&w, core, 339, 1);
    place(&w, store, 345, 2);
    let cap = core_item_capacity(&w, 1);
    *w.game_state.core_items.write() = vec![cap; 22];
    for item in [0, 1] {
        assert_eq!(
            item_storage_target(&w, store).unwrap().deposit(&w, item, 7),
            7
        );
    }
    let payment =
        campaign::command(&w, &NOOP, CampaignCommand::Research("conveyor".into())).unwrap();
    assert!(payment.contains("finished=true spent=[5,"));
    assert_eq!(&w.game_state.core_items.read()[..2], &[cap, cap + 7]);
    assert_eq!(
        &campaign::snapshot(&w).bases[HOME].stock()[..2],
        &[cap, cap + 7]
    );
}
