//! Pure parsers turning Antigravity payloads into (primary, secondary) quota windows.
//! Port of `statusbar.collectors.antigravity_quota`.
//!
//! - Connect RPC `GetUserStatus`: per-model `quotaInfo` + monthly prompt credits.
//! - AGY `statusLine` hook JSON: `quota` buckets classified as hourly, weekly or credits.

use chrono::{DateTime, Duration, Utc};
use serde_json::{Map, Value};

use crate::collectors::local_insights::{is_truthy, json_int};
use crate::models::{clamp_percent, truncate_text, QuotaWindow};

pub fn short_pool_label(model_name: Option<&str>) -> &'static str {
    let low = model_name.unwrap_or("").to_lowercase();
    if low.contains("gemini") || low.contains("orchestrator") {
        "GEM"
    } else if ["claude", "opus", "sonnet", "haiku"]
        .iter()
        .any(|k| low.contains(k))
    {
        "CLD"
    } else if low.contains("gpt") || low.contains("openai") {
        "GPT"
    } else {
        "POOL"
    }
}

fn norm_model_key(value: Option<&str>) -> String {
    value
        .unwrap_or("")
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// Python `parse_iso`: ISO-8601 strings only; naive timestamps are UTC.
pub fn parse_iso(value: Option<&Value>) -> Option<DateTime<Utc>> {
    let s = value?.as_str()?.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(&s.replace(' ', "T")) {
        return Some(dt.with_timezone(&Utc));
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|f| chrono::NaiveDateTime::parse_from_str(s, f).ok())
        .or_else(|| {
            chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
        .map(|n| n.and_utc())
}

fn json_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// `value or {}` for JSON objects.
fn obj_or_empty(v: Option<&Value>) -> &Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    v.filter(|v| is_truthy(v))
        .and_then(Value::as_object)
        .unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

fn window(
    label: &str,
    used: Option<f64>,
    resets: Option<DateTime<Utc>>,
    detail: Option<String>,
) -> QuotaWindow {
    QuotaWindow {
        label: label.to_string(),
        used_percent: used.map(clamp_percent),
        resets_at: resets,
        detail_text: detail,
    }
}

/// `(1 - remaining) * 100` when the fraction is present.
fn used_from_remaining(rem: Option<&Value>) -> Option<f64> {
    rem.filter(|v| !v.is_null())
        .and_then(json_float)
        .map(|r| (1.0 - r) * 100.0)
}

/// Python `extract_rpc_quota` → (primary, secondary, active model label).
pub fn extract_rpc_quota(
    user_data: &Value,
    preferred_model: Option<&str>,
) -> (Option<QuotaWindow>, Option<QuotaWindow>, Option<String>) {
    let status_obj = user_data
        .get("userStatus")
        .filter(|v| is_truthy(v))
        .unwrap_or(user_data);
    let cascade = obj_or_empty(status_obj.get("cascadeModelConfigData"));
    let configs = cascade
        .get("clientModelConfigs")
        .filter(|v| is_truthy(v))
        .or_else(|| status_obj.get("modelConfigs").filter(|v| is_truthy(v)));
    let dict_configs: Vec<&Map<String, Value>> = configs
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default();

    let model_of = |cfg: &Map<String, Value>| {
        obj_or_empty(cfg.get("modelOrAlias"))
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string)
    };

    let mut primary = None;
    let mut active_model = None;
    if !dict_configs.is_empty() {
        let pref_key = norm_model_key(preferred_model);
        let mut chosen = None;
        if !pref_key.is_empty() {
            chosen = dict_configs.iter().copied().find(|cfg| {
                let lbl_key = norm_model_key(cfg.get("label").and_then(Value::as_str));
                let id_key = norm_model_key(model_of(cfg).as_deref());
                pref_key.contains(&lbl_key) || lbl_key.contains(&pref_key) || pref_key == id_key
            });
        }
        if chosen.is_none() {
            chosen = dict_configs.iter().copied().find(|cfg| {
                obj_or_empty(cfg.get("quotaInfo"))
                    .get("remainingFraction")
                    .filter(|v| !v.is_null())
                    .and_then(json_float)
                    .is_some_and(|r| r < 0.9999)
            });
        }
        let chosen = chosen.unwrap_or(dict_configs[0]);

        let label = chosen
            .get("label")
            .filter(|v| is_truthy(v))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| model_of(chosen));
        active_model = truncate_text(label.as_deref(), 28);
        let qinfo = obj_or_empty(chosen.get("quotaInfo"));
        primary = Some(window(
            short_pool_label(active_model.as_deref().or(preferred_model)),
            used_from_remaining(qinfo.get("remainingFraction")),
            parse_iso(qinfo.get("resetTime")),
            None,
        ));
    }

    let plan = obj_or_empty(status_obj.get("planStatus"));
    let avail = plan.get("availablePromptCredits").filter(|v| !v.is_null());
    let monthly = obj_or_empty(plan.get("planInfo"))
        .get("monthlyPromptCredits")
        .filter(|v| is_truthy(v));
    let mut secondary = None;
    if let (Some(avail), Some(monthly)) = (avail, monthly) {
        let avail_i = json_int(avail).unwrap_or(0);
        let monthly_i = json_int(monthly).unwrap_or(0);
        let monthly_f = json_float(monthly).unwrap_or(0.0);
        let used = (monthly_i - avail_i).max(0);
        secondary = Some(window(
            "CRD",
            Some(used as f64 / monthly_f * 100.0),
            None,
            truncate_text(Some(&format!("{avail_i} left")), 32),
        ));
    } else if primary.is_none() {
        primary = Some(window(
            "POOL",
            Some(0.0),
            None,
            Some("Connected".to_string()),
        ));
    }
    (primary, secondary, active_model)
}

/// Python `detect_running`: any conversation in a running/cancelling state.
pub fn detect_running(conv_data: &Value) -> bool {
    conv_data
        .get("conversations")
        .and_then(Value::as_array)
        .is_some_and(|convs| {
            convs.iter().filter(|c| c.is_object()).any(|c| {
                matches!(
                    obj_or_empty(c.get("state"))
                        .get("runState")
                        .and_then(Value::as_str),
                    Some("RUN_STATE_RUNNING" | "RUN_STATE_CANCELLING")
                )
            })
        })
}

type Bucket<'a> = (&'a String, &'a Map<String, Value>);

/// Python `_pick`: prefer buckets of the active model family, then the first one with
/// the smallest remaining fraction (Python `min` keeps the first of equal items).
fn pick_bucket<'a>(items: &[Bucket<'a>], family: Option<&str>) -> Option<Bucket<'a>> {
    let mut pool: Vec<Bucket<'a>> = items.to_vec();
    if let Some(fam) = family {
        let matches: Vec<Bucket<'a>> = pool
            .iter()
            .copied()
            .filter(|(k, _)| k.to_lowercase().contains(fam))
            .collect();
        if !matches.is_empty() {
            pool = matches;
        }
    }
    let rem = |e: &Map<String, Value>| {
        e.get("remaining_fraction")
            .filter(|v| !v.is_null())
            .and_then(json_float)
            .unwrap_or(1.0)
    };
    let mut best: Option<Bucket<'a>> = None;
    for item in pool {
        if best.is_none_or(|b| rem(item.1) < rem(b.1)) {
            best = Some(item);
        }
    }
    best
}

