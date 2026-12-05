//! Network throughput of the physical adapters.

use std::collections::HashMap;
use std::time::Instant;

/// Download samples kept for the dashboard graph.
pub const NET_HISTORY: usize = 24;

/// Adapters that would double count or are not real traffic.
const VIRTUAL_HINTS: [&str; 16] = [
    "loopback",
    "vethernet",
    "virtual",
    "vmware",
    "virtualbox",
    "hyper-v",
    "bluetooth",
    "tailscale",
    "zerotier",
    "wintun",
    "vpn",
    "tap-",
    "isatap",
    "teredo",
    "filter",
    "-0000",
];

pub fn is_physical_interface(name: &str) -> bool {
    let lower = name.to_lowercase();
    !VIRTUAL_HINTS.iter().any(|hint| lower.contains(hint))
}

/// Turns cumulative per-adapter counters into bytes per second.
#[derive(Debug, Default)]
pub struct NetMeter {
    previous: HashMap<String, (u64, u64)>,
    at: Option<Instant>,
}

impl NetMeter {
    /// `counters` is `(name, total_received, total_sent)`; the result is `(down, up)`.
    pub fn sample(&mut self, counters: &[(String, u64, u64)], at: Instant) -> Option<(u64, u64)> {
        let (mut down, mut up) = (0u64, 0u64);
        for (name, received, sent) in counters {
            if let Some((r, s)) = self.previous.get(name) {
                down = down.saturating_add(received.saturating_sub(*r));
                up = up.saturating_add(sent.saturating_sub(*s));
            }
        }
        self.previous = counters
            .iter()
            .map(|(name, r, s)| (name.clone(), (*r, *s)))
            .collect();
        let elapsed = at.duration_since(self.at.replace(at)?).as_secs_f64();
        (elapsed > 0.0).then(|| {
            (
                (down as f64 / elapsed).round() as u64,
                (up as f64 / elapsed).round() as u64,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn only_physical_interfaces_count() {
        for n in ["Wi-Fi", "Ethernet", "Wi-Fi 5"] {
            assert!(is_physical_interface(n), "{n}");
        }
        for n in [
            "Loopback Pseudo-Interface 1",
            "vEthernet (WSL (Hyper-V firewall))",
            "Conexión de red Bluetooth",
            "Ethernet-WFP Native MAC Layer LightWeight Filter-0000",
        ] {
            assert!(!is_physical_interface(n), "{n}");
        }
    }

    #[test]
    fn rates_never_spike() {
        let mut m = NetMeter::default();
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let c = |n: &str, r, s| (n.to_string(), r, s);
        assert_eq!(m.sample(&[c("a", 1000, 100)], at(0)), None);
        assert_eq!(m.sample(&[c("a", 3000, 300)], at(2)), Some((1000, 100)));
        // a new interface with a big total adds nothing on its first sample
        assert_eq!(
            m.sample(&[c("a", 3000, 300), c("b", 9_000_000, 9)], at(4)),
            Some((0, 0))
        );
        // counter reset
        assert_eq!(
            m.sample(&[c("a", 10, 1), c("b", 9_000_000, 9)], at(6)),
            Some((0, 0))
        );
    }
}
