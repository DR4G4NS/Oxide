use crate::console::command::{
    BanKind, BanListAction, MapFilter, NameBanAction, ServerCommand, WhitelistAction,
};
use crate::engine::tick::TickEngine;
use crate::network::packets::KickReason;
use crate::network::world::{NetworkControl, RuntimeCommand};
use crate::state::administration::Administration;
use crate::state::game_state::{GameMode, GameState};
use std::io::BufRead;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use tracing::{info, warn};

// Keep the handler's established println-style call sites readable while
// allowing the TUI to capture their output without redirecting process-wide
// stdout. In classic/headless mode `write_line` still writes to stdout.
macro_rules! println {
    ($($arg:tt)*) => {
        crate::console::output::write_line(format!($($arg)*))
    };
}

fn rule_value(raw: &str) -> serde_json::Value {
    if let Ok(value) = serde_json::from_str(raw) {
        return value;
    }
    if raw.starts_with(['{', '[']) {
        if let Ok(value) = serde_json::from_str(&crate::engine::arc_json::arc_json_to_strict(raw)) {
            return value;
        }
    }
    if raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("false") {
        return serde_json::Value::Bool(raw.eq_ignore_ascii_case("true"));
    }
    serde_json::Value::String(raw.to_owned())
}

pub struct ConsoleHandler {
    pub state: GameState,
    pub admin: Administration,
    pub tick_engine: Arc<TickEngine>,
    pub network: NetworkControl,
    suggested: parking_lot::Mutex<Option<ServerCommand>>,
}

impl ConsoleHandler {
    pub fn new(
        state: GameState,
        admin: Administration,
        tick_engine: Arc<TickEngine>,
        network: NetworkControl,
    ) -> Self {
        Self {
            state,
            admin,
            tick_engine,
            network,
            suggested: parking_lot::Mutex::new(None),
        }
    }

    /// Capture once. A command that changes startCommands takes effect only
    /// on the following boot. Arc does not trim spaces after the comma.
    pub async fn run_startup_commands(&self) -> bool {
        let commands = self.admin.hosting().start_commands;
        for line in commands.trim_end_matches(',').split_terminator(',') {
            if line.starts_with(char::is_whitespace) || line.is_empty() {
                warn!("Invalid startup command: '{line}'");
                continue;
            }
            if let Some(command) = ServerCommand::parse(line) {
                if self.handle_command(command).await {
                    return true;
                }
            }
        }
        false
    }

    fn map_catalog(&self) -> crate::engine::map_catalog::MapCatalog {
        crate::engine::map_catalog::MapCatalog::installed(self.state.campaign_archive.as_ref())
    }

