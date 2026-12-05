//! OpenCode: model, activity and context of the latest assistant reply, read-only from
//! its SQLite database. Only token counts, model ids and timestamps are extracted.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::models::{AiAppId, AiAppStatus};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenCodeProvider {
    pub name: Option<String>,
    pub base_url: Option<String>,
    pub context_limit: Option<u64>,
    /// The newest reply has not completed: OpenCode is the server's client now.
    pub reply_open: bool,
}

pub fn provider_for(config: &Value, provider_id: &str, model_id: &str) -> OpenCodeProvider {
    let provider = &config["provider"][provider_id];
    OpenCodeProvider {
        name: provider["name"].as_str().map(str::to_string),
        base_url: provider["options"]["baseURL"].as_str().map(str::to_string),
        context_limit: provider["models"][model_id]["limit"]["context"].as_u64(),
        reply_open: false,
    }
}

fn millis(v: &Value) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(v.as_i64()?).single()
}

/// Tokens in context after a reply: everything the model saw plus what it wrote.
fn context_tokens(tokens: &Value) -> Option<u64> {
    if !tokens.is_object() {
        return None;
    }
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    Some(
        n(&tokens["input"])
            + n(&tokens["output"])
            + n(&tokens["reasoning"])
            + n(&tokens["cache"]["read"])
            + n(&tokens["cache"]["write"]),
    )
}

/// Latest OpenCode reply and its provider. `Ok(None)` when OpenCode is not installed or has no replies.
pub fn read_opencode(
    db: &Path,
    config: Option<&Value>,
    now: DateTime<Utc>,
    thinking_timeout_sec: u64,
) -> Result<Option<(AiAppStatus, OpenCodeProvider)>, String> {
    if !db.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    conn.busy_timeout(Duration::from_millis(200))
        .map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT time_created, data FROM session_message WHERE type = 'assistant'              ORDER BY time_created DESC LIMIT 20",
        )
        .map_err(|e| e.to_string())?;
    let rows: Vec<(i64, Value)> = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter_map(|(t, data)| Some((t, serde_json::from_str(&data).ok()?)))
        .collect();
    let Some((created_ms, newest)) = rows.first() else {
        return Ok(None);
    };

    let created = Utc.timestamp_millis_opt(*created_ms).single();
    let completed = millis(&newest["time"]["completed"]);
    let thinking = completed.is_none()
        && created.is_some_and(|c| (now - c).num_seconds() < thinking_timeout_sec as i64);
    let model_id = newest["model"]["id"].as_str();
    let provider_id = newest["model"]["providerID"].as_str();
    let mut provider = match (config, provider_id, model_id) {
        (Some(cfg), Some(p), Some(m)) => provider_for(cfg, p, m),
        _ => OpenCodeProvider::default(),
    };
    provider.reply_open = completed.is_none();
    let status = AiAppStatus {
        app: AiAppId::OpenCode,
        model: model_id.map(str::to_string),
        thinking,
        last_activity_at: completed.or(created),
        context_used_tokens: rows.iter().find_map(|(_, d)| context_tokens(&d["tokens"])),
        context_window: provider.context_limit,
        ..Default::default()
    };
    Ok(Some((status, provider)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    fn at(secs: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(secs, 0).unwrap()
    }

    fn config() -> Value {
        json!({"model": "strata/qwen4-35b-a3b-ud-q4_k_xl", "provider": {
            "strata": {"name": "Strata (local)",
                       "options": {"baseURL": "http://127.0.0.1:8081/v1"},
                       "models": {"qwen4-35b-a3b-ud-q4_k_xl": {"limit": {"context": 250000}}}}}})
    }

    fn db_with_rows(dir: &tempfile::TempDir) -> std::path::PathBuf {
        let path = dir.path().join("opencode.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT,
             seq INTEGER, time_created INTEGER, time_updated INTEGER, data TEXT);",
        )
        .unwrap();
        let model = json!({"id": "qwen4-35b-a3b-ud-q4_k_xl", "providerID": "strata"});
        let done = json!({"time": {"created": 1_000_000, "completed": 1_000_500}, "model": model,
            "tokens": {"input": 74, "output": 3386, "reasoning": 1424,
                       "cache": {"read": 106002, "write": 0}}});
        let running = json!({"time": {"created": 2_000_000}, "model": model});
        for (id, t, data) in [("a", 1_000_000, done), ("b", 2_000_000, running)] {
            conn.execute(
                "INSERT INTO session_message VALUES (?1, 's', 'assistant', 1, ?2, ?2, ?3)",
                rusqlite::params![id, t, data.to_string()],
            )
            .unwrap();
        }
        path
    }

    #[test]
    fn context_comes_from_the_latest_message_with_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let db = db_with_rows(&dir);
        let s = read_opencode(&db, Some(&config()), at(2_005), 120)
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(s.context_used_tokens, Some(110_886));
        assert_eq!(s.context_window, Some(250_000));
        assert_eq!(s.model.as_deref(), Some("qwen4-35b-a3b-ud-q4_k_xl"));
        assert_eq!(s.last_activity_at, Some(at(2_000)));
        assert!(s.thinking);
    }

    #[test]
    fn reply_open_follows_the_newest_reply() {
        let dir = tempfile::tempdir().unwrap();
        let db = db_with_rows(&dir);
        let (_, provider) = read_opencode(&db, Some(&config()), at(9_000), 120)
            .unwrap()
            .unwrap();
        assert!(provider.reply_open);
    }

    #[test]
    fn stale_unfinished_message_is_not_thinking() {
        let dir = tempfile::tempdir().unwrap();
        let db = db_with_rows(&dir);
        let s = read_opencode(&db, Some(&config()), at(2_600), 120)
            .unwrap()
            .unwrap()
            .0;
        assert!(!s.thinking);
    }

    #[test]
    fn missing_db_is_none_and_wrong_schema_is_err() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_opencode(&dir.path().join("none.db"), None, at(0), 120),
            Ok(None)
        );
        let path = dir.path().join("bad.db");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE session_message (id TEXT, type TEXT, time_created INTEGER);",
            )
            .unwrap();
        assert!(read_opencode(&path, None, at(0), 120).is_err());
    }

    #[test]
    fn provider_lookup() {
        let p = provider_for(&config(), "strata", "qwen4-35b-a3b-ud-q4_k_xl");
        assert_eq!(p.name.as_deref(), Some("Strata (local)"));
        assert_eq!(p.base_url.as_deref(), Some("http://127.0.0.1:8081/v1"));
        assert_eq!(p.context_limit, Some(250_000));
        assert_eq!(provider_for(&json!({}), "x", "y").context_limit, None);
    }
}
