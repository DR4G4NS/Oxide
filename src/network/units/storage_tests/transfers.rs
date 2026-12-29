//! Replay generated player requests including zero transfers. The stack
//! in the unit, the inventory call and the action filter can all report
//! different quantities.
use super::*;
use crate::{
    network::{
        economy::building_center,
        outbound::unreliable_body,
        units::{authority_tests::session, possession_tests::combat},
        wire::{
            transfer::actions::{process, Action, Reply},
            ChatRateLimiter,
        },
    },
    state::administration::ActionType,
};

const CORE: i32 = (16 << 16) | 18;
const SECTOR: &str = "serpulo-170";

fn packet(out: &mut Vec<u8>, frame: Vec<u8>) {
    out.write_bool(unreliable_body(&frame).is_none()).unwrap();
    out.extend(frame);
}

fn layout(out: &mut Vec<u8>, block: i16, owner: u8) {
    let w = builder_world();
    crate::network::simulation::campaign::test_base(&w, SECTOR);
    core(&w, CORE, block, owner);
    let linked = CORE + ((i32::from(block_size(block)) / 2 + 1) << 16);
    place(&w, linked, 345, owner);
    after_placement(&w, linked, &[]);
    let cap = core_item_capacity(&w, owner);
    out.write_s(block).unwrap();
    out.write_b(owner).unwrap();
    out.write_i(cap).unwrap();
    for (origin, kind) in [(CORE, block), (linked, 345)] {
        let (x, y) = building_center(origin, kind);
        for item in 0..ITEM_COUNT as i16 {
            for case in 0u8..20 {
                let mut actor = session(17);
                let team = if matches!(case, 6 | 7 | 16 | 17) {
                    3 - owner
                } else {
                    owner
                };
                let mut pilot = combat(&actor, team);
                pilot.core_kind = Some(35);
                pilot.dead = matches!(case, 8 | 18);
                actor.x = x + match case {
                    4 | 14 => 219.99,
                    5 | 15 => 220.,
                    _ => 0.,
                };
                actor.y = y;
                pilot.x = actor.x;
                pilot.y = actor.y;
                w.players.insert(actor.unit_id, pilot.clone());
                let mut rules = w.wave_rules.write();
                rules.editor = matches!(case, 7 | 17);
                rules.core_incinerates = case == 2;
                rules.only_deposit_core = case == 4;
                drop(rules);
                let stock = match case {
                    1 => cap - 3,
                    2 | 3 => cap,
                    10 => 3,
                    11 => 0,
                    _ => 90,
                };
                items_for_team_mut(&w, owner)[item as usize] = stock;
                let hold = match case {
                    0..=8 | 12 | 13 => 7,
                    _ => 0,
                };
                actor.carried_item = if hold == 0 {
                    -1
                } else if case == 13 {
                    (item + 1) % 22
                } else {
                    item
                };
                actor.carried_amount = hold;
                let action = if case < 10 {
                    Action::Deposit
                } else {
                    Action::Withdraw(item, 41)
                };
                let allow = case != 19;
                let requested = origin + 1;
                out.write_i(requested).unwrap();
                out.write_b(case).unwrap();
                out.write_s(item).unwrap();
                out.write_i(stock).unwrap();
                out.write_b(team).unwrap();
                out.write_f(actor.x).unwrap();
                out.write_f(actor.y).unwrap();
                out.write_s(actor.carried_item).unwrap();
                out.write_i(hold).unwrap();
                let mut filter = None;
                let reply = process(
                    &w,
                    &mut actor,
                    requested,
                    action,
                    &mut ChatRateLimiter::new(),
                    |_, context| {
                        filter = Some(context);
                        Ok(allow)
                    },
                )
                .unwrap();
                out.write_bool(filter.is_some()).unwrap();
                if let Some(c) = filter {
                    assert_eq!(c.tile, Some(origin));
                    assert_eq!(
                        c.action_type,
                        if case < 10 {
                            ActionType::DepositItem
                        } else {
                            ActionType::WithdrawItem
                        }
                    );
                    out.write_s(c.item.unwrap()).unwrap();
                    out.write_i(c.item_amount).unwrap();
                }
                match reply {
                    Reply::Forward {
                        delivery,
                        echo,
                        moved,
                        ..
                    } => {
                        assert_eq!(moved, (actor.carried_amount - hold).abs());
                        out.write_b(1 + u8::from(delivery.is_some())).unwrap();
                        if let Some(frame) = delivery {
                            packet(out, frame);
                        }
                        packet(out, echo);
                    }
                    Reply::Denied => out.write_b(0).unwrap(),
                    Reply::Kick(_) => panic!("unexpected kick"),
                }
                out.write_i(actor.carried_amount).unwrap();
                let stack = crate::network::units::valid_item_stack(
                    actor.carried_item,
                    actor.carried_amount,
                );
                out.write_s(stack.0).unwrap();
                out.write_i(items_for_team(&w, owner)[item as usize])
                    .unwrap();
                let campaign = w.game_state.extras.campaign.lock();
                let freight = &campaign.bases[SECTOR].freight;
                out.write_i(freight.core_delta(item as usize)).unwrap();
                out.write_i(freight.production_delta(item as usize))
                    .unwrap();
                drop(campaign);
                if matches!(case,5..=9|15..=19) {
                    assert_eq!(actor.carried_amount, hold);
                    assert_eq!(items_for_team(&w, owner)[item as usize], stock);
                }
            }
        }
    }
}

#[test]
fn player_inventory_calls_preserve_request_filter_and_campaign_quantities() {
    let mut out = Vec::new();
    for block in 339..=344 {
        for team in [1, 2] {
            layout(&mut out, block, team);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_TRANSFER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("transfers.bin"), out).unwrap();
    }
}
