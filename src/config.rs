//! Local configuration persistence, cached tool state, logging setup & secret redaction.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use serde_json::Value;

use crate::models::{
    ActivityState, ConnectionState, DashboardProfile, ToolId, ToolStatus, ValidationError,
};

pub fn default_profile_path() -> PathBuf {
    if let Some(dir) = dirs::config_dir() {
        return dir.join("statusbar").join("profile.json");
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("statusbar")
        .join("profile.json")
}

pub fn default_state_cache_path(profile_path: Option<&Path>) -> PathBuf {
    let base = match profile_path {
        Some(p) => p
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
        None => default_profile_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    base.join("state_cache.json")
}

pub fn default_log_dir() -> PathBuf {
    if let Some(dir) = dirs::data_local_dir() {
        return dir.join("statusbar").join("logs");
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("share")
        .join("statusbar")
        .join("logs")
}

pub fn atomic_write(target: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension("json.tmp");
    fs::write(&tmp, content)?;
    if target.exists() {
        let _ = fs::remove_file(target);
    }
    fs::rename(&tmp, target)
}

pub fn load_profile(path: Option<&Path>) -> DashboardProfile {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_profile_path);
    let Ok(raw) = fs::read_to_string(&target) else {
        return DashboardProfile::default();
    };
    match serde_json::from_str::<DashboardProfile>(&raw) {
        Ok(mut p) => {
            if p.validate().is_ok() {
                p
            } else {
                DashboardProfile::default()
            }
        }
        Err(_) => DashboardProfile::default(),
    }
}

pub fn save_profile(profile: &DashboardProfile, path: Option<&Path>) -> std::io::Result<PathBuf> {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_profile_path);
    let json = serde_json::to_string_pretty(profile).map_err(std::io::Error::other)?;
    atomic_write(&target, &json)?;
    Ok(target)
}

pub fn update_profile(
    current: &DashboardProfile,
    patch: &Value,
    path: Option<&Path>,
) -> Result<DashboardProfile, ValidationError> {
    let mut base =
        serde_json::to_value(current).map_err(|e| ValidationError::Invalid(e.to_string()))?;
    let patch_obj = patch
        .as_object()
        .ok_or_else(|| ValidationError::Invalid("Patch must be a JSON object".to_string()))?;
    let base_obj = base
        .as_object_mut()
        .ok_or_else(|| ValidationError::Invalid("Profile must serialize to object".to_string()))?;
    for (k, v) in patch_obj {
        base_obj.insert(k.clone(), v.clone());
    }
    let mut updated: DashboardProfile =
        serde_json::from_value(base).map_err(|e| ValidationError::Invalid(e.to_string()))?;
    updated.validate()?;
    save_profile(&updated, path).map_err(|e| ValidationError::Invalid(e.to_string()))?;
    Ok(updated)
}

fn sanitize_for_cache(mut status: ToolStatus, force_stale: bool) -> ToolStatus {
    if force_stale && status.connection == ConnectionState::Online {
        status.connection = ConnectionState::Stale;
    }
    status.activity = ActivityState::Idle;
    status.activity_since = None;
    status.details.current_action = None;
    status
}

pub fn load_cached_tools(path: Option<&Path>) -> BTreeMap<ToolId, ToolStatus> {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_state_cache_path(None));
    let Ok(raw) = fs::read_to_string(&target) else {
        return BTreeMap::new();
    };
    let Ok(map) = serde_json::from_str::<BTreeMap<ToolId, ToolStatus>>(&raw) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter(|(_, s)| s.source_mode != "simulated")
        .map(|(tid, s)| (tid, sanitize_for_cache(s.normalize(), true)))
        .collect()
}

pub fn save_cached_tools(
    tools: &BTreeMap<ToolId, ToolStatus>,
    path: Option<&Path>,
) -> std::io::Result<PathBuf> {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_state_cache_path(None));
    let mut payload = BTreeMap::new();
    for (tid, status) in tools {
        if status.source_mode == "simulated" {
            continue;
        }
        let has_useful = status.primary_quota.is_some()
            || status.secondary_quota.is_some()
            || status.active_model.is_some()
            || status.details.context_used_percent.is_some();
        if !has_useful {
            continue;
        }
        payload.insert(*tid, sanitize_for_cache(status.clone(), false));
    }
    let json = serde_json::to_string_pretty(&payload).map_err(std::io::Error::other)?;
    atomic_write(&target, &json)?;
    Ok(target)
}

/// Secret patterns, kept identical to the Python `statusbar.logging_setup._REDACTIONS`
/// (tests/python_compat.rs checks both produce the same output).
static REDACTIONS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        // Authorization headers: "Bearer <token>" / "Basic <token>"
        (r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{8,}", "${1} ***"),
        // key=value / key: value pairs for common secret names
        (
            r#"(?i)\b([a-z_-]*(?:token|secret|password|passwd|api[_-]?key|csrf|session|cookie)[a-z_-]*)(\s*[=:]\s*)("?)[^\s&"',;]{4,}"#,
            "${1}${2}${3}***",
        ),
        // JWTs
        (r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}", "***"),
        // Vendor-prefixed keys (sk-..., sk-ant-..., ghp_..., etc.)
        (r"\b(?:sk|pk|rk|ghp|gho|ghs|xox[abp])[-_][A-Za-z0-9_-]{12,}", "***"),
    ]
    .into_iter()
    .map(|(pattern, repl)| (Regex::new(pattern).expect("valid redaction regex"), repl))
    .collect()
});

/// Mask bearer tokens, key=value secrets, JWTs and vendor API keys in free text.
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_string();
    for (re, repl) in REDACTIONS.iter() {
        out = re.replace_all(&out, *repl).into_owned();
    }
    out
}

pub fn redact_opt(opt: Option<&str>) -> Option<String> {
    opt.map(redact_secrets)
}
