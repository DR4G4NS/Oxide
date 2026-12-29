use crate::state::administration::Administration;
use clap::Parser;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone)]
#[command(
    author,
    version,
    about = "Oxide — high-performance Mindustry headless server"
)]
pub struct ServerConfig {
    /// Force the interactive terminal dashboard, even when terminal
    /// auto-detection is unavailable (for example through a PTY wrapper).
    #[arg(long, conflicts_with = "no_tui")]
    pub tui: bool,

    /// Disable the terminal dashboard and keep the classic line console.
    #[arg(long)]
    pub no_tui: bool,

    /// IPv4 or IPv6 address for the game sockets. A specific address
    /// disables the additional wildcard multicast discovery listener.
    #[arg(long, default_value = "0.0.0.0")]
    pub bind: std::net::IpAddr,

    /// Override the saved game port for this process. Zero selects a free port.
    #[arg(short, long, default_value_t = 6567)]
    pub port: u16,

    #[arg(long, default_value_t = 100)]
    pub max_players: u32,

    #[arg(long, default_value_t = 60)]
    pub tps: u32,

    #[arg(long, default_value = "Oxide")]
    pub name: String,

    #[arg(long, default_value = "Oxide, a fast Mindustry server written in Rust")]
    pub description: String,

    #[arg(long, default_value = "survival")]
    pub mode: String,

    #[arg(long, default_value = "maze")]
    pub map_name: String,

    /// Official Mindustry .msav map loaded into the initial network world.
    #[arg(long)]
    pub map_file: Option<PathBuf>,

    /// Read the original base designs for buildAi from a local Mindustry JAR.
    /// Defaults to the selected version if present in .cache/mindustry.
    #[arg(long)]
    pub base_parts_jar: Option<PathBuf>,

    /// Read built-in multiplayer and campaign maps from a local desktop or server JAR.
    /// Defaults to the selected version if present in .cache/mindustry.
    #[arg(long)]
    pub campaign_jar: Option<PathBuf>,

    /// Round 74d: develop mode dumps real-time runtime diagnostics every
    /// `develop_interval_ms` (tick stats, per-connection ping RTT, outbound
    /// drops, pending builds, power graph health, host events and save
    /// latency) to the log with the `develop` target, for debugging the
    /// hard-to-reproduce multiplayer issues.
    #[arg(long)]
    pub develop: bool,

    /// Interval between develop dumps in milliseconds.
    #[arg(long, default_value_t = 5000)]
    pub develop_interval_ms: u64,

    /// Mindustry protocol build advertised during LAN discovery.
    #[arg(long, default_value_t = crate::compat_target::CURRENT_PROTOCOL_BUILD)]
    pub build: i32,

    /// Shared world simulation for both supported clients.
    #[arg(long, value_enum, default_value = crate::compat_target::CURRENT_BUILD_NAME)]
    pub simulation_version: crate::compat_target::SimulationVersion,

    #[arg(long, default_value = "official")]
    pub version_type: String,

    /// Pause before the first simulation step. Resume with `pause off`.
    #[arg(long)]
    pub start_paused: bool,

    /// File used to persist player-built tiles across restarts.
    #[arg(long, default_value = "world-delta.json")]
    pub save_file: PathBuf,
}

impl ServerConfig {
    /// CLI options take precedence over saved console edits. A default supplied
    /// by clap should not undo a deliberate change on the next restart.
    pub fn administration(&self, args: &clap::ArgMatches, path: PathBuf) -> Administration {
        let admin = Administration::unloaded(path, self.max_players, self.description.clone());
        admin.load();
        self.apply_listing(args, admin)
    }

    /// The dedicated server cannot accept connections without its saved
    /// access policy. Keep the original infallible library API for callers.
    pub fn try_administration(
        &self,
        args: &clap::ArgMatches,
        path: PathBuf,
    ) -> std::io::Result<Administration> {
        let admin = Administration::unloaded(path, self.max_players, self.description.clone());
        admin.try_load()?;
        Ok(self.apply_listing(args, admin))
    }

    fn apply_listing(&self, args: &clap::ArgMatches, admin: Administration) -> Administration {
        let use_arg = |key| args.value_source(key) == Some(clap::parser::ValueSource::CommandLine);
        if use_arg("max_players") {
            admin.set_startup_limit(self.max_players);
        }
        let select =
            |key, arg: &str, saved: String| if use_arg(key) { arg.to_owned() } else { saved };
        admin.set_listing(
            select("name", &self.name, admin.server_name()),
            select("description", &self.description, admin.server_description()),
            if use_arg("build") {
                self.build
            } else {
                admin.server_build()
            },
            select(
                "version_type",
                &self.version_type,
                admin.server_version_type(),
            ),
        );
        admin
    }

    pub fn use_configured_port(args: &clap::ArgMatches) -> bool {
        args.value_source("port") != Some(clap::parser::ValueSource::CommandLine)
    }

    pub fn game_port(&self, args: &clap::ArgMatches, admin: &Administration) -> u16 {
        if Self::use_configured_port(args) {
            admin.hosting().port
        } else {
            self.port
        }
    }

