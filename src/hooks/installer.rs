//! Idempotent hook installer/uninstaller for Claude Code, Cursor and Antigravity.
//! Port of `statusbar.hooks.installer`.
//!
//! Hooks run `"<statusbar.exe>" hook <tool> --event <name>`. Entries written by the
//! Python implementation (`python -m statusbar.hooks.<tool>_hook ...`) are recognized as
//! ours too: installing replaces them with the binary's command, uninstalling removes them.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

const PY_MARKER: &str = "statusbar.hooks.";
const AGY_HOOK_KEY: &str = "statusbar-monitor";

/// True for a hook command installed by statusbar (Python module or Rust binary).
pub fn is_statusbar_command(cmd: &str) -> bool {
    if cmd.contains(PY_MARKER) {
        return true;
    }
    // `<exe> hook <tool> --event <name>`, whatever the executable is named.
    ["claude", "cursor", "agy"]
        .iter()
        .any(|t| cmd.contains(&format!(" hook {t} --event ")))
}

fn command_of(v: &Value) -> String {
    match v.get("command") {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// `"<exe>" hook <tool> --event <event>`.
pub fn hook_command(exe: &Path, tool: &str, event: &str) -> String {
    // Always quoted, like the Python installer: on Windows Claude Code runs hooks
    // through Git Bash, which strips the backslashes of an unquoted `C:\...` path.
    format!("\"{}\" hook {tool} --event {event}", exe.to_string_lossy())
}

/// Current executable, used as the hook command target.
pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("statusbar"))
}

