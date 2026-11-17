from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app
from ableton_cli.device_profiles import (
    DeviceProfileError,
    load_aliases,
    resolve_alias,
    save_alias,
)

runner = CliRunner()


def _parameter(index: int, name: str, value: float) -> dict[str, Any]:
    return {
        "index": index,
        "name": name,
        "value": value,
        "stable_ref": f"parameter:{index}",
    }


@pytest.fixture
def profile_file(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    path = tmp_path / "device_profiles.json"
    monkeypatch.setenv("ABLETON_CLI_DEVICE_PROFILES", str(path))
    return path


def test_save_and_resolve_alias(profile_file: Path) -> None:
    save_alias(
        "cutoff",
        device_name="Serum 2",
        class_name="PluginDevice",
        parameter_name="Filter Cutoff",
        parameter_index=7,
    )

    resolved = resolve_alias("cutoff")
    assert resolved["parameter_name"] == "Filter Cutoff"
    assert resolved["parameter_index"] == 7
    assert resolved["device_name"] == "Serum 2"
    stored = json.loads(profile_file.read_text(encoding="utf-8"))
    assert stored["aliases"]["cutoff"]["class_name"] == "PluginDevice"


def test_resolve_alias_reports_missing_and_corrupt(profile_file: Path) -> None:
    with pytest.raises(DeviceProfileError, match="unknown alias"):
        resolve_alias("nope")
    profile_file.write_text("{not json", encoding="utf-8")
    with pytest.raises(DeviceProfileError, match="not valid JSON"):
        resolve_alias("nope")
    with pytest.raises(DeviceProfileError, match="not valid JSON"):
        load_aliases()


class _LearnClient:
    def __init__(self) -> None:
        self.calls = 0

    def device_parameters_list(self, track_ref: Any, device_ref: Any) -> dict[str, Any]:
        self.calls += 1
        cutoff = 0.2 if self.calls == 1 else 0.8
        return {
            "device_name": "Serum 2",
            "class_name": "PluginDevice",
            "parameters": [
                _parameter(0, "Volume", 0.5),
                _parameter(7, "Filter Cutoff", cutoff),
            ],
        }


class _SetClient:
    def __init__(self) -> None:
        self.calls: list[dict[str, Any]] = []

    def device_parameters_list(self, track_ref: Any, device_ref: Any) -> dict[str, Any]:
        return {
            "device_name": "Serum 2",
            "class_name": "PluginDevice",
            "parameters": [_parameter(7, "Filter Cutoff", 0.2)],
        }

    def set_device_parameter(
        self, track_ref: Any, device_ref: Any, parameter_ref: Any, value: float
    ) -> dict[str, Any]:
        self.calls.append(
            {"track": track_ref, "device": device_ref, "parameter": parameter_ref, "value": value}
        )
        return {
            "track": 0,
            "device": 0,
            "parameter": 7,
            "track_stable_ref": "track:0",
            "device_stable_ref": "device:0",
            "parameter_stable_ref": "parameter:7",
            "value": value,
            "display": "0.75",
        }


def test_cli_device_learn_saves_single_changed_parameter(
    monkeypatch: pytest.MonkeyPatch, profile_file: Path
) -> None:
    client = _LearnClient()
    monkeypatch.setattr("ableton_cli.commands.device.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "device",
            "learn",
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--name",
            "cutoff",
            "--duration-ms",
            "250",
            "--interval-ms",
            "10",
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["command"] == "device learn"
    assert payload["result"]["alias"]["name"] == "cutoff"
    assert payload["result"]["changed"][0]["name"] == "Filter Cutoff"
    assert resolve_alias("cutoff")["parameter_name"] == "Filter Cutoff"


def test_cli_device_learn_requires_name_for_multiple_changes(
    monkeypatch: pytest.MonkeyPatch, profile_file: Path
) -> None:
    class _TwoChangeClient(_LearnClient):
        def device_parameters_list(self, track_ref: Any, device_ref: Any) -> dict[str, Any]:
            self.calls += 1
            base = 0.2 if self.calls == 1 else 0.8
            return {
                "device_name": "Serum 2",
                "class_name": "PluginDevice",
                "parameters": [
                    _parameter(0, "Volume", base),
                    _parameter(7, "Filter Cutoff", base),
                ],
            }

    client = _TwoChangeClient()
    monkeypatch.setattr("ableton_cli.commands.device.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "device",
            "learn",
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--duration-ms",
            "250",
            "--interval-ms",
            "10",
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["result"]["alias"] is None
    assert [item["name"] for item in payload["result"]["changed"]] == [
        "Volume",
        "Filter Cutoff",
    ]

    monkeypatch.setattr("ableton_cli.commands.device.get_client", lambda _ctx: _TwoChangeClient())
    named = runner.invoke(
        app,
        [
            "--output",
            "json",
            "device",
            "learn",
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--name",
            "both",
            "--duration-ms",
            "250",
            "--interval-ms",
            "10",
        ],
    )
    assert named.exit_code == 2
    error = json.loads(named.stdout)["error"]
    assert error["code"] == "INVALID_ARGUMENT"
    assert [item["name"] for item in error["details"]["changed"]] == [
        "Volume",
        "Filter Cutoff",
    ]


def test_cli_device_parameter_set_resolves_parameter_alias(
    monkeypatch: pytest.MonkeyPatch, profile_file: Path
) -> None:
    save_alias(
        "cutoff",
        device_name="Serum 2",
        class_name="PluginDevice",
        parameter_name="Filter Cutoff",
        parameter_index=7,
    )
    client = _SetClient()
    monkeypatch.setattr("ableton_cli.commands.device.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "device",
            "parameter",
            "set",
            "0.75",
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--parameter-name",
            "alias:cutoff",
        ],
    )
    assert res.exit_code == 0, res.stdout
    assert client.calls[0]["parameter"] == {"mode": "name", "name": "Filter Cutoff"}


def test_cli_device_parameter_set_rejects_alias_from_another_device(
    monkeypatch: pytest.MonkeyPatch, profile_file: Path
) -> None:
    save_alias(
        "cutoff",
        device_name="Reverb",
        class_name="PluginDevice",
        parameter_name="Mix",
        parameter_index=3,
    )
    client = _SetClient()
    monkeypatch.setattr("ableton_cli.commands.device.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "device",
            "parameter",
            "set",
            "0.5",
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--parameter-name",
            "alias:cutoff",
        ],
    )
    assert res.exit_code == 2
    error = json.loads(res.stdout)["error"]
    assert error["code"] == "INVALID_ARGUMENT"
    assert "Reverb" in error["message"]
    assert client.calls == []


def test_save_alias_refuses_silent_rebind(profile_file: Path) -> None:
    save_alias(
        "mix",
        device_name="Reverb",
        class_name="PluginDevice",
        parameter_name="Mix",
        parameter_index=3,
    )
    with pytest.raises(DeviceProfileError, match="--force"):
        save_alias(
            "mix",
            device_name="Delay",
            class_name="PluginDevice",
            parameter_name="Mix",
            parameter_index=4,
        )
    save_alias(
        "mix",
        device_name="Delay",
        class_name="PluginDevice",
        parameter_name="Mix",
        parameter_index=4,
        force=True,
    )
    assert resolve_alias("mix")["device_name"] == "Delay"


def test_load_aliases_rejects_incomplete_entry(profile_file: Path) -> None:
    profile_file.write_text(
        json.dumps({"aliases": {"broken": {"device_name": "Serum 2"}}}), encoding="utf-8"
    )
    with pytest.raises(DeviceProfileError, match="incomplete"):
        load_aliases()


def test_cli_device_parameter_set_rejects_alias_with_other_selector(
    monkeypatch: pytest.MonkeyPatch, profile_file: Path
) -> None:
    save_alias(
        "cutoff",
        device_name="Serum 2",
        class_name="PluginDevice",
        parameter_name="Filter Cutoff",
        parameter_index=7,
    )
    client = _SetClient()
    monkeypatch.setattr("ableton_cli.commands.device.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "device",
            "parameter",
            "set",
            "0.75",
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--parameter-name",
            "alias:cutoff",
            "--parameter-index",
            "3",
        ],
    )
    assert res.exit_code == 2
    payload = json.loads(res.stdout)
    assert payload["error"]["code"] == "INVALID_ARGUMENT"


def test_cli_device_parameter_set_display_resolves_parameter_alias(
    monkeypatch: pytest.MonkeyPatch, profile_file: Path
) -> None:
    save_alias(
        "cutoff",
        device_name="Serum 2",
        class_name="PluginDevice",
        parameter_name="Filter Cutoff",
        parameter_index=7,
    )

    class _DisplayClient(_SetClient):
        def device_parameter_display_set(
            self, track_ref: Any, device_ref: Any, parameter_ref: Any, value: float
        ) -> dict[str, Any]:
            return self.set_device_parameter(track_ref, device_ref, parameter_ref, value)

    client = _DisplayClient()
    monkeypatch.setattr("ableton_cli.commands.device.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "device",
            "parameter",
            "set-display",
            "1200",
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--parameter-name",
            "alias:cutoff",
        ],
    )
    assert res.exit_code == 0, res.stdout
    assert client.calls[0]["parameter"] == {"mode": "name", "name": "Filter Cutoff"}