    /// Selects the dashboard without making terminal detection part of the
    /// configuration model.  `--no-tui` always wins for programmatic callers;
    /// clap prevents users from passing it together with `--tui`.
    pub fn should_use_tui(&self, stdin_is_terminal: bool, stdout_is_terminal: bool) -> bool {
        !self.no_tui && (self.tui || (stdin_is_terminal && stdout_is_terminal))
    }
}

#[cfg(test)]
mod tests {
    use super::ServerConfig;
    use clap::Parser;

    fn config(args: &[&str]) -> ServerConfig {
        ServerConfig::try_parse_from(args).expect("valid server arguments")
    }

    #[test]
    fn port_overrides_are_process_local_and_preserve_the_operator_default() {
        use clap::{CommandFactory, FromArgMatches};
        let path =
            std::env::temp_dir().join(format!("oxide-game-port-{}.json", rand::random::<u64>()));
        let admin = super::Administration::with_file(path.clone());
        let load = |extra: &[&str]| {
            let args = ServerConfig::command().try_get_matches_from(extra).unwrap();
            let config = ServerConfig::from_arg_matches(&args).unwrap();
            let saved = config.administration(&args, path.clone());
            (config.bind.to_string(), config.game_port(&args, &saved))
        };
        assert_eq!(load(&["oxide"]), ("0.0.0.0".to_owned(), 6567));
        admin.set_hosting("port", "7020").unwrap();
        for bad in ["-1", "65536", "5.5", "abc"] {
            assert!(admin.set_hosting("port", bad).is_err());
        }
        assert_eq!(
            load(&["oxide", "--bind", "::1", "-p", "0"]),
            ("::1".to_owned(), 0)
        );
        assert_eq!(load(&["oxide", "--port", "6567"]).1, 6567);
        assert_eq!(load(&["oxide"]).1, 7020);
        assert!(ServerConfig::try_parse_from(["oxide", "--bind", "::ffff::"]).is_err());
        admin.set_hosting("port", "default").unwrap();
        assert_eq!(load(&["oxide"]).1, 6567);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn explicit_flags_override_individual_saved_settings_and_legacy_files_have_defaults() {
        use clap::{CommandFactory, FromArgMatches};
        let path =
            std::env::temp_dir().join(format!("oxide-saved-config-{}.json", std::process::id()));
        let load = |options: &[&str]| {
            let args = ServerConfig::command()
                .try_get_matches_from(options)
                .unwrap();
            ServerConfig::from_arg_matches(&args)
                .unwrap()
                .administration(&args, path.clone())
        };
        std::fs::write(&path, br#"{"admins":["legacy"]}"#).unwrap();
        let admin = load(&["oxide"]);
        assert!(admin.is_admin("legacy"));
        assert_eq!(admin.get_player_limit(), 100);
        assert_eq!(admin.server_build(), 160);
        assert_eq!(admin.server_version_type(), "official");
        assert_eq!(admin.server_name(), "Oxide");
        admin.set_player_limit(0);
        admin.set_server_name("Saved name");
        admin.set_server_description("Saved description");
        let restored = load(&["oxide"]);
        assert_eq!(restored.get_player_limit(), 0);
        assert_eq!(restored.server_name(), "Saved name");
        let explicit = load(&[
            "oxide",
            "--name",
            "Oxide",
            "--max-players",
            "8",
            "--build",
            "163",
        ]);
        assert_eq!(explicit.server_name(), "Oxide");
        assert_eq!(explicit.get_player_limit(), 8);
        assert_eq!(explicit.server_build(), 163);
        assert_eq!(explicit.server_description(), "Saved description");
        assert!(explicit.is_admin("legacy"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn startup_pause_is_opt_in_for_fresh_worlds_and_restarts() {
        for mut args in [vec!["oxide"], vec!["oxide", "--save-file", "resume.json"]] {
            assert!(!config(&args).start_paused);
            args.push("--start-paused");
            assert!(config(&args).start_paused);
        }
    }

    #[test]
    fn supported_profiles_share_the_same_network_build() {
        use crate::compat_target::{SimulationVersion, CURRENT_PROTOCOL_BUILD};
        assert_eq!(
            config(&["server"]).simulation_version,
            SimulationVersion::Current
        );
        for version in [SimulationVersion::Current, SimulationVersion::Previous] {
            let parsed = config(&["server", "--simulation-version", version.name()]);
            assert_eq!(parsed.build, CURRENT_PROTOCOL_BUILD);
            assert_eq!(parsed.simulation_version, version);
        }
        assert!(ServerConfig::try_parse_from(["server", "--simulation-version", "159.7"]).is_err());
    }

    #[test]
    fn tui_auto_detection_requires_an_interactive_input_and_output() {
        let config = config(&["server"]);
        assert!(config.should_use_tui(true, true));
        assert!(!config.should_use_tui(true, false));
        assert!(!config.should_use_tui(false, true));
    }

    #[test]
    fn tui_flags_override_auto_detection() {
        assert!(config(&["server", "--tui"]).should_use_tui(false, false));
        assert!(!config(&["server", "--no-tui"]).should_use_tui(true, true));
        assert!(ServerConfig::try_parse_from(["server", "--tui", "--no-tui"]).is_err());
    }
}
