//! Commands registered by a headless server. Only a successful /sync asks
//! the session writer to suspend play and start a new world stream.
use super::{
    chat_message, connection_for_player, enqueue_outbound, player_team, send_message_to_player,
    votes, Administration, DashMap, DynamicWorld, PendingConnection, SessionPlayer,
};
use crate::game::content::COLORS;
use std::fmt::Write;

struct Command {
    name: &'static str,
    parameters: &'static str,
    description: &'static str,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "help",
        parameters: "[page]",
        description: "Lists all commands.",
    },
    Command {
        name: "t",
        parameters: "<message...>",
        description: "Send a message only to your teammates.",
    },
    Command {
        name: "a",
        parameters: "<message...>",
        description: "Send a message only to admins.",
    },
    Command {
        name: "votekick",
        parameters: "[player] [reason...]",
        description: "Vote to kick a player with a valid reason.",
    },
    Command {
        name: "vote",
        parameters: "<y/n/c>",
        description: "Vote to kick the current player. Admins can cancel the voting with 'c'.",
    },
    Command {
        name: "sync",
        parameters: "",
        description: "Re-synchronize world state.",
    },
];

fn help(page: &str) -> String {
    if !page.is_empty() {
        match crate::engine::arc_number::index(page) {
            None => return "[scarlet]'page' must be a number.".into(),
            Some(1) => {}
            _ => return "[scarlet]'page' must be a number between[orange] 1[] and[orange] 1[scarlet].".into(),
        }
    }
    let mut result =
        "[orange]-- Commands Page[lightgray] 1[gray]/[lightgray]1[orange] --\n\n".to_string();
    for cmd in COMMANDS {
        let _ = writeln!(
            result,
            "[orange] /{}[white] {}[lightgray] - {}",
            cmd.name, cmd.parameters, cmd.description
        );
    }
    result
}

// Arc compares UTF-16 code units. Stop considering names that cannot be
// within two insertions, replacements or deletions of the typed command.
fn command_distance(input: &str, name: &str) -> usize {
    let columns = name.len();
    if input.encode_utf16().count().abs_diff(columns) > 2 {
        return 3;
    }
    let mut row: Vec<_> = (0..=columns).collect();
    for (i, ch) in input.encode_utf16().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, expected) in name.encode_utf16().enumerate() {
            let value = (previous + usize::from(ch != expected)).min(row[j].min(row[j + 1]) + 1);
            previous = std::mem::replace(&mut row[j + 1], value);
        }
    }
    row[columns]
}

fn unknown(verb: &str) -> String {
    let closest = COMMANDS
        .iter()
        .map(|cmd| (command_distance(verb, cmd.name), cmd.name))
        .min_by_key(|pair| pair.0);
    if let Some((0..=2, name)) = closest {
        format!("[scarlet]Unknown command. Did you mean \"[lightgray]{name}[]\"?")
    } else {
        "[scarlet]Unknown command. Check [lightgray]/help[scarlet].".into()
    }
}

fn parse_client_command(message: &str) -> Result<(&'static str, &str), String> {
    let raw = message.strip_prefix('/').unwrap_or(message);
    let (verb, mut args) = raw.split_once(' ').unwrap_or((raw, ""));
    let Some(cmd) = COMMANDS.iter().find(|cmd| cmd.name == verb) else {
        return Err(unknown(verb));
    };
    let missing = args.is_empty() && cmd.parameters.starts_with('<');
    let excess = match cmd.name {
        "help" | "vote" => {
            if let Some((first, rest)) = args.split_once(' ') {
                args = first;
                !rest.is_empty()
            } else {
                false
            }
        }
        "sync" => !args.is_empty(),
        _ => false,
    };
    if missing || excess {
        let how = if missing { "few" } else { "many" };
        return Err(format!(
            "[scarlet]Too {how} arguments. Usage:[lightgray] {verb}[gray] {}",
            cmd.parameters
        ));
    }
    Ok((cmd.name, args))
}

