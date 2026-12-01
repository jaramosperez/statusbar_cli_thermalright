//! `statusbar` command line (Rust port). Mirrors the Python `statusbar` CLI.
//!
//! Without a subcommand it serves the panel: collectors, renderer, USB output and the
//! localhost Control Studio (`/api/*`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use statusbar::collectors::simulator::StateSimulator;
use statusbar::config::load_profile;
use statusbar::engine::{Engine, EngineConfig};
use statusbar::hooks::{installer, run_hook, HookTool};
use statusbar::models::{
    LayoutMode, OutputMode, SimulationPreset, SimulationState, SystemTelemetry, TerminalViewMode,
    ThemeMode, ToolId, ToolStatus, UsbFrameFormat,
};
use statusbar::renderer::CanvasRenderer;
use statusbar::usb::{FrameTransport, ThermalrightUsbTransport};

#[derive(Parser)]
#[command(
    name = "statusbar",
    version,
    about = "Thermalright Grand Vision 360 AI Usage Panel"
)]
struct Cli {
    /// Custom path to profile.json
    #[arg(long, global = true)]
    profile: Option<PathBuf>,

    /// Override output mode (trcc_coexist or direct_hardware)
    #[arg(long, value_enum)]
    mode: Option<OutputMode>,

    /// Loopback bind host for this run only (default: profile, 127.0.0.1)
    #[arg(long, value_parser = parse_local_host)]
    host: Option<String>,

    /// Localhost port (default: profile, 18480)
    #[arg(long, value_parser = clap::value_parser!(u16).range(1024..=65535))]
    port: Option<u16>,

    /// Open the desktop preview window (not supported by the Rust build yet)
    #[arg(long)]
    preview_window: bool,

    /// Log verbosity: DEBUG, INFO, WARNING, ERROR (default: INFO when serving,
    /// WARNING for one-shot commands)
    #[arg(long, global = true, value_parser = ["DEBUG", "INFO", "WARNING", "ERROR"], ignore_case = true)]
    log_level: Option<String>,

    /// Rotating log file when serving (default: %LOCALAPPDATA%\statusbar\logs)
    #[arg(long)]
    log_file: Option<PathBuf>,

    /// Disable file logging (console only)
    #[arg(long)]
    no_log_file: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Probe Thermalright USB LCD, print handshake PM/SUB, and send a 480x480 test frame
    TestUsb {
        /// Frame pixel format to test
        #[arg(long, value_enum, default_value_t = UsbFrameFormat::Jpeg)]
        fmt: UsbFrameFormat,
        /// USB Vendor ID
        #[arg(long, value_parser = parse_u16, default_value = "0x87AD")]
        vid: u16,
        /// USB Product ID
        #[arg(long, value_parser = parse_u16, default_value = "0x70DB")]
        pid: u16,
        /// Seconds to stream animated test frames
        #[arg(long, default_value_t = 5.0)]
        duration: f64,
        /// Layout to render during test
        #[arg(long, value_enum, default_value_t = LayoutMode::Terminal)]
        layout: LayoutMode,
        /// Theme to render during test
        #[arg(long, value_enum, default_value_t = ThemeMode::Dark)]
        theme: ThemeMode,
    },
    /// Render one 480x480 frame to a PNG (profile settings + simulation preset)
    Render {
        /// Output PNG path
        #[arg(long, default_value = "statusbar-frame.png")]
        out: PathBuf,
        /// Simulated tool state to render
        #[arg(long, value_enum, default_value_t = SimulationPreset::AllThinking)]
        preset: SimulationPreset,
        /// Override the profile layout
        #[arg(long, value_enum)]
        layout: Option<LayoutMode>,
        /// Override the profile theme
        #[arg(long, value_enum)]
        theme: Option<ThemeMode>,
        /// Override the profile terminal view
        #[arg(long, value_enum)]
        view: Option<TerminalViewMode>,
        /// Animation tick (spinner / dots phase)
        #[arg(long, default_value_t = 0)]
        tick: u64,
    },
    /// IDE hook forwarder: read hook JSON on stdin, POST it to the panel (always exits 0)
    Hook {
        /// IDE that runs the hook
        #[arg(value_enum)]
        tool: HookTool,
        /// Hook event name (tool-specific default)
        #[arg(long)]
        event: Option<String>,
        /// Override the /api/events URL
        #[arg(long)]
        url: Option<String>,
        /// Extra arguments are ignored so a hook never fails on them
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },
    /// Poll Claude Code, Cursor, and Antigravity once and print sanitized status summary
    Diagnose,
    /// Probe local Antigravity Language Server and transcript logs (no CSRF printed)
    DiagnoseAgy,
    /// Register non-blocking Claude Code, Cursor, and AGY hooks
    InstallHooks,
    /// Remove Statusbar hooks from Claude Code, Cursor, and AGY
    UninstallHooks,
}

