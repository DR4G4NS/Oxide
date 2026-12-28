//! Physical building interactions. Rejection of an already predicted
//! configuration has a different recipient from a successful change.
use super::*;
use crate::network::{buildings::dummy, codec::Writes};
use crate::state::administration::ActionType;
use std::io;

pub(crate) enum Action<'a> {
    Configure(&'a [u8]),
    Rotate(bool),
}

pub(crate) enum Reply {
    Ignore,
    Kick(Vec<u8>),
    Undo(Vec<u8>),
    Forward { frame: Vec<u8>, changed: bool },
}

/// Building.config() may differ from the last object the client submitted.
/// In particular, a node stores a set of relative links, and factories
/// return the plan index even if the request selected a unit by name.
pub(crate) fn value(t: &DynamicTile) -> io::Result<Vec<u8>> {
    Ok(match t.block {
        228 | 229 => vec![10, u8::from(t.door_open)],
        431 | 446 => vec![10, u8::from(t.enabled)],
        430 | 442 | 445 => {
            let mut bytes = vec![4];
            let message = t
                .message
                .clone()
                .or_else(|| logic_io::message_config(t.block, &t.config));
            bytes.write_typeio_string(Some(message.as_deref().unwrap_or_default()))?;
            bytes
        }
        262 | 263 | 271 | 293 | 294 | 402 | 403 => {
            if t.config.len() == 9 && t.config[0] == 7 {
                return Ok(t.config.clone());
            }
            let link = building_config::integer(&t.config).unwrap_or(-1);
            let mut point = vec![7];
            point.write_i((link >> 16) - (t.position >> 16))?;
            point.write_i(i32::from(link as i16) - i32::from(t.position as i16))?;
            point
        }
        302..=304 | 410 => power_nodes::node_config(t),
        377..=379 | 386..=388 => {
            let plan = resolved_unit_factory_plan(t.block, &t.config).map_or(-1, |(plan, _)| plan);
            factory_plan_config(plan)
        }
        380..=383 | 389..=392 => {
            configured_unit_command(t).map_or_else(|| vec![0], |cmd| vec![5, 16, 0, cmd])
        }
        419 => dummy::Dummy::get(t).config(t),
        420 => {
            let mut color = vec![1];
            color.write_i(t.light_color)?;
            color
        }
        440 | 441 if !logic_io::valid_canvas(t.block, &t.config) => {
            logic_io::blank_canvas(crate::game::logic_blocks::logic_stats(t.block))
        }
        432..=434 | 443 => {
            let empty;
            let code = match building_config::logic_payload(&t.config) {
                Some(bytes) => bytes,
                None => {
                    empty = crate::logic::LogicContainer::default().compress()?;
                    &empty
                }
            };
            let mut bytes = vec![14];
            bytes.write_i(code.len() as i32)?;
            bytes.extend_from_slice(code);
            bytes
        }
        _ if valid_tile_config(t.block, &t.config) => t.config.clone(),
        _ => vec![0],
    })
}

/// Run the server action filter only for an interactable, extant building.
/// This also keeps a denied attempt from counting against the action rate limit.
pub(crate) fn process(
    world: &DynamicWorld,
    player: &SessionPlayer,
    position: i32,
    action: Action<'_>,
    authorize: impl FnOnce(ActionType, i32) -> Result<bool, Vec<u8>>,
) -> io::Result<Reply> {
    let Some(tile) = dynamic_at(world, position).filter(|t| t.block != 0) else {
        return Ok(Reply::Ignore);
    };
    let pos = tile.position;
    let kind = match action {
        Action::Rotate(_) => ActionType::Rotate,
        Action::Configure(_) => ActionType::Configure,
    };
    let allowed = can_interact(player, world, &tile)
        && match authorize(kind, pos) {
            Ok(active) => active,
            Err(frame) => return Ok(Reply::Kick(frame)),
        };
    Ok(match action {
        Action::Rotate(_) if !allowed => Reply::Ignore,
        Action::Rotate(direction) => {
            if apply_rotate_block(player, world, pos, direction).is_none() {
                return Ok(Reply::Ignore);
            }
            Reply::Forward {
                frame: encode_rotate_block_frame(player, pos, direction)?,
                changed: true,
            }
        }
        Action::Configure(_) if !allowed => {
            Reply::Undo(encode_tile_config_frame(player, pos, &value(&tile)?)?)
        }
        Action::Configure(raw) => {
            // TypeIO.readObject also accepts the legacy command tag.
            // writeObject sends the registered Content reference.
            let command;
            let raw = if let [23, 0, id @ 0..=9] = raw {
                command = [5, 16, 0, *id];
                &command[..]
            } else {
                raw
            };
            let mut sent = raw;
            let stored;
            let mut config = raw;
            let mut empty_source = false;
            // A linked cell serializes back as the building's origin. A
            // vanished reference decodes to null. Copying an existing
            // building without a configuration leaves the recipient alone.
            if let [12, a, b, c, d] = raw {
                let from = i32::from_be_bytes([*a, *b, *c, *d]);
                if let Some(other) = dynamic_at(world, from).filter(|t| t.block != 0) {
                    stored = (
                        value(&other)?,
                        [vec![12], other.position.to_be_bytes().to_vec()].concat(),
                    );
                    config = &stored.0;
                    sent = &stored.1;
                    empty_source = config == [0];
                } else {
                    config = &[0];
                    sent = config;
                }
            }
            let deselect;
            if matches!(tile.block, 377..=379)
                && factory_plan_configured(config)
                && unit_factory_plan(tile.block, config).is_none()
                && scalar_object(config)
            {
                // Factory UI accepts both a unit and an index. An unknown
                // plan (even a valid unit of another factory) clears it.
                deselect = factory_plan_config(-1);
                config = &deselect;
            }
            let changed = !empty_source && apply_authorized_config(world, &tile, config);
            if !changed && !empty_source {
                // Unhandled scalar types have no effect on the receiving
                // block. The generated RPC still relays them. Keep validation
                // for restricted content, compressed programs and arrays.
                let forward = if valid_tile_config(tile.block, config) {
                    value(&tile)? == config
                        || matches!(tile.block,377..=383|386..=392)
                            && decode_unit_command_config(config).is_some()
                } else {
                    scalar_object(config)
                };
                if !forward {
                    return Ok(Reply::Ignore);
                }
            }
            Reply::Forward {
                frame: encode_tile_config_frame(player, pos, sent)?,
                changed,
            }
        }
    })
}

fn scalar_object(raw: &[u8]) -> bool {
    match raw {
        [0] | [10, 0 | 1] | [1, _, _, _, _] => true,
        [5, kind @ (0 | 1 | 4 | 6 | 16), h, l] => {
            crate::game::content::valid_content_id(*kind, i16::from_be_bytes([*h, *l]))
        }
        _ => false,
    }
}
