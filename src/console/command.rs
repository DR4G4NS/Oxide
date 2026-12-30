pub use crate::engine::map_catalog::MapFilter;

#[derive(Debug, PartialEq)]
pub enum ServerCommand {
    Help,
    Status,
    HostRandom,
    Host {
        map: String,
        mode: String,
    },
    Stop,
    Exit,
    Maps(MapFilter),
    Save {
        slot: String,
    },
    /// Restore a native save and its active game clocks.
    LoadMsav {
        slot: String,
    },
    SaveMsav {
        slot: String,
    },
    Load {
        slot: String,
    },
    Kick {
        player: String,
    },
    Ban {
        target: String,
        kind: BanKind,
    },
    Info(String),
    Search(String),
    Unban {
        target: String,
    },
    Pardon {
        target: String,
    },
    Say {
        message: String,
    },
    GameOver,
    /// Immediate manual wave. This also runs when automatic waves are disabled.
    RunWave,
    FillItems {
        team: Option<String>,
    },
    DumpSettings,
    Yes,
    Waves {
        wave: Option<u32>,
    },
    Spawn {
        unit: String,
        count: u32,
        x: Option<i16>,
        y: Option<i16>,
    },
    Mode {
        mode: String,
    },
    Time {
        value: f32,
        seconds: bool,
    },
    /// `version` — prints the advertised protocol build and version type.
    Version,
    /// `rules [key [value]]` / `rules remove <key>` — inspect or set global
    /// rules overrides applied on every world load (official `rules`).
    Rules {
        key: Option<String>,
        value: Option<String>,
    },
    /// The original two-argument Oxide command patches individual fields.
    PatchTeams(String),
    /// `nextmap` — immediately rotates to the next map in the rotation.
    NextMap,
    Campaign(crate::state::CampaignCommand),
    /// Choose the next round without interrupting the active match.
    QueueMap(String),
    /// `saves` — lists the save slots found next to the active save file.
    Saves,
    /// `loadautosave` selects a native save or the legacy autosave1 slot.
    LoadAutosave,
    /// `reloadmaps` — rescans the maps directory and refreshes the rotation.
    ReloadMaps,
    /// `shuffle [none|all|custom|builtin]` — show or set the map shuffle mode.
    Shuffle {
        mode: Option<String>,
    },
    /// `players` — list connected players with id/uuid/ip (official parity).
    Players,
    /// `bans` — list all banned IPs and UUIDs.
    Bans,
    /// `pause [on|off]` / `resume` — pause or resume the simulation.
    Pause {
        on: bool,
    },
    /// `playerlimit [off|<n>]` — show or change the live player limit.
    PlayerLimit {
        limit: Option<u32>,
    },
    /// `whitelist [add|remove <uuid>|on|off]` — manage the whitelist.
    Whitelist {
        action: Option<WhitelistAction>,
    },
    /// `admin <add|remove> <uuid|name>` — manage persisted admins.
    Admin {
        add: bool,
        target: String,
    },
    /// `admins` — list all admins.
    Admins,
    /// `config [key [value...]]` — show/change runtime config.
    Config {
        key: Option<String>,
        value: Option<String>,
    },
    /// `team <player> <team>` — assign a connected player to a team.
    Team {
        player: String,
        team: String,
    },
    /// `subnet-ban [add|remove <address>]` — ban IP prefixes.
    SubnetBan {
        action: Option<BanListAction>,
    },
    /// `name-ban [add/remove/clear] [pattern]`
    NameBan(NameBanAction),
    /// `dos-ban [add|remove <ip>]` — manage DOS bans.
    DosBan {
        action: Option<BanListAction>,
    },
    Unknown(String),
}

/// How `ban <target>` should interpret its argument. Official syntax is
/// `ban <type-id/name/ip> <value>`; the shorthand `ban <name|uuid|ip>` is
/// resolved automatically (connected name first, then uuid, then IP).
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum BanKind {
    Auto,
    Ip,
    Id,
    Name,
}

#[derive(Debug, PartialEq)]
pub enum WhitelistAction {
    Add(String),
    Remove(String),
    Enable(bool),
}

#[derive(Debug, PartialEq)]
pub enum NameBanAction {
    List,
    Clear,
    Add(String),
    Remove(String),
}

#[derive(Debug, PartialEq)]
pub enum BanListAction {
    Add(String),
    Remove(String),
}

