//! Windowless `statusbar` server for autostart (like `pythonw`): same options as the
//! default command of `statusbar.exe`, but no console window. Output goes to the log file.
#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use statusbar::app::{run_serve, ServeArgs};

#[derive(Parser)]
#[command(
    name = "statusbarw",
    version,
    about = "Statusbar panel server (no console)"
)]
struct Cli {
    /// Custom path to profile.json
    #[arg(long)]
    profile: Option<PathBuf>,

    /// Log verbosity: DEBUG, INFO, WARNING, ERROR
    #[arg(long, value_parser = ["DEBUG", "INFO", "WARNING", "ERROR"], ignore_case = true)]
    log_level: Option<String>,

    #[command(flatten)]
    serve: ServeArgs,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    run_serve(cli.profile, cli.log_level.as_deref(), &cli.serve)
}
