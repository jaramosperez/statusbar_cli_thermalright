"""Pure parsers turning Antigravity payloads into QuotaWindow pairs.

Two sources feed the same (primary, secondary) shape:
- Connect RPC ``GetUserStatus``: per-model ``quotaInfo`` + monthly prompt credits.
- AGY ``statusLine`` hook JSON: ``quota`` buckets classified as hourly, weekly or credits.
"""

from __future__ import annotations

import re
from datetime import UTC, datetime, timedelta
from typing import Any

from statusbar.collectors.base import truncate_text
from statusbar.models import QuotaWindow


def short_pool_label(model_name: str | None) -> str:
    low = (model_name or "").lower()
    if "gemini" in low or "orchestrator" in low:
        return "GEM"
    if any(k in low for k in ("claude", "opus", "sonnet", "haiku")):
        return "CLD"
    if "gpt" in low or "openai" in low:
        return "GPT"
    return "POOL"


def _norm_model_key(value: str | None) -> str:
    return re.sub(r"[^a-z0-9]+", "", (value or "").lower())


def parse_iso(value: Any) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        dt = datetime.fromisoformat(value.replace("Z", "+00:00"))
        return dt if dt.tzinfo is not None else dt.replace(tzinfo=UTC)
    except ValueError:
        return None


def extract_rpc_quota(
    user_data: dict[str, Any],
    *,
    preferred_model: str | None = None,
) -> tuple[QuotaWindow | None, QuotaWindow | None, str | None]:
    status_obj = user_data.get("userStatus") or user_data
    cascade = status_obj.get("cascadeModelConfigData") or {}
    configs = cascade.get("clientModelConfigs") or status_obj.get("modelConfigs") or []

    primary: QuotaWindow | None = None
    active_model: str | None = None

    dict_configs = (
        [c for c in configs if isinstance(c, dict)] if isinstance(configs, list) else []
    )
    if dict_configs:
        chosen: dict[str, Any] | None = None
        pref_key = _norm_model_key(preferred_model)
        if pref_key:
            for cfg in dict_configs:
                lbl_key = _norm_model_key(cfg.get("label"))
                id_key = _norm_model_key((cfg.get("modelOrAlias") or {}).get("model"))
                if pref_key and (
                    pref_key in lbl_key
                    or lbl_key in pref_key
                    or pref_key == id_key
                ):
                    chosen = cfg
                    break

        if chosen is None:
            for cfg in dict_configs:
                rem = (cfg.get("quotaInfo") or {}).get("remainingFraction")
                if rem is not None and float(rem) < 0.9999:
                    chosen = cfg
                    break

        if chosen is None:
            chosen = dict_configs[0]

        active_model = truncate_text(
            chosen.get("label") or (chosen.get("modelOrAlias") or {}).get("model"),
            28,
        )
        qinfo = chosen.get("quotaInfo") or {}
        rem = qinfo.get("remainingFraction")
        used_pct = (1.0 - float(rem)) * 100.0 if rem is not None else None
        primary = QuotaWindow(
            label=short_pool_label(active_model or preferred_model),
            used_percent=used_pct,
            resets_at=parse_iso(qinfo.get("resetTime")),
        )

    plan_status = status_obj.get("planStatus") or {}
    avail_credits = plan_status.get("availablePromptCredits")
    monthly_credits = (plan_status.get("planInfo") or {}).get("monthlyPromptCredits")
    secondary: QuotaWindow | None = None
    if avail_credits is not None and monthly_credits:
        used_credits = max(0, int(monthly_credits) - int(avail_credits))
        pct = used_credits / float(monthly_credits) * 100.0
        secondary = QuotaWindow(
            label="CRD",
            used_percent=pct,
            detail_text=truncate_text(f"{int(avail_credits)} left", 32),
        )
    elif primary is None:
        primary = QuotaWindow(label="POOL", used_percent=0.0, detail_text="Connected")

    return primary, secondary, active_model


def detect_running(conv_data: dict[str, Any]) -> bool:
    convs = conv_data.get("conversations") or []
    if not isinstance(convs, list):
        return False
    for item in convs:
        if not isinstance(item, dict):
            continue
        state = item.get("state") or {}
        if state.get("runState") in {"RUN_STATE_RUNNING", "RUN_STATE_CANCELLING"}:
            return True
    return False