/// Leave spaces inside rule values intact, including nested strings.
fn rule_tail(mut line: &str, prefix: &[&str]) -> String {
    for token in prefix {
        line = line[token.len()..].trim_start();
    }
    line.to_owned()
}

fn parse_u32(text: &str) -> Option<u32> {
    text.parse::<u32>().ok()
}

fn parse_i16(text: &str) -> Option<i16> {
    text.parse::<i16>().ok()
}

fn parse_f32(text: &str) -> Option<f32> {
    text.parse::<f32>().ok()
}

fn parse_pause_arg(args: &[&str]) -> Option<bool> {
    match args {
        [] => Some(true),
        [arg] => match arg.to_lowercase().as_str() {
            "on" | "true" | "1" => Some(true),
            "off" | "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

// In registration order, so ties in edit distance resolve consistently.
const COMMANDS: &[&str] = &[
    "help",
    "version",
    "exit",
    "stop",
    "host",
    "maps",
    "reloadmaps",
    "status",
    "say",
    "pause",
    "rules",
    "dumpsettings",
    "fillitems",
    "playerlimit",
    "config",
    "subnet-ban",
    "name-ban",
    "whitelist",
    "shuffle",
    "nextmap",
    "campaign",
    "kick",
    "ban",
    "bans",
    "unban",
    "pardon",
    "admin",
    "admins",
    "players",
    "runwave",
    "loadautosave",
    "load",
    "save",
    "saves",
    "gameover",
    "info",
    "search",
    "yes",
    "dos-ban",
    "waves",
    "spawn",
    "team",
    "mode",
    "time",
    "save-msav",
    "load-msav",
    "resume",
    "quit",
];

fn distance(word: &str, command: &str) -> usize {
    let mut costs: Vec<_> = (0..=command.len()).collect();
    for (i, letter) in word.chars().enumerate() {
        let mut diagonal = costs[0];
        costs[0] = i + 1;
        for (j, candidate) in command.chars().enumerate() {
            let old = costs[j + 1];
            costs[j + 1] = (diagonal + usize::from(letter != candidate)).min(old.min(costs[j]) + 1);
            diagonal = old;
        }
    }
    costs[command.len()]
}

impl ServerCommand {
    /// Only suggest a corrected command if the unmodified arguments parse.
    /// Never reinterpret a valid command with bad arguments as another one.
    pub(super) fn suggest(line: &str) -> Option<(&'static str, Self)> {
        let input = line.trim();
        let verb = input.split_whitespace().next()?;
        let name = verb.to_ascii_lowercase();
        if COMMANDS.contains(&name.as_str()) || name.len() > 24 {
            return None;
        }
        let (edits, nearest) = COMMANDS
            .iter()
            .map(|&cmd| (distance(&name, cmd), cmd))
            .min_by_key(|x| x.0)?;
        if edits > 2 || nearest == "yes" {
            return None;
        }
        let corrected = Self::parse(&format!("{nearest}{}", &input[verb.len()..]))?;
        if matches!(corrected, Self::Unknown(_)) {
            return None;
        }
        Some((nearest, corrected))
    }

    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }

        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        let cmd = parts[0].to_lowercase();
        let args = &parts[1..];

        match cmd.as_str() {
            "help" | "?" => Some(ServerCommand::Help),
            "status" => Some(ServerCommand::Status),
            "campaign" => {
                use crate::state::CampaignCommand::*;
                Some(Self::Campaign(match args {
                    [] | ["status"] => Status,
                    ["play", sector, source @ ..] => Play {
                        sector: (*sector).to_owned(),
                        map: (!source.is_empty()).then(|| source.join(" ")),
                    },
                    ["launch", sector, options @ ..] => {
                        let mut selection = crate::state::LaunchSelection::default();
                        for (i, token) in options.iter().enumerate() {
                            if *token == "--schematic" {
                                if selection.core.is_some() || i + 1 == options.len() {
                                    return None;
                                }
                                selection.schematic = Some(options[i + 1..].join(" "));
                                break;
                            }
                            let (name, value) = token.split_once('=')?;
                            if name == "core" {
                                if value.is_empty()
                                    || selection.core.replace(value.to_owned()).is_some()
                                {
                                    return None;
                                }
                            } else {
                                let count = value.parse::<i32>().ok().filter(|n| *n >= 0)?;
                                selection.items.push((name.to_owned(), count));
                            }
                        }
                        Launch {
                            sector: (*sector).to_owned(),
                            selection,
                        }
                    }
                    ["rules", key, value] => Rule {
                        key: (*key).into(),
                        value: (*value).into(),
                    },
                    ["research", name] => Research((*name).to_owned()),
                    ["export", name] => Export((*name).to_owned()),
                    ["pads", "legacy"] => Pads { legacy: true },
                    ["pads", "modern"] => Pads { legacy: false },
                    _ => return None,
                }))
            }
            "host" => {
                use crate::state::game_state::GameMode;
                let (map, mode) = match args {
                    [] => return Some(ServerCommand::HostRandom),
                    [map @ .., mode] if !map.is_empty() && GameMode::from_name(mode).is_some() => {
                        (map.join(" "), (*mode).to_owned())
                    }
                    _ => (args.join(" "), "survival".to_owned()),
                };
                Some(ServerCommand::Host { map, mode })
            }
            "stop" => Some(ServerCommand::Stop),
            "exit" | "quit" => Some(ServerCommand::Exit),
            "maps" => match args {
                [] | ["custom"] => Some(Self::Maps(MapFilter::Custom)),
                ["default"] => Some(Self::Maps(MapFilter::Default)),
                ["all"] => Some(Self::Maps(MapFilter::All)),
                _ => None,
            },
            "save" => {
                let slot = args.first().copied().unwrap_or("1").to_string();
                Some(ServerCommand::Save { slot })
            }
            "save-msav" => {
                let slot = args.first().copied().unwrap_or("1").to_string();
                Some(ServerCommand::SaveMsav { slot })
            }
            "load-msav" => {
                let slot = args.first().copied().unwrap_or("1").to_owned();
                Some(ServerCommand::LoadMsav { slot })
            }
            "load" => {
                let slot = args.first().copied().unwrap_or("1").to_string();
                Some(ServerCommand::Load { slot })
            }
            "kick" => {
                let player = args.join(" ");
                Some(ServerCommand::Kick { player })
            }
            // Official: `ban <type-id/name/ip> <value>`. Shorthand:
            // `ban <name|uuid|ip>` resolves automatically.
            "ban" => match args {
                [target] => Some(ServerCommand::Ban {
                    target: (*target).to_string(),
                    kind: BanKind::Auto,
                }),
                [kind, target @ ..] if !target.is_empty() => {
                    let kind = match kind.to_lowercase().as_str() {
                        "ip" => BanKind::Ip,
                        "id" | "uuid" => BanKind::Id,
                        "name" => BanKind::Name,
                        _ => return Some(ServerCommand::Unknown(trimmed.to_string())),
                    };
                    Some(ServerCommand::Ban {
                        target: target.join(" "),
                        kind,
                    })
                }
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            "info" if !args.is_empty() => Some(Self::Info(
                trimmed[parts[0].len()..].trim_start().to_owned(),
            )),
            "search" if !args.is_empty() => Some(Self::Search(
                trimmed[parts[0].len()..].trim_start().to_owned(),
            )),
            "pardon" if args.len() == 1 => Some(Self::Pardon {
                target: args[0].to_owned(),
            }),
            "unban" if !args.is_empty() => Some(Self::Unban {
                target: args.join(" "),
            }),
            "say" => {
                let message = args.join(" ");
                Some(ServerCommand::Say { message })
            }
            "gameover" => Some(ServerCommand::GameOver),
            "runwave" if args.is_empty() => Some(Self::RunWave),
            "fillitems" => match args {
                [] => Some(Self::FillItems { team: None }),
                [team] => Some(Self::FillItems {
                    team: Some((*team).to_owned()),
                }),
                _ => None,
            },
            "dumpsettings" if args.is_empty() => Some(Self::DumpSettings),
            "yes" if args.is_empty() => Some(Self::Yes),
            "players" => Some(ServerCommand::Players),
            "bans" => Some(ServerCommand::Bans),
            "pause" => parse_pause_arg(args)
                .map(|on| ServerCommand::Pause { on })
                .or_else(|| Some(ServerCommand::Unknown(trimmed.to_string()))),
            "resume" => parse_pause_arg(&[])
                .map(|_| ServerCommand::Pause { on: false })
                .or_else(|| Some(ServerCommand::Unknown(trimmed.to_string()))),
            "playerlimit" => match args {
                [] => Some(ServerCommand::PlayerLimit { limit: None }),
                [text] if text.eq_ignore_ascii_case("off") => {
                    Some(ServerCommand::PlayerLimit { limit: Some(0) })
                }
                [text] => crate::engine::arc_number::nonnegative(text)
                    .filter(|&limit| limit != 0)
                    .map(|limit| ServerCommand::PlayerLimit { limit: Some(limit) })
                    .or_else(|| Some(ServerCommand::Unknown(trimmed.to_string()))),
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            "whitelist" => match args {
                [] => Some(ServerCommand::Whitelist { action: None }),
                [action] => match action.to_lowercase().as_str() {
                    "on" => Some(ServerCommand::Whitelist {
                        action: Some(WhitelistAction::Enable(true)),
                    }),
                    "off" => Some(ServerCommand::Whitelist {
                        action: Some(WhitelistAction::Enable(false)),
                    }),
                    _ => Some(ServerCommand::Unknown(trimmed.to_string())),
                },
                [action, uuid] => match action.to_lowercase().as_str() {
                    "add" => Some(ServerCommand::Whitelist {
                        action: Some(WhitelistAction::Add((*uuid).to_string())),
                    }),
                    "remove" => Some(ServerCommand::Whitelist {
                        action: Some(WhitelistAction::Remove((*uuid).to_string())),
                    }),
                    _ => Some(ServerCommand::Unknown(trimmed.to_string())),
                },
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            "admin" => match args {
                [action, target @ ..] if !target.is_empty() => match action.to_lowercase().as_str()
                {
                    "add" => Some(ServerCommand::Admin {
                        add: true,
                        target: target.join(" "),
                    }),
                    "remove" => Some(ServerCommand::Admin {
                        add: false,
                        target: target.join(" "),
                    }),
                    _ => Some(ServerCommand::Unknown(trimmed.to_string())),
                },
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            "admins" => Some(ServerCommand::Admins),
            "config" => match args {
                [] => Some(ServerCommand::Config {
                    key: None,
                    value: None,
                }),
                [key] => Some(ServerCommand::Config {
                    key: Some((*key).to_string()),
                    value: None,
                }),
                [key, ..] => {
                    // Arc treats the value as a single variadic parameter.
                    // Preserve spaces within announcements and startup lists.
                    let tail = trimmed[parts[0].len()..].trim_start();
                    Some(ServerCommand::Config {
                        key: Some((*key).to_string()),
                        value: Some(tail[key.len()..].trim_start().to_owned()),
                    })
                }
            },
            // `team <name...> <team>`: the team is the last argument, so names
            // with spaces work (runtime resolves names/uuid case-insensitively).
            "team" => match args.split_last() {
                Some((team, player)) if !player.is_empty() => Some(ServerCommand::Team {
                    player: player.join(" "),
                    team: (*team).to_string(),
                }),
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            "name-ban" => {
                // Do not normalize whitespace or escapes within a pattern.
                let pattern = || {
                    trimmed[parts[0].len()..].trim_start()[args[0].len()..]
                        .trim_start()
                        .to_owned()
                };
                match args {
                    [] => Some(Self::NameBan(NameBanAction::List)),
                    ["clear"] => Some(Self::NameBan(NameBanAction::Clear)),
                    ["add", _, ..] => Some(Self::NameBan(NameBanAction::Add(pattern()))),
                    ["remove", _, ..] => Some(Self::NameBan(NameBanAction::Remove(pattern()))),
                    _ => None,
                }
            }
            "subnet-ban" => match args {
                [] => Some(ServerCommand::SubnetBan { action: None }),
                [action, address] => match action.to_lowercase().as_str() {
                    "add" => Some(ServerCommand::SubnetBan {
                        action: Some(BanListAction::Add((*address).to_string())),
                    }),
                    "remove" => Some(ServerCommand::SubnetBan {
                        action: Some(BanListAction::Remove((*address).to_string())),
                    }),
                    _ => Some(ServerCommand::Unknown(trimmed.to_string())),
                },
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            "dos-ban" => match args {
                [] => Some(ServerCommand::DosBan { action: None }),
                [action, ip] => match action.to_lowercase().as_str() {
                    "add" => Some(ServerCommand::DosBan {
                        action: Some(BanListAction::Add((*ip).to_string())),
                    }),
                    "remove" => Some(ServerCommand::DosBan {
                        action: Some(BanListAction::Remove((*ip).to_string())),
                    }),
                    _ => Some(ServerCommand::Unknown(trimmed.to_string())),
                },
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            // `waves` alone dispatches the next wave (wave_time = 0);
            // `waves <n>` re-anchors the wave counter to n.
            "waves" => match args {
                [] => Some(ServerCommand::Waves { wave: None }),
                [text] => parse_u32(text).map(|wave| ServerCommand::Waves { wave: Some(wave) }),
                _ => None,
            },
            // `spawn <unit> <count> [x y]` spawns enemy (team 2) units.
            "spawn" => match args {
                [unit, count] => parse_u32(count).map(|count| ServerCommand::Spawn {
                    unit: (*unit).to_string(),
                    count,
                    x: None,
                    y: None,
                }),
                [unit, count, x, y] => match (parse_u32(count), parse_i16(x), parse_i16(y)) {
                    (Some(count), Some(x), Some(y)) => Some(ServerCommand::Spawn {
                        unit: (*unit).to_string(),
                        count,
                        x: Some(x),
                        y: Some(y),
                    }),
                    _ => None,
                },
                _ => None,
            },
            // `mode <survival|sandbox|pvp|attack|editor>` switches GameMode in vivo.
            "mode" => args.first().map(|mode| ServerCommand::Mode {
                mode: (*mode).to_string(),
            }),
            // `version` prints the advertised build/version type.
            "version" => Some(ServerCommand::Version),
            // `rules` / `rules <key> [value]` / `rules remove <key>`.
            "rules" => match args {
                [] => Some(ServerCommand::Rules {
                    key: None,
                    value: None,
                }),
                [key] => Some(ServerCommand::Rules {
                    key: Some((*key).to_string()),
                    value: None,
                }),
                ["add", key, value @ ..] if !value.is_empty() => Some(ServerCommand::Rules {
                    key: Some((*key).to_string()),
                    value: Some(rule_tail(trimmed, &parts[..3])),
                }),
                ["add", ..] => None,
                ["teams", ..] => Some(Self::PatchTeams(rule_tail(trimmed, &parts[..2]))),
                [key, ..] => Some(ServerCommand::Rules {
                    key: Some((*key).to_string()),
                    value: Some(rule_tail(trimmed, &parts[..2])),
                }),
            },
            "nextmap" if args.is_empty() => Some(Self::NextMap),
            "nextmap" => Some(Self::QueueMap(args.join(" "))),
            "saves" => Some(ServerCommand::Saves),
            "loadautosave" => Some(ServerCommand::LoadAutosave),
            "reloadmaps" => Some(ServerCommand::ReloadMaps),
            "shuffle" => match args {
                [] => Some(ServerCommand::Shuffle { mode: None }),
                [mode] => Some(ServerCommand::Shuffle {
                    mode: Some((*mode).to_string()),
                }),
                _ => Some(ServerCommand::Unknown(trimmed.to_string())),
            },
            // `time <n>` sets wave_time in ticks; `time <n> s|sec|seconds` in seconds.
            "time" => match args {
                [value] => parse_f32(value).map(|value| ServerCommand::Time {
                    value,
                    seconds: false,
                }),
                [value, unit] if matches!(*unit, "s" | "sec" | "seconds") => {
                    parse_f32(value).map(|value| ServerCommand::Time {
                        value,
                        seconds: true,
                    })
                }
                _ => None,
            },
            _ => Some(ServerCommand::Unknown(trimmed.to_string())),
        }
        .or_else(|| Some(ServerCommand::Unknown(trimmed.to_string())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_operator_requests_keep_paths_and_reject_incomplete_commands() {
        use crate::state::CampaignCommand::*;
        for (input, action) in [
            ("campaign", Status),
            ("campaign status", Status),
            ("campaign pads legacy", Pads { legacy: true }),
            ("campaign pads modern", Pads { legacy: false }),
            (
                "campaign rules difficulty hard",
                Rule {
                    key: "difficulty".into(),
                    value: "hard".into(),
                },
            ),
            (
                "campaign launch frozenForest lead=15 --schematic Starter Base.msch",
                Launch {
                    sector: "frozenForest".to_owned(),
                    selection: crate::state::LaunchSelection {
                        core: None,
                        items: vec![("lead".into(), 15)],
                        schematic: Some("Starter Base.msch".into()),
                    },
                },
            ),
            (
                "campaign play groundZero",
                Play {
                    sector: "groundZero".into(),
                    map: None,
                },
            ),
            (
                "campaign play erekir-10 My Maps/onset.msav",
                Play {
                    sector: "erekir-10".into(),
                    map: Some("My Maps/onset.msav".into()),
                },
            ),
            (
                "campaign research duct-router",
                Research("duct-router".into()),
            ),
            (
                "campaign export frozenForest",
                Export("frozenForest".into()),
            ),
        ] {
            assert_eq!(
                ServerCommand::parse(input),
                Some(ServerCommand::Campaign(action))
            );
        }
        for input in [
            "campaign play",
            "campaign status all",
            "campaign export",
            "campaign rules difficulty",
            "campaign rules fog true false",
            "campaign launch",
            "campaign launch onset lead=-1",
            "campaign launch frozenForest --schematic",
            "campaign launch frozenForest core=shard --schematic starter.msch",
            "campaign research x y",
            "campaign cheat",
        ] {
            assert_eq!(ServerCommand::parse(input), None);
        }
    }

    #[test]
    fn map_filters_and_named_rounds_preserve_multiword_names() {
        for (line, filter) in [
            ("maps", MapFilter::Custom),
            ("maps custom", MapFilter::Custom),
            ("maps default", MapFilter::Default),
            ("maps all", MapFilter::All),
        ] {
            assert_eq!(
                ServerCommand::parse(line),
                Some(ServerCommand::Maps(filter))
            );
        }
        assert_eq!(
            ServerCommand::parse("nextmap Ice Fields"),
            Some(ServerCommand::QueueMap("Ice Fields".into()))
        );
        assert_eq!(
            ServerCommand::parse("host Ice Fields attack"),
            Some(ServerCommand::Host {
                map: "Ice Fields".into(),
                mode: "attack".into(),
            })
        );
    }

    #[test]
    fn rule_assignment_keeps_spaces_and_distinguishes_team_patches() {
        let raw = r#"{1:{cheat:true}}"#;
        assert_eq!(
            ServerCommand::parse(&format!("rules teams {raw}")),
            Some(ServerCommand::PatchTeams(raw.into()))
        );
        for (input, key, value) in [
            ("rules add teams {1:{cheat:true}}", "teams", raw),
            (
                r#"rules    add   tags   {"a b":"one  two"}"#,
                "tags",
                r#"{"a b":"one  two"}"#,
            ),
            ("rules   mission   Aim  here", "mission", "Aim  here"),
        ] {
            assert_eq!(
                ServerCommand::parse(input),
                Some(ServerCommand::Rules {
                    key: Some(key.into()),
                    value: Some(value.into())
                })
            );
        }
    }

    #[test]
    fn parses_the_p2_operational_commands() {
        assert!(matches!(
            ServerCommand::parse("version"),
            Some(ServerCommand::Version)
        ));
        match ServerCommand::parse("rules") {
            Some(ServerCommand::Rules {
                key: None,
                value: None,
            }) => {}
            other => panic!("rules bare: {other:?}"),
        }
        match ServerCommand::parse("rules infiniteResources true") {
            Some(ServerCommand::Rules {
                key: Some(key),
                value: Some(value),
            }) => {
                assert_eq!(key, "infiniteResources");
                assert_eq!(value, "true");
            }
            other => panic!("rules set: {other:?}"),
        }
        assert!(matches!(
            ServerCommand::parse(r#"rules add loadout [{"item":"copper", "amount":42}]"#),
            Some(ServerCommand::Rules { key: Some(key), value: Some(value) })
                if key == "loadout" && value == r#"[{"item":"copper", "amount":42}]"#
        ));
        match ServerCommand::parse("rules remove buildSpeedMultiplier") {
            Some(ServerCommand::Rules {
                key: Some(key),
                value: Some(value),
            }) => {
                assert_eq!(key, "remove");
                assert_eq!(value, "buildSpeedMultiplier");
            }
            other => panic!("rules remove: {other:?}"),
        }
        assert!(matches!(
            ServerCommand::parse("nextmap"),
            Some(ServerCommand::NextMap)
        ));
        assert!(matches!(
            ServerCommand::parse("saves"),
            Some(ServerCommand::Saves)
        ));
        assert!(matches!(
            ServerCommand::parse("loadautosave"),
            Some(ServerCommand::LoadAutosave)
        ));
        assert!(matches!(
            ServerCommand::parse("reloadmaps"),
            Some(ServerCommand::ReloadMaps)
        ));
        match ServerCommand::parse("shuffle all") {
            Some(ServerCommand::Shuffle { mode: Some(mode) }) => assert_eq!(mode, "all"),
            other => panic!("shuffle: {other:?}"),
        }
        assert!(matches!(
            ServerCommand::parse("shuffle"),
            Some(ServerCommand::Shuffle { mode: None })
        ));
    }
}
