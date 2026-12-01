"""LibreHardwareMonitor tree parsing."""

from __future__ import annotations

from statusbar.collectors.system_telemetry import _walk_lhm_tree


def _found(tree: dict) -> dict:
    found = {"cpu_temp_c": None, "gpu_temp_c": None, "gpu_percent": None}
    _walk_lhm_tree(tree, found)
    return found


def test_amd_cpu_temperature_is_found_without_cpu_in_its_name() -> None:
    tree = {
        "Text": "Sensor",
        "Children": [
            {
                "Text": "AMD Ryzen 9 7950X",
                "ImageURL": "images_icon/cpu.png",
                "Children": [
                    {
                        "Text": "Temperatures",
                        "Children": [
                            {
                                "Text": "Core (Tctl/Tdie)",
                                "Value": "71.3 °C",
                                "SensorId": "/amdcpu/0/temperature/2",
                                "Type": "Temperature",
                            }
                        ],
                    }
                ],
            }
        ],
    }
    assert _found(tree)["cpu_temp_c"] == 71.3


def test_cpu_family_name_alone_is_enough() -> None:
    tree = {
        "Text": "Intel Xeon W-2295",
        "Children": [{"Text": "Temperatures", "Children": [{"Text": "Package", "Value": "55 °C"}]}],
    }
    assert _found(tree)["cpu_temp_c"] == 55.0
