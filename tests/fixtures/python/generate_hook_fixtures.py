"""Record what the Python hook forwarders POST and print, and how they resolve the URL.

Run from the repo root:  uv run python tests/fixtures/python/generate_hook_fixtures.py
Writes tests/fixtures/python/hooks/ (profiles + cases.json), replayed by tests/hooks.rs.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import shutil
import sys
from pathlib import Path

from statusbar.hooks import _common, agy_hook, claude_hook, cursor_hook

ROOT = Path(__file__).resolve().parent / "hooks"
FAKE_CWD = "C:/fake/process-cwd"
MODULES = {"claude": claude_hook, "cursor": cursor_hook, "agy": agy_hook}

CLAUDE_SL = {
    "model": {"display_name": "Opus 4.6", "id": "claude-opus-4-6"},
    "workspace": {"current_dir": "  D:/repos/app  "},
    "rate_limits": {
        "five_hour": {"used_percentage": 42.5},
        "seven_day": {"used_percentage": "3.5"},
    },
}
AGY_SL = {
    "agent_state": "Working",
    "model": {"display_name": "", "id": " gemini-3-pro-high "},
    "workspace": {"current_dir": " ", "project_dir": "D:/agy"},
    "transcriptPath": " C:/t/transcript.jsonl ",
    "conversation_id": "",
    "conversationId": "conv-9",
    "quota": {"x": {"remaining_fraction": 0.5}},
}

# (tool, argv, stdin, env)
CASES = [
    ("claude", ["--event", "statusline"], json.dumps(CLAUDE_SL), {}),
    ("claude", ["--event", "statusline"], "{}", {}),
    ("claude", ["--event", "statusline"], json.dumps({"rate_limits": {"five_hour": {}}}), {}),
    (
        "claude",
        ["--event", "thinking_heartbeat", "--unknown", "x"],
        json.dumps({"cwd": "  ", "model": {"display_name": "Sonnet"}, "tool_name": " Bash "}),
        {},
    ),
    ("claude", [], json.dumps({"workspace": {"current_dir": "  "}}), {}),
    ("claude", ["--event", "thinking_stop"], "not json", {}),
    ("claude", ["--event", "thinking_start"], "[1, 2]", {}),
    ("cursor", [], json.dumps({"workspace_roots": ["  D:/cur  ", "x"], "model": "gpt-5"}), {}),
    ("cursor", ["--event", "stop"], json.dumps({"cwd": " C:/c ", "model": {"x": 1}}), {}),
    ("cursor", ["--event", "THINKING_START"], json.dumps({"workspace_roots": [" "]}), {}),
    ("cursor", ["--event", "afterFileEdit"], "", {}),
    (
        "agy",
        [],
        json.dumps({"modelName": " Auto ", "model": {"id": "gpt-oss"}, "toolCall": {"name": "x"}}),
        {"ANTIGRAVITY_LS_ADDRESS": " 127.0.0.1:5000 ", "ANTIGRAVITY_CSRF_TOKEN": " tok "},
    ),
    ("agy", ["--event", "statusline"], json.dumps(AGY_SL), {"ANTIGRAVITY_LS_ADDRESS": "x"}),
    ("agy", ["--event", "statusline"], json.dumps({"agent_state": "IDLE"}), {}),
    ("agy", ["--event", "statusline"], "", {}),
    (
        "agy",
        ["--event", "PostToolUse"],
        json.dumps(
            {
                "modelName": "Claude Sonnet 4.5",
                "toolCall": {"name": " run_command "},
                "workspacePaths": [" D:/w "],
                "transcript_path": "",
                "transcriptPath": "C:/tp",
            }
        ),
        {},
    ),
    ("agy", ["--event", "Stop"], json.dumps({"cwd": "C:/s", "agent_state": "working"}), {}),
    ("agy", ["--event", "SessionStart"], json.dumps({"workspacePaths": [3]}), {}),
]

# (name, STATUSBAR_URL, profile json text or None)
URL_CASES = [
    ("env_wins", " http://127.0.0.1:9999/ ", '{"bind_port": 20000}'),
    ("no_profile", None, None),
    ("custom_port", None, '{"bind_host": "LOCALHOST ", "bind_port": 20000}'),
    ("ipv6", None, '{"bind_host": "::1", "bind_port": 18481}'),
    ("lan_host", None, '{"bind_host": "0.0.0.0", "bind_port": 20000}'),
    ("low_port", None, '{"bind_port": 80}'),
    ("float_port", None, '{"bind_port": 20000.0}'),
    ("bool_port", None, '{"bind_port": true}'),
    ("empty_host", None, '{"bind_host": "", "bind_port": 20001}'),
    ("bad_json", None, "{nope"),
    ("not_object", None, "[1]"),
]


def run_hook(tool: str, argv: list[str], stdin: str, env: dict[str, str]):
    module = MODULES[tool]
    posted: list[tuple[str, dict]] = []
    module._post_event = lambda url, body: posted.append((url, body))
    module._default_url = lambda: "DEFAULT"
    saved_env = {
        k: os.environ.pop(k, None) for k in ("ANTIGRAVITY_LS_ADDRESS", "ANTIGRAVITY_CSRF_TOKEN")
    }
    os.environ.update(env)
    saved_stdin, saved_getcwd = sys.stdin, os.getcwd
    sys.stdin = io.StringIO(stdin)
    os.getcwd = lambda: FAKE_CWD
    out = io.StringIO()
    try:
        with contextlib.redirect_stdout(out):
            code = module.main(argv)
    finally:
        sys.stdin, os.getcwd = saved_stdin, saved_getcwd
        for k, v in saved_env.items():
            os.environ.pop(k, None)
            if v is not None:
                os.environ[k] = v
    assert code == 0 and len(posted) == 1
    return {"body": posted[0][1], "stdout": out.getvalue()}


def main() -> None:
    shutil.rmtree(ROOT, ignore_errors=True)
    ROOT.mkdir(parents=True)
    cases = {
        "fake_cwd": FAKE_CWD,
        "hooks": [[t, a, s, e, run_hook(t, a, s, e)] for t, a, s, e in CASES],
        "urls": [],
    }
    for name, env_url, profile in URL_CASES:
        path = ROOT / f"{name}.json"
        if profile is not None:
            path.write_text(profile, encoding="utf-8")
        saved = os.environ.pop("STATUSBAR_URL", None)
        if env_url is not None:
            os.environ["STATUSBAR_URL"] = env_url
        try:
            url = _common.resolve_event_url("cursor", profile_path=path)
        finally:
            os.environ.pop("STATUSBAR_URL", None)
            if saved is not None:
                os.environ["STATUSBAR_URL"] = saved
        cases["urls"].append([name, env_url, url])
    (ROOT / "cases.json").write_text(json.dumps(cases, indent=2), encoding="utf-8", newline="\n")
    print(f"wrote {ROOT}")


if __name__ == "__main__":
    main()