fn load_json(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

/// Write pretty JSON, keeping a one-time `.bak` of the original file.
fn backup_and_write(path: &Path, data: &Map<String, Value>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.is_file() {
        let mut bak = path.as_os_str().to_owned();
        bak.push(".bak");
        let bak = PathBuf::from(bak);
        if !bak.exists() {
            std::fs::copy(path, &bak)?;
        }
    }
    let text = serde_json::to_string_pretty(data).map_err(std::io::Error::other)?;
    std::fs::write(path, text + "\n")
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn hooks_obj(data: &mut Map<String, Value>) -> &mut Map<String, Value> {
    if !data.get("hooks").is_some_and(Value::is_object) {
        data.insert("hooks".into(), json!({}));
    }
    data.get_mut("hooks")
        .and_then(Value::as_object_mut)
        .expect("hooks is an object")
}

/// Claude entries look like `{"matcher": "", "hooks": [{"type": "command", "command": ..}]}`.
fn claude_entry_is_ours(e: &Value) -> bool {
    e.get("hooks").and_then(Value::as_array).is_some_and(|hs| {
        hs.iter()
            .any(|h| h.is_object() && is_statusbar_command(&command_of(h)))
    })
}

fn cursor_entry_is_ours(e: &Value) -> bool {
    e.is_object() && is_statusbar_command(&command_of(e))
}

fn statusline_is_ours(sl: Option<&Value>) -> bool {
    sl.is_some_and(|s| s.is_object() && is_statusbar_command(&command_of(s)))
}

/// Register the Claude Code statusLine and thinking hooks in `~/.claude/settings.json`.
/// A statusLine configured by the user is left alone.
pub fn install_claude_hooks(settings: Option<&Path>, exe: &Path) -> std::io::Result<PathBuf> {
    let target = settings.map_or_else(|| home().join(".claude/settings.json"), Path::to_path_buf);
    let mut data = load_json(&target);
    if !data.contains_key("statusLine") || statusline_is_ours(data.get("statusLine")) {
        data.insert(
            "statusLine".into(),
            json!({"type": "command", "command": hook_command(exe, "claude", "statusline")}),
        );
    }
    let hooks = hooks_obj(&mut data);
    for (name, ev) in [
        ("UserPromptSubmit", "thinking_start"),
        ("PreToolUse", "thinking_heartbeat"),
        ("Stop", "thinking_stop"),
    ] {
        let mut entries: Vec<Value> = hooks
            .get(name)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        entries.retain(|e| !claude_entry_is_ours(e));
        entries.push(json!({
            "matcher": "",
            "hooks": [{"type": "command", "command": hook_command(exe, "claude", ev)}],
        }));
        hooks.insert(name.into(), Value::Array(entries));
    }
    backup_and_write(&target, &data)?;
    Ok(target)
}

/// Register Cursor lifecycle hooks (`beforeSubmitPrompt`, `stop`) in `~/.cursor/hooks.json`.
pub fn install_cursor_hooks(hooks_path: Option<&Path>, exe: &Path) -> std::io::Result<PathBuf> {
    let target = hooks_path.map_or_else(|| home().join(".cursor/hooks.json"), Path::to_path_buf);
    let mut data = load_json(&target);
    data.entry("version").or_insert(json!(1));
    let hooks = hooks_obj(&mut data);
    for name in ["beforeSubmitPrompt", "stop"] {
        let mut entries: Vec<Value> = hooks
            .get(name)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        entries.retain(|e| !cursor_entry_is_ours(e));
        entries.push(json!({"command": hook_command(exe, "cursor", name)}));
        hooks.insert(name.into(), Value::Array(entries));
    }
    backup_and_write(&target, &data)?;
    Ok(target)
}

fn remove_from_hooks(data: &mut Map<String, Value>, is_ours: fn(&Value) -> bool) {
    if let Some(hooks) = data.get_mut("hooks").and_then(Value::as_object_mut) {
        for entries in hooks.values_mut() {
            if let Some(arr) = entries.as_array_mut() {
                arr.retain(|e| !is_ours(e));
            }
        }
    }
}

pub fn uninstall_claude_hooks(settings: Option<&Path>) -> std::io::Result<PathBuf> {
    let target = settings.map_or_else(|| home().join(".claude/settings.json"), Path::to_path_buf);
    if !target.is_file() {
        return Ok(target);
    }
    let mut data = load_json(&target);
    if statusline_is_ours(data.get("statusLine")) {
        data.remove("statusLine");
    }
    remove_from_hooks(&mut data, claude_entry_is_ours);
    backup_and_write(&target, &data)?;
    Ok(target)
}

pub fn uninstall_cursor_hooks(hooks_path: Option<&Path>) -> std::io::Result<PathBuf> {
    let target = hooks_path.map_or_else(|| home().join(".cursor/hooks.json"), Path::to_path_buf);
    if !target.is_file() {
        return Ok(target);
    }
    let mut data = load_json(&target);
    remove_from_hooks(&mut data, cursor_entry_is_ours);
    backup_and_write(&target, &data)?;
    Ok(target)
}

fn agy_settings_path(hooks_path: Option<&Path>, settings: Option<&Path>) -> Option<PathBuf> {
    match (settings, hooks_path) {
        (Some(s), _) => Some(s.to_path_buf()),
        (None, None) => Some(home().join(".gemini/antigravity-cli/settings.json")),
        (None, Some(_)) => None,
    }
}

/// Register AGY hooks in `~/.gemini/config/hooks.json` and its statusLine in
/// `~/.gemini/antigravity-cli/settings.json` (unless the user configured their own).
pub fn install_antigravity_hooks(
    hooks_path: Option<&Path>,
    settings: Option<&Path>,
    exe: &Path,
) -> std::io::Result<PathBuf> {
    let target = hooks_path.map_or_else(
        || home().join(".gemini/config/hooks.json"),
        Path::to_path_buf,
    );
    let mut data = load_json(&target);
    let cmd = |ev: &str| hook_command(exe, "agy", ev);
    data.insert(
        AGY_HOOK_KEY.into(),
        json!({
            "enabled": true,
            "PreInvocation": [{"type": "command", "command": cmd("PreInvocation"), "timeout": 3}],
            "PostToolUse": [{
                "matcher": "*",
                "hooks": [{"type": "command", "command": cmd("PostToolUse"), "timeout": 3}],
            }],
            "Stop": [{"type": "command", "command": cmd("Stop"), "timeout": 3}],
        }),
    );
    backup_and_write(&target, &data)?;

    if let Some(sp) = agy_settings_path(hooks_path, settings) {
        let mut s = load_json(&sp);
        let existing = s.get("statusLine");
        if existing.is_none_or(Value::is_null) || statusline_is_ours(existing) {
            s.insert(
                "statusLine".into(),
                json!({
                    "type": "command",
                    "command": cmd("statusline"),
                    "enabled": true,
                    "padding": 0,
                    "stack_with_default": true,
                }),
            );
            backup_and_write(&sp, &s)?;
        }
    }
    Ok(target)
}

pub fn uninstall_antigravity_hooks(
    hooks_path: Option<&Path>,
    settings: Option<&Path>,
) -> std::io::Result<PathBuf> {
    let target = hooks_path.map_or_else(
        || home().join(".gemini/config/hooks.json"),
        Path::to_path_buf,
    );
    if target.is_file() {
        let mut data = load_json(&target);
        if data.remove(AGY_HOOK_KEY).is_some() {
            backup_and_write(&target, &data)?;
        }
    }
    if let Some(sp) = agy_settings_path(hooks_path, settings).filter(|p| p.is_file()) {
        let mut s = load_json(&sp);
        if statusline_is_ours(s.get("statusLine")) {
            s.remove("statusLine");
            backup_and_write(&sp, &s)?;
        }
    }
    Ok(target)
}

/// (tool, result) for Claude Code, Cursor and Antigravity with the default paths.
pub fn install_all_hooks(exe: &Path) -> Vec<(&'static str, std::io::Result<PathBuf>)> {
    vec![
        ("claude_code", install_claude_hooks(None, exe)),
        ("cursor", install_cursor_hooks(None, exe)),
        ("antigravity", install_antigravity_hooks(None, None, exe)),
    ]
}

pub fn uninstall_all_hooks() -> Vec<(&'static str, std::io::Result<PathBuf>)> {
    vec![
        ("claude_code", uninstall_claude_hooks(None)),
        ("cursor", uninstall_cursor_hooks(None)),
        ("antigravity", uninstall_antigravity_hooks(None, None)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_are_always_quoted_for_git_bash() {
        // Unquoted, bash turns `C:\Users\me\statusbar.exe` into `C:Usersmestatusbar.exe`.
        let cmd = hook_command(Path::new(r"C:\Users\me\statusbar.exe"), "claude", "stop");
        assert_eq!(
            cmd,
            r#""C:\Users\me\statusbar.exe" hook claude --event stop"#
        );
        assert!(is_statusbar_command(&cmd));
    }
    fn read(p: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    const PY: &str = r"C:\Python\python.exe -m statusbar.hooks.claude_hook --event thinking_start";

    #[test]
    fn claude_install_migrates_python_entries_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let exe = Path::new(r"C:\Program Files\statusbar\statusbar.exe");
        std::fs::write(
            &path,
            serde_json::to_string(&json!({
                "model": "opus",
                "statusLine": {"type": "command", "command": PY.replace("thinking_start", "statusline")},
                "hooks": {
                    "UserPromptSubmit": [
                        {"matcher": "", "hooks": [{"type": "command", "command": "other-tool"}]},
                        {"matcher": "", "hooks": [{"type": "command", "command": PY}]},
                    ],
                    "Notification": [{"hooks": [{"command": "keep me"}]}],
                },
            }))
            .unwrap(),
        )
        .unwrap();

        install_claude_hooks(Some(&path), exe).unwrap();
        install_claude_hooks(Some(&path), exe).unwrap();
        let v = read(&path);
        let quoted = r#""C:\Program Files\statusbar\statusbar.exe""#;
        assert_eq!(v["model"], "opus");
        assert_eq!(
            v["statusLine"]["command"],
            format!("{quoted} hook claude --event statusline")
        );
        let ups = v["hooks"]["UserPromptSubmit"].as_array().unwrap();
        assert_eq!(ups.len(), 2, "{ups:?}");
        assert_eq!(ups[0]["hooks"][0]["command"], "other-tool");
        assert_eq!(
            ups[1]["hooks"][0]["command"],
            format!("{quoted} hook claude --event thinking_start")
        );
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        // The original file is kept once as settings.json.bak.
        assert_eq!(read(&dir.path().join("settings.json.bak"))["model"], "opus");

        uninstall_claude_hooks(Some(&path)).unwrap();
        let v = read(&path);
        assert!(v.get("statusLine").is_none());
        assert_eq!(v["hooks"]["UserPromptSubmit"].as_array().unwrap().len(), 1);
        assert_eq!(v["hooks"]["Stop"], json!([]));
        assert_eq!(
            v["hooks"]["Notification"][0]["hooks"][0]["command"],
            "keep me"
        );
    }

    #[test]
    fn user_statuslines_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("claude.json");
        std::fs::write(&claude, r#"{"statusLine": {"command": "my-line"}}"#).unwrap();
        install_claude_hooks(Some(&claude), Path::new("sb")).unwrap();
        uninstall_claude_hooks(Some(&claude)).unwrap();
        assert_eq!(read(&claude)["statusLine"]["command"], "my-line");

        let hooks = dir.path().join("hooks.json");
        let settings = dir.path().join("agy.json");
        std::fs::write(&settings, r#"{"statusLine": {"command": "mine"}}"#).unwrap();
        install_antigravity_hooks(Some(&hooks), Some(&settings), Path::new("sb")).unwrap();
        assert_eq!(read(&settings)["statusLine"]["command"], "mine");
        assert_eq!(
            read(&hooks)[AGY_HOOK_KEY]["PostToolUse"][0]["hooks"][0]["command"],
            "\"sb\" hook agy --event PostToolUse"
        );
        uninstall_antigravity_hooks(Some(&hooks), Some(&settings)).unwrap();
        assert!(read(&hooks).get(AGY_HOOK_KEY).is_none());
        assert_eq!(read(&settings)["statusLine"]["command"], "mine");
    }

    #[test]
    fn cursor_install_and_uninstall() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/hooks.json");
        install_cursor_hooks(Some(&path), Path::new("sb")).unwrap();
        install_cursor_hooks(Some(&path), Path::new("sb")).unwrap();
        let v = read(&path);
        assert_eq!(v["version"], 1);
        assert_eq!(
            v["hooks"]["stop"],
            json!([{"command": "\"sb\" hook cursor --event stop"}])
        );
        uninstall_cursor_hooks(Some(&path)).unwrap();
        assert_eq!(read(&path)["hooks"]["beforeSubmitPrompt"], json!([]));
    }

    #[test]
    fn statusbar_commands_are_recognized() {
        assert!(is_statusbar_command(PY));
        assert!(is_statusbar_command(
            r#""C:\x\statusbar.exe" hook agy --event Stop"#
        ));
        assert!(is_statusbar_command("/opt/sb hook cursor --event stop"));
        assert!(!is_statusbar_command("statusbar-other hook-thing"));
        assert!(!is_statusbar_command("my-hook claude"));
    }
}
