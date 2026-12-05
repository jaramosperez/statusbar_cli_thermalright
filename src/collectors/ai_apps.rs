//! Polls the AI applications that are not `ToolId`s: OpenCode (with its local model
//! server), Codex and Grok. Each source is isolated from the others.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::collectors::codex::read_codex;
use crate::collectors::grok::read_grok;
use crate::collectors::local_llm::{apply_local, metrics_url, parse_strata_metrics};
use crate::collectors::opencode::read_opencode;
pub use crate::collectors::telemetry::LhmFetch;
use crate::models::AiAppStatus;

pub type AiAppsPoll = Box<dyn FnMut() -> Vec<AiAppStatus> + Send>;

fn http_json_fetch(url: &str) -> Option<Value> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(300))
        .no_proxy()
        .build()
        .ok()?;
    let resp = client.get(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json().ok()
}

pub struct AiAppsCollector {
    home: PathBuf,
    thinking_timeout_sec: u64,
    fetch: LhmFetch,
    /// `opencode.json`, re-read only when its mtime changes.
    config: Option<(SystemTime, Value)>,
    errors: HashMap<&'static str, String>,
}

impl Default for AiAppsCollector {
    fn default() -> Self {
        Self::new(
            dirs::home_dir().unwrap_or_default(),
            120,
            Box::new(http_json_fetch),
        )
    }
}

impl AiAppsCollector {
    pub fn new(home: PathBuf, thinking_timeout_sec: u64, fetch: LhmFetch) -> Self {
        Self {
            home,
            thinking_timeout_sec,
            fetch,
            config: None,
            errors: HashMap::new(),
        }
    }

    fn opencode_config(&mut self) -> Option<&Value> {
        let path = self.home.join(".config/opencode/opencode.json");
        let mtime = path.metadata().and_then(|m| m.modified()).ok()?;
        if self.config.as_ref().map(|(t, _)| *t) != Some(mtime) {
            let value = std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())?;
            self.config = Some((mtime, value));
        }
        self.config.as_ref().map(|(_, v)| v)
    }

    fn poll_opencode(&mut self, now: DateTime<Utc>) -> Result<Option<AiAppStatus>, String> {
        let db = self.home.join(".local/share/opencode/opencode.db");
        let timeout = self.thinking_timeout_sec;
        let config = self.opencode_config().cloned();
        let Some((mut status, provider)) = read_opencode(&db, config.as_ref(), now, timeout)?
        else {
            return Ok(None);
        };
        if let Some(url) = provider.base_url.as_deref().and_then(metrics_url) {
            let live = (self.fetch)(&url).map(|v| parse_strata_metrics(&v));
            apply_local(
                &mut status,
                provider.name.as_deref(),
                live.as_ref(),
                provider.reply_open,
            );
        }
        Ok(Some(status))
    }

    /// Logs a source error only when it changes.
    fn track(
        &mut self,
        source: &'static str,
        result: Result<Option<AiAppStatus>, String>,
    ) -> Option<AiAppStatus> {
        match result {
            Ok(status) => {
                if self.errors.remove(source).is_some() {
                    log::debug!("ai_apps {source} recovered");
                }
                status
            }
            Err(e) => {
                if self.errors.get(source) != Some(&e) {
                    log::debug!("ai_apps {source} failed: {e}");
                    self.errors.insert(source, e);
                }
                None
            }
        }
    }

    pub fn poll(&mut self, now: DateTime<Utc>) -> Vec<AiAppStatus> {
        let timeout = self.thinking_timeout_sec;
        let home = self.home.clone();
        let guarded = |f: &mut dyn FnMut() -> Result<Option<AiAppStatus>, String>| {
            catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("panic".to_string()))
        };
        let opencode = guarded(&mut || self.poll_opencode(now));
        let codex = guarded(&mut || Ok(read_codex(&home, now, timeout)));
        let grok = guarded(&mut || Ok(read_grok(&home)));
        [("opencode", opencode), ("codex", codex), ("grok", grok)]
            .into_iter()
            .filter_map(|(source, result)| self.track(source, result))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AiAppId;
    use serde_json::json;

    #[test]
    fn opencode_with_a_local_strata_server() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join(".local/share/opencode");
        let config = home.path().join(".config/opencode");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("opencode.json"),
            json!({"provider": {"strata": {"name": "Strata (local)",
                "options": {"baseURL": "http://127.0.0.1:9/v1"}}}})
            .to_string(),
        )
        .unwrap();
        let conn = rusqlite::Connection::open(data.join("opencode.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, seq INTEGER,
             time_created INTEGER, time_updated INTEGER, data TEXT);",
        )
        .unwrap();
        let reply = json!({"time": {"created": 1},
                           "model": {"id": "qwen", "providerID": "strata"}});
        conn.execute(
            "INSERT INTO session_message VALUES ('a', 's', 'assistant', 1, 1, 1, ?1)",
            [reply.to_string()],
        )
        .unwrap();
        drop(conn);

        let fetch: LhmFetch = Box::new(|url| {
            (url == "http://127.0.0.1:9/metrics").then(|| {
                json!({"engine": {"max_context": 262144},
                       "live": {"state": "generating", "tok_s": 190.8}})
            })
        });
        let mut c = AiAppsCollector::new(home.path().to_path_buf(), 120, fetch);
        let apps = c.poll(Utc::now());
        assert_eq!(apps.len(), 1);
        let oc = &apps[0];
        assert_eq!(oc.app, AiAppId::OpenCode);
        assert_eq!(oc.server.as_deref(), Some("Strata (local)"));
        assert_eq!(oc.tok_per_sec, Some(190.8));
        assert!(oc.thinking);
    }
}
