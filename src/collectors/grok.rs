//! Grok: model, last activity and weekly credits. Grok does not record context usage.

use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::collectors::codex::{file_mtime, read_tail, TAIL_BYTES};
use crate::models::{AiAppId, AiAppStatus, QuotaWindow};

const CREDITS_MSG: &str = "billing: fetched credits config";

fn timestamp(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

pub fn parse_summary(v: &Value) -> AiAppStatus {
    AiAppStatus {
        app: AiAppId::Grok,
        model: v["current_model_id"].as_str().map(str::to_string),
        last_activity_at: timestamp(&v["updated_at"]),
        ..Default::default()
    }
}

/// Weekly credits from the last billing line of the log tail.
pub fn parse_credits(log_tail: &str) -> Option<QuotaWindow> {
    let line = log_tail.lines().rev().find(|l| l.contains(CREDITS_MSG))?;
    let v: Value = serde_json::from_str(line).ok()?;
    if v["msg"] != CREDITS_MSG {
        return None;
    }
    let config = &v["ctx"]["config"];
    let mut q = QuotaWindow::new("WK", Some(config["creditUsagePercent"].as_f64()?));
    q.resets_at = timestamp(&config["currentPeriod"]["end"]);
    Some(q)
}

/// Newest session summary plus weekly credits. Grok leaves no "thinking" signal.
pub fn read_grok(home: &Path) -> Option<AiAppStatus> {
    let grok = home.join(".grok");
    let summary = std::fs::read_dir(grok.join("sessions"))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|project| std::fs::read_dir(project.path()).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|session| session.path().join("summary.json"))
        .filter_map(|p| Some((file_mtime(&p)?, p)))
        .max_by_key(|(t, _)| *t)?
        .1;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(summary).ok()?).ok()?;
    let mut status = parse_summary(&v);
    status.secondary_quota = read_tail(&grok.join("logs/unified.jsonl"), TAIL_BYTES)
        .as_deref()
        .and_then(parse_credits);
    Some(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summary_and_credits() {
        let s = parse_summary(
            &json!({"current_model_id": "grok-4.7", "updated_at": "2026-12-01T03:47:04.35Z"}),
        );
        assert_eq!(s.app, AiAppId::Grok);
        assert_eq!(s.model.as_deref(), Some("grok-4.7"));
        assert_eq!(
            s.last_activity_at.unwrap().to_rfc3339(),
            "2026-12-01T03:47:04.350+00:00"
        );
        let log = concat!(
            r#"{"msg":"startup timing"}"#,
            "\n",
            r#"{"msg":"billing: fetched credits config","ctx":{"config":{"creditUsagePercent":1.0,"currentPeriod":{"end":"2026-12-07T03:17:18.729+00:00"}}}}"#,
            "\n"
        );
        let q = parse_credits(log).unwrap();
        assert_eq!(q.used_percent, Some(1.0));
        assert_eq!(
            q.resets_at.unwrap().to_rfc3339(),
            "2026-12-07T03:17:18.729+00:00"
        );
        assert!(parse_credits("{\"msg\":\"other\"}\n").is_none());
        assert_eq!(
            parse_summary(&json!({"updated_at": 5})).last_activity_at,
            None
        );
    }
}
