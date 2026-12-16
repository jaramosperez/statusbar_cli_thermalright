//! The `serve` entry point shared by `statusbar.exe` (console) and `statusbarw.exe`
//! (windowless, for autostart).

use std::path::PathBuf;
use std::process::ExitCode;

use crate::engine::{Engine, EngineConfig};
use crate::models::OutputMode;

/// Options of the default (serve) command.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct ServeArgs {
    /// Override output mode (trcc_coexist or direct_hardware)
    #[arg(long, value_enum)]
    pub mode: Option<OutputMode>,

    /// Loopback bind host for this run only (default: profile, 127.0.0.1)
    #[arg(long, value_parser = parse_local_host)]
    pub host: Option<String>,

    /// Localhost port (default: profile, 18480)
    #[arg(long, value_parser = clap::value_parser!(u16).range(1024..=65535))]
    pub port: Option<u16>,

    /// Open the borderless 480x480 desktop preview window
    #[arg(long)]
    pub preview_window: bool,

    /// Rotating log file when serving (default: %LOCALAPPDATA%\statusbar\logs)
    #[arg(long)]
    pub log_file: Option<PathBuf>,

    /// Disable file logging (console only)
    #[arg(long)]
    pub no_log_file: bool,
}

/// The server must never bind to a non-loopback interface.
pub fn parse_local_host(value: &str) -> Result<String, String> {
    let host = value.trim().to_lowercase();
    if crate::server::LOCAL_HOSTNAMES.contains(&host.as_str()) {
        Ok(host)
    } else {
        Err(format!(
            "--host must be a loopback address (127.0.0.1, ::1, localhost), got {value:?}"
        ))
    }
}

/// Serve the panel until Ctrl+C / console close / logoff / shutdown.
pub fn run_serve(profile: Option<PathBuf>, log_level: Option<&str>, args: &ServeArgs) -> ExitCode {
    use crate::logging::{configure_logging, default_log_path, parse_level};
    crate::os::quiet_child_errors();
    let log_path =
        (!args.no_log_file).then(|| args.log_file.clone().unwrap_or_else(default_log_path));
    let level = parse_level(log_level.unwrap_or("INFO"));
    let log_file = configure_logging(level, log_path.as_deref());
    log::info!(
        "Statusbar starting (log file: {})",
        log_file
            .as_ref()
            .map_or("disabled".to_string(), |p| p.display().to_string())
    );

    let engine = Engine::new(EngineConfig::production(profile, log_file));
    let mut patch = serde_json::Map::new();
    if let Some(mode) = args.mode {
        patch.insert("output_mode".into(), mode.as_str().into());
    }
    if args.preview_window {
        patch.insert("show_preview_window".into(), true.into());
    }
    if !patch.is_empty() {
        if let Err(e) = engine.update_profile(&serde_json::Value::Object(patch)) {
            eprintln!("ERROR: {e}");
            return ExitCode::FAILURE;
        }
    }
    let profile = engine.get_profile();
    let host = args.host.clone().unwrap_or(profile.bind_host);
    let port = args.port.unwrap_or(profile.bind_port);
    let addr = crate::server::bind_addr(&host, port);

    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("ERROR: cannot start async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    engine.start();
    log::info!("Statusbar listening on http://{host}:{port}");
    let result = rt.block_on(crate::server::serve(engine.clone(), addr, async {
        shutdown_signal().await;
        log::info!("Shutting down");
    }));
    engine.stop();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("Server error on {addr}: {e}");
            eprintln!("ERROR: cannot serve on {addr}: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Ctrl+C, or closing the console / logging off / shutting down on Windows (SIGTERM
/// elsewhere), so the state cache is saved and USB released on every normal exit.
async fn shutdown_signal() {
    #[cfg(windows)]
    {
        use tokio::signal::windows;
        let (Ok(mut close), Ok(mut shutdown), Ok(mut logoff)) = (
            windows::ctrl_close(),
            windows::ctrl_shutdown(),
            windows::ctrl_logoff(),
        ) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = close.recv() => {}
            _ = shutdown.recv() => {}
            _ = logoff.recv() => {}
        }
    }
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            },
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
}
