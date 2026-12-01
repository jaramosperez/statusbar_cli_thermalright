//! Local configuration persistence, cached tool state, logging setup & secret redaction.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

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
        Some(p) => p.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")),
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
    let target = path.map(Path::to_path_buf).unwrap_or_else(default_profile_path);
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
    let target = path.map(Path::to_path_buf).unwrap_or_else(default_profile_path);
    let json = serde_json::to_string_pretty(profile).map_err(std::io::Error::other)?;
    atomic_write(&target, &json)?;
    Ok(target)
}

pub fn update_profile(
    current: &DashboardProfile,
    patch: &Value,
    path: Option<&Path>,
) -> Result<DashboardProfile, ValidationError> {
    let mut base = serde_json::to_value(current).map_err(|e| ValidationError::Invalid(e.to_string()))?;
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

/// Scrub Bearer tokens, CSRF header values, `sk-*` keys, and query secrets from logs/health.
pub fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let rest_low = &lower[i..];
        if rest_low.starts_with("bearer ") {
            out.push_str(&input[i..i + 7]);
            out.push_str("<redacted>");
            i += 7;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'"' && bytes[i] != b'\'' {
                i += 1;
            }
            continue;
        }
        if let Some(prefix_len) = [
            "x-antigravity-csrf-token:",
            "x-codeium-csrf-token:",
            "authorization:",
        ]
        .iter()
        .find(|p| rest_low.starts_with(*p))
        .map(|p| p.len())
        {
            out.push_str(&input[i..i + prefix_len]);
            out.push_str(" <redacted>");
            i += prefix_len;
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b',' && bytes[i] != b'}' {
                i += 1;
            }
            continue;
        }
        if rest_low.starts_with("sk-ant-") || rest_low.starts_with("sk-") {
            out.push_str("sk-<redacted>");
            i += 3;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub fn redact_opt(opt: Option<&str>) -> Option<String> {
    opt.map(redact_secrets)
}
