//! Codex: model, context and rate limits from the tail of the newest session rollout.
//! Only `token_count`, `turn_context` and task start/complete events are parsed.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Local, TimeZone, Utc};
use serde_json::Value;

use crate::models::{AiAppId, AiAppStatus, QuotaWindow};

/// Bytes read from the end of a log file.
pub const TAIL_BYTES: u64 = 256 * 1024;

/// The last `max` bytes of a file (lossy UTF-8; the first line may be cut).
pub fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut buf = Vec::new();
    file.take(max).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

pub fn file_mtime(path: &Path) -> Option<DateTime<Utc>> {
    Some(DateTime::<Utc>::from(
        path.metadata().ok()?.modified().ok()?,
    ))
}

/// Newest `rollout-*.jsonl` in today's or yesterday's `YYYY/MM/DD` folder (local time).
pub fn latest_rollout(sessions_dir: &Path, now: DateTime<Local>) -> Option<PathBuf> {
    [now, now - Duration::days(1)]
        .iter()
        .filter_map(|d| std::fs::read_dir(sessions_dir.join(d.format("%Y/%m/%d").to_string())).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        })
        .filter_map(|p| Some((file_mtime(&p)?, p)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

fn quota(v: &Value, label: &str) -> Option<QuotaWindow> {
    let used = v["used_percent"].as_f64()?;
    let mut q = QuotaWindow::new(label, Some(used));
    q.resets_at = v["resets_at"]
        .as_i64()
        .and_then(|s| Utc.timestamp_opt(s, 0).single());
    Some(q)
}

const MARKERS: [&str; 4] = [
    "token_count",
    "turn_context",
    "task_started",
    "task_complete",
];

pub fn parse_rollout(
    tail: &str,
    mtime: DateTime<Utc>,
    now: DateTime<Utc>,
    thinking_timeout_sec: u64,
) -> Option<AiAppStatus> {
    let mut status = AiAppStatus {
        app: AiAppId::Codex,
        last_activity_at: Some(mtime),
        ..Default::default()
    };
    let mut useful = false;
    let mut task_open = false;
    // Skip every other line before parsing: rollouts also hold prompts and outputs.
    for line in tail
        .lines()
        .filter(|l| MARKERS.iter().any(|m| l.contains(m)))
    {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["type"] == "turn_context" {
            if let Some(model) = v["payload"]["model"].as_str() {
                status.model = Some(model.to_string());
                useful = true;
            }
            continue;
        }
        if v["type"] != "event_msg" {
            continue;
        }
        let payload = &v["payload"];
        match payload["type"].as_str() {
            Some("task_started") => task_open = true,
            Some("task_complete") => task_open = false,
            Some("token_count") => {
                let info = &payload["info"];
                status.context_used_tokens = info["last_token_usage"]["total_tokens"].as_u64();
                status.context_window = info["model_context_window"].as_u64();
                status.primary_quota = quota(&payload["rate_limits"]["primary"], "5H");
                status.secondary_quota = quota(&payload["rate_limits"]["secondary"], "WK");
                useful = true;
            }
            _ => continue,
        }
    }
    status.thinking = task_open && (now - mtime).num_seconds() < thinking_timeout_sec as i64;
    useful.then_some(status)
}

pub fn read_codex(
    home: &Path,
    now: DateTime<Utc>,
    thinking_timeout_sec: u64,
) -> Option<AiAppStatus> {
    let path = latest_rollout(&home.join(".codex/sessions"), now.with_timezone(&Local))?;
    let mtime = file_mtime(&path)?;
    parse_rollout(
        &read_tail(&path, TAIL_BYTES)?,
        mtime,
        now,
        thinking_timeout_sec,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const TAIL: &str = concat!(
        "ial\":\"cut line\"}\n",
        r#"{"type":"turn_context","payload":{"model":"gpt-6","cwd":"x"}}"#,
        "\n",
        r#"{"type":"event_msg","payload":{"type":"task_started"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","content":"token_count secret prompt"}}"#,
        "\n",
        r#"{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":59926},"model_context_window":475000},"rate_limits":{"primary":{"used_percent":6.0,"resets_at":1795913686},"secondary":{"used_percent":4.0,"resets_at":1796384749}}}}"#,
        "\n",
    );

    fn mtime() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 5, 6, 0, 0).unwrap()
    }

    #[test]
    fn rollout_tail_gives_context_quotas_and_state() {
        let s = parse_rollout(TAIL, mtime(), mtime() + Duration::seconds(5), 120).unwrap();
        assert_eq!(
            (s.context_used_tokens, s.context_window),
            (Some(59_926), Some(475_000))
        );
        assert_eq!(s.model.as_deref(), Some("gpt-6"));
        assert_eq!(s.primary_quota.as_ref().unwrap().used_percent, Some(6.0));
        assert_eq!(
            s.secondary_quota.unwrap().resets_at.unwrap().timestamp(),
            1_796_384_749
        );
        assert_eq!(s.last_activity_at, Some(mtime()));
        assert!(s.thinking);
        let later = parse_rollout(TAIL, mtime(), mtime() + Duration::seconds(600), 120).unwrap();
        assert!(!later.thinking);
        let done = format!(
            "{TAIL}{}\n",
            r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#
        );
        assert!(
            !parse_rollout(&done, mtime(), mtime(), 120)
                .unwrap()
                .thinking
        );
    }

    #[test]
    fn junk_tail_is_none() {
        assert!(parse_rollout("garbage\n{\"type\":", mtime(), mtime(), 120).is_none());
    }

    #[test]
    fn latest_rollout_ignores_compressed_and_old_days() {
        let dir = tempfile::tempdir().unwrap();
        let now = Local::now();
        let day = |d: DateTime<Local>| dir.path().join(d.format("%Y/%m/%d").to_string());
        let today = day(now);
        let old = day(now - Duration::days(3));
        std::fs::create_dir_all(&today).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(today.join("rollout-a.jsonl"), "{}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(today.join("rollout-b.jsonl.zst"), "x").unwrap();
        std::fs::write(old.join("rollout-c.jsonl"), "{}").unwrap();
        assert_eq!(
            latest_rollout(dir.path(), now),
            Some(today.join("rollout-a.jsonl"))
        );
        assert_eq!(latest_rollout(&dir.path().join("missing"), now), None);
    }
}