fn channel(
    world: &DynamicWorld,
    connections: &DashMap<i32, PendingConnection>,
    player: &SessionPlayer,
    message: &str,
    admin_only: bool,
    admin: &Administration,
) {
    let team = player_team(world, player);
    let prefix = if admin_only {
        "[#ff4000ff]<A> ".to_owned()
    } else {
        format!("[#{:08x}]<T> ", COLORS[usize::from(team)].team)
    };
    let Ok(frame) = chat_message(player, message, &prefix) else {
        return;
    };
    // Restrict the recipients to confirmed sessions. Recheck device grants
    // even if an idle session still holds its previous role in a snapshot.
    let roster: Vec<_> = world
        .player_sessions
        .iter()
        .map(|p| p.value().clone())
        .collect();
    for recipient in roster {
        let allowed = if admin_only {
            admin.session_admin(recipient.id, &recipient.uuid)
        } else {
            player_team(world, &recipient) == team
        };
        if allowed {
            if let Some(connection) = connections.get(&connection_for_player(recipient.id)) {
                enqueue_outbound(&connection, frame.clone(), false);
            }
        }
    }
}

pub(crate) fn handle_client_command(
    world: &DynamicWorld,
    connections: &DashMap<i32, PendingConnection>,
    player: &mut SessionPlayer,
    message: &str,
    admin: &Administration,
) -> bool {
    let reply = |value: &str| send_message_to_player(connections, player.id, value);
    let (cmd, args) = match parse_client_command(message) {
        Ok(parsed) => parsed,
        Err(error) => {
            reply(&error);
            return false;
        }
    };
    match cmd {
        "help" => reply(&help(args)),
        "a" if !player.admin => reply("[scarlet]You must be an admin to use this command."),
        "a" | "t" => channel(world, connections, player, args, cmd == "a", admin),
        "votekick" | "vote" => {
            votes::handle(world, connections, admin, player, cmd == "votekick", args)
        }
        "sync" => {
            if admin.allow_world_sync(&player.uuid, std::time::Instant::now()) {
                return true;
            }
            reply("[scarlet]You may only /sync every 5 seconds.");
        }
        _ => unreachable!("command list and dispatch must agree"),
    }
    false
}

use crate::network::packets::KickReason;
use crate::state::administration::ChatDecision;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(crate) enum ChatAction {
    Handled,
    Refresh,
    Disconnect {
        reason: KickReason,
        duration: Duration,
        blacklist: bool,
        warning: Option<Vec<u8>>,
    },
}

/// The transport cap includes commands. The text filter applies to public and
/// team messages, with a shared history across both channels and reconnects.
pub(crate) fn receive_chat(
    world: &DynamicWorld,
    connections: &DashMap<i32, PendingConnection>,
    player: &mut SessionPlayer,
    payload: &[u8],
    admin: &Administration,
    age: Duration,
) -> std::io::Result<ChatAction> {
    use crate::network::codec::Reads;
    if age < Duration::from_millis(500) {
        return Ok(ChatAction::Handled);
    }
    let limits = admin.limits();
    if !player.chat_rate.allow(2_000, limits.chat_spam_limit) {
        return Ok(ChatAction::Disconnect {
            reason: KickReason::Kick,
            duration: KickReason::Kick.cooldown(),
            blacklist: true,
            warning: None,
        });
    }
    let mut input = payload;
    let Ok(Some(raw)) = input.read_typeio_string() else {
        return Ok(ChatAction::Handled);
    };
    if !input.is_empty() || raw.encode_utf16().count() > 150 {
        return Ok(ChatAction::Handled);
    }
    let message = raw.replace('\n', "");
    let command = message.starts_with('/');
    if command && limits.log_commands {
        tracing::info!("<{}> {}", player.name, message);
    }
    let filtered = if command {
        message.strip_prefix("/t ").filter(|s| !s.is_empty())
    } else {
        Some(message.as_str())
    };
    if let Some(text) = filtered {
        match admin.filter_chat(&player.uuid, player.admin, text, Instant::now()) {
            ChatDecision::Allow => {}
            ChatDecision::Suppress(warning) => {
                send_message_to_player(connections, player.id, &warning);
                return Ok(ChatAction::Handled);
            }
            ChatDecision::Kick(warning) => {
                return Ok(ChatAction::Disconnect {
                    reason: KickReason::Custom("You have been kicked for spamming.".to_owned()),
                    duration: Duration::from_secs(120),
                    blacklist: false,
                    warning: Some(super::player_message_frame(&warning, None, None)?),
                })
            }
        }
    }
    if command {
        if handle_client_command(world, connections, player, &message, admin) {
            return Ok(ChatAction::Refresh);
        }
    } else {
        tracing::info!("<{}> {}", player.name, message);
        super::broadcast(
            connections,
            super::encode_chat_message2_frame(player, &message)?,
        );
    }
    Ok(ChatAction::Handled)
}