fn report_hooks(verb: &str, results: Vec<(&'static str, std::io::Result<PathBuf>)>) -> ExitCode {
    let mut code = ExitCode::SUCCESS;
    for (name, res) in results {
        match res {
            Ok(path) => println!("{verb} {name} hooks -> {}", path.display()),
            Err(e) => {
                eprintln!("ERROR: {name} hooks: {e}");
                code = ExitCode::FAILURE;
            }
        }
    }
    code
}

/// The server must never bind to a non-loopback interface.
fn parse_local_host(value: &str) -> Result<String, String> {
    let host = value.trim().to_lowercase();
    if statusbar::server::LOCAL_HOSTNAMES.contains(&host.as_str()) {
        Ok(host)
    } else {
        Err(format!(
            "--host must be a loopback address (127.0.0.1, ::1, localhost), got {value:?}"
        ))
    }
}

fn run_serve(cli: &Cli) -> ExitCode {
    use statusbar::logging::{configure_logging, default_log_path, parse_level};
    let log_path =
        (!cli.no_log_file).then(|| cli.log_file.clone().unwrap_or_else(default_log_path));
    let level = parse_level(cli.log_level.as_deref().unwrap_or("INFO"));
    let log_file = configure_logging(level, log_path.as_deref());
    log::info!(
        "Statusbar starting (log file: {})",
        log_file
            .as_ref()
            .map_or("disabled".to_string(), |p| p.display().to_string())
    );

    let engine = Engine::new(EngineConfig::production(cli.profile.clone(), log_file));
    let mut patch = serde_json::Map::new();
    if let Some(mode) = cli.mode {
        patch.insert("output_mode".into(), mode.as_str().into());
    }
    if cli.preview_window {
        patch.insert("show_preview_window".into(), true.into());
    }
    if !patch.is_empty() {
        if let Err(e) = engine.update_profile(&serde_json::Value::Object(patch)) {
            eprintln!("ERROR: {e}");
            return ExitCode::FAILURE;
        }
    }
    let profile = engine.get_profile();
    let host = cli.host.clone().unwrap_or(profile.bind_host);
    let port = cli.port.unwrap_or(profile.bind_port);
    let addr = statusbar::server::bind_addr(&host, port);

    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("ERROR: cannot start async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    engine.start();
    log::info!("Statusbar listening on http://{host}:{port}");
    let result = rt.block_on(statusbar::server::serve(engine.clone(), addr, async {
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

/// Parse decimal or 0x-prefixed hex, like Python's `int(x, 0)`.
fn parse_u16(value: &str) -> Result<u16, String> {
    let v = value.trim();
    let parsed = match v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        Some(hex) => u16::from_str_radix(hex, 16),
        None => v.parse::<u16>(),
    };
    parsed.map_err(|e| format!("invalid USB id {value:?}: {e}"))
}

fn simulated_tools(preset: SimulationPreset) -> BTreeMap<ToolId, ToolStatus> {
    let live = [ToolId::ClaudeCode, ToolId::Cursor, ToolId::Antigravity]
        .into_iter()
        .map(|t| (t, ToolStatus::default_for(t)))
        .collect();
    let sim = SimulationState {
        enabled: true,
        preset,
        ..Default::default()
    };
    StateSimulator.apply(&live, &sim)
}

fn hex_head(bytes: &[u8], n: usize) -> String {
    bytes
        .iter()
        .take(n)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn run_test_usb(
    profile_path: Option<&PathBuf>,
    fmt: UsbFrameFormat,
    vid: u16,
    pid: u16,
    duration: f64,
    layout: LayoutMode,
    theme: ThemeMode,
) -> ExitCode {
    let mut transport = match ThermalrightUsbTransport::new(vid, pid, fmt) {
        Ok(t) => t,
        Err(e) => {
            println!("ERROR: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = transport.open() {
        println!("ERROR: {e}");
        return ExitCode::FAILURE;
    }

    let (ep_out, ep_in) = transport.endpoints();
    let resp = &transport.handshake_response;
    let fmt_opt = |v: Option<u8>| v.map_or_else(|| "None".to_string(), |x| x.to_string());
    println!("Connected: {}", transport.device_label());
    println!("Endpoints: OUT=0x{ep_out:02X}, IN=0x{ep_in:02X}");
    println!(
        "Handshake ({} bytes): PM={} SUB={} head={}",
        resp.len(),
        fmt_opt(transport.pm),
        fmt_opt(transport.sub),
        hex_head(resp, 40)
    );

    let mut profile = load_profile(profile_path.map(PathBuf::as_path));
    profile.layout = layout;
    profile.theme = theme;
    profile.usb_format = fmt;
    let tools = simulated_tools(SimulationPreset::AllThinking);
    let renderer = CanvasRenderer::new();
    let telemetry = SystemTelemetry::default();

    let duration = duration.max(0.0);
    let deadline = Instant::now() + Duration::from_secs_f64(duration);
    let mut frames_sent = 0u64;
    loop {
        let img = renderer.render(&tools, &telemetry, &profile, frames_sent);
        if let Err(e) = transport.send_frame(&img, profile.jpeg_quality) {
            println!("ERROR after {frames_sent} frames: {e}");
            return ExitCode::FAILURE;
        }
        frames_sent += 1;
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    transport.close();
    println!(
        "Streamed {frames_sent} animated 480x480 frames ({}) over {duration:.1}s.",
        fmt.as_str().to_ascii_uppercase()
    );
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // A hook must never fail the IDE (exit code 2 blocks a Claude Code tool call).
        Err(_) if std::env::args().any(|a| a == "hook") => return ExitCode::SUCCESS,
        Err(e) => e.exit(),
    };
    if matches!(cli.command, Some(Command::Diagnose | Command::DiagnoseAgy)) {
        // One-shot commands: console only, quiet by default so their output stays readable.
        let level = statusbar::logging::parse_level(cli.log_level.as_deref().unwrap_or("WARNING"));
        statusbar::logging::configure_logging(level, None);
    }
    match cli.command {
        Some(Command::TestUsb {
            fmt,
            vid,
            pid,
            duration,
            layout,
            theme,
        }) => run_test_usb(cli.profile.as_ref(), fmt, vid, pid, duration, layout, theme),
        Some(Command::Render {
            out,
            preset,
            layout,
            theme,
            view,
            tick,
        }) => {
            let mut profile = load_profile(cli.profile.as_deref());
            profile.layout = layout.unwrap_or(profile.layout);
            profile.theme = theme.unwrap_or(profile.theme);
            profile.terminal_view = view.unwrap_or(profile.terminal_view);
            let started = Instant::now();
            let img = CanvasRenderer::new().render(
                &simulated_tools(preset),
                &SystemTelemetry::default(),
                &profile,
                tick,
            );
            let elapsed = started.elapsed();
            if let Err(e) = img.save(&out) {
                eprintln!("ERROR: cannot write {}: {e}", out.display());
                return ExitCode::FAILURE;
            }
            println!(
                "Wrote {} ({:.1} ms incl. font load)",
                out.display(),
                elapsed.as_secs_f64() * 1000.0
            );
            ExitCode::SUCCESS
        }
        Some(Command::Hook {
            tool, event, url, ..
        }) => {
            run_hook(tool, event.as_deref(), url.as_deref());
            ExitCode::SUCCESS
        }
        Some(Command::Diagnose) => {
            statusbar::diagnose::run_diagnose_all();
            ExitCode::SUCCESS
        }
        Some(Command::DiagnoseAgy) => {
            statusbar::diagnose::run_diagnose_agy();
            ExitCode::SUCCESS
        }
        Some(Command::InstallHooks) => report_hooks(
            "Installed",
            installer::install_all_hooks(&installer::current_exe()),
        ),
        Some(Command::UninstallHooks) => report_hooks("Removed", installer::uninstall_all_hooks()),
        None => run_serve(&cli),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn usb_ids_accept_hex_and_decimal_like_python() {
        assert_eq!(parse_u16("0x87AD"), Ok(0x87AD));
        assert_eq!(parse_u16("0X70db"), Ok(0x70DB));
        assert_eq!(parse_u16("34733"), Ok(34733));
        assert!(parse_u16("0xZZ").is_err());
        assert!(parse_u16("70000").is_err());
    }

    #[test]
    fn enum_values_use_python_names() {
        let cli = Cli::try_parse_from([
            "statusbar",
            "test-usb",
            "--fmt",
            "rgb565_be",
            "--layout",
            "terminal",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::TestUsb {
                fmt: UsbFrameFormat::Rgb565Be,
                ..
            })
        ));
        let cli =
            Cli::try_parse_from(["statusbar", "render", "--preset", "mixed_offline"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Render {
                preset: SimulationPreset::MixedOffline,
                ..
            })
        ));
    }
}
