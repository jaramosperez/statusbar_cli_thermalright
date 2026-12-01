//! Antigravity Language Server discovery and Connect RPC access (localhost only).
//! Port of `statusbar.collectors.antigravity_ls`.
//!
//! The LS listens on a random localhost port and requires a per-process CSRF token.
//! Candidates come from the AGY daemon state files and the running `language_server`
//! process; every address is validated to be `127.0.0.1`/`localhost` before a token is
//! ever sent to it.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};

pub const GET_USER_STATUS: &str = "/exa.language_server_pb.LanguageServerService/GetUserStatus";
pub const LIST_CONVERSATIONS: &str = "/product.v1.ConversationService/ListConversations";

fn localhost_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:(https?)://)?(127\.0\.0\.1|localhost):(\d{1,5})/?$").expect("regex")
    })
}

/// Canonical `http(s)://host:port` if `addr` strictly targets localhost, else `None`.
pub fn normalize_base_url(addr: &str) -> Option<String> {
    let caps = localhost_re().captures(addr.trim())?;
    let port: u32 = caps[3].parse().ok()?;
    if !(1..=65535).contains(&port) {
        return None;
    }
    let scheme = caps
        .get(1)
        .map_or("http".to_string(), |m| m.as_str().to_lowercase());
    Some(format!("{scheme}://{}:{port}", caps[2].to_lowercase()))
}

pub fn is_localhost_address(addr: &str) -> bool {
    normalize_base_url(addr).is_some()
}

