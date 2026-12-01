//! Optional PC telemetry: CPU/RAM via sysinfo plus temperatures and GPU load from a local
//! LibreHardwareMonitor web server. Port of `statusbar.collectors.system_telemetry`.

use std::sync::OnceLock;
use std::time::Duration;

use chrono::Utc;
use regex::Regex;
use serde_json::Value;
use sysinfo::{MemoryRefreshKind, System};

use crate::models::SystemTelemetry;

pub const DEFAULT_LHM_URL: &str = "http://127.0.0.1:8085/data.json";

/// Python `round(x, 1)`: correctly rounded on the exact binary value.
fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().unwrap_or(x)
}

pub fn parse_celsius(raw: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)(-?\d+(?:\.\d+)?)\s*°?\s*C").expect("regex"));
    re.captures(raw)?[1].parse().ok().map(round1)
}

pub fn parse_percent(raw: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(\d+(?:\.\d+)?)\s*%").expect("regex"));
    re.captures(raw)?[1]
        .parse::<f64>()
        .ok()
        .map(|v| round1(v).clamp(0.0, 100.0))
}

/// Sensors found in a LibreHardwareMonitor `data.json` tree.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct LhmSensors {
    pub cpu_temp_c: Option<f64>,
    pub gpu_temp_c: Option<f64>,
    pub gpu_percent: Option<f64>,
}

/// Python `_walk_lhm_tree`: depth-first, the context is the lowercased path of `Text`s.
pub fn walk_lhm_tree(node: &Value, found: &mut LhmSensors, context: &str) {
    let text = match node.get("Text") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if crate::collectors::local_insights::is_truthy(v) => v.to_string(),
        _ => String::new(),
    };
    // LHM names AMD/Intel CPUs by model ("AMD Ryzen 9 7950X"), so "cpu" may be missing
    // from the label; the icon URL, sensor id and model family give it away.
    let hints: Vec<&str> = ["ImageURL", "HardwareId", "SensorId", "Type"]
        .iter()
        .filter_map(|k| node.get(*k).and_then(Value::as_str))
        .collect();
    let ctx = format!("{context} {text} {}", hints.join(" "))
        .trim()
        .to_lowercase();

    if let Some(val) = node.get("Value").and_then(Value::as_str) {
        if ctx.contains("temperature") || val.to_lowercase().contains("°c") {
            if let Some(temp) = parse_celsius(val) {
                let cpu_pref = ctx.contains("package") || ctx.contains("tctl");
                let is_gpu =
                    ctx.contains("gpu") || ctx.contains("nvidia") || ctx.contains("radeon");
                let is_cpu = ["cpu", "ryzen", "threadripper", "epyc", "xeon", "athlon"]
                    .iter()
                    .any(|h| ctx.contains(h));
                if is_cpu && (cpu_pref || found.cpu_temp_c.is_none()) {
                    found.cpu_temp_c = Some(temp);
                } else if is_gpu
                    && (ctx.contains("core")
                        || ctx.contains("hotspot")
                        || found.gpu_temp_c.is_none())
                {
                    found.gpu_temp_c = Some(temp);
                }
            }
        } else if (ctx.contains("load") || val.contains('%'))
            && (ctx.contains("gpu core") || ctx.contains("d3d 3d"))
        {
            if let Some(pct) = parse_percent(val) {
                if found.gpu_percent.is_none() {
                    found.gpu_percent = Some(pct);
                }
            }
        }
    }

    if let Some(children) = node.get("Children").and_then(Value::as_array) {
        for child in children.iter().filter(|c| c.is_object()) {
            walk_lhm_tree(child, found, &ctx);
        }
    }
}

/// Fetches the LHM tree (`None` when the server is absent or answers badly).
pub type LhmFetch = Box<dyn Fn(&str) -> Option<Value> + Send + Sync>;

fn http_lhm_fetch(url: &str) -> Option<Value> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(250))
        .no_proxy()
        .build()
        .ok()?;
    let resp = client.get(url).send().ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    resp.json().ok()
}

pub struct SystemTelemetryCollector {
    lhm_url: String,
    fetch: LhmFetch,
    sys: System,
}

impl Default for SystemTelemetryCollector {
    fn default() -> Self {
        Self::new(DEFAULT_LHM_URL, Box::new(http_lhm_fetch))
    }
}

impl SystemTelemetryCollector {
    pub fn new(lhm_url: &str, fetch: LhmFetch) -> Self {
        let mut sys = System::new();
        // Prime the CPU usage baseline (like psutil.cpu_percent(interval=None)).
        sys.refresh_cpu_usage();
        Self {
            lhm_url: lhm_url.to_string(),
            fetch,
            sys,
        }
    }

    /// Collect host metrics, degrading gracefully when sensors are absent.
    pub fn poll(&mut self) -> SystemTelemetry {
        let now = Utc::now();
        self.sys.refresh_cpu_usage();
        self.sys
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        let total = self.sys.total_memory();
        if total == 0 {
            return SystemTelemetry {
                available: false,
                last_updated: Some(now),
                ..Default::default()
            };
        }
        let cpu = f64::from(self.sys.global_cpu_usage());
        // psutil: (total - available) / total
        let ram = (total - self.sys.available_memory().min(total)) as f64 / total as f64 * 100.0;

        let mut sensors = LhmSensors::default();
        if let Some(tree) = (self.fetch)(&self.lhm_url).filter(Value::is_object) {
            walk_lhm_tree(&tree, &mut sensors, "");
        }
        SystemTelemetry {
            available: true,
            cpu_percent: Some(round1(cpu.clamp(0.0, 100.0))),
            cpu_temp_c: sensors.cpu_temp_c,
            gpu_percent: sensors.gpu_percent,
            gpu_temp_c: sensors.gpu_temp_c,
            ram_percent: Some(round1(ram.clamp(0.0, 100.0))),
            last_updated: Some(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_reads_host_and_lhm() {
        let mut c = SystemTelemetryCollector::new(
            "x",
            Box::new(|_| {
                Some(serde_json::json!({"Text": "Sensor", "Children": [
                    {"Text": "AMD Ryzen CPU", "Children": [
                        {"Text": "Temperatures", "Children": [
                            {"Text": "Core (Tctl/Tdie)", "Value": "61.4 °C"}]}]}]}))
            }),
        );
        let t = c.poll();
        assert!(t.available);
        assert_eq!(t.cpu_temp_c, Some(61.4));
        assert!(t.ram_percent.is_some_and(|r| r > 0.0 && r <= 100.0));
    }
}