/// Python `extract_statusline_quotas`: (hourly primary, weekly or credits secondary).
pub fn extract_statusline_quotas(
    raw: &Value,
    active_model: Option<&str>,
    now: DateTime<Utc>,
) -> (Option<QuotaWindow>, Option<QuotaWindow>) {
    let Some(quota_map) = raw.get("quota").and_then(Value::as_object) else {
        return (None, None);
    };
    let mut entries: Vec<(&String, &Map<String, Value>)> = quota_map
        .iter()
        .filter_map(|(k, v)| v.as_object().map(|o| (k, o)))
        .collect();
    if entries.is_empty() {
        return (None, None);
    }
    let enabled: Vec<_> = entries
        .iter()
        .copied()
        .filter(|(_, v)| !v.get("disabled").is_some_and(is_truthy))
        .collect();
    if !enabled.is_empty() {
        entries = enabled;
    }

    let (mut hourly, mut weekly, mut credits) = (Vec::new(), Vec::new(), Vec::new());
    for (key, entry) in entries {
        let kl = key.to_lowercase();
        let reset_secs = entry
            .get("reset_in_seconds")
            .filter(|v| v.is_number())
            .and_then(Value::as_f64);
        let has = |k: &str| entry.get(k).is_some_and(|v| !v.is_null());
        if kl.contains("credit") || (has("remaining_amount") && !has("remaining_fraction")) {
            credits.push((key, entry));
        } else if kl.contains("week")
            || kl.contains("7d")
            || reset_secs.is_some_and(|s| s > 86400.0)
        {
            weekly.push((key, entry));
        } else {
            hourly.push((key, entry));
        }
    }

    let ml = active_model.unwrap_or("").to_lowercase();
    let family = ["gemini", "claude", "gpt"]
        .into_iter()
        .find(|f| ml.contains(f));

    let reset_dt = |e: &Map<String, Value>| {
        parse_iso(e.get("reset_time")).or_else(|| {
            e.get("reset_in_seconds")
                .filter(|v| v.is_number())
                .and_then(Value::as_f64)
                .filter(|s| *s >= 0.0)
                .map(|s| now + Duration::seconds(s.trunc() as i64))
        })
    };

    let primary = pick_bucket(&hourly, family).map(|(key, entry)| {
        let kl = key.to_lowercase();
        let hint = if ["gemini", "claude", "gpt"].iter().any(|x| kl.contains(x)) {
            Some(key.as_str())
        } else {
            active_model
        };
        window(
            short_pool_label(hint),
            used_from_remaining(entry.get("remaining_fraction")),
            reset_dt(entry),
            None,
        )
    });

    let secondary = if let Some((_, entry)) = pick_bucket(&weekly, family) {
        Some(window(
            "7d",
            used_from_remaining(entry.get("remaining_fraction")),
            reset_dt(entry),
            None,
        ))
    } else if let Some((_, entry)) = credits.first() {
        let amount = entry.get("remaining_amount").filter(|v| !v.is_null());
        let detail = amount.and_then(json_int).map(|a| format!("{a} left"));
        Some(window(
            "CRD",
            used_from_remaining(entry.get("remaining_fraction")),
            None,
            truncate_text(detail.as_deref(), 32),
        ))
    } else {
        None
    };
    (primary, secondary)
}
