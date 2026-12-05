"""Record what the Python telemetry parsers return for LibreHardwareMonitor trees.

Run from the repo root:  uv run python tests/fixtures/python/generate_telemetry_fixtures.py
Writes tests/fixtures/python/telemetry_cases.json, replayed by tests/telemetry.rs.
"""

from __future__ import annotations

import json
from pathlib import Path

from statusbar.collectors import system_telemetry as st

OUT = Path(__file__).resolve().parent / "telemetry_cases.json"


def n(text, value=None, *children):
    node = {"Text": text, "Children": list(children)}
    if value is not None:
        node["Value"] = value
    return node


TREES = [
    n(
        "Sensor",
        None,
        n(
            "DESKTOP",
            None,
            n(
                "AMD Ryzen 9 7950X",
                None,
                n(
                    "Temperatures",
                    None,
                    n("Core (Tctl/Tdie)", "71.25 °C"),
                    n("CCD1 (Tdie)", "65.0 °C"),
                ),
                n("Load", None, n("CPU Total", "12.5 %")),
            ),
            n(
                "NVIDIA GeForce RTX 4090",
                None,
                n("Temperatures", None, n("GPU Hot Spot", "58.35 °C"), n("GPU Memory", "50 °C")),
                n("Load", None, n("GPU Core", "97.45 %"), n("GPU Memory", "40 %")),
            ),
        ),
    ),
    n(
        "Sensor",
        None,
        n(
            "Intel Core i7 CPU",
            None,
            n("Temps", None, n("CPU Core #1", "40 C"), n("CPU Package", "-3.05C")),
        ),
        n("Radeon RX", None, n("Temperatures", None, n("Edge", "44°c"), n("Junction", "60 °C"))),
        n("GPU", None, n("D3D 3D", "150.5%"), n("D3D Copy", "5 %")),
    ),
    n("Sensor", None, n("Temperature", "n/a"), n("GPU Core load", "abc"), "junk", n(None, "1 °C")),
    n(
        "CPU",
        None,
        n(
            "Temperature",
            None,
            n("Core #1", "40.05 °C"),
            n("Package", "55 °C"),
            n("Core #2", "45 °C"),
        ),
        n("GPU Core", "33 °C"),
    ),
    {
        "Text": "Sensor",
        "Children": [
            {
                "Text": "AMD Ryzen 9 7950X",
                "ImageURL": "images_icon/cpu.png",
                "Children": [
                    {
                        "Text": "Temperatures",
                        "Children": [
                            {"Text": "CCD1 (Tdie)", "Value": "65.0 °C", "Type": "Temperature"},
                            {
                                "Text": "Core (Tctl/Tdie)",
                                "Value": "71.25 °C",
                                "SensorId": "/amdcpu/0/temperature/2",
                            },
                        ],
                    }
                ],
            },
            {
                "Text": "AMD Radeon RX 7900 XTX",
                "ImageURL": "images_icon/ati.png",
                "Children": [
                    {
                        "Text": "Temperatures",
                        "Children": [
                            {"Text": "GPU Hot Spot", "Value": "80 °C", "SensorId": "/gpu-amd/0/t/1"}
                        ],
                    },
                    {"Text": "Load", "Children": [{"Text": "GPU Core", "Value": "33 %"}]},
                ],
            },
        ],
    },
    n("Xeon W", None, n("Temperatures", None, n("Package", "55 °C"))),
    {"Text": 5, "Children": "nope", "Value": 3, "ImageURL": 7},
    {},
]

STRINGS = ["", "71.25 °C", "-3.05C", "44°c", "n/a", "12.35 %", "150%", "0.05 %", "1e3 C", "C"]


def main() -> None:
    cases = {"trees": [], "celsius": [], "percent": []}
    for tree in TREES:
        found = {"cpu_temp_c": None, "gpu_temp_c": None, "gpu_percent": None}
        st._walk_lhm_tree(tree, found)
        cases["trees"].append([tree, found])
    for s in STRINGS:
        cases["celsius"].append([s, st._parse_celsius(s)])
        cases["percent"].append([s, st._parse_percent(s)])
    OUT.write_text(json.dumps(cases, indent=2, ensure_ascii=False), encoding="utf-8", newline="\n")
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
