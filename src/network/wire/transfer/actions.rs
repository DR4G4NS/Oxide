//! Generated item calls have two distinct outputs. A successful handler
//! forwards its original arguments even on an early return. The separate
//! inventory call contains the unit's limit and can move fewer items.
use super::*;
use crate::{
    network::wire::{
        encode::{player_call, request_item_call},
        ChatRateLimiter,
    },
    state::administration::{ActionType, PlayerAction},
};
use std::io;

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Withdraw(i16, i32),
    Deposit,
}

pub(crate) enum Reply {
    Denied,
    Kick(Vec<u8>),
    Forward {
        origin: i32,
        echo: Vec<u8>,
        delivery: Option<Vec<u8>>,
        moved: i32,
    },
}

fn in_reach(w: &DynamicWorld, actor: &SessionPlayer, target: ItemStorageTarget) -> bool {
    let (x, y) = building_center(target.position(), target.block);
    crate::game::within(actor.x, actor.y, x, y, 220.)
        && w.players.get(&actor.unit_id).is_none_or(|p| !p.dead)
        && match actor.controlled_unit {
            ControlledUnit::Core => true,
            ControlledUnit::Building(at) => w.tiles.get(&at).is_some_and(|t| t.health > 0.),
            ControlledUnit::Standard(id) => w.enemies.get(&id).is_some_and(|u| {
                u.health > 0.
                    && u.authority
                        == (UnitAuthority::Player {
                            player_id: actor.id,
                        })
            }),
        }
}

fn capacity(w: &DynamicWorld, p: &SessionPlayer, item: i16) -> i32 {
    if p.carried_amount > 0 && p.carried_item != item {
        return 0;
    }
    let kind = match p.controlled_unit {
        ControlledUnit::Core => {
            crate::network::combat::avatar::session_kind(w, p, player_team(w, p))
        }
        ControlledUnit::Standard(id) => {
            let Some(unit) = w.enemies.get(&id) else {
                return 0;
            };
            unit.unit_type
        }
        ControlledUnit::Building(_) => return 0,
    };
    crate::game::unit_types::unit_stats(kind).map_or(0, |s| {
        s.item_capacity.saturating_sub(p.carried_amount).max(0)
    })
}

pub(crate) fn process(
    w: &DynamicWorld,
    p: &mut SessionPlayer,
    position: i32,
    action: Action,
    limiter: &ChatRateLimiter,
    now: std::time::Instant,
    authorize: impl FnOnce(&SessionPlayer, PlayerAction) -> Result<bool, Vec<u8>>,
) -> io::Result<Reply> {
    let target = resolve(w, position);
    let origin = target.map_or(-1, ItemStorageTarget::position);
    let forward = |delivery, moved| -> io::Result<Reply> {
        let echo = match action {
            Action::Withdraw(item, amount) => request_item_call(p.id, origin, item, amount)?,
            Action::Deposit => {
                player_call(TRANSFER_INVENTORY_PACKET_ID, p.id, &origin.to_be_bytes())?
            }
        };
        Ok(Reply::Forward {
            origin,
            echo,
            delivery,
            moved,
        })
    };
    let Some(target) = target.filter(|t| in_reach(w, p, *t)) else {
        return forward(None, 0);
    };
    let team = player_team(w, p);
    let interactable = target.team == 0 || target.team == team;
    let (kind, item, amount) = match action {
        Action::Withdraw(item, amount) => {
            if !interactable || amount <= 0 {
                return forward(None, 0);
            }
            (ActionType::WithdrawItem, item, amount)
        }
        Action::Deposit => {
            if !target.has_items() || !target.allow_deposit(w) {
                return forward(None, 0);
            }
            let rules = w.wave_rules.read();
            // The signed millisecond interval resets the counter even
            // within this millisecond if it is negative. Zero still has
            // a two-call budget, including tiny negatives rounded to zero.
            let interval = (rules.item_deposit_cooldown * 2000.) as i64;
            if p.carried_amount <= 0
                || !(0..22).contains(&p.carried_item)
                || (!interactable && !rules.editor)
                || !limiter.allow_at(now, i128::from(interval), 2)
            {
                return Ok(Reply::Denied);
            }
            (ActionType::DepositItem, p.carried_item, p.carried_amount)
        }
    };
    let mut context = PlayerAction::new(p.uuid.clone(), p.admin, kind)
        .with_tile(origin)
        .with_item(item);
    context.item_amount = amount;
    match authorize(p, context) {
        Ok(true) => {}
        Ok(false) => return Ok(Reply::Denied),
        Err(frame) => return Ok(Reply::Kick(frame)),
    }
    let id = p.controlled_unit.standard_id().unwrap_or(p.unit_id);
    let (delivery, moved) = match action {
        Action::Withdraw(..) => {
            let wanted = amount.min(capacity(w, p, item));
            let moved = if target.has_items() {
                withdraw_storage_items(w, target, item, wanted).unwrap_or(0)
            } else {
                0
            };
            if moved > 0 {
                p.carried_item = item;
                p.carried_amount += moved;
            }
            (
                take_items_frame(
                    origin,
                    item,
                    wanted,
                    id,
                    p.controlled_unit.building_position(),
                )?,
                moved,
            )
        }
        Action::Deposit => {
            // Building.acceptStack also checks the source's team, even
            // when the actor is allowed to interact in the editor.
            let moved = if target.team == team {
                target.deposit(w, item, amount)
            } else {
                0
            };
            if moved > 0 {
                p.carried_amount -= moved;
            }
            (
                encode_transfer_item_to_frame(id, item, moved, p.x, p.y, origin)?,
                moved,
            )
        }
    };
    if moved > 0 {
        store_controlled_stack(w, p);
    }
    forward(Some(delivery), moved)
}
