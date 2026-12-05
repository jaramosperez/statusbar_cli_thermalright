//! `diagnose` / `diagnose-agy`: poll the collectors once and print a sanitized summary
//! (never tokens or CSRF values). Port of the Python CLI's `_run_diagnose_*`.

use chrono::{DateTime, Utc};

use crate::collectors::antigravity::AntigravityCollector;
use crate::collectors::claude::ClaudeCodeCollector;
use crate::collectors::cursor::CursorCollector;
use crate::collectors::local_insights::{
    format_compact_tokens, format_countdown, inspect_antigravity_transcript_usage,
};
use crate::models::ToolStatus;

fn pct(v: Option<f64>) -> Option<String> {
    v.map(|p| format!("{p:.1}%"))
}

/// One tool block of `statusbar diagnose`.
pub fn format_tool_summary(title: &str, s: &ToolStatus, now: DateTime<Utc>) -> String {
    let det = &s.details;
    let pq = s.primary_quota.as_ref();
    let sq = s.secondary_quota.as_ref();

    let mut p_txt = match pq {
        Some(q) => match q.used_percent {
            Some(u) => format!("{}={u:.1}%", q.label),
            None => format!("{}=--", q.label),
        },
        None => "--".to_string(),
    };
    if let Some(r) = pq.and_then(|q| q.resets_at) {
        p_txt += &format!(" ({})", format_countdown(r, now));
    }
    let s_txt = match sq {
        Some(q) => match q.used_percent {
            Some(u) => format!("{}={u:.1}%", q.label),
            None => q
                .detail_text
                .clone()
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| "--".into()),
        },
        None => "--".into(),
    };
    let ctx_txt = match pct(det.context_used_percent) {
        Some(p) => format!(
            "{p} ({})",
            det.context_tokens_text.as_deref().unwrap_or("--")
        ),
        None => "--".into(),
    };
    let or_dash = |v: &Option<String>| {
        v.clone()
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| "--".into())
    };
    let mut out = vec![
        format!("=== {title} ==="),
        format!(
            "  Connection: {} (source={})",
            s.connection.as_str(),
            s.source_mode
        ),
        format!(
            "  Model: {} | PWD: {} ({})",
            or_dash(&s.active_model),
            or_dash(&det.cwd_name),
            or_dash(&det.git_branch)
        ),
        format!("  5H/Primary: {p_txt} | WK/Secondary: {s_txt}"),
        format!(
            "  Context: {ctx_txt} | Tokens: {}/{}d/{}m",
            format_compact_tokens(det.tokens_session),
            format_compact_tokens(det.tokens_today),
            format_compact_tokens(det.tokens_month)
        ),
    ];
    if let Some(e) = s.error_message.as_deref().filter(|e| !e.is_empty()) {
        out.push(format!("  Note: {e}"));
    }
    out.join("\n")
}

/// Output of `statusbar diagnose-agy`.
pub fn format_agy_summary(
    endpoint: Option<&str>,
    s: &ToolStatus,
    transcript_model: Option<&str>,
    now: DateTime<Utc>,
) -> String {
    let mut out = vec![
        format!("Endpoint: {}", endpoint.unwrap_or("none")),
        format!(
            "Connection: {} (source={})",
            s.connection.as_str(),
            s.source_mode
        ),
        format!(
            "Model: {}",
            s.active_model
                .as_deref()
                .filter(|m| !m.is_empty())
                .or(transcript_model.filter(|m| !m.is_empty()))
                .unwrap_or("--")
        ),
    ];
    match &s.primary_quota {
        Some(q) => out.push(format!(
            "Primary Quota ({}): {} used (reset in {})",
            q.label,
            pct(q.used_percent).unwrap_or_else(|| "--".into()),
            q.resets_at
                .map_or_else(|| "--".into(), |r| format_countdown(r, now))
        )),
        None => out.push("Primary Quota: --".into()),
    }
    if let Some(q) = &s.secondary_quota {
        out.push(format!(
            "Secondary ({}): {} ({})",
            q.label,
            pct(q.used_percent).unwrap_or_else(|| "--".into()),
            q.detail_text
                .as_deref()
                .filter(|d| !d.is_empty())
                .unwrap_or("--")
        ));
    }
    let det = &s.details;
    out.push(format!(
        "Context: {} ({})",
        pct(det.context_used_percent).unwrap_or_else(|| "--".into()),
        det.context_tokens_text
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or("--")
    ));
    out.push(format!(
        "Tokens: session={} | today={} | month={}",
        format_compact_tokens(det.tokens_session),
        format_compact_tokens(det.tokens_today),
        format_compact_tokens(det.tokens_month)
    ));
    if let Some(e) = s.error_message.as_deref().filter(|e| !e.is_empty()) {
        out.push(format!("Error: {e}"));
    }
    out.join("\n")
}

/// `statusbar diagnose`: poll Claude Code, Cursor and Antigravity once.
pub fn run_diagnose_all() {
    use crate::collectors::ToolCollector;
    let mut collectors: Vec<(&str, Box<dyn ToolCollector>)> = vec![
        ("Claude Code", Box::new(ClaudeCodeCollector::default())),
        ("Cursor", Box::new(CursorCollector::default())),
        ("Antigravity", Box::new(AntigravityCollector::default())),
    ];
    for (title, c) in &mut collectors {
        let status = c.poll();
        println!("{}", format_tool_summary(title, &status, Utc::now()));
    }
}

/// `statusbar diagnose-agy`: probe the local Antigravity LS and transcripts.
pub fn run_diagnose_agy() {
    let mut collector = AntigravityCollector::default();
    let now = Utc::now();
    let status = collector.poll_at(now);
    let tr = inspect_antigravity_transcript_usage(None, None, now);
    println!(
        "{}",
        format_agy_summary(
            collector.discovered_endpoint_url().as_deref(),
            &status,
            tr.active_model.as_deref(),
            now
        )
    );
}
