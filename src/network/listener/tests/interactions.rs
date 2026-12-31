use super::*;
use crate::network::{
    buildings::construction::replacement,
    codec::{read_tcp_packet, Writes},
    wire::tile_config::interaction::{self, Action, Reply},
};

const AT: i32 = (20 << 16) | 18;
const SOURCE: i32 = (5 << 16) | 7;

fn record_action_body(out: &mut Vec<u8>, raw: &[u8]) {
    out.write_us(u16::try_from(raw.len()).unwrap()).unwrap();
    out.extend_from_slice(raw);
}

#[test]
fn configure_and_rotate_calls_check_ownership_before_filters_and_undo_private_predictions() {
    let (w, _, _, _) = legacy_weapons_test_world();
    let p = player();
    let mut data = Vec::new();
    let mut fixtures = 0;
    let mut rejected = 0;
    let mut forwarded = 0;
    let mut filter_calls = 0;
    let copy = [vec![12], SOURCE.to_be_bytes().to_vec()].concat();
    let mut message = vec![4];
    message.write_typeio_string(Some("  test\nβ  ")).unwrap();
    let mut actions = vec![
        (264, Some(vec![5, 0, 0, 1])),
        (264, Some(copy.clone())),
        (264, Some(vec![12, 255, 255, 255, 255])),
        (264, Some([vec![12], AT.to_be_bytes().to_vec()].concat())),
        (267, Some(copy)),
        (257, Some(vec![10, 1])),
        (377, Some(vec![5, 6, 0, 15])),
        (377, Some(vec![1, 0, 0, 1, 0])),
        (431, Some(vec![10, 0])),
        (430, Some(message)),
        (229, Some(vec![10, 1])),
        (377, Some(vec![5, 6, 0, 10])),
        (377, Some(vec![5, 6, 0, 0])),
        (262, Some(vec![1, 0, 22, 0, 18])),
        (420, Some(vec![1, 4, 9, 8, 3])),
        (319, Some(vec![1, 0, 32, 0, 18])),
        (304, Some(vec![7, 0, 0, 0, 4, 0, 0, 0, 0])),
        (302, Some(vec![8, 1, 0, 100, 0, 200])),
        (319, Some([vec![8, 255], [0, 6, 0, 0].repeat(255)].concat())),
        (257, None),
        (267, None),
    ];
    let permission_cases = actions.len();
    for block in [
        216, 228, 229, 262, 263, 264, 265, 270, 271, 274, 278, 280, 282, 293, 294, 302, 303, 304,
        319, 377, 378, 379, 380, 381, 382, 383, 386, 387, 388, 389, 390, 391, 392, 399, 401, 402,
        403, 406, 407, 410, 412, 414, 416, 419, 420, 428, 430, 431, 432, 433, 434, 440, 441, 442,
        443, 445, 446,
    ] {
        actions.push((block, Some(vec![0])));
    }
    let commands = actions.len();
    for block in (377..=383).chain(386..=392) {
        for cmd in 0..10 {
            actions.push((block, Some(vec![5, 16, 0, cmd])));
            actions.push((block, Some(vec![23, 0, cmd])));
        }
    }
    let admin =
        Administration::with_file(std::path::PathBuf::from("target/action-window-admin.json"));
    let rate_index = actions.len();
    actions.push((431, Some(vec![10, 0])));
    for (index, (block, config)) in actions.into_iter().enumerate() {
        let rate = index == rate_index;
        let command = (commands..rate_index).contains(&index);
        let entries = if rate {
            40
        } else if command {
            2
        } else if index < permission_cases {
            32
        } else {
            1
        };
        for trial in 0u8..entries {
            let flags = if rate {
                // A single player first tries ten enemy switches, then
                // thirty switches on the player's own team.
                if trial < 10 {
                    18
                } else {
                    17
                }
            } else if command {
                1 | (trial << 4)
            } else if index < permission_cases {
                trial
            } else {
                2
            };
            let team = [0, 1, 2, 255][usize::from(flags & 3)];
            let editor = flags & 4 != 0;
            let dead = flags & 8 != 0;
            let permit = flags & 16 != 0;
            let mut profile = client_chat::profile(&p, 1);
            profile.dead = dead;
            w.players.insert(p.unit_id, profile);
            w.wave_rules.write().editor = editor;
            w.tiles.clear();
            w.tile_footprint.clear();
            replacement::set_block(&w, SOURCE, 265, 1, 0).unwrap();
            w.tiles.get_mut(&SOURCE).unwrap().config = vec![5, 0, 0, 3];
            replacement::set_block(&w, AT, block, team, 0).unwrap();
            if command {
                w.tiles.get_mut(&AT).unwrap().factory_command = Some(7);
            }
            // A wrong UnitType and an out-of-range Integer can both
            // deselect the plan, with different effects on the order.
            let plan = block == 377 && matches!(config.as_deref(), Some([1, ..] | [5, 6, ..]));
            if plan {
                let mut factory = w.tiles.get_mut(&AT).unwrap();
                if matches!(config.as_deref(), Some([1, ..])) {
                    factory.config = crate::network::wire::tile_config::factory_plan_config(-1);
                }
                if config.as_deref() == Some(&[5, 6, 0, 0][..]) {
                    // Reselect using the same UnitType. A successful call
                    // still reaches other players even with no mutation.
                    factory.config = vec![5, 6, 0, 0];
                }
                factory.factory_command = Some(0);
                factory.production_progress = 12.5;
            }
            if config.as_deref() == Some(&[12, 255, 255, 255, 255][..]) {
                w.tiles.get_mut(&AT).unwrap().config = vec![5, 0, 0, 1];
            }
            let target = w.tiles.get(&AT).unwrap().occupied.last().copied().unwrap();
            data.write_s(block).unwrap();
            data.write_b(flags | (u8::from(rate) << 7)).unwrap();
            data.write_i(target).unwrap();
            let raw = config.as_deref().unwrap_or(&[1]);
            data.write_b(if config.is_some() {
                TILE_CONFIG_PACKET_ID
            } else {
                ROTATE_BLOCK_PACKET_ID
            })
            .unwrap();
            record_action_body(&mut data, raw);
            let action = config
                .as_deref()
                .map_or(Action::Rotate(true), Action::Configure);
            let mut called = false;
            let result = interaction::process(&w, &p, target, action, |kind, origin| {
                assert_eq!(origin, AT);
                if rate
                    && !crate::network::wire::auth::actor_action_allowed(
                        &admin,
                        &p,
                        kind,
                        Some(origin),
                        None,
                        None,
                    )
                {
                    return Ok(false);
                }
                called = true;
                Ok(permit)
            })
            .unwrap();
            let allowed = (team == 0 || team == 1 || editor) && (!rate || trial < 35);
            assert_eq!(called, allowed);
            filter_calls += usize::from(called);
            data.write_bool(called).unwrap();
            let (mask, frame) = match result {
                Reply::Ignore => (0, vec![]),
                Reply::Undo(frame) => {
                    rejected += 1;
                    (1, frame)
                }
                Reply::Forward { frame, .. } => {
                    forwarded += 1;
                    (if config.is_some() { 2 } else { 3 }, frame)
                }
                Reply::Kick(_) => unreachable!(),
            };
            assert_eq!(
                mask,
                match (allowed && permit, config.is_some()) {
                    (true, true) => 2,
                    (true, false) => 3,
                    (false, true) => 1,
                    _ => 0,
                },
                "block {block} flags {flags}"
            );
            data.write_b(mask).unwrap();
            if mask != 0 {
                let body = read_tcp_packet(frame.as_slice()).unwrap();
                assert_eq!(
                    body[0],
                    if config.is_some() {
                        TILE_CONFIG_PACKET_ID
                    } else {
                        ROTATE_BLOCK_PACKET_ID
                    }
                );
                record_action_body(&mut data, &body[1..]);
            }
            let tile = w.tiles.get(&AT).unwrap().clone();
            data.write_b(tile.rotation).unwrap();
            record_action_body(&mut data, &interaction::value(&tile).unwrap());
            if command {
                let id = *config.as_ref().unwrap().last().unwrap();
                assert_eq!(tile.factory_command, Some(if permit { id } else { 7 }));
                data.write_b(tile.factory_command.unwrap()).unwrap();
            }
            if plan {
                data.write_b(tile.factory_command.unwrap_or(255)).unwrap();
                data.write_f(tile.production_progress).unwrap();
            }
            fixtures += 1;
        }
    }
    assert_eq!(
        (fixtures, filter_calls, rejected, forwarded),
        (1329, 1089, 732, 557)
    );
    if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("building-actions.bin"),
            data,
        )
        .unwrap();
    }
}

#[test]
fn missing_buildings_skip_the_filter_and_a_kick_preempts_the_reply() {
    let (w, _, _, _) = legacy_weapons_test_world();
    let p = player();
    let request = || Action::Configure(&[10, 1]);
    let absent = interaction::process(&w, &p, -1, request(), |_, _| unreachable!()).unwrap();
    assert!(matches!(absent, Reply::Ignore));
    replacement::set_block(&w, AT, 431, 1, 0).unwrap();
    let denied = interaction::process(&w, &p, AT, request(), |_, _| Err(vec![59])).unwrap();
    assert!(matches!(denied, Reply::Kick(frame) if frame == [59]));
}
