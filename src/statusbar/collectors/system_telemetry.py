"""Optional PC telemetry collector (CPU/RAM via psutil + optional LibreHardwareMonitor)."""

from __future__ import annotations

import re
from typing import Any

import httpx
import psutil

from statusbar.models import SystemTelemetry, utc_now


def _parse_celsius(raw: str | None) -> float | None:
    if not raw:
        return None
    m = re.search(r"(-?\d+(?:\.\d+)?)\s*°?\s*C", raw, re.IGNORECASE)
    if not m:
        return None
    try:
        return round(float(m.group(1)), 1)
    except ValueError:
        return None


def _parse_percent(raw: str | None) -> float | None:
    if not raw:
        return None
    m = re.search(r"(\d+(?:\.\d+)?)\s*%", raw)
    if not m:
        return None
    try:
        return max(0.0, min(100.0, round(float(m.group(1)), 1)))
    except ValueError:
        return None


# LibreHardwareMonitor names AMD/Intel CPUs by model ("AMD Ryzen 9 7950X"), so "cpu" is
# not in the label; the icon URL, sensor id and model family give it away.
_LHM_HINT_KEYS = ("ImageURL", "HardwareId", "SensorId", "Type")
_CPU_HINTS = ("cpu", "ryzen", "threadripper", "epyc", "xeon", "athlon")


def _walk_lhm_tree(
    node: dict[str, Any],
    found: dict[str, float | None],
    context: str = "",
) -> None:
    text = str(node.get("Text") or "")
    hints = " ".join(str(node[k]) for k in _LHM_HINT_KEYS if isinstance(node.get(k), str))
    new_ctx = f"{context} {text} {hints}".strip().lower()
    val = node.get("Value")

    if isinstance(val, str):
        if "temperature" in new_ctx or "°c" in val.lower():
            temp = _parse_celsius(val)
            if temp is not None:
                is_cpu_pref = "package" in new_ctx or "tctl" in new_ctx
                is_cpu = any(h in new_ctx for h in _CPU_HINTS)
                if is_cpu and (is_cpu_pref or found["cpu_temp_c"] is None):
                    found["cpu_temp_c"] = temp
                elif ("gpu" in new_ctx or "nvidia" in new_ctx or "radeon" in new_ctx) and (
                    "core" in new_ctx or "hotspot" in new_ctx or found["gpu_temp_c"] is None
                ):
                    found["gpu_temp_c"] = temp
        elif ("load" in new_ctx or "%" in val) and ("gpu core" in new_ctx or "d3d 3d" in new_ctx):
            pct = _parse_percent(val)
            if pct is not None and found["gpu_percent"] is None:
                found["gpu_percent"] = pct

    for child in node.get("Children") or []:
        if isinstance(child, dict):
            _walk_lhm_tree(child, found, new_ctx)


class SystemTelemetryCollector:
    """Reads host CPU/RAM and optional local LibreHardwareMonitor temperatures."""

    def __init__(
        self,
        *,
        lhm_url: str = "http://127.0.0.1:8085/data.json",
        http_client: httpx.Client | None = None,
    ) -> None:
        self._lhm_url = lhm_url
        self._client = http_client
        # Prime psutil cpu_percent baseline
        try:
            psutil.cpu_percent(interval=None)
        except Exception:
            pass

    def poll(self) -> SystemTelemetry:
        """Collect host metrics, degrading gracefully when temp sensors are absent."""
        now = utc_now()
        try:
            cpu_pct = float(psutil.cpu_percent(interval=None))
            ram_pct = float(psutil.virtual_memory().percent)
        except Exception:
            return SystemTelemetry(available=False, last_updated=now)

        sensors: dict[str, float | None] = {
            "cpu_temp_c": None,
            "gpu_temp_c": None,
            "gpu_percent": None,
        }
        client = self._client or httpx.Client(timeout=0.25, trust_env=False)
        try:
            resp = client.get(self._lhm_url)
            if resp.status_code == 200:
                tree = resp.json()
                if isinstance(tree, dict):
                    _walk_lhm_tree(tree, sensors)
        except Exception:
            pass
        finally:
            if self._client is None:
                client.close()

        return SystemTelemetry(
            available=True,
            cpu_percent=round(max(0.0, min(100.0, cpu_pct)), 1),
            cpu_temp_c=sensors["cpu_temp_c"],
            gpu_percent=sensors["gpu_percent"],
            gpu_temp_c=sensors["gpu_temp_c"],
            ram_percent=round(max(0.0, min(100.0, ram_pct)), 1),
            last_updated=now,
        )
