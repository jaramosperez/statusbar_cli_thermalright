//! Process-wide logging: stderr plus an optional size-rotated file, with secrets redacted
//! from every line. Port of `statusbar.logging_setup` (1 MB × 3 backups).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::config::redact_secrets;

pub const LOG_MAX_BYTES: u64 = 1_000_000;
pub const LOG_BACKUP_COUNT: usize = 3;

/// `%LOCALAPPDATA%\statusbar\logs\statusbar.log` (or `~/.local/state/statusbar/`).
pub fn default_log_path() -> PathBuf {
    match std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        Some(local) => PathBuf::from(local)
            .join("statusbar")
            .join("logs")
            .join("statusbar.log"),
        None => dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local")
            .join("state")
            .join("statusbar")
            .join("statusbar.log"),
    }
}

struct RotatingFile {
    path: PathBuf,
    file: File,
    size: u64,
}

impl RotatingFile {
    fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path: path.to_path_buf(),
            file,
            size,
        })
    }

    /// statusbar.log → .1 → .2 → .3 (oldest dropped), like RotatingFileHandler.
    fn rotate(&mut self) -> std::io::Result<()> {
        let numbered = |n: usize| {
            let mut s = self.path.as_os_str().to_owned();
            s.push(format!(".{n}"));
            PathBuf::from(s)
        };
        let _ = std::fs::remove_file(numbered(LOG_BACKUP_COUNT));
        for n in (1..LOG_BACKUP_COUNT).rev() {
            let _ = std::fs::rename(numbered(n), numbered(n + 1));
        }
        let _ = std::fs::rename(&self.path, numbered(1));
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.size = 0;
        Ok(())
    }

    fn write_line(&mut self, line: &str) {
        let len = line.len() as u64 + 1;
        if self.size > 0 && self.size + len > LOG_MAX_BYTES && self.rotate().is_err() {
            return;
        }
        if writeln!(self.file, "{line}").is_ok() {
            self.size += len;
        }
    }
}

struct Logger {
    level: LevelFilter,
    console: bool,
    file: Option<Mutex<RotatingFile>>,
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        // Third-party crates stay at WARNING so the log is about Statusbar.
        let ours = m.target().starts_with("statusbar");
        m.level() <= self.level && (ours || m.level() <= Level::Warn)
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let thread = std::thread::current();
        let line = redact_secrets(&format!(
            "{} {:<7} {} [{}] {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f"),
            r.level().as_str().replace("WARN", "WARNING"),
            r.target().replace("::", "."),
            thread.name().unwrap_or("main"),
            r.args()
        ));
        if self.console {
            eprintln!("{line}");
        }
        if let Some(f) = &self.file {
            f.lock()
                .unwrap_or_else(|e| e.into_inner())
                .write_line(&line);
        }
    }

    fn flush(&self) {
        if let Some(f) = &self.file {
            let _ = f.lock().unwrap_or_else(|e| e.into_inner()).file.flush();
        }
    }
}

/// Parse `DEBUG|INFO|WARNING|ERROR` (case-insensitive); unknown → INFO.
pub fn parse_level(level: &str) -> LevelFilter {
    match level.to_uppercase().as_str() {
        "DEBUG" => LevelFilter::Debug,
        "WARNING" | "WARN" => LevelFilter::Warn,
        "ERROR" => LevelFilter::Error,
        _ => LevelFilter::Info,
    }
}

/// Install the global logger. Returns the log file in use (None if disabled/unopenable).
/// Only the first call takes effect.
pub fn configure_logging(level: LevelFilter, log_file: Option<&Path>) -> Option<PathBuf> {
    let file = log_file.and_then(|p| match RotatingFile::open(p) {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("WARNING: cannot open log file {}: {e}", p.display());
            None
        }
    });
    let used = file.as_ref().map(|f| f.path.clone());
    let logger = Logger {
        level,
        console: true,
        file: file.map(Mutex::new),
    };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(level);
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_by_size_and_keeps_three_backups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.log");
        let mut f = RotatingFile::open(&path).unwrap();
        let line = "x".repeat(399_999);
        for _ in 0..12 {
            f.write_line(&line);
        }
        for n in 1..=3 {
            assert!(dir.path().join(format!("s.log.{n}")).is_file());
        }
        assert!(!dir.path().join("s.log.4").exists());
        assert!(std::fs::metadata(&path).unwrap().len() <= LOG_MAX_BYTES);
    }
}