/// Connect RPC headers (Python `rpc_headers`).
pub fn rpc_headers(csrf: &str) -> [(&'static str, String); 4] {
    [
        ("Content-Type", "application/json".to_string()),
        ("Connect-Protocol-Version", "1".to_string()),
        ("x-antigravity-csrf-token", csrf.to_string()),
        ("x-codeium-csrf-token", csrf.to_string()),
    ]
}

/// Error text of a non-2xx response, formatted like httpx's `HTTPStatusError` (the
/// Python collector shows `str(exc)` truncated to 80 characters).
pub fn http_status_message(code: u16, url: &str) -> String {
    let kind = match code {
        100..=199 => "Informational response",
        300..=399 => "Redirect response",
        400..=499 => "Client error",
        _ => "Server error",
    };
    let reason = reqwest::StatusCode::from_u16(code)
        .ok()
        .and_then(|s| s.canonical_reason())
        .unwrap_or("");
    format!(
        "{kind} '{code} {reason}' for url '{url}'\nFor more information check: \
         https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/{code}"
    )
}

/// POST a Connect RPC call to a localhost LS. Proxies are bypassed (Python
/// `trust_env=False`) and the LS's self-signed certificate is accepted on https.
pub fn post_rpc(
    base_url: &str,
    path: &str,
    csrf: &str,
    body: &Value,
    timeout: Duration,
) -> Result<Value, String> {
    if normalize_base_url(base_url).is_none() {
        return Err("refusing to send the CSRF token to a non-localhost address".into());
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .no_proxy()
        .danger_accept_invalid_certs(base_url.starts_with("https://"))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("{base_url}{path}");
    let mut req = client.post(&url).json(body);
    for (k, v) in rpc_headers(csrf) {
        req = req.header(k, v);
    }
    let resp = req.send().map_err(|e| e.to_string())?;
    let code = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(http_status_message(code, &url));
    }
    resp.json::<Value>().map_err(|e| e.to_string())
}

/// Probe a candidate LS URL with GetUserStatus (400 ms, like Python).
pub fn probe_ls_endpoint(base_url: &str, csrf: &str) -> bool {
    post_rpc(
        base_url,
        GET_USER_STATUS,
        csrf,
        &json!({}),
        Duration::from_millis(400),
    )
    .is_ok_and(|v| v.get("userStatus").is_some() && v.is_object())
}

fn push_unique<T: PartialEq>(items: &mut Vec<T>, v: T) {
    if !items.contains(&v) {
        items.push(v);
    }
}

/// (port, csrf) hints from `~/.gemini/antigravity-cli/daemon/*.json`.
pub fn discover_daemon_candidates(home: Option<&Path>) -> Vec<(u16, String)> {
    let Some(base) = home.map(Path::to_path_buf).or_else(dirs::home_dir) else {
        return Vec::new();
    };
    let daemon_dir = base.join(".gemini").join("antigravity-cli").join("daemon");
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&daemon_dir) else {
        return out;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !path.is_file() || !is_json {
            continue;
        }
        let Some(data) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(Value::is_object)
        else {
            continue;
        };
        let csrf = ["csrfToken", "csrf_token"].iter().find_map(|k| {
            data.get(*k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        });
        let Some(csrf) = csrf.map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        for key in ["httpPort", "httpsPort", "port", "lsPort", "serverPort"] {
            if let Some(port) = data
                .get(key)
                .and_then(Value::as_u64)
                .filter(|p| (1..=65535).contains(p))
            {
                push_unique(&mut out, (port as u16, csrf.to_string()));
            }
        }
    }
    out
}

/// CSRF tokens and ports named on an LS command line.
pub fn parse_ls_cmdline(cmdline: &str) -> (Vec<String>, Vec<u16>) {
    static TOKEN_RES: OnceLock<[Regex; 2]> = OnceLock::new();
    static PORT_RES: OnceLock<[Regex; 2]> = OnceLock::new();
    let token_res = TOKEN_RES.get_or_init(|| {
        [
            Regex::new(r"--csrf_token[=\s]+(\S+)").expect("regex"),
            Regex::new(r"--extension_server_csrf_token[=\s]+(\S+)").expect("regex"),
        ]
    });
    let port_res = PORT_RES.get_or_init(|| {
        [
            Regex::new(r"--(?:lsp_port|server_port|port)[=\s]+(\d+)").expect("regex"),
            Regex::new(r"--extension_server_port[=\s]+(\d+)").expect("regex"),
        ]
    });
    let mut tokens = Vec::new();
    for re in token_res {
        for c in re.captures_iter(cmdline) {
            let tok = c[1].trim_matches(|ch| ch == '"' || ch == '\'');
            if !tok.is_empty() {
                push_unique(&mut tokens, tok.to_string());
            }
        }
    }
    let mut ports = Vec::new();
    for re in port_res {
        for c in re.captures_iter(cmdline) {
            if let Some(p) = c[1].parse::<u32>().ok().filter(|p| (1..=65535).contains(p)) {
                push_unique(&mut ports, p as u16);
            }
        }
    }
    (tokens, ports)
}

/// Localhost/any-address TCP ports a process is listening on.
fn listening_ports(pid: u32) -> Vec<u16> {
    use netstat2::{
        get_sockets_info, AddressFamilyFlags, ProtocolFlags, ProtocolSocketInfo, TcpState,
    };
    let af = AddressFamilyFlags::IPV4 | AddressFamilyFlags::IPV6;
    let Ok(sockets) = get_sockets_info(af, ProtocolFlags::TCP) else {
        return Vec::new();
    };
    let mut ports = Vec::new();
    for s in sockets {
        if !s.associated_pids.contains(&pid) {
            continue;
        }
        if let ProtocolSocketInfo::Tcp(tcp) = s.protocol_socket_info {
            let ip = tcp.local_addr;
            let local_or_any = ip.is_loopback() || ip.is_unspecified();
            if tcp.state == TcpState::Listen && local_or_any {
                push_unique(&mut ports, tcp.local_port);
            }
        }
    }
    ports
}

/// Find a running Antigravity Language Server: env override, daemon files, then the
/// `language_server` process command line and listening ports. Returns (base URL, csrf).
pub fn discover_antigravity_ls(home: Option<&Path>) -> Option<(String, String)> {
    if let (Ok(addr), Ok(csrf)) = (
        std::env::var("ANTIGRAVITY_LS_ADDRESS"),
        std::env::var("ANTIGRAVITY_CSRF_TOKEN"),
    ) {
        if !addr.is_empty() && !csrf.is_empty() {
            if let Some(norm) = normalize_base_url(&addr) {
                return Some((norm, csrf.trim().to_string()));
            }
        }
    }

    for (port, csrf) in discover_daemon_candidates(home) {
        for scheme in ["http", "https"] {
            let url = format!("{scheme}://127.0.0.1:{port}");
            if probe_ls_endpoint(&url, &csrf) {
                return Some((url, csrf));
            }
        }
    }

    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    for (pid, proc_) in sys.processes() {
        let name = proc_.name().to_string_lossy().to_lowercase();
        if !["language_server", "antigravity", "agy"]
            .iter()
            .any(|k| name.contains(k))
        {
            continue;
        }
        let cmdline = proc_
            .cmd()
            .iter()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        let (tokens, cmd_ports) = parse_ls_cmdline(&cmdline);
        if tokens.is_empty() {
            continue;
        }
        let mut ports = listening_ports(pid.as_u32());
        for p in cmd_ports {
            push_unique(&mut ports, p);
        }
        for csrf in &tokens {
            for port in &ports {
                for scheme in ["http", "https"] {
                    let url = format!("{scheme}://127.0.0.1:{port}");
                    if probe_ls_endpoint(&url, csrf) {
                        return Some((url, csrf.clone()));
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_localhost_addresses_are_accepted() {
        for (addr, want) in [
            ("127.0.0.1:52011", Some("http://127.0.0.1:52011")),
            ("  HTTPS://LocalHost:443/ ", Some("https://localhost:443")),
            ("http://localhost:0", None),
            ("http://localhost:70000", None),
            ("http://evil.com:80", None),
            ("http://127.0.0.1.evil.com:80", None),
            ("http://127.0.0.1:80/path", None),
            ("ftp://127.0.0.1:21", None),
        ] {
            assert_eq!(normalize_base_url(addr).as_deref(), want, "{addr}");
        }
    }

    #[test]
    fn cmdline_tokens_and_ports_are_extracted() {
        let (tokens, ports) = parse_ls_cmdline(
            "language_server.exe --csrf_token=\"abc\" --extension_server_csrf_token def \
             --server_port 4321 --extension_server_port=99999 --lsp_port=4321",
        );
        assert_eq!(tokens, ["abc", "def"]);
        assert_eq!(ports, [4321]);
    }
}
