from __future__ import annotations

import json
from typing import Any

import pytest

from ableton_cli.mix_audit import UNITY_VOLUME


def _track(
    *,
    index: int = 0,
    name: str = "Bass",
    kind: str = "track",
    volume: float = UNITY_VOLUME,
    mute: bool = False,
    solo: bool = False,
    sends: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    return {
        "index": index,
        "stable_ref": f"track:{index}",
        "name": name,
        "kind": kind,
        "is_group": False,
        "volume": volume,
        "panning": 0.0,
        "mute": mute,
        "solo": solo,
        "sends": sends or [],
        "output": {"type": "Master", "channel": "1/2"},
        "device_count": 1,
    }


class _MixerAuditClient:
    def __init__(self, payload: dict[str, Any]) -> None:
        self.payload = payload
        self.calls: list[str] = []

    def mixer_audit(self) -> dict[str, Any]:
        self.calls.append("mixer_audit")
        return self.payload


@pytest.fixture
def payload() -> dict[str, Any]:
    return {
        "master": {"volume": 0.9, "panning": 0.0},
        "tracks": [
            _track(index=0, name="Bass", volume=0.95),
            _track(index=1, name="Pad", sends=[{"index": 0, "name": "Reverb", "value": 0.3}]),
        ],
        "return_tracks": [
            _track(index=0, name="Reverb", kind="return"),
            _track(index=1, name="Delay", kind="return"),
        ],
    }


@pytest.fixture
def client(monkeypatch, payload):  # noqa: ANN001
    from ableton_cli.commands import mixer

    fake = _MixerAuditClient(payload)
    monkeypatch.setattr(mixer, "get_client", lambda ctx: fake)
    return fake


def test_mixer_audit_reports_findings_in_json(runner, cli_app, client) -> None:
    result = runner.invoke(cli_app, ["--output", "json", "mixer", "audit"])

    assert result.exit_code == 0, result.output
    body = json.loads(result.output)
    assert body["ok"] is True
    assert body["command"] == "mixer audit"
    assert body["args"] == {"unity_volume": UNITY_VOLUME, "tolerance": 0.01}
    audit = body["result"]
    assert audit["summary"]["track_count"] == 2
    assert audit["summary"]["return_track_count"] == 2
    codes = [finding["code"] for finding in audit["findings"]]
    assert codes == [
        "MASTER_ABOVE_UNITY",
        "TRACK_ABOVE_UNITY",
        "RETURN_UNUSED",
    ]
    assert client.calls == ["mixer_audit"]


def test_mixer_audit_human_output_lists_findings(runner, cli_app, client) -> None:
    result = runner.invoke(cli_app, ["mixer", "audit"])

    assert result.exit_code == 0, result.output
    assert "mixer audit: 2 tracks, 2 returns, 3 findings" in result.output
    assert "WARNING" in result.output
    assert "TRACK_ABOVE_UNITY" in result.output


def test_mixer_audit_accepts_a_custom_reference(runner, cli_app, client) -> None:
    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "mixer",
            "audit",
            "--unity-volume",
            "0.9",
            "--tolerance",
            "0.05",
        ],
    )

    assert result.exit_code == 0, result.output
    body = json.loads(result.output)
    assert body["args"] == {"unity_volume": 0.9, "tolerance": 0.05}
    codes = [finding["code"] for finding in body["result"]["findings"]]
    assert "TRACK_ABOVE_UNITY" not in codes


def test_mixer_audit_rejects_an_out_of_range_reference(runner, cli_app, client) -> None:
    result = runner.invoke(cli_app, ["--output", "json", "mixer", "audit", "--unity-volume", "1.5"])

    assert result.exit_code == 2, result.output
    body = json.loads(result.output)
    assert body["ok"] is False
    assert body["error"]["code"] == "INVALID_ARGUMENT"
    assert client.calls == []


def test_mixer_audit_is_allowed_under_read_only(runner, cli_app, client) -> None:
    result = runner.invoke(cli_app, ["--read-only", "--output", "json", "mixer", "audit"])

    assert result.exit_code == 0, result.output
    assert json.loads(result.output)["ok"] is True
