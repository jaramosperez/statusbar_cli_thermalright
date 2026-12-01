"""Process-wide logging setup with rotating file output and secret redaction."""

from __future__ import annotations

import logging
import os
import re
import sys
from logging.handlers import RotatingFileHandler
from pathlib import Path

LOG_MAX_BYTES = 1_000_000
LOG_BACKUP_COUNT = 3
_HANDLER_TAG = "_statusbar_handler"
# Third-party loggers that log every request/handshake; kept at WARNING even in DEBUG mode
# so the log stays about Statusbar (Antigravity alone polls every 2s).
_NOISY_LOGGERS = ("httpx", "httpcore", "asyncio", "PIL", "urllib3", "usb")

_REDACTIONS: tuple[tuple[re.Pattern[str], str], ...] = (
    # Authorization headers: "Bearer <token>" / "Basic <token>"
    (re.compile(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{8,}"), r"\1 ***"),
    # key=value / key: value pairs for common secret names
    (
        re.compile(
            r"(?i)\b([a-z_-]*(?:token|secret|password|passwd|api[_-]?key|csrf|session|cookie)"
            r"[a-z_-]*)(\s*[=:]\s*)(\"?)[^\s&\"',;]{4,}"
        ),
        r"\1\2\3***",
    ),
    # JWTs
    (re.compile(r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}"), "***"),
    # Vendor-prefixed keys (sk-..., sk-ant-..., ghp_..., etc.)
    (re.compile(r"\b(?:sk|pk|rk|ghp|gho|ghs|xox[abp])[-_][A-Za-z0-9_-]{12,}"), "***"),
)


def redact_secrets(text: str | None) -> str | None:
    """Mask bearer tokens, key=value secrets, JWTs and vendor API keys in free text."""
    if text is None:
        return None
    for pattern, repl in _REDACTIONS:
        text = pattern.sub(repl, text)
    return text


class RedactingFormatter(logging.Formatter):
    """Formatter that redacts secrets from the fully formatted record, traceback included."""

    def format(self, record: logging.LogRecord) -> str:
        return redact_secrets(super().format(record)) or ""


def default_log_path() -> Path:
    """Return the user-local rotating log path (``%LOCALAPPDATA%\\statusbar\\logs``)."""
    local = os.environ.get("LOCALAPPDATA")
    if local:
        return Path(local) / "statusbar" / "logs" / "statusbar.log"
    return Path.home() / ".local" / "state" / "statusbar" / "statusbar.log"


def configure_logging(
    level: str | int = "INFO",
    *,
    log_file: Path | None = None,
    console: bool = True,
) -> Path | None:
    """(Re)configure root logging. Idempotent: replaces handlers it installed before.

    Returns the log file path actually in use, or ``None`` when file logging is
    disabled or the file cannot be opened.
    """
    root = logging.getLogger()
    for h in list(root.handlers):
        if getattr(h, _HANDLER_TAG, False):
            root.removeHandler(h)
            h.close()

    resolved = logging.getLevelName(level.upper()) if isinstance(level, str) else level
    if not isinstance(resolved, int):
        resolved = logging.INFO
    root.setLevel(resolved)
    for name in _NOISY_LOGGERS:
        logging.getLogger(name).setLevel(logging.WARNING)

    fmt = RedactingFormatter("%(asctime)s %(levelname)-7s %(name)s [%(threadName)s] %(message)s")

    if console:
        stream = logging.StreamHandler(sys.stderr)
        stream.setFormatter(fmt)
        setattr(stream, _HANDLER_TAG, True)
        root.addHandler(stream)

    if log_file is None:
        return None
    try:
        log_file.parent.mkdir(parents=True, exist_ok=True)
        file_handler = RotatingFileHandler(
            log_file,
            maxBytes=LOG_MAX_BYTES,
            backupCount=LOG_BACKUP_COUNT,
            encoding="utf-8",
        )
    except OSError:
        logging.getLogger(__name__).warning("Cannot open log file %s", log_file)
        return None
    file_handler.setFormatter(fmt)
    setattr(file_handler, _HANDLER_TAG, True)
    root.addHandler(file_handler)
    return log_file
