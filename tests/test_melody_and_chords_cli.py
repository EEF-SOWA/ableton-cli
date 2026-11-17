from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app
from ableton_cli.melody_notation import MelodySyntaxError, parse_melody

runner = CliRunner()


def test_parse_compact_melody_dotted_and_rest() -> None:
    notes = parse_melody("c3:8 e3:8 g3:4. r:8 c4:4", notation="compact", velocity=95, gate=1.0)
    assert notes == [
        {"pitch": 60, "start_time": 0.0, "duration": 0.5, "velocity": 95, "mute": False},
        {"pitch": 64, "start_time": 0.5, "duration": 0.5, "velocity": 95, "mute": False},
        {"pitch": 67, "start_time": 1.0, "duration": 1.5, "velocity": 95, "mute": False},
        {"pitch": 72, "start_time": 3.0, "duration": 1.0, "velocity": 95, "mute": False},
    ]


def test_parse_abc_melody_with_key_signature_and_durations() -> None:
    abc = """
    X:1
    T:Test
    M:4/4
    L:1/8
    K:G
    G A B c | d2 ^c =c | f z e2 |
    """
    notes = parse_melody(abc, notation="abc", velocity=100, gate=1.0)
    assert [(n["pitch"], n["start_time"], n["duration"]) for n in notes] == [
        (67, 0.0, 0.5),
        (69, 0.5, 0.5),
        (71, 1.0, 0.5),
        (72, 1.5, 0.5),
        (74, 2.0, 1.0),
        (73, 3.0, 0.5),
        (72, 3.5, 0.5),
        (78, 4.0, 0.5),
        (76, 5.0, 1.0),
    ]


def test_parse_melody_rejects_invalid_syntax() -> None:
    with pytest.raises(MelodySyntaxError):
        parse_melody("h3:4", notation="compact")
    with pytest.raises(MelodySyntaxError):
        parse_melody("X:1\nK:C\n", notation="abc")


class _RecordingClient:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []

    def add_notes_to_clip(
        self, track: int, clip: int, notes: list[dict[str, Any]]
    ) -> dict[str, Any]:
        self.calls.append(("add_notes_to_clip", {"track": track, "clip": clip, "notes": notes}))
        return {"track": track, "clip": clip, "added_count": len(notes)}

    def replace_clip_notes(
        self,
        track: int,
        clip: int,
        notes: list[dict[str, Any]],
        *,
        start_time: float | None = None,
        end_time: float | None = None,
        pitch: int | None = None,
    ) -> dict[str, Any]:
        self.calls.append(("replace_clip_notes", {"track": track, "clip": clip, "notes": notes}))
        return {"track": track, "clip": clip, "replaced_count": len(notes)}


def test_cli_clip_chords_set_with_rhythm_and_roman_numerals(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    client = _RecordingClient()
    monkeypatch.setattr("ableton_cli.commands.clip.get_client", lambda _ctx: client)

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "clip",
            "chords",
            "set",
            "0",
            "0",
            "--key",
            "A minor",
            "--progression",
            "i | VI",
            "--voicing",
            "close",
            "--rhythm",
            "x~x~",
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["ok"] is True
    assert payload["command"] == "clip chords set"
    assert payload["result"]["note_count"] == 12
    assert client.calls[0][0] == "replace_clip_notes"
    starts = sorted({n["start_time"] for n in client.calls[0][1]["notes"]})
    assert starts == [0.0, 2.0, 4.0, 6.0]


def test_cli_clip_melody_set_from_abc_file(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    client = _RecordingClient()
    monkeypatch.setattr("ableton_cli.commands.clip.get_client", lambda _ctx: client)
    abc_file = tmp_path / "melody.abc"
    abc_file.write_text("X:1\nL:1/8\nK:C\nC D E2 |", encoding="utf-8")

    res = runner.invoke(
        app,
        [
            "--output",
            "json",
            "clip",
            "melody",
            "set",
            "0",
            "0",
            "--notation",
            "abc",
            "--file",
            str(abc_file),
        ],
    )
    assert res.exit_code == 0, res.stdout
    payload = json.loads(res.stdout)
    assert payload["ok"] is True
    assert payload["command"] == "clip melody set"
    assert payload["result"]["note_count"] == 3
