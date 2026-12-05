//! Live status of a local model server (Strata `/metrics`).

use serde_json::Value;

use crate::models::AiAppStatus;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalLlm {
    pub generating: bool,
    pub phase: Option<String>,
    pub tok_per_sec: Option<f64>,
    pub max_context: Option<u64>,
}

pub fn parse_strata_metrics(v: &Value) -> LocalLlm {
    let live = &v["live"];
    LocalLlm {
        generating: live["state"].as_str() == Some("generating"),
        phase: live["phase"].as_str().map(str::to_string),
        tok_per_sec: live["tok_s"].as_f64(),
        max_context: v["engine"]["max_context"].as_u64(),
    }
}

/// `<base without /v1>/metrics`, only for a loopback host.
pub fn metrics_url(base_url: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(base_url).ok()?;
    if !matches!(url.host_str()?, "127.0.0.1" | "localhost" | "[::1]") {
        return None;
    }
    let path = url.path().trim_end_matches('/');
    let path = path.strip_suffix("/v1").unwrap_or(path).to_string();
    url.set_path(&format!("{path}/metrics"));
    url.set_query(None);
    Some(url.to_string())
}

/// Adds the local server label and its limits to an app status, and its live state only
/// when `client_active` (the server may be generating for another program).
pub fn apply_local(
    status: &mut AiAppStatus,
    server_name: Option<&str>,
    llm: Option<&LocalLlm>,
    client_active: bool,
) {
    if let Some(name) = server_name {
        status.server = Some(name.to_string());
    }
    let Some(llm) = llm else { return };
    if status.context_window.is_none() {
        status.context_window = llm.max_context;
    }
    if !client_active {
        return;
    }
    status.tok_per_sec = llm.tok_per_sec.or(status.tok_per_sec);
    if llm.generating {
        status.thinking = true;
        if llm.phase.is_some() {
            status.action = llm.phase.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strata_metrics() {
        let v = json!({"engine": {"max_context": 262144},
                       "live": {"state": "generating", "phase": "writing a tool call: write", "tok_s": 190.8}});
        let l = parse_strata_metrics(&v);
        assert!(l.generating);
        assert_eq!(l.phase.as_deref(), Some("writing a tool call: write"));
        assert_eq!((l.tok_per_sec, l.max_context), (Some(190.8), Some(262144)));
        assert!(!parse_strata_metrics(&json!({"live": {"state": 3}})).generating);
    }

    #[test]
    fn only_local_servers() {
        assert_eq!(
            metrics_url("http://127.0.0.1:8081/v1").as_deref(),
            Some("http://127.0.0.1:8081/metrics")
        );
        assert_eq!(
            metrics_url("http://localhost:1234/v1/").as_deref(),
            Some("http://localhost:1234/metrics")
        );
        assert_eq!(metrics_url("https://api.example.com/v1"), None);
        assert_eq!(metrics_url("http://127.0.0.1.evil.com/v1"), None);
    }

    #[test]
    fn apply_local_merges_live_state() {
        let mut s = AiAppStatus::default();
        let llm = LocalLlm {
            generating: true,
            phase: Some("thinking".into()),
            tok_per_sec: Some(50.0),
            max_context: Some(1000),
        };
        apply_local(&mut s, Some("Strata (local)"), Some(&llm), true);
        assert!(s.thinking);
        assert_eq!(s.action.as_deref(), Some("thinking"));
        assert_eq!((s.context_window, s.tok_per_sec), (Some(1000), Some(50.0)));
        assert_eq!(s.server.as_deref(), Some("Strata (local)"));
    }

    #[test]
    fn server_busy_for_another_client_is_not_opencode_thinking() {
        let mut s = AiAppStatus::default();
        let llm = LocalLlm {
            generating: true,
            phase: Some("thinking".into()),
            tok_per_sec: Some(50.0),
            max_context: Some(1000),
        };
        apply_local(&mut s, Some("Strata (local)"), Some(&llm), false);
        assert!(!s.thinking);
        assert_eq!((s.action.as_deref(), s.tok_per_sec), (None, None));
        assert_eq!(s.context_window, Some(1000));
    }
}
