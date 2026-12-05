//! Optional PC telemetry: CPU/RAM via sysinfo plus temperatures and GPU load from a local
//! LibreHardwareMonitor web server. Port of `statusbar.collectors.system_telemetry`.

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use chrono::Utc;
use regex::Regex;
use serde_json::Value;
use sysinfo::{MemoryRefreshKind, Networks, System};

use crate::collectors::gpu::{nvml_reader, GpuRead, GpuSample};
use crate::collectors::network::{is_physical_interface, NetMeter, NET_HISTORY};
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
    gpu: Option<GpuRead>,
    networks: Networks,
    net: NetMeter,
    net_history: VecDeque<u64>,
}

impl Default for SystemTelemetryCollector {
    fn default() -> Self {
        Self::new(DEFAULT_LHM_URL, Box::new(http_lhm_fetch)).with_gpu(nvml_reader())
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
            gpu: None,
            networks: Networks::new_with_refreshed_list(),
            net: NetMeter::default(),
            net_history: VecDeque::new(),
        }
    }

    /// Adds a driver-level GPU source; its values win over LibreHardwareMonitor.
    pub fn with_gpu(mut self, read: GpuRead) -> Self {
        self.gpu = Some(read);
        self
    }

    /// Download/upload rate since the previous poll, updating the history.
    fn poll_network(&mut self) -> Option<(u64, u64)> {
        self.networks.refresh(true);
        let counters: Vec<(String, u64, u64)> = self
            .networks
            .iter()
            .filter(|(name, _)| is_physical_interface(name))
            .map(|(name, data)| {
                (
                    name.clone(),
                    data.total_received(),
                    data.total_transmitted(),
                )
            })
            .collect();
        let rate = self.net.sample(&counters, Instant::now())?;
        if self.net_history.len() == NET_HISTORY {
            self.net_history.pop_front();
        }
        self.net_history.push_back(rate.0);
        Some(rate)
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
        let net = self.poll_network();
        let used = total - self.sys.available_memory().min(total);
        let gpu: GpuSample = self
            .gpu
            .as_mut()
            .and_then(|read| read())
            .unwrap_or_default();
        SystemTelemetry {
            available: true,
            cpu_percent: Some(round1(cpu.clamp(0.0, 100.0))),
            cpu_temp_c: sensors.cpu_temp_c,
            gpu_percent: gpu.percent.or(sensors.gpu_percent),
            gpu_temp_c: gpu.temp_c.or(sensors.gpu_temp_c),
            gpu_mem_used_mib: gpu.mem_used_mib,
            gpu_mem_total_mib: gpu.mem_total_mib,
            ram_used_bytes: Some(used),
            ram_total_bytes: Some(total),
            net_down_bps: net.map(|n| n.0),
            net_up_bps: net.map(|n| n.1),
            net_history: self.net_history.iter().copied().collect(),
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

    fn collector() -> SystemTelemetryCollector {
        SystemTelemetryCollector::new(
            "x",
            Box::new(|_| Some(serde_json::json!({"Text": "GPU Core", "Value": "40.0 %"}))),
        )
    }

    #[test]
    fn gpu_reader_wins_over_lhm_and_fills_memory() {
        let mut c = collector().with_gpu(Box::new(|| {
            Some(GpuSample {
                percent: Some(97.0),
                temp_c: Some(53.0),
                mem_used_mib: Some(14831),
                mem_total_mib: Some(16303),
            })
        }));
        let t = c.poll();
        assert_eq!((t.gpu_percent, t.gpu_temp_c), (Some(97.0), Some(53.0)));
        assert_eq!(
            (t.gpu_mem_used_mib, t.gpu_mem_total_mib),
            (Some(14831), Some(16303))
        );
        assert!(t.ram_used_bytes.unwrap() <= t.ram_total_bytes.unwrap());
    }

    #[test]
    fn failing_gpu_reader_falls_back_to_lhm() {
        let t = collector().with_gpu(Box::new(|| None)).poll();
        assert!(t.available);
        assert_eq!(t.gpu_percent, Some(40.0));
        assert_eq!(t.gpu_mem_total_mib, None);
    }

    #[test]
    fn empty_new_fields_are_not_serialized() {
        let v = serde_json::to_value(SystemTelemetry::default()).unwrap();
        assert!(v.get("gpu_mem_used_mib").is_none() && v.get("ram_total_bytes").is_none());
    }

    #[test]
    fn net_history_is_bounded() {
        let mut c = collector();
        for _ in 0..30 {
            c.poll();
        }
        assert!(c.poll().net_history.len() <= NET_HISTORY);
    }
}