    pub async fn run_interactive_loop(&self) {
        info!("Mindustry Headless Console Ready. Type 'help' for commands.");
        // A pending Tokio stdin read cannot be cancelled at runtime shutdown.
        // A service manager may keep the pipe open while sending SIGTERM.
        let (tx, mut lines) = tokio::sync::mpsc::channel(32);
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.blocking_send(line).is_err() {
                    break;
                }
            }
        });

        // Rolling UPS sampling state for the extended `status` command.
        let mut last_status_sample = Instant::now();
        let mut last_status_ticks = self.tick_engine.total_ticks.load(Ordering::Relaxed);

        while let Some(line) = lines.recv().await {
            if let Some(cmd) = ServerCommand::parse(&line) {
                if matches!(cmd, ServerCommand::Status | ServerCommand::Help) {
                    self.suggested.lock().take();
                }
                match cmd {
                    ServerCommand::Status => {
                        // The status sampling state lives in the loop so UPS
                        // is measured between consecutive `status` commands.
                        self.status(&mut last_status_sample, &mut last_status_ticks);
                    }
                    ServerCommand::Help => {
                        self.print_help();
                    }
                    other => {
                        if self.handle_command(other).await {
                            return;
                        }
                    }
                }
            }
        }

        // Services commonly run without an attached stdin. EOF must not tear
        // down the Tokio runtime (and therefore every network listener).
        info!("Console input closed; server will continue until SIGINT/SIGTERM.");
        std::future::pending::<()>().await;
    }

    fn print_help(&self) {
        println!("--- Mindustry Server Commands ---");
        println!("help               - Display this help message");
        println!("status             - Print server CPU/TPS and player stats");
        println!("runwave            - Spawn the next wave immediately");
        println!("fillitems [team]   - Fill the team's shared core inventory");
        println!("dumpsettings       - List server settings");
        println!("yes                - Run the most recent suggested command");
        println!("players            - List connected players (name/uuid/ip/admin)");
        println!("campaign rules <field> <value> - Update the current planet's campaign settings");
        println!("campaign launch <sector> [item=count ...] [core=name | --schematic path.msch]");
        println!("campaign status | play <sector> [map] | research <name> | export <sector> | pads <modern|legacy>");
        println!("host [map] [mode]  - Start hosting or hot-switch map");
        println!("stop               - Disconnect all players and stop hosting");
        println!("exit / quit        - Flush saves and shutdown server");
        println!("maps [custom/default/all] - List available maps");
        println!("save <slot>        - Save game state");
        println!("load <slot>        - Load an Oxide JSON checkpoint");
        println!("save-msav <slot>   - Export a native Mindustry save");
        println!("load-msav <slot>   - Resume a native Mindustry save");
        println!("kick <player>      - Kick player");
        println!("ban <name|uuid|ip> - Ban and immediately kick (ban ip <ip> / ban id <uuid>)");
        println!("unban <uuid|ip>    - Remove a ban");
        println!("pardon <uuid>      - Clear a temporary kick");
        println!("info <id|ip|name>  - Show a player's connection history");
        println!("search <text>      - Look for part of a previous name");
        println!("bans               - List banned IPs and UUIDs");
        println!("pause [on|off]     - Pause or resume the simulation");
        println!("playerlimit [n]    - Show or change the live player limit (off to disable)");
        println!("whitelist          - List whitelist; whitelist add|remove <uuid>; on|off");
        println!("admin <add|remove> <uuid|name> - Manage admins");
        println!("admins             - List all admins");
        println!("config [k [v]]     - Show/change name, desc, build, versionType, maxPlayers");
        println!("name-ban [add|remove|clear] [regex] - Filter connecting names");
        println!("subnet-ban [add|remove <prefix>] - Ban an IP prefix");
        println!("dos-ban [add|remove <ip>] - Manage DOS bans");
        println!("say <message>      - Broadcast chat message");
        println!("gameover           - Trigger game over");
        println!("waves [n]          - Dispatch next wave, or set wave counter to n");
        println!("spawn <u> <n> [x y]- Spawn n enemy units");
        println!("mode <mode>        - Switch GameMode live (survival/sandbox/pvp/attack/editor)");
        println!("time <n> [s]       - Set wave countdown in ticks (or seconds with s)");
        println!("version            - Print the advertised protocol build and type");
        println!("rules [add k v]    - Inspect/set global rules (rules remove <k>)");
        println!("nextmap [name]     - Queue a named map, or advance now without a name");
        println!("saves              - List save slots");
        println!("loadautosave       - Recover a native autosave or the autosave1 checkpoint");
        println!("reloadmaps         - Rescan the maps directory and refresh the rotation");
        println!("shuffle [m]        - Show/set shuffle mode (none/all/custom/builtin)");
    }

    /// Shared command dispatch for the dashboard and the line console.
    /// Returns `true` when the operator requests a graceful process exit.
    /// The caller owns the event loop, which lets a TUI restore raw mode and
    /// the alternate screen before `main` returns.
    pub async fn handle_command(&self, cmd: ServerCommand) -> bool {
        let previous = self.suggested.lock().take();
        let cmd = match cmd {
            ServerCommand::Yes => match previous {
                Some(command) => command,
                None => {
                    println!("No suggested command to run.");
                    return false;
                }
            },
            cmd => cmd,
        };
        match cmd {
            ServerCommand::Help => self.print_help(),
            ServerCommand::Status => {
                let mut sample = Instant::now();
                let mut ticks = self.tick_engine.total_ticks.load(Ordering::Relaxed);
                self.status(&mut sample, &mut ticks);
            }
            ServerCommand::HostRandom => {
                let previous = self.state.map_name.read().clone();
                if let Some(map) = self
                    .admin
                    .random_host(&previous, self.state.campaign_archive.as_ref())
                {
                    info!("Randomized next map to '{}'", map);
                    self.network.send(RuntimeCommand::HostMap {
                        map,
                        mode: "survival".into(),
                    });
                } else {
                    warn!("No survival map available in the selected shuffle mode");
                }
            }
            ServerCommand::Host { map, mode } => {
                info!(
                    "Hosting map '{}' [{}] requested; hot-swapping the world...",
                    map, mode
                );
                self.network.send(RuntimeCommand::HostMap { map, mode });
            }
            ServerCommand::Stop => {
                self.stop_all();
            }
            ServerCommand::Exit => return true,
            ServerCommand::Maps(filter) => {
                println!("Loaded map: {}", self.state.map_name.read());
                let maps = self.map_catalog().names(filter);
                if maps.is_empty() {
                    println!("{:?} maps: <none>", filter);
                } else {
                    println!("{:?} maps: {}", filter, maps.join(", "));
                }
            }
            ServerCommand::Save { slot } => {
                self.network.send(RuntimeCommand::Save(slot));
            }
            ServerCommand::SaveMsav { slot } => {
                self.network.send(RuntimeCommand::SaveMsav(slot));
            }
            ServerCommand::LoadMsav { slot } => {
                self.network.send(RuntimeCommand::LoadMsav(slot));
            }
            ServerCommand::Load { slot } => {
                self.network.send(RuntimeCommand::Load(slot));
            }
            ServerCommand::Kick { player } => {
                self.network.send(RuntimeCommand::Kick {
                    target: player,
                    reason: KickReason::Kick,
                });
            }
            ServerCommand::Ban { target, kind } => {
                self.ban_target(&target, kind);
            }
            ServerCommand::Info(query) => self.show_player_info(&query, false),
            ServerCommand::Search(query) => self.show_player_info(&query, true),
            ServerCommand::Unban { target } => self.unban_target(&target),
            ServerCommand::Pardon { target } => {
                if self.admin.pardon_kick(&target) {
                    println!("Pardoned player: {target}");
                } else {
                    println!("That ID could not be found.");
                }
            }
            ServerCommand::Say { message } => {
                self.network.send(RuntimeCommand::Say(message));
            }
            ServerCommand::GameOver => self.network.send(RuntimeCommand::GameOver),
            ServerCommand::Players => {
                self.list_players();
            }
            ServerCommand::Bans => {
                self.list_bans();
            }
            ServerCommand::Pause { on } => {
                self.set_paused(on);
            }
            ServerCommand::Team { player, team } => {
                self.network.send(RuntimeCommand::SetTeam { player, team });
            }
            ServerCommand::PlayerLimit { limit } => {
                self.set_player_limit(limit);
            }
            ServerCommand::Whitelist { action } => {
                self.manage_whitelist(action);
            }
            ServerCommand::Admin { add, target } => {
                self.manage_admin(add, &target);
            }
            ServerCommand::Admins => {
                let admins = self.admin.admins_list();
                if admins.is_empty() {
                    println!("No admins have been found.");
                } else {
                    println!("Admins:");
                    for uuid in admins {
                        let name = self
                            .admin
                            .find_connected_by_uuid(&uuid)
                            .map(|player| player.name)
                            .unwrap_or_else(|| "<offline>".to_string());
                        println!(" - {} / ID: {}", name, uuid);
                    }
                }
            }
            ServerCommand::Config { key, value } => {
                self.manage_config(key.as_deref(), value.as_deref());
            }
            ServerCommand::NameBan(action) => match action {
                NameBanAction::List => {
                    let names = self.admin.banned_names_list();
                    let patterns = self.admin.name_patterns();
                    if patterns.is_empty() && names.is_empty() {
                        println!("No names are banned.");
                    }
                    for pattern in patterns {
                        println!("Regex: {pattern}");
                    }
                    for name in names {
                        println!("Literal: {name}");
                    }
                }
                NameBanAction::Add(pattern) => match self.admin.add_name_pattern(&pattern) {
                    Ok(true) => println!("Banned names by regex: {pattern}"),
                    Ok(false) => println!("That name regex is already banned."),
                    Err(error) => println!("Invalid name regex: {error}"),
                },
                NameBanAction::Remove(pattern) => {
                    if self.admin.remove_name_pattern(&pattern) || self.admin.pardon_name(&pattern)
                    {
                        println!("Removed name ban: {pattern}");
                    } else {
                        println!("That name is not banned.");
                    }
                }
                NameBanAction::Clear => {
                    self.admin.clear_name_bans();
                    println!("Cleared name bans.");
                }
            },
            ServerCommand::SubnetBan { action } => match action {
                None => {
                    let subnets = self.admin.subnet_bans_list();
                    if subnets.is_empty() {
                        println!("Subnets banned: <none>");
                    } else {
                        println!("Subnets banned:");
                        for subnet in subnets {
                            println!("\t{}", subnet);
                        }
                    }
                }
                Some(BanListAction::Add(address)) => {
                    if self.admin.subnet_bans.contains(&address) {
                        warn!("That subnet is already banned.");
                    } else {
                        self.admin.add_subnet_ban(&address);
                        info!("Banned subnet {}", address);
                    }
                }
                Some(BanListAction::Remove(address)) => {
                    if self.admin.remove_subnet_ban(&address) {
                        info!("Unbanned subnet {}", address);
                    } else {
                        warn!("That subnet isn't banned.");
                    }
                }
            },
            ServerCommand::DosBan { action } => match action {
                None => {
                    let dos = self.admin.dos_banned_ips_list();
                    if dos.is_empty() {
                        println!("DOS bans: <none>");
                    } else {
                        println!("DOS bans:");
                        for ip in dos {
                            println!("\t{}", ip);
                        }
                    }
                }
                Some(BanListAction::Add(ip)) => {
                    self.admin.add_dos_ban(&ip);
                    info!("Dos banned: {}", ip);
                }
                Some(BanListAction::Remove(ip)) => {
                    if self.admin.remove_dos_ban(&ip) {
                        info!("Removed dos ban: {}", ip);
                    } else {
                        warn!("That IP is not DOS-banned.");
                    }
                }
            },
            ServerCommand::RunWave => self.network.send(RuntimeCommand::RunWave),
            ServerCommand::FillItems { team } => self.network.send(RuntimeCommand::FillItems(team)),
            ServerCommand::DumpSettings => {
                self.manage_config(None, None);
                println!(
                    "| strictContent: {}",
                    self.state.strict_mode.load(Ordering::Relaxed)
                );
                println!("| shuffle: {}", self.admin.shuffle_mode());
                println!(
                    "| autosaveIntervalSeconds: {}",
                    self.admin.autosave_interval_secs()
                );
                println!("| roundWaitTicks: {}", self.admin.round_wait_ticks());
                println!("| mapRotation: {:?}", self.admin.map_list());
                println!("| mapIndex: {}", self.admin.map_index());
                for (key, value) in self.admin.rules_overrides_snapshot() {
                    println!("| rules.{key}: {value}");
                }
            }
            ServerCommand::Yes => unreachable!("suggestions cannot chain"),
            ServerCommand::Waves { wave } => self.network.send(RuntimeCommand::Waves(wave)),
            ServerCommand::Spawn { unit, count, x, y } => {
                self.network
                    .send(RuntimeCommand::SpawnEnemy { unit, count, x, y });
            }
            ServerCommand::Mode { mode } => {
                let game_mode = GameMode::from_name(&mode);
                match game_mode {
                    Some(_) => self.network.send(RuntimeCommand::SetMode { mode }),
                    None => {
                        warn!("Unknown game mode '{}'; leaving mode unchanged", mode);
                        println!(
                            "Unknown mode '{}'. Valid: survival, sandbox, pvp, attack, editor.",
                            mode
                        );
                    }
                }
            }
            ServerCommand::Time { value, seconds } => {
                self.network
                    .send(RuntimeCommand::WaveTimer { value, seconds });
            }
            ServerCommand::Version => {
                println!(
                    "Oxide {} (build {}, type {})",
                    self.admin.server_name(),
                    self.admin.server_build(),
                    self.admin.server_version_type()
                );
            }
            ServerCommand::Rules { key, value } => {
                self.rules_command(key.as_deref(), value.as_deref());
            }
            ServerCommand::PatchTeams(raw) => {
                self.network
                    .send(RuntimeCommand::PatchTeams(rule_value(&raw)));
            }
            ServerCommand::QueueMap(name) => {
                let map = self.map_catalog().lookup(&name).or_else(|| {
                    self.state.campaign_archive.as_ref()?;
                    crate::engine::map_catalog::MapCatalog::installed(None).lookup(&name)
                });
                if let Some(map) = map {
                    println!("Queued next map: {}", map);
                    self.admin.queue_map(map);
                } else {
                    println!("No map '{}' found.", name);
                }
            }
            ServerCommand::Campaign(command) => {
                self.network.send(RuntimeCommand::Campaign(command));
            }
            ServerCommand::NextMap => {
                self.network.send(RuntimeCommand::NextMap);
                println!("Advancing to the next map in the rotation.");
            }
            ServerCommand::Saves => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                self.network.send(RuntimeCommand::ListSaves(tx));
                match rx.await {
                    Ok(Ok(files)) if files.is_empty() => println!("Save slots: <none>"),
                    Ok(Ok(files)) => println!("Save slots: {}", files.join(", ")),
                    Ok(Err(err)) => warn!("Could not list save slots: {}", err),
                    Err(_) => warn!("Network runtime is not available"),
                }
            }
            ServerCommand::LoadAutosave => self.network.send(RuntimeCommand::LoadAutosave),
            ServerCommand::ReloadMaps => {
                let maps = self.map_catalog().names(MapFilter::All);
                self.admin.set_map_list(maps.clone());
                println!("Reloaded {} maps into the rotation.", maps.len());
            }
            ServerCommand::Shuffle { mode } => match mode {
                None => {
                    println!("Shuffle mode is currently '{}'.", self.admin.shuffle_mode());
                }
                Some(mode) => {
                    if self.admin.set_shuffle_mode(&mode) {
                        println!("Shuffle mode set to '{}'.", mode);
                    } else {
                        println!(
                            "Invalid shuffle mode '{}'. Valid: none, all, custom, builtin.",
                            mode
                        );
                    }
                }
            },
            ServerCommand::Unknown(u) => {
                if let Some((name, command)) = ServerCommand::suggest(&u) {
                    *self.suggested.lock() = Some(command);
                    println!("Command not found. Did you mean '{name}'? Type 'yes' to run it.");
                } else {
                    println!("Unknown command: '{}'. Type 'help' for command list.", u);
                }
            }
        }
        false
    }

    /// `rules [key [value]]` / `rules remove <key>`: inspects or mutates the
    /// global rules overrides (official `rules` command).
    fn rules_command(&self, key: Option<&str>, value: Option<&str>) {
        match (key, value) {
            (None, _) => {
                let overrides = self.admin.rules_overrides_snapshot();
                if overrides.is_empty() {
                    println!("Global rules overrides: <none>");
                } else {
                    println!("Global rules overrides:");
                    for (key, value) in overrides {
                        println!("\t{} = {}", key, value);
                    }
                }
            }
            (Some("remove"), Some(target)) => {
                self.network.send(RuntimeCommand::SetRule {
                    key: target.to_string(),
                    value: None,
                });
            }
            (Some(key), Some(raw_value)) => {
                let value = rule_value(raw_value);
                self.network.send(RuntimeCommand::SetRule {
                    key: key.to_string(),
                    value: Some(value),
                });
            }
            (Some(_), None) => {
                println!("Usage: rules [key [value]] | rules remove <key>");
            }
        }
    }

    fn status(&self, last_status_sample: &mut Instant, last_status_ticks: &mut u64) {
        let total_ticks = self.tick_engine.total_ticks.load(Ordering::Relaxed);
        let is_active = self.state.is_active();
        let map = self.state.map_name.read().clone();
        let players = self.state.players_count.load(Ordering::Relaxed);
        let limit = self.admin.get_player_limit();
        let wave = self.state.wave.load(Ordering::Relaxed);
        let wave_time = *self.state.wave_time.read();
        let enemies = self.state.enemies_count.load(Ordering::Relaxed);
        let core_health = *self.state.core_health.read();
        let mode = *self.state.mode.read();

        // Rolling UPS sample: ticks processed by the tick engine since the
        // previous `status` invocation.
        let now = Instant::now();
        let elapsed = now.duration_since(*last_status_sample).as_secs_f64();
        let delta_ticks = total_ticks.saturating_sub(*last_status_ticks);
        *last_status_ticks = total_ticks;
        *last_status_sample = now;
        let ups = if elapsed > 0.0 {
            delta_ticks as f64 / elapsed
        } else {
            0.0
        };

        println!("--- Server Status ---");
        println!("Status: {}", if is_active { "HOSTING" } else { "STOPPED" });
        println!("Paused: {}", self.state.is_paused.load(Ordering::Relaxed));
        println!("Map: {}", map);
        println!("Game Mode: {:?}", mode);
        println!(
            "Players: {}/{}",
            players,
            if limit == 0 {
                "Unlimited".to_string()
            } else {
                limit.to_string()
            }
        );
        println!("Wave: {}", wave);
        println!("Wave Timer: {:.1} ticks remaining", wave_time);
        println!("Enemies Alive: {}", enemies);
        println!("Core Health: {:.0}", core_health);
        println!("Total Ticks Processed: {}", total_ticks);
        println!("Target TPS: {}", self.tick_engine.target_tps);
        println!("UPS (since last status): {:.1}", ups);
        println!("CPU Multithreading: Rayon Worker Pool Active");
        // P2: world-loop metrics (the authoritative game loop, distinct from
        // the TickEngine fixed loop).
        println!(
            "World Loop Iterations: {}",
            self.state.world_ticks.load(Ordering::Relaxed)
        );
        println!(
            "World Tick Duration: {:.1} ms (max {:.1} ms)",
            self.state.world_tick_us.load(Ordering::Relaxed) as f64 / 1000.0,
            self.state.world_tick_max_us.load(Ordering::Relaxed) as f64 / 1000.0
        );
        println!(
            "Dropped Outbound Frames: {}",
            self.state.dropped_frames_total.load(Ordering::Relaxed)
        );
    }

    /// `players`: official format `[A] name / ID: uuid / IP: ip`.
    fn list_players(&self) {
        let players = self.admin.connected_players_list();
        if players.is_empty() {
            println!("No players are currently in the server.");
            return;
        }
        println!("Players: {}", players.len());
        for player in players {
            let marker = if self.admin.connected_admin(&player.uuid) {
                "[A]"
            } else {
                "[P]"
            };
            println!(
                " {} {} / ID: {} / IP: {}",
                marker, player.name, player.uuid, player.ip
            );
        }
    }

    fn list_bans(&self) {
        let uuids = self.admin.banned_uuids_list();
        if uuids.is_empty() {
            println!("No ID-banned players have been found.");
        } else {
            println!("Banned players [ID]:");
            for uuid in uuids {
                println!("  {}", uuid);
            }
        }
        let ips = self.admin.banned_ips_list();
        if ips.is_empty() {
            println!("No IP-banned players have been found.");
        } else {
            println!("Banned players [IP]:");
            for ip in ips {
                println!("  {}", ip);
            }
        }
    }

    /// Explicit ID, name and address bans follow ServerControl. Keep the
    /// combined name + address shorthand supported by earlier Oxide versions.
    fn ban_target(&self, target: &str, kind: BanKind) {
        let resolved = self.resolve_ban_target(target, kind);
        let Some((uuid, ip, kick_name)) = resolved else {
            match kind {
                BanKind::Name => {
                    warn!(
                        "No online player named '{}'. Use 'ban id <uuid>' to ban an offline player.",
                        target
                    );
                }
                _ => warn!("Could not ban '{}': no matching player/IP/UUID", target),
            }
            return;
        };
        if let Some(uuid) = &uuid {
            self.admin.ban_uuid(uuid);
        }
        if let Some(ip) = &ip {
            self.admin.ban_ip(ip);
        }
        if let Some(name) = &kick_name {
            self.network.send(RuntimeCommand::Kick {
                target: name.clone(),
                reason: KickReason::Banned,
            });
            info!("Banned and kicked connected player '{}'", name);
        } else {
            info!("Banned '{}' (no connected player to kick)", target);
        }
    }

    fn resolve_ban_target(
        &self,
        target: &str,
        kind: BanKind,
    ) -> Option<(Option<String>, Option<String>, Option<String>)> {
        match kind {
            BanKind::Auto => {
                // Connected name first, then IP-shaped, then raw UUID.
                if let Some(player) = self.admin.find_connected_by_name(target) {
                    return Some((Some(player.uuid), Some(player.ip), Some(player.name)));
                }
                let kind = if target.parse::<std::net::IpAddr>().is_ok() {
                    BanKind::Ip
                } else {
                    BanKind::Id
                };
                self.resolve_ban_target(target, kind)
            }
            BanKind::Ip => {
                let ip = target
                    .parse::<std::net::IpAddr>()
                    .ok()?
                    .to_canonical()
                    .to_string();
                Some((None, Some(ip.clone()), Some(ip)))
            }
            BanKind::Id => {
                let name = self.admin.find_connected_by_uuid(target).map(|p| p.name);
                Some((Some(target.to_owned()), None, name))
            }
            BanKind::Name => self.admin.find_connected_by_name(target).map(|player| {
                // banPlayer short-circuits on the first successful ID ban.
                let ip = self
                    .admin
                    .banned_uuids
                    .contains(&player.uuid)
                    .then_some(player.ip);
                (Some(player.uuid), ip, Some(player.name))
            }),
        }
    }

    fn show_player_info(&self, query: &str, partial: bool) {
        let matches = self.admin.player_lookup(query, partial);
        if matches.is_empty() {
            println!("Nobody with that name could be found.");
            return;
        }
        println!("Players found: {}", matches.len());
        for (index, (uuid, player)) in matches.iter().enumerate() {
            println!("[{index}] {:?} / UUID {uuid}", player.plain_name());
            if !partial {
                println!("  Last name: {:?}", player.last_name);
                println!("  All names used: {:?}", player.names);
                println!("  IP: {}", player.last_ip);
                println!("  All IPs used: {:?}", player.ips);
                println!("  Times joined: {}", player.times_joined);
                println!("  Times kicked: {}", player.times_kicked);
            }
        }
    }

    /// `unban <uuid|name|ip>`: pardons by connected name, uuid and/or IP.
    fn unban_target(&self, target: &str) {
        if target.is_empty() {
            warn!("Usage: unban <uuid|name|ip>");
            return;
        }
        let mut removed = false;
        if let Some(player) = self.admin.find_connected_by_name(target) {
            removed |= self.admin.pardon_uuid(&player.uuid);
            removed |= self.admin.pardon_ip(&player.ip);
        }
        if let Ok(ip) = target.parse::<std::net::IpAddr>() {
            removed |= self.admin.pardon_ip(&ip.to_canonical().to_string());
        }
        if !removed {
            removed = self.admin.pardon_ip(target) || self.admin.pardon_uuid(target);
        }
        if removed {
            info!("Unbanned player: {}", target);
            println!("Unbanned player: {}", target);
        } else {
            warn!("That IP/ID is not banned: {}", target);
        }
    }

    /// `pause [on|off]` / `resume`: flips the simulation flag through the
    /// runtime channel. The listener's `RuntimeCommand::Pause` handler clears
    /// the PvP auto-pause marker (so a manual pause is never overridden) and
    /// the world simulation loop gates on `state.is_active()` (which includes
    /// `!is_paused`); StateSnapshot already transmits `is_paused`.
    fn set_paused(&self, on: bool) {
        if !self.state.is_hosting.load(Ordering::SeqCst) {
            warn!("Cannot pause without a game running.");
            return;
        }
        self.network.send(RuntimeCommand::Pause(on));
        if on {
            info!("Game paused.");
            println!("Game paused.");
        } else {
            info!("Game unpaused.");
            println!("Game unpaused.");
        }
    }

    /// `playerlimit [off|<n>]`: hot-change of the admission cap.
    fn set_player_limit(&self, limit: Option<u32>) {
        match limit {
            None => {
                let current = self.admin.get_player_limit();
                println!(
                    "Player limit is currently {}.",
                    if current == 0 {
                        "off".to_string()
                    } else {
                        current.to_string()
                    }
                );
            }
            Some(0) => {
                self.admin.set_player_limit(0);
                info!("Player limit disabled.");
                println!("Player limit disabled.");
            }
            Some(limit) => {
                self.admin.set_player_limit(limit);
                info!("Player limit is now {}.", limit);
                println!("Player limit is now {}.", limit);
            }
        }
    }

    /// `whitelist [add|remove <uuid>|on|off]`: management + persistence.
    /// ConnectPacket enforcement (KickReason.whitelist = 13) is the
    /// orchestrator's listener.rs integration; see console_impl.md.
    fn manage_whitelist(&self, action: Option<WhitelistAction>) {
        match action {
            None => {
                println!(
                    "Whitelist {}.",
                    if self.admin.is_whitelist_enabled() {
                        "enabled"
                    } else {
                        "disabled"
                    }
                );
                let whitelist = self.admin.whitelist_list();
                if whitelist.is_empty() {
                    println!("No whitelisted players found.");
                } else {
                    println!("Whitelist:");
                    for uuid in whitelist {
                        let name = self
                            .admin
                            .find_connected_by_uuid(&uuid)
                            .map(|player| player.name)
                            .unwrap_or_else(|| "<offline>".to_string());
                        println!("- Name: {} / UUID: {}", name, uuid);
                    }
                }
            }
            Some(WhitelistAction::Add(uuid)) => {
                if self.admin.whitelist_add(&uuid) {
                    info!("Player '{}' has been whitelisted.", uuid);
                    println!("Player '{}' has been whitelisted.", uuid);
                } else {
                    warn!("Player '{}' is already whitelisted.", uuid);
                }
            }
            Some(WhitelistAction::Remove(uuid)) => {
                if self.admin.whitelist_remove(&uuid) {
                    info!("Player '{}' has been un-whitelisted.", uuid);
                    println!("Player '{}' has been un-whitelisted.", uuid);
                } else {
                    warn!("Player '{}' is not whitelisted.", uuid);
                }
            }
            Some(WhitelistAction::Enable(on)) => {
                self.admin.set_whitelist_enabled(on);
                info!("Whitelist {}.", if on { "enabled" } else { "disabled" });
                println!("Whitelist {}.", if on { "enabled" } else { "disabled" });
            }
        }
    }

    /// `admin <add|remove> <uuid|name>`: resolve online names to UUIDs.
    fn manage_admin(&self, add: bool, target: &str) {
        let uuid = self
            .admin
            .find_connected_by_name(target)
            .map(|player| player.uuid)
            .unwrap_or_else(|| target.to_string());
        if add {
            if self.admin.add_admin(&uuid) {
                info!("Changed admin status of player: {}", uuid);
                println!("Admin added: {}", uuid);
            } else {
                warn!("Player '{}' is already an admin.", uuid);
            }
        } else if self.admin.remove_admin(&uuid) {
            info!("Changed admin status of player: {}", uuid);
            println!("Admin removed: {}", uuid);
        } else {
            warn!("Player '{}' is not an admin.", uuid);
        }
    }

    fn config_entries(&self) -> impl Iterator<Item = (&'static str, String)> {
        [
            ("name", self.admin.server_name()),
            ("desc", self.admin.server_description()),
            ("build", self.admin.server_build().to_string()),
            ("versionType", self.admin.server_version_type()),
            ("maxPlayers", self.admin.get_player_limit().to_string()),
            ("strict", self.admin.strict_connections().to_string()),
            ("whitelist", self.admin.is_whitelist_enabled().to_string()),
            ("enableVotekick", self.admin.votekick_enabled().to_string()),
            (
                "snapshotInterval",
                self.admin.snapshot_interval().to_string(),
            ),
            (
                "roundExtraTime",
                (self.admin.round_wait_ticks() / 60).to_string(),
            ),
            ("autoUpdate", "false".to_owned()),
        ]
        .into_iter()
        .chain(self.admin.limits().entries())
        .chain(self.admin.hosting().entries())
    }

    fn manage_config(&self, key: Option<&str>, value: Option<&str>) {
        let Some(key) = key else {
            println!("All config values:");
            for (name, value) in self.config_entries() {
                println!("| {name}: {value}");
            }
            return;
        };
        if key.eq_ignore_ascii_case("autoUpdate") {
            if matches!(value, Some("true" | "on")) {
                warn!("The bleeding-edge JAR updater is unavailable on Oxide.");
            }
            println!("'autoUpdate' is currently false.");
            return;
        }
        // Explicit resets follow the official operator defaults. Preserve
        // Oxide's original listing and 50 ms cadence on an unconfigured boot.
        let normalized = key.to_ascii_lowercase();
        let reset;
        let value = if value == Some("default") {
            reset = Administration::limits_default(&normalized);
            match normalized.as_str() {
                "name" | "servername" => Some("Server"),
                "desc" | "description" => Some("off"),
                "snapshotinterval" => Some("200"),
                "roundextratime" => Some("12"),
                "strict" | "enablevotekick" => Some("true"),
                _ => reset.as_deref().or(value),
            }
        } else {
            value
        };
        if let Some((name, current)) = self
            .admin
            .hosting()
            .entries()
            .into_iter()
            .find(|(name, _)| key.eq_ignore_ascii_case(name))
        {
            if let Some(value) = value {
                match self.admin.set_hosting(name, value) {
                    Ok(assigned) => println!("{name} set to {assigned}."),
                    Err(message) => warn!("Invalid value for {name}, {message}"),
                }
            } else {
                println!("'{name}' is currently {current}.");
            }
            return;
        }
        if key.eq_ignore_ascii_case("whitelist") {
            if let Some(value) = value {
                let enabled = matches!(value, "true" | "on");
                self.admin.set_whitelist_enabled(enabled);
                println!("whitelist set to {enabled}.");
            } else {
                println!(
                    "'whitelist' is currently {}.",
                    self.admin.is_whitelist_enabled()
                );
            }
            return;
        }
        if key.eq_ignore_ascii_case("snapshotInterval") {
            if let Some(value) = value {
                if let Ok(millis) = value.parse::<i32>() {
                    self.admin.set_snapshot_interval(millis);
                    println!("snapshotInterval set to {millis}.");
                } else {
                    warn!("Invalid number of milliseconds for snapshotInterval");
                }
            } else {
                println!(
                    "'snapshotInterval' is currently {}.",
                    self.admin.snapshot_interval()
                );
            }
            return;
        }
        if key.eq_ignore_ascii_case("roundExtraTime") {
            if let Some(value) = value {
                if let Some(ticks) = value
                    .parse::<u32>()
                    .ok()
                    .and_then(|seconds| seconds.checked_mul(60))
                {
                    self.admin.set_round_wait_ticks(ticks);
                    println!("roundExtraTime set to {value}.");
                } else {
                    warn!("Invalid number of seconds for roundExtraTime");
                }
            } else {
                println!(
                    "'roundExtraTime' is currently {}.",
                    self.admin.round_wait_ticks() / 60
                );
            }
            return;
        }
        if let Some((name, current)) = self
            .admin
            .limits()
            .entries()
            .into_iter()
            .find(|(name, _)| key.eq_ignore_ascii_case(name))
        {
            if let Some(value) = value {
                match self.admin.set_limit(name, value) {
                    Ok(()) => println!("{name} set to {value}."),
                    Err(message) => warn!("Invalid value for {name}, {message}"),
                }
            } else {
                println!("'{name}' is currently {current}.");
            }
            return;
        }
        let matches = |name: &str| normalized == name;
        let known = matches("name")
            || matches("servername")
            || matches("desc")
            || matches("description")
            || matches("build")
            || matches("versiontype")
            || matches("version_type")
            || matches("maxplayers")
            || matches("enablevotekick")
            || matches("strict");
        if !known {
            warn!(
                "Unknown config: '{}'. Run the command with no arguments to get a list.",
                key
            );
            println!(
                "Unknown config: '{}'. Run 'config' with no arguments to get a list.",
                key
            );
            return;
        }
        let Some(value) = value else {
            let current = if matches("name") || matches("servername") {
                self.admin.server_name()
            } else if matches("desc") || matches("description") {
                self.admin.server_description()
            } else if matches("build") {
                self.admin.server_build().to_string()
            } else if matches("versiontype") || matches("version_type") {
                self.admin.server_version_type()
            } else if matches("enablevotekick") {
                self.admin.votekick_enabled().to_string()
            } else if matches("strict") {
                if self.admin.strict_connections() {
                    "on".to_string()
                } else {
                    "off".to_string()
                }
            } else {
                let limit = self.admin.get_player_limit();
                if limit == 0 {
                    "off".to_string()
                } else {
                    limit.to_string()
                }
            };
            println!("'{}' is currently {}.", key, current);
            return;
        };
        if matches("name") || matches("servername") {
            self.admin.set_server_name(&value.replace("\\n", "\n"));
        } else if matches("desc") || matches("description") {
            self.admin
                .set_server_description(&value.replace("\\n", "\n"));
        } else if matches("build") {
            match value.parse::<i32>() {
                Ok(build) => self.admin.set_server_build(build),
                Err(_) => {
                    warn!("Not a valid number: {}", value);
                    return;
                }
            }
        } else if matches("versiontype") || matches("version_type") {
            self.admin.set_server_version_type(value);
        } else if matches("strict") || matches("enablevotekick") {
            let enabled = match value.to_ascii_lowercase().as_str() {
                "on" | "1" | "true" | "yes" => true,
                "off" | "0" | "false" | "no" => false,
                _ => {
                    warn!("Not a valid boolean: {}", value);
                    return;
                }
            };
            if matches("enablevotekick") {
                self.admin.set_votekick_enabled(enabled);
                println!("enableVotekick set to {enabled}.");
                return;
            }
            self.admin.set_strict_connections(enabled);
            self.state.strict_mode.store(enabled, Ordering::Relaxed);
            if enabled {
                warn!(
                    "Strict mode ON: unsupported logic statements and unknown spawn groups now reject content with diagnostics instead of degrading silently."
                );
            } else {
                info!("Strict mode OFF: unsupported content warns and continues.");
            }
        } else {
            match value.parse::<u32>() {
                Ok(limit) => self.admin.set_player_limit(limit),
                Err(_) => {
                    warn!("Not a valid number: {}", value);
                    return;
                }
            }
        }
        println!("{} set to {}.", key, value);
    }

    /// `stop`: disconnect every connected player (KickCallPacket) and stop
    /// hosting. The official `stop` does `net.closeServer()` + menu state.
    fn stop_all(&self) {
        let names: Vec<String> = self
            .admin
            .connected_players_list()
            .iter()
            .map(|player| player.name.clone())
            .collect();
        for name in &names {
            self.network.send(RuntimeCommand::Kick {
                target: name.clone(),
                reason: KickReason::ServerClose,
            });
        }
        self.admin.clear_connections();
        self.state.stop_hosting();
        info!("Stopped server; disconnected {} player(s).", names.len());
        println!("Stopped server; disconnected {} player(s).", names.len());
    }

    /// The dashboard, line console and process signals all finish here.
    pub async fn shutdown(&self) -> std::io::Result<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.network.send(RuntimeCommand::Shutdown(tx));
        let saved = rx.await;
        let admin = self.admin.persist();
        let bytes = saved.map_err(|_| std::io::Error::other("final save was interrupted"))??;
        admin?;
        info!("Shutdown complete, saved {} bytes and admin data", bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::administration::ConnectedPlayer;
    use tokio::sync::mpsc;

    fn temp_file(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "mindustry-console-test-{}-{}.json",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    fn harness(name: &str) -> (ConsoleHandler, mpsc::UnboundedReceiver<RuntimeCommand>) {
        let state = GameState::new();
        state.start_hosting("maze".to_string(), GameMode::Survival);
        let admin = Administration::with_file(temp_file(name));
        let tick_engine = Arc::new(TickEngine::new(60, state.clone()));
        let (tx, rx) = mpsc::unbounded_channel();
        let network = NetworkControl { sender: tx };
        (ConsoleHandler::new(state, admin, tick_engine, network), rx)
    }

    #[tokio::test]
    async fn rules_parse_arc_objects_without_losing_string_whitespace() {
        let (handler, mut rx) = harness("rule-edits");
        for cmd in [
            "rules add teams {0:{},255:{checkPlacement:false}}",
            r#"rules teams {"2":{"cheat":true}}"#,
            r#"rules add tags {region:"Río  del  Sur"}"#,
            "rules add mission Protect  this  team",
        ] {
            handler
                .handle_command(ServerCommand::parse(cmd).unwrap())
                .await;
        }
        assert!(
            matches!(rx.try_recv().unwrap(), RuntimeCommand::SetRule{key,value:Some(v)}
            if key=="teams" && v==serde_json::json!({"0":{},"255":{"checkPlacement":false}}))
        );
        assert!(
            matches!(rx.try_recv().unwrap(), RuntimeCommand::PatchTeams(v) if v["2"]["cheat"]==true)
        );
        assert!(
            matches!(rx.try_recv().unwrap(), RuntimeCommand::SetRule{key,value:Some(v)}
            if key=="tags" && v["region"]=="Río  del  Sur")
        );
        assert!(
            matches!(rx.try_recv().unwrap(), RuntimeCommand::SetRule{key,value:Some(v)}
            if key=="mission" && v=="Protect  this  team")
        );
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn startup_commands_preserve_order_and_only_edit_the_next_invocation() {
        use crate::network::codec::Writes;
        let (handler, _rx) = harness("startup");
        let mut records = Vec::new();
        let commands = "config port 6809,config motd First, config port 8,,config port bad,config MOTD Server ready,config StartCommands config port 7019,config showConnectMessages off,config port 7017,,";
        assert!(!handler.run_startup_commands().await);
        let original = handler.admin.hosting();
        assert_eq!(original.port, 6567);
        assert!(original.start_commands.is_empty());
        records.write_i(original.port.into()).unwrap();
        records.write_utf(&original.start_commands).unwrap();
        handler
            .handle_command(
                ServerCommand::parse(&format!("config startCommands {commands}")).unwrap(),
            )
            .await;
        records
            .write_utf(&handler.admin.hosting().start_commands)
            .unwrap();
        assert!(!handler.run_startup_commands().await);
        let saved = handler.admin.hosting();
        assert_eq!(saved.port, 7017);
        assert_eq!(saved.start_commands, "config port 7019");
        assert_eq!(saved.motd, "Server ready");
        assert!(!saved.show_connect_messages);
        records.write_i(saved.port.into()).unwrap();
        records.write_utf(&saved.start_commands).unwrap();
        records.write_utf(&saved.motd).unwrap();
        records.write_bool(saved.show_connect_messages).unwrap();
        assert!(!handler.run_startup_commands().await);
        assert_eq!(handler.admin.hosting().port, 7019);
        if let Some(dir) = std::env::var_os("OXIDE_HOSTING_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("startup.bin"), records).unwrap();
        }
        handler
            .admin
            .set_hosting("startCommands", "exit,config port 1")
            .unwrap();
        assert!(handler.run_startup_commands().await);
        assert_eq!(handler.admin.hosting().port, 7019);
        handler
            .admin
            .set_hosting("startCommands", "default")
            .unwrap();
        assert!(!handler.run_startup_commands().await);
    }

    #[tokio::test]
    async fn manual_waves_and_team_fills_preserve_arguments_across_one_confirmation() {
        let (handler, mut rx) = harness("suggest");
        for bad in [
            "runwave 1",
            "fillitems crux sharded",
            "dumpsettings name",
            "yes yes",
        ] {
            assert!(matches!(
                ServerCommand::parse(bad),
                Some(ServerCommand::Unknown(_))
            ));
            assert!(ServerCommand::suggest(bad).is_none());
        }
        for (typo, expected) in [
            ("runwve", RuntimeCommand::RunWave),
            (
                "fillitms team#227",
                RuntimeCommand::FillItems(Some("team#227".into())),
            ),
        ] {
            assert!(
                !handler
                    .handle_command(ServerCommand::parse(typo).unwrap())
                    .await
            );
            assert!(rx.is_empty());
            assert!(!handler.handle_command(ServerCommand::Yes).await);
            match (rx.try_recv().unwrap(), expected) {
                (RuntimeCommand::RunWave, RuntimeCommand::RunWave) => (),
                (
                    RuntimeCommand::FillItems(Some(got)),
                    RuntimeCommand::FillItems(Some(expected)),
                ) => assert_eq!(got, expected),
                (actual, expected) => panic!("expected {expected:?}, got {actual:?}"),
            }
            assert!(!handler.handle_command(ServerCommand::Yes).await);
            assert!(rx.is_empty());
        }
        for command in ["fillitems", "dumpsettings"] {
            assert!(
                !handler
                    .handle_command(ServerCommand::parse(command).unwrap())
                    .await
            );
        }
        assert!(matches!(rx.try_recv(), Ok(RuntimeCommand::FillItems(None))));
        for text in [
            "runwve",
            "status",
            "yes",
            "fillitemsx",
            "help",
            "yes",
            "ye",
            "yes",
        ] {
            assert!(
                !handler
                    .handle_command(ServerCommand::parse(text).unwrap())
                    .await
            );
        }
        assert!(rx.is_empty());
    }

    #[tokio::test]
    async fn name_bans_preserve_escaped_characters_and_persist_valid_commands_only() {
        let (handler, _rx) = harness("names");
        let path = handler.admin.file_path();
        handler.admin.ban_name("a.b");
        for line in [
            r"name-ban add ^[",
            r"name-ban add ^Echo  [0-9]+$",
            r"name-ban add ^Echo  [0-9]+$",
            r"name-ban add (?i:Bad)\.",
            "name-ban",
        ] {
            handler
                .handle_command(ServerCommand::parse(line).unwrap())
                .await;
        }
        let stored = Administration::with_file(path.clone());
        assert_eq!(stored.name_patterns(), [r"^Echo  [0-9]+$", r"(?i:Bad)\."]);
        assert!(stored.is_name_banned("ECHO  3"));
        assert!(stored.is_name_banned("a.b"));
        assert!(stored.is_name_banned("bad."));
        for name in ["a-b", "echo 3", " echo  3", "echo  33 ", "bada"] {
            assert!(!stored.is_name_banned(name));
        }
        for (line, count) in [
            (r"name-ban remove ^echo  [0-9]+$", 2),
            (r"name-ban remove ^Echo  [0-9]+$", 1),
            ("name-ban clear", 0),
        ] {
            handler
                .handle_command(ServerCommand::parse(line).unwrap())
                .await;
            stored.load();
            assert_eq!(stored.name_patterns().len(), count);
        }
        assert!(!stored.is_name_banned("a.b"));
        for line in [
            "name-ban add",
            "name-ban clear abc",
            "name-ban remove",
            "name-ban invalid",
        ] {
            assert!(matches!(
                ServerCommand::parse(line),
                Some(ServerCommand::Unknown(_))
            ));
        }
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn info_search_and_pardon_use_saved_profiles_without_removing_permanent_bans() {
        let (handler, mut rx) = harness("trace");
        let id = "example-id";
        let ip = "192.0.2.4";
        let path = handler.admin.file_path();
        let name = "[green]Ice Lake";
        handler.admin.player_joined(
            id,
            ip,
            name,
            "ja",
            true,
            crate::compat_target::SimulationVersion::Current,
        );
        register(&handler.admin, id, name, ip);
        test_assert_info_commands();
        for command in [
            "info Ice Lake",
            "search laKE",
            "admin add Ice Lake",
            "ban name Ice Lake",
        ] {
            handler
                .handle_command(ServerCommand::parse(command).unwrap())
                .await;
        }
        assert!(handler.admin.is_admin(id));
        assert!(handler.admin.is_banned(ip, id));
        assert!(
            matches!(rx.try_recv(),Ok(RuntimeCommand::Kick{target,reason:KickReason::Banned}) if target==name)
        );
        handler
            .admin
            .handle_kicked(id, ip, std::time::Duration::from_secs(20));
        handler
            .handle_command(ServerCommand::parse("pardon example-id").unwrap())
            .await;
        let stored = Administration::with_file(path.clone());
        assert!(stored.kick_time(id, ip).is_none());
        assert!(stored.is_banned(ip, id));
        handler
            .handle_command(ServerCommand::parse("unban Ice Lake").unwrap())
            .await;
        stored.load();
        assert!(!stored.is_banned(ip, id));
        assert_eq!(stored.player_record(id).unwrap().times_kicked, 1);
        std::fs::remove_file(path).unwrap();
    }

    fn test_assert_info_commands() {
        assert_eq!(
            ServerCommand::parse("info Ice  Lake"),
            Some(ServerCommand::Info("Ice  Lake".into()))
        );
        assert_eq!(
            ServerCommand::parse("search icE  la"),
            Some(ServerCommand::Search("icE  la".into()))
        );
        for bad in ["info", "search", "pardon", "pardon a b", "unban"] {
            assert!(matches!(
                ServerCommand::parse(bad),
                Some(ServerCommand::Unknown(_))
            ));
        }
    }

    fn register(admin: &Administration, uuid: &str, name: &str, ip: &str) {
        admin.register_connection(ConnectedPlayer {
            uuid: uuid.to_string(),
            name: name.to_string(),
            ip: ip.to_string(),
            player_id: 1_000_001,
            unit_id: 2_000_001,
        });
    }

    #[tokio::test]
    async fn address_bans_recognize_ipv6_and_preserve_explicit_id_scope() {
        let (handler, mut rx) = harness("address-bans");
        let path = handler.admin.file_path();
        register(&handler.admin, "p", "Player", "192.0.2.7");
        for (command, ip) in [
            ("ban 2001:0db8:0:0:0:0:0:1", "2001:db8::1"),
            ("ban ip ::ffff:192.0.2.8", "192.0.2.8"),
        ] {
            handler
                .handle_command(ServerCommand::parse(command).unwrap())
                .await;
            assert_eq!(handler.admin.banned_ips_list(), [ip]);
            assert!(handler.admin.banned_uuids_list().is_empty());
            assert!(
                matches!(rx.try_recv(),Ok(RuntimeCommand::Kick{target,reason: KickReason::Banned}) if target==ip)
            );
            handler
                .handle_command(
                    ServerCommand::parse(&format!(
                        "unban {}",
                        command.split_whitespace().last().unwrap()
                    ))
                    .unwrap(),
                )
                .await;
            assert!(handler.admin.banned_ips_list().is_empty());
        }
        for command in ["ban id p", "ban not.an.ip", "ban ip bad.address"] {
            handler
                .handle_command(ServerCommand::parse(command).unwrap())
                .await;
        }
        let reloaded = Administration::with_file(path.clone());
        assert_eq!(reloaded.banned_uuids_list(), ["not.an.ip", "p"]);
        assert!(reloaded.banned_ips_list().is_empty());
        assert!(
            matches!(rx.try_recv(),Ok(RuntimeCommand::Kick{target,reason:KickReason::Banned}) if target=="Player")
        );
        assert!(rx.is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn ban_persists_and_kicks_connected_player() {
        let path = temp_file("ban-kick");
        let state = GameState::new();
        let admin = Administration::with_file(path.clone());
        register(&admin, "uuid-player", "Attacker", "203.0.113.9");
        let tick_engine = Arc::new(TickEngine::new(60, state.clone()));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let handler = ConsoleHandler::new(
            state,
            admin.clone(),
            tick_engine,
            NetworkControl { sender: tx },
        );

        handler
            .handle_command(ServerCommand::Ban {
                target: "attacker".to_string(),
                kind: BanKind::Auto,
            })
            .await;

        // Persisted ban on both ID and IP.
        assert!(admin.is_banned("203.0.113.9", "uuid-player"));
        // Immediate expulsion: a KickCallPacket command is queued for the name.
        match rx.try_recv() {
            Ok(RuntimeCommand::Kick {
                target,
                reason: KickReason::Banned,
            }) => assert_eq!(target, "Attacker"),
            other => panic!("expected Kick command, got {:?}", other),
        }
        drop(handler);
        let reloaded = Administration::with_file(path.clone());
        assert!(reloaded.is_banned("203.0.113.9", "uuid-player"));
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn ordered_map_changes_do_not_mutate_the_departing_sector() {
        let (handler, mut rx) = harness("ordered");
        let wave = handler.state.wave.load(Ordering::Relaxed);
        let time = *handler.state.wave_time.read();
        for input in [
            "campaign play onset",
            "gameover",
            "waves 12",
            "time 3 s",
            "waves",
        ] {
            handler
                .handle_command(ServerCommand::parse(input).unwrap())
                .await;
        }
        assert!(!handler.state.game_over.load(Ordering::Acquire));
        assert_eq!(handler.state.wave.load(Ordering::Relaxed), wave);
        assert_eq!(*handler.state.wave_time.read(), time);
        assert!(matches!(rx.try_recv(), Ok(RuntimeCommand::Campaign(_))));
        assert!(matches!(rx.try_recv(), Ok(RuntimeCommand::GameOver)));
        assert!(matches!(rx.try_recv(), Ok(RuntimeCommand::Waves(Some(12)))));
        assert!(matches!(
            rx.try_recv(),
            Ok(RuntimeCommand::WaveTimer {
                value: 3.,
                seconds: true
            })
        ));
        assert!(matches!(rx.try_recv(), Ok(RuntimeCommand::Waves(None))));
    }

    #[tokio::test]
    async fn pause_flag_toggles_simulation_active() {
        let (handler, mut rx) = harness("pause");
        handler
            .handle_command(ServerCommand::Pause { on: true })
            .await;
        // The command routes through the runtime channel; the listener task
        // flips `is_paused`, which gates the simulation loop via is_active().
        match rx.try_recv() {
            Ok(RuntimeCommand::Pause(true)) => {}
            other => panic!("expected RuntimeCommand::Pause(true), got {:?}", other),
        }
        handler
            .handle_command(ServerCommand::Pause { on: false })
            .await;
        match rx.try_recv() {
            Ok(RuntimeCommand::Pause(false)) => {}
            other => panic!("expected RuntimeCommand::Pause(false), got {:?}", other),
        }
        // `resume` parses to the same off-pause command.
        assert_eq!(
            ServerCommand::parse("resume"),
            Some(ServerCommand::Pause { on: false })
        );
        assert_eq!(
            ServerCommand::parse("pause"),
            Some(ServerCommand::Pause { on: true })
        );
        assert_eq!(
            ServerCommand::parse("pause off"),
            Some(ServerCommand::Pause { on: false })
        );
    }

    #[tokio::test]
    async fn team_command_forwards_to_runtime() {
        let (handler, mut rx) = harness("team");
        handler
            .handle_command(ServerCommand::Team {
                player: "Alpha".to_string(),
                team: "blue".to_string(),
            })
            .await;
        match rx.try_recv() {
            Ok(RuntimeCommand::SetTeam { player, team }) => {
                assert_eq!(player, "Alpha");
                assert_eq!(team, "blue");
            }
            other => panic!("expected RuntimeCommand::SetTeam, got {:?}", other),
        }
        assert_eq!(
            ServerCommand::parse("team Alpha blue"),
            Some(ServerCommand::Team {
                player: "Alpha".to_string(),
                team: "blue".to_string(),
            })
        );
    }

    #[tokio::test]
    async fn playerlimit_changes_in_hot() {
        let (handler, _rx) = harness("playerlimit");
        handler
            .handle_command(ServerCommand::PlayerLimit { limit: Some(7) })
            .await;
        assert_eq!(handler.admin.get_player_limit(), 7);
        handler
            .handle_command(ServerCommand::PlayerLimit { limit: Some(0) })
            .await;
        assert_eq!(handler.admin.get_player_limit(), 0);
        assert_eq!(
            ServerCommand::parse("playerlimit 12"),
            Some(ServerCommand::PlayerLimit { limit: Some(12) })
        );
        assert_eq!(
            ServerCommand::parse("playerlimit off"),
            Some(ServerCommand::PlayerLimit { limit: Some(0) })
        );
        assert_eq!(
            ServerCommand::parse("playerlimit"),
            Some(ServerCommand::PlayerLimit { limit: None })
        );
    }

    #[tokio::test]
    async fn whitelist_command_management_and_filtering() {
        let path = temp_file("whitelist-cmd");
        let state = GameState::new();
        let admin = Administration::with_file(path.clone());
        let tick_engine = Arc::new(TickEngine::new(60, state.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let handler = ConsoleHandler::new(
            state,
            admin.clone(),
            tick_engine,
            NetworkControl { sender: tx },
        );

        handler
            .handle_command(ServerCommand::Whitelist {
                action: Some(WhitelistAction::Enable(true)),
            })
            .await;
        assert!(admin.is_whitelist_enabled());
        handler
            .handle_command(ServerCommand::Whitelist {
                action: Some(WhitelistAction::Add("wl-uuid".to_string())),
            })
            .await;
        assert!(admin.is_whitelisted("wl-uuid"));
        assert!(!admin.is_whitelisted("other-uuid"));
        // Persisted across reload.
        drop(handler);
        let reloaded = Administration::with_file(path.clone());
        assert!(reloaded.is_whitelist_enabled());
        assert!(reloaded.is_whitelisted("wl-uuid"));
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn stop_disconnects_all_players_and_stops_hosting() {
        let (handler, mut rx) = harness("stop");
        register(&handler.admin, "u1", "Alpha", "10.0.0.1");
        register(&handler.admin, "u2", "Beta", "10.0.0.2");

        handler.handle_command(ServerCommand::Stop).await;

        assert!(!handler.state.is_hosting.load(Ordering::SeqCst));
        assert!(handler.admin.connected_players_list().is_empty());
        let mut kicks = Vec::new();
        while let Ok(RuntimeCommand::Kick {
            target,
            reason: KickReason::ServerClose,
        }) = rx.try_recv()
        {
            kicks.push(target);
        }
        kicks.sort();
        assert_eq!(kicks, vec!["Alpha".to_string(), "Beta".to_string()]);
    }

    #[tokio::test]
    async fn admin_command_resolves_online_name_and_persists() {
        let path = temp_file("admin-cmd");
        let state = GameState::new();
        let admin = Administration::with_file(path.clone());
        register(&admin, "uuid-boss", "Boss", "10.1.1.1");
        let tick_engine = Arc::new(TickEngine::new(60, state.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let handler = ConsoleHandler::new(
            state,
            admin.clone(),
            tick_engine,
            NetworkControl { sender: tx },
        );

        handler
            .handle_command(ServerCommand::Admin {
                add: true,
                target: "boss".to_string(),
            })
            .await;
        assert!(admin.is_admin("uuid-boss"));
        handler
            .handle_command(ServerCommand::Admin {
                add: false,
                target: "uuid-boss".to_string(),
            })
            .await;
        assert!(!admin.is_admin("uuid-boss"));
        drop(handler);
        let reloaded = Administration::with_file(path.clone());
        assert!(!reloaded.is_admin("uuid-boss"));
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn dedicated_settings_match_assignments_resets_and_restart() {
        use crate::network::codec::Writes;
        let (handler, _rx) = harness("settings");
        let mut data = Vec::new();
        let cases = [
            ("name", "Test  server"),
            ("desc", r"First\nSecond"),
            ("port", "7123"),
            ("autoUpdate", "off"),
            ("showConnectMessages", "false"),
            ("enableVotekick", "off"),
            ("startCommands", "config motd Hello,config port 6666"),
            ("logging", "off"),
            ("strict", "false"),
            ("antiSpam", "false"),
            ("interactRateWindow", "4"),
            ("interactRateLimit", "35"),
            ("interactRateKick", "75"),
            ("messageRateLimit", "7"),
            ("messageSpamKick", "9"),
            ("packetSpamLimit", "400"),
            ("uuidChangeLimit", "2"),
            ("uuidChangeTimePeriod", "12"),
            ("chatSpamLimit", "16"),
            ("socketInput", "off"),
            ("socketInputPort", "6857"),
            ("socketInputAddress", "::1"),
            ("allowCustomClients", "true"),
            ("whitelist", "on"),
            ("motd", r"Welcome\nBack"),
            ("autosave", "on"),
            ("autosaveAmount", "7"),
            ("autosaveSpacing", "72"),
            ("debug", "true"),
            ("snapshotInterval", "104"),
            ("autoPause", "on"),
            ("roundExtraTime", "18"),
            ("maxLogLength", "2345678"),
            ("logCommands", "off"),
        ];
        let values = |handler: &ConsoleHandler| {
            handler
                .config_entries()
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let before = values(&handler);
        let path = handler.admin.file_path();
        assert_eq!(before.len(), cases.len() + 3);
        data.write_b(cases.len() as u8).unwrap();
        for reset in [false, true] {
            for (name, value) in cases {
                let setting = if reset { "default" } else { value };
                let command = format!("config {} {setting}", name.to_ascii_uppercase());
                let parsed = ServerCommand::parse(&command).unwrap();
                assert!(!handler.handle_command(parsed).await);
                let after = values(&handler);
                let expected = if reset {
                    match name {
                        "name" => "Server",
                        "desc" => "off",
                        "snapshotInterval" => "200",
                        _ => &before[name],
                    }
                    .to_owned()
                } else {
                    match value {
                        "on" => "true".to_owned(),
                        "off" => "false".to_owned(),
                        _ => value.replace("\\n", "\n"),
                    }
                };
                assert_eq!(after[name], expected, "{command}");
                data.write_utf(name).unwrap();
                data.write_utf(&command).unwrap();
                data.write_utf(&after[name]).unwrap();
            }
            let (mut again, _) = harness("settings-readback");
            again.admin = Administration::with_file(path.clone());
            assert_eq!(values(&again), values(&handler));
        }
        std::fs::remove_file(path).unwrap();
        if let Some(dir) = std::env::var_os("OXIDE_HOSTING_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("settings.bin"), data).unwrap();
        }
    }

    #[tokio::test]
    async fn config_command_reads_and_writes_runtime_values() {
        let (handler, _rx) = harness("config");
        for (value, expected) in [
            ("on", true),
            ("off", false),
            ("true", true),
            ("default", false),
        ] {
            handler.manage_config(Some("WhiteList"), Some(value));
            handler.manage_config(Some("allowCustomClients"), Some(value));
            assert_eq!(handler.admin.is_whitelist_enabled(), expected);
            assert_eq!(handler.admin.allow_custom_clients(), expected);
        }
        assert_eq!(handler.admin.snapshot_interval(), 50);
        let mut active = handler.admin.snapshot_changes();
        for (input, expected) in [("200", 200), ("0", 0), ("50", 50), ("2147483648", 50)] {
            handler.manage_config(Some("snapshotInterval"), Some(input));
            assert_eq!(handler.admin.snapshot_interval(), expected);
            assert_eq!(*active.borrow_and_update(), expected);
        }
        assert_eq!(handler.admin.round_wait_ticks(), 720);
        for (input, ticks) in [("2", 120), ("-1", 120), ("4294967295", 120), ("0", 0)] {
            handler.manage_config(Some("roundExtraTime"), Some(input));
            assert_eq!(handler.admin.round_wait_ticks(), ticks);
        }
        handler
            .handle_command(ServerCommand::Config {
                key: Some("name".to_string()),
                value: Some("Test Arena".to_string()),
            })
            .await;
        assert_eq!(handler.admin.server_name(), "Test Arena");
        handler
            .handle_command(ServerCommand::Config {
                key: Some("maxPlayers".to_string()),
                value: Some("5".to_string()),
            })
            .await;
        assert_eq!(handler.admin.get_player_limit(), 5);
        handler
            .handle_command(ServerCommand::Config {
                key: Some("build".to_string()),
                value: Some("159".to_string()),
            })
            .await;
        assert_eq!(handler.admin.server_build(), 159);
        // Parsing keeps multi-word values (desc).
        assert_eq!(
            ServerCommand::parse("config desc a server with space"),
            Some(ServerCommand::Config {
                key: Some("desc".to_string()),
                value: Some("a server with space".to_string()),
            })
        );
    }

    #[tokio::test]
    async fn players_command_lists_registry() {
        let (handler, _rx) = harness("players");
        register(&handler.admin, "u1", "Alpha", "10.0.0.1");
        handler.admin.add_admin("u1");
        handler.handle_command(ServerCommand::Players).await;
        handler.handle_command(ServerCommand::Bans).await;
        // Registry is readable; the command itself only prints.
        let players = handler.admin.connected_players_list();
        assert_eq!(players.len(), 1);
        assert!(handler.admin.is_admin(&players[0].uuid));
    }

    #[tokio::test]
    async fn subnet_and_dos_commands() {
        let (handler, _rx) = harness("subnet-dos");
        handler
            .handle_command(ServerCommand::SubnetBan {
                action: Some(BanListAction::Add("192.168.".to_string())),
            })
            .await;
        assert!(handler.admin.is_subnet_banned("192.168.55.1"));
        handler
            .handle_command(ServerCommand::DosBan {
                action: Some(BanListAction::Add("198.51.100.2".to_string())),
            })
            .await;
        assert!(handler.admin.is_dos_blacklisted("198.51.100.2"));
        assert!(handler.admin.is_banned("198.51.100.2", "whatever"));
    }
}
