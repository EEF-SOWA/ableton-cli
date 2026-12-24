from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app
from ableton_cli.midi_export import MidiExportError, export_midi
from ableton_cli.midi_import import parse_midi_file

runner = CliRunner()


def _note(pitch: int, start: float, duration: float, velocity: int = 100) -> dict[str, Any]:
    return {
        "pitch": pitch,
        "start_time": start,
        "duration": duration,
        "velocity": velocity,
        "mute": False,
    }


def test_export_roundtrips_through_the_importer(tmp_path: Path) -> None:
    notes = [_note(60, 0.0, 1.0), _note(64, 1.0, 0.5, velocity=90)]
    out = tmp_path / "clip.mid"

    result = export_midi(notes, out_path=out, bpm=120.0)

    assert result["note_count"] == 2
    parsed = parse_midi_file(out)
    assert parsed["format"] == 0
    assert parsed["ppq"] == 480
    assert parsed["notes"] == notes


def test_export_rejects_bad_tempo_and_empty_notes(tmp_path: Path) -> None:
    with pytest.raises(MidiExportError):
        export_midi([_note(60, 0.0, 1.0)], out_path=tmp_path / "a.mid", bpm=5.0)
    with pytest.raises(MidiExportError):
        export_midi([], out_path=tmp_path / "b.mid", bpm=120.0)


class _MidiClient:
    def __init__(self) -> None:
        self.tempo = 128.0

    def song_info(self) -> dict[str, Any]:
        return {"tempo": self.tempo}

    def get_clip_notes(self, **kwargs: Any) -> dict[str, Any]:
        return {
            "notes": [
                {**_note(36, 0.0, 0.25), "note_id": 0},
                {**_note(38, 1.02, 0.25, velocity=64), "note_id": 1},
                {**_note(36, 2.0, 0.25), "note_id": 2},
                {**_note(38, 3.0, 0.25, velocity=64), "note_id": 3},
            ]
        }


def test_cli_export_midi_uses_set_tempo_and_drops_note_ids(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    client = _MidiClient()
    monkeypatch.setattr("ableton_cli.commands.clip.get_client", lambda _ctx: client)
    out = tmp_path / "drums.mid"

    res = runner.invoke(
        app,
        ["--output", "json", "clip", "notes", "export-midi", "0", "0", "--out", str(out)],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["command"] == "clip notes export-midi"
    assert payload["result"]["note_count"] == 4
    assert payload["result"]["bpm"] == 128.0
    assert parse_midi_file(out)["notes"][1]["start_time"] == pytest.approx(1.02, abs=0.001)


def test_cli_groove_extract_from_clip_writes_profile(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    client = _MidiClient()
    monkeypatch.setattr("ableton_cli.commands.clip.get_client", lambda _ctx: client)
    out = tmp_path / "groove.json"

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "clip",
            "notes",
            "groove",
            "extract",
            "0",
            "0",
            "--grid",
            "1/16",
            "--out",
            str(out),
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["command"] == "clip notes groove extract"
    profile = json.loads(out.read_text(encoding="utf-8"))
    assert profile["grid"] == "1/16"
    assert len(profile["slots"]) == 16
    # the note at beat 1.02 lands in slot 4 (beat 1.0) with a 0.02-beat offset
    assert profile["slots"][4]["timing_offset"] == pytest.approx(0.02)
    assert profile["slots"][4]["velocity_scale"] == pytest.approx(64 / 127, abs=1e-6)


def test_cli_groove_extract_rejects_bad_grid(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    client = _MidiClient()
    monkeypatch.setattr("ableton_cli.commands.clip.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        ["--output", "json", "clip", "notes", "groove", "extract", "0", "0", "--grid", "3/32"],
    )
    assert res.exit_code == 2
    assert json.loads(res.stdout)["error"]["code"] == "INVALID_ARGUMENT"


def test_export_rejects_a_negative_start_without_writing(tmp_path: Path) -> None:
    from ableton_cli.midi_export import _vlq

    note = {"pitch": 60, "start_time": -0.5, "duration": 1.0, "velocity": 100}
    out = tmp_path / "a.mid"
    with pytest.raises(MidiExportError, match="start_time must be >= 0"):
        export_midi([note], out_path=out)
    assert not out.exists()
    with pytest.raises(MidiExportError):
        _vlq(-1)
