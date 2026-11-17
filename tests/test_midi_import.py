from __future__ import annotations

import json
import struct
from pathlib import Path
from typing import Any

import pytest
from typer.testing import CliRunner

from ableton_cli.cli import app
from ableton_cli.midi_import import MidiImportError, parse_midi_file

runner = CliRunner()


def _vlq(value: int) -> bytes:
    out = [value & 0x7F]
    value >>= 7
    while value:
        out.append((value & 0x7F) | 0x80)
        value >>= 7
    return bytes(reversed(out))


def _chunk(tag: bytes, data: bytes) -> bytes:
    return tag + struct.pack(">I", len(data)) + data


def _smf(*tracks: bytes, fmt: int = 0, division: int = 480) -> bytes:
    header = _chunk(b"MThd", struct.pack(">HHH", fmt, len(tracks), division))
    body = b"".join(_chunk(b"MTrk", track) for track in tracks)
    return header + body


def test_parse_format0_basic_notes(tmp_path: Path) -> None:
    track = (
        _vlq(0)
        + bytes([0x90, 60, 100])
        + _vlq(480)
        + bytes([0x80, 60, 0])
        + _vlq(0)
        + bytes([0x90, 64, 90])
        + _vlq(240)
        + bytes([0x90, 64, 0])
        + _vlq(0)
        + bytes([0xFF, 0x2F, 0x00])
    )
    mid = tmp_path / "basic.mid"
    mid.write_bytes(_smf(track, fmt=0, division=480))

    parsed = parse_midi_file(mid)

    assert parsed["format"] == 0
    assert parsed["ppq"] == 480
    assert parsed["track_count"] == 1
    assert parsed["notes"] == [
        {"pitch": 60, "start_time": 0.0, "duration": 1.0, "velocity": 100, "mute": False},
        {"pitch": 64, "start_time": 1.0, "duration": 0.5, "velocity": 90, "mute": False},
    ]


def test_parse_running_status_and_meta_events(tmp_path: Path) -> None:
    track = (
        _vlq(0)
        + bytes([0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20])
        + _vlq(0)
        + bytes([0x91, 60, 110])
        + _vlq(240)
        + bytes([60, 0])
        + _vlq(0)
        + bytes([0xFF, 0x2F, 0x00])
    )
    mid = tmp_path / "running.mid"
    mid.write_bytes(_smf(track, fmt=0, division=480))

    parsed = parse_midi_file(mid)
    assert parsed["notes"] == [
        {"pitch": 60, "start_time": 0.0, "duration": 0.5, "velocity": 110, "mute": False}
    ]


def test_parse_format1_merges_or_selects_track(tmp_path: Path) -> None:
    tempo_track = (
        _vlq(0) + bytes([0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]) + _vlq(0) + bytes([0xFF, 0x2F, 0x00])
    )
    track_1 = (
        _vlq(0)
        + bytes([0x90, 60, 100])
        + _vlq(480)
        + bytes([0x80, 60, 0])
        + _vlq(0)
        + bytes([0xFF, 0x2F, 0x00])
    )
    track_2 = (
        _vlq(240)
        + bytes([0x90, 67, 80])
        + _vlq(240)
        + bytes([0x80, 67, 0])
        + _vlq(0)
        + bytes([0xFF, 0x2F, 0x00])
    )

    mid = tmp_path / "multi.mid"
    mid.write_bytes(_smf(tempo_track, track_1, track_2, fmt=1, division=480))

    merged = parse_midi_file(mid)
    assert [note["pitch"] for note in merged["notes"]] == [60, 67]

    only_track_2 = parse_midi_file(mid, midi_track=2)
    assert only_track_2["notes"] == [
        {"pitch": 67, "start_time": 0.5, "duration": 0.5, "velocity": 80, "mute": False}
    ]


def test_parse_rejects_invalid_header_and_smpte_and_bad_track(tmp_path: Path) -> None:
    bad = tmp_path / "bad.mid"
    bad.write_bytes(b"NOT_MIDI")
    with pytest.raises(MidiImportError):
        parse_midi_file(bad)

    smpte = tmp_path / "smpte.mid"
    smpte.write_bytes(_smf(bytes([0x00, 0xFF, 0x2F, 0x00]), fmt=0, division=0xE728))
    with pytest.raises(MidiImportError, match="SMPTE"):
        parse_midi_file(smpte)

    valid = tmp_path / "valid.mid"
    valid.write_bytes(_smf(_vlq(0) + bytes([0xFF, 0x2F, 0x00]), fmt=0, division=480))
    with pytest.raises(MidiImportError, match="out of range"):
        parse_midi_file(valid, midi_track=3)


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
        self.calls.append(
            (
                "replace_clip_notes",
                {
                    "track": track,
                    "clip": clip,
                    "notes": notes,
                    "start_time": start_time,
                    "end_time": end_time,
                    "pitch": pitch,
                },
            )
        )
        return {"track": track, "clip": clip, "replaced_count": len(notes)}


def test_cli_clip_notes_import_midi_add_and_replace(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    client = _RecordingClient()
    monkeypatch.setattr("ableton_cli.commands.clip.get_client", lambda _ctx: client)

    track = (
        _vlq(0)
        + bytes([0x90, 60, 100])
        + _vlq(480)
        + bytes([0x80, 60, 0])
        + _vlq(0)
        + bytes([0xFF, 0x2F, 0x00])
    )
    mid = tmp_path / "clip.mid"
    mid.write_bytes(_smf(track, fmt=0, division=480))

    res_add = runner.invoke(
        app,
        ["--output", "json", "clip", "notes", "import-midi", "0", "0", "--file", str(mid)],
    )
    assert res_add.exit_code == 0, res_add.stdout
    payload = json.loads(res_add.stdout)
    assert payload["ok"] is True
    assert payload["command"] == "clip notes import-midi"
    assert payload["result"]["imported_count"] == 1
    assert payload["result"]["mode"] == "add"
    assert client.calls[0][0] == "add_notes_to_clip"

    res_replace = runner.invoke(
        app,
        [
            "--output",
            "json",
            "clip",
            "notes",
            "import-midi",
            "0",
            "0",
            "--file",
            str(mid),
            "--mode",
            "replace",
        ],
    )
    assert res_replace.exit_code == 0, res_replace.stdout
    payload_replace = json.loads(res_replace.stdout)
    assert payload_replace["result"]["mode"] == "replace"
    assert client.calls[1][0] == "replace_clip_notes"


def test_cli_clip_notes_import_midi_rejects_bad_mode_or_missing_file(tmp_path: Path) -> None:
    missing = tmp_path / "missing.mid"
    res = runner.invoke(
        app,
        ["--output", "json", "clip", "notes", "import-midi", "0", "0", "--file", str(missing)],
    )
    assert res.exit_code == 2
