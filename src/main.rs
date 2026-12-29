// The binary is a thin launcher: it consumes the library crate instead of
// re-declaring modules, so unit tests compile and run exactly once
// (SOL-AUDIT SOL-013).
mod tui;

use clap::{CommandFactory, FromArgMatches};
use oxide::config::ServerConfig;
use oxide::console::handler::ConsoleHandler;
use oxide::engine::tick::TickEngine;
use oxide::network::listener::NetworkListener;
use oxide::state::game_state::{GameMode, GameState};
use std::io::IsTerminal;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tracing::{info, warn};
use tracing_subscriber::{
    fmt::writer::{BoxMakeWriter, MakeWriterExt},
    EnvFilter, FmtSubscriber,
};

fn log_filter(debug: bool) -> EnvFilter {
    use tracing::level_filters::LevelFilter;
    let default = if debug {
        LevelFilter::DEBUG
    } else {
        LevelFilter::INFO
    };
    EnvFilter::builder()
        .with_default_directive(default.into())
        .from_env_lossy()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = ServerConfig::command().get_matches();
    let config = ServerConfig::from_arg_matches(&args).unwrap_or_else(|err| err.exit());
    let admin = config
        .try_administration(&args, "admin-data.json".into())
        .map_err(|err| {
            std::io::Error::new(err.kind(), format!("Cannot load admin-data.json: {err}"))
        })?;
    let port = config.game_port(&args, &admin);
    let use_tui = config.should_use_tui(
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
    );
    let force_tui = config.tui;
    let tui_logs = use_tui.then(tui::LogBuffer::new);

    let mut settings = admin.operator_settings();
    let journal = oxide::console::journal::Journal::start(settings.clone(), "logs".into())?;
    let mut debug = settings.borrow().debug;
    let writer = match &tui_logs {
        Some(logs) => BoxMakeWriter::new(logs.clone()),
        None => BoxMakeWriter::new(std::io::stdout),
    };
    let subscriber = FmtSubscriber::builder()
        .with_ansi(false)
        .with_writer(writer.and(journal.mirror.clone()))
        .with_env_filter(log_filter(debug))
        .with_filter_reloading();
    let filter = subscriber.reload_handle();
    tracing::subscriber::set_global_default(subscriber.finish())?;
    tokio::spawn(async move {
        while settings.changed().await.is_ok() {
            let new = settings.borrow_and_update().debug;
            if new != debug {
                debug = new;
                if let Err(e) = filter.reload(log_filter(debug)) {
                    warn!("Cannot update the diagnostic log level: {e}");
                } else {
                    tracing::debug!("Operator debug logging enabled");
                }
            }
        }
    });

    info!(
        "Starting Mindustry High-Performance Rust Server v{}",
        env!("CARGO_PKG_VERSION")
    );
    info!(
        "Configuration: Port={}, MaxPlayers={}, TargetTPS={}",
        port,
        admin.get_player_limit(),
        config.tps
    );

    let mut state = GameState::new();
    state.simulation_version = config.simulation_version;
    let installed = std::path::Path::new(".cache/mindustry")
        .join(format!("{}.jar", config.simulation_version.name()));
    if let Some(path) = config
        .campaign_jar
        .as_deref()
        .or_else(|| installed.is_file().then_some(installed.as_path()))
    {
        match oxide::engine::campaign_maps::CampaignArchive::open(path, config.simulation_version) {
            Ok(maps) => {
                info!(
                    "Using local multiplayer and campaign maps from {}",
                    path.display()
                );
                state.campaign_archive = Some(maps);
            }
            Err(e) if config.campaign_jar.is_none() => {
                warn!("Cannot read campaign archive {} ({e})", path.display());
            }
            Err(e) => {
                return Err(
                    std::io::Error::new(e.kind(), format!("{} ({e})", path.display())).into(),
                )
            }
        }
    }
    if let Some(path) = config
        .base_parts_jar
        .as_deref()
        .or_else(|| installed.is_file().then_some(installed.as_path()))
    {
        match oxide::engine::base_parts::BaseParts::load(path) {
            Ok(parts) => {
                info!(
                    "Loaded {} autonomous construction designs from {}",
                    parts.len(),
                    path.display()
                );
                state.base_parts = Arc::new(parts);
            }
            Err(e) if config.base_parts_jar.is_none() => {
                warn!("Cannot load base designs from {} ({e})", path.display())
            }
            Err(e) => {
                return Err(
                    std::io::Error::new(e.kind(), format!("{} ({e})", path.display())).into(),
                )
            }
        }
    }
    info!(
        "Simulating Mindustry {} on protocol {}",
        state.simulation_version.name(),
        config.build
    );
    state.develop_mode.store(config.develop, Ordering::Relaxed);
    state
        .develop_interval_ms
        .store(config.develop_interval_ms, Ordering::Relaxed);
    if config.develop {
        info!(target: "develop", "develop mode enabled: dump every {} ms", config.develop_interval_ms);
    }

    // Auto-start hosting on configured map and game mode
    let mode = GameMode::from_name(&config.mode).unwrap_or(GameMode::Survival);
    state.start_hosting(config.map_name, mode);
    if config.start_paused {
        state.is_paused.store(true, Ordering::Relaxed);
        info!("Game paused at startup. Resume with `pause off`.");
    }

    // The listener owns the dedicated world's only simulation loop.
    // The console and TUI read its completed steps through the existing
    // counter. Standalone TickEngine users retain their independent clock.
    let tick_engine = Arc::new(TickEngine {
        total_ticks: state.world_ticks.clone(),
        ..TickEngine::new(config.tps, state.clone())
    });

    let net_listener = NetworkListener::new(port, state.clone(), admin.clone())
        .with_bind_address(config.bind)
        .with_port_updates(ServerConfig::use_configured_port(&args))
        .with_save_path(config.save_file)
        .with_map_path(config.map_file)
        .with_tps(config.tps);
    let network_control = net_listener.control();
    net_listener.start().await?;

    // Launch interactive server console
    let console = ConsoleHandler::new(state, admin, tick_engine, network_control);
    if console.run_startup_commands().await {
        console.shutdown().await?;
        return Ok(());
    }
    let interactive = async {
        if let Some(logs) = tui_logs {
            if let Err(error) = tui::run(&console, logs.clone(), force_tui).await {
                // Terminal capabilities can differ from TTY detection (notably
                // under minimal PTY wrappers). Keep the server operable.
                logs.enable_stderr();
                warn!("Could not start terminal dashboard: {error}; using classic console");
                console.run_interactive_loop().await;
            }
        } else {
            console.run_interactive_loop().await;
        }
    };
    tokio::select! {
        biased;
        result = shutdown_signal() => result?,
        () = interactive => {},
        () = console.run_socket(&journal.mirror) => {}
    }
    console.shutdown().await?;
    Ok(())
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}
