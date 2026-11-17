from __future__ import annotations

from typing import Any

import pytest

from ableton_cli.chord_analysis import ChordAnalysisError, analyze_notes


def _note(pitch: int, start: float, duration: float = 1.0) -> dict[str, Any]:
    return {
        "pitch": pitch,
        "start_time": start,
        "duration": duration,
        "velocity": 100,
        "mute": False,
    }


def _chord(pitches: list[int], start: float) -> list[dict[str, Any]]:
    return [_note(pitch, start) for pitch in pitches]


def test_analyze_notes_labels_a_major_triad() -> None:
    result = analyze_notes(_chord([60, 64, 67], 0.0))

    [window] = result["windows"]
    assert window["chord"]["symbol"] == "C"
    assert window["chord"]["root"] == "C"
    assert window["chord"]["quality"] == ""
    assert window["chord"]["confidence"] == 1.0
    assert window["chord"]["is_inversion"] is False
    assert window["pitch_names"] == ["C", "E", "G"]
    assert window["start_time"] == 0.0
    assert window["end_time"] == 4.0


def test_analyze_notes_labels_a_minor_triad() -> None:
    result = analyze_notes(_chord([57, 60, 64], 0.0))

    assert result["windows"][0]["chord"]["symbol"] == "Am"


def test_analyze_notes_reports_a_slash_bass_as_an_inversion() -> None:
    result = analyze_notes(_chord([52, 55, 60], 0.0))

    chord = result["windows"][0]["chord"]
    assert chord["symbol"] == "C"
    assert chord["bass"] == "E"
    assert chord["is_inversion"] is True


def test_analyze_notes_adds_roman_numerals_for_a_key() -> None:
    result = analyze_notes(
        _chord([60, 64, 67], 0.0) + _chord([57, 60, 64], 4.0),
        key="C major",
    )

    first, second = result["windows"]
    assert first["roman_numeral"] == "I"
    assert second["roman_numeral"] == "vi"
    assert result["summary"]["key"] == "C major"
    assert result["summary"]["distinct_chords"] == ["Am", "C"]


def test_analyze_notes_flags_notes_outside_the_key() -> None:
    result = analyze_notes(_chord([66, 69, 73], 0.0), key="C major")

    [window] = result["windows"]
    assert window["outside_key"] is True
    assert window["roman_numeral"] is None
    assert result["summary"]["outside_key_window_count"] == 1


def test_analyze_notes_slices_the_clip_into_windows() -> None:
    notes = _chord([60, 64, 67], 0.0) + _chord([65, 69, 72], 4.0) + _chord([67, 71, 74], 8.0)

    result = analyze_notes(notes, window_beats=4.0)

    assert [window["start_time"] for window in result["windows"]] == [0.0, 4.0, 8.0]
    assert [window["chord"]["symbol"] for window in result["windows"]] == ["C", "F", "G"]
    assert result["summary"]["window_count"] == 3
    assert result["summary"]["chord_count"] == 3


def test_analyze_notes_uses_the_requested_window_length() -> None:
    notes = _chord([60, 64, 67], 0.0) + _chord([57, 60, 64], 2.0)

    result = analyze_notes(notes, window_beats=2.0)

    assert [window["end_time"] for window in result["windows"]] == [2.0, 4.0]
    assert [window["chord"]["symbol"] for window in result["windows"]] == ["C", "Am"]


def test_analyze_notes_leaves_an_unmatchable_cluster_unlabelled() -> None:
    result = analyze_notes(_chord(list(range(60, 72)), 0.0))

    assert result["windows"][0]["chord"] is None
    assert result["summary"]["chord_count"] == 0


def test_analyze_notes_returns_empty_windows_for_an_empty_clip() -> None:
    result = analyze_notes([])

    assert result["windows"] == []
    assert result["summary"] == {
        "window_beats": 4.0,
        "window_count": 0,
        "chord_count": 0,
        "distinct_chords": [],
        "outside_key_window_count": 0,
        "key": None,
    }


@pytest.mark.parametrize("window_beats", [0.0, -1.0])
def test_analyze_notes_rejects_a_non_positive_window(window_beats: float) -> None:
    with pytest.raises(ChordAnalysisError):
        analyze_notes([], window_beats=window_beats)


def test_analyze_notes_rejects_an_unknown_key() -> None:
    with pytest.raises(ChordAnalysisError):
        analyze_notes([], key="H major")
