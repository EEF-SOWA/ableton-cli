from __future__ import annotations

import json
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app

runner = CliRunner()


def _note(pitch: int, start: float) -> dict[str, Any]:
    return {
        "note_id": 1,
        "pitch": pitch,
        "start_time": start,
        "duration": 1.0,
        "velocity": 100,
        "mute": False,
    }


class _RecordingClient:
    def __init__(self, notes: list[dict[str, Any]]) -> None:
        self.notes = notes
        self.calls: list[tuple[str, dict[str, Any]]] = []

    def get_clip_notes(
        self,
        track: int,
        clip: int,
        *,
        start_time: float | None = None,
        end_time: float | None = None,
        pitch: int | None = None,
    ) -> dict[str, Any]:
        self.calls.append(
            (
                "get_clip_notes",
                {
                    "track": track,
                    "clip": clip,
                    "start_time": start_time,
                    "end_time": end_time,
                    "pitch": pitch,
                },
            )
        )
        return {"track": track, "clip": clip, "notes": self.notes}


@pytest.fixture
def client(monkeypatch: pytest.MonkeyPatch) -> _RecordingClient:
    recording = _RecordingClient(
        notes=[
            *[_note(pitch, 0.0) for pitch in (60, 64, 67)],
            *[_note(pitch, 4.0) for pitch in (57, 60, 64)],
        ]
    )
    monkeypatch.setattr("ableton_cli.commands.clip.get_client", lambda _ctx: recording)
    return recording


def test_clip_notes_analyze_reports_chords_in_json(client: _RecordingClient) -> None:
    res = runner.invoke(
        app,
        ["--output", "json", "clip", "notes", "analyze", "0", "1", "--key", "C major"],
    )

    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["ok"] is True
    assert payload["command"] == "clip notes analyze"
    assert payload["args"]["key"] == "C major"
    assert payload["args"]["window_beats"] == 4.0
    result = payload["result"]
    assert result["track"] == 0
    assert result["clip"] == 1
    assert result["summary"]["distinct_chords"] == ["Am", "C"]
    assert [window["chord"]["symbol"] for window in result["windows"]] == ["C", "Am"]
    assert [window["roman_numeral"] for window in result["windows"]] == ["I", "vi"]
    assert client.calls[0][0] == "get_clip_notes"
    assert client.calls[0][1]["track"] == 0
    assert client.calls[0][1]["clip"] == 1


def test_clip_notes_analyze_human_output_lists_windows(client: _RecordingClient) -> None:
    res = runner.invoke(app, ["clip", "notes", "analyze", "0", "1"])

    assert res.exit_code == 0, res.stdout
    assert "clip notes analyze: 2 windows, 2 chords (Am, C)" in res.stdout
    assert "C" in res.stdout
    assert "Am" in res.stdout


def test_clip_notes_analyze_rejects_a_non_positive_window(client: _RecordingClient) -> None:
    res = runner.invoke(
        app,
        ["--output", "json", "clip", "notes", "analyze", "0", "1", "--window-beats", "0"],
    )

    assert res.exit_code == 2, res.stdout
    payload = json.loads(res.stdout)
    assert payload["error"]["code"] == "INVALID_ARGUMENT"
    assert client.calls == []


def test_clip_notes_analyze_rejects_an_unknown_key(client: _RecordingClient) -> None:
    res = runner.invoke(
        app,
        ["--output", "json", "clip", "notes", "analyze", "0", "1", "--key", "H major"],
    )

    assert res.exit_code == 2, res.stdout
    payload = json.loads(res.stdout)
    assert payload["error"]["code"] == "INVALID_ARGUMENT"


def test_clip_notes_analyze_is_allowed_under_read_only(client: _RecordingClient) -> None:
    res = runner.invoke(
        app, ["--read-only", "--output", "json", "clip", "notes", "analyze", "0", "1"]
    )

    assert res.exit_code == 0, res.stdout
    assert json.loads(res.stdout)["ok"] is True