def extract_statusline_quotas(
    raw: dict[str, Any],
    active_model: str | None,
    now: datetime,
) -> tuple[QuotaWindow | None, QuotaWindow | None]:
    """Parse AGY statusLine `quota` buckets into (hourly_primary, weekly_or_crd_secondary)."""
    quota_map = raw.get("quota")
    if not isinstance(quota_map, dict) or not quota_map:
        return None, None

    entries: list[tuple[str, dict[str, Any]]] = [
        (str(k), v) for k, v in quota_map.items() if isinstance(v, dict)
    ]
    if not entries:
        return None, None
    enabled_entries = [(k, v) for k, v in entries if not v.get("disabled")]
    if enabled_entries:
        entries = enabled_entries

    hourly: list[tuple[str, dict[str, Any]]] = []
    weekly: list[tuple[str, dict[str, Any]]] = []
    credits: list[tuple[str, dict[str, Any]]] = []

    for key, entry in entries:
        kl = key.lower()
        reset_secs = entry.get("reset_in_seconds")
        rem_frac = entry.get("remaining_fraction")
        rem_amt = entry.get("remaining_amount")
        if "credit" in kl or (rem_amt is not None and rem_frac is None):
            credits.append((key, entry))
        elif (
            "week" in kl
            or "7d" in kl
            or (isinstance(reset_secs, (int, float)) and float(reset_secs) > 86400.0)
        ):
            weekly.append((key, entry))
        else:
            hourly.append((key, entry))

    family: str | None = None
    ml = (active_model or "").lower()
    for fam in ("gemini", "claude", "gpt"):
        if fam in ml:
            family = fam
            break

    def _pick(items: list[tuple[str, dict[str, Any]]]) -> tuple[str, dict[str, Any]] | None:
        if not items:
            return None
        if family:
            fam_matches = [item for item in items if family in item[0].lower()]
            if fam_matches:
                items = fam_matches
        return min(
            items,
            key=lambda item: float(item[1].get("remaining_fraction", 1.0))
            if item[1].get("remaining_fraction") is not None
            else 1.0,
        )

    def _reset_dt(entry: dict[str, Any]) -> datetime | None:
        dt = parse_iso(entry.get("reset_time"))
        if dt is not None:
            return dt
        secs = entry.get("reset_in_seconds")
        if isinstance(secs, (int, float)) and secs >= 0:
            return now + timedelta(seconds=int(secs))
        return None

    primary: QuotaWindow | None = None
    chosen_hr = _pick(hourly)
    if chosen_hr is not None:
        h_key, h_entry = chosen_hr
        rem = h_entry.get("remaining_fraction")
        used_pct = (1.0 - float(rem)) * 100.0 if rem is not None else None
        pool_hint = (
            h_key
            if any(x in h_key.lower() for x in ("gemini", "claude", "gpt"))
            else active_model
        )
        primary = QuotaWindow(
            label=short_pool_label(pool_hint),
            used_percent=used_pct,
            resets_at=_reset_dt(h_entry),
        )

    secondary: QuotaWindow | None = None
    chosen_wk = _pick(weekly)
    if chosen_wk is not None:
        _, w_entry = chosen_wk
        rem = w_entry.get("remaining_fraction")
        used_pct = (1.0 - float(rem)) * 100.0 if rem is not None else None
        secondary = QuotaWindow(
            label="7d",
            used_percent=used_pct,
            resets_at=_reset_dt(w_entry),
        )
    elif credits:
        _, c_entry = credits[0]
        rem_frac = c_entry.get("remaining_fraction")
        rem_amt = c_entry.get("remaining_amount")
        used_pct = (1.0 - float(rem_frac)) * 100.0 if rem_frac is not None else None
        detail = f"{int(rem_amt)} left" if rem_amt is not None else None
        secondary = QuotaWindow(
            label="CRD",
            used_percent=used_pct,
            detail_text=truncate_text(detail, 32),
        )

    return primary, secondary
