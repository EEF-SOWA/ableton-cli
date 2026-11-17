"""Chord and key analysis for existing clip notes.

The analysis is deliberately conservative: it slices the clip into fixed beat
windows, matches each window's pitch-class set against a curated chord
template table, and reports the best match only when enough of the template is
present. Windows that match nothing report ``chord: null`` instead of guessing.
"""

from __future__ import annotations

from itertools import product
from typing import Any

from .harmony import CHORD_QUALITIES, HarmonyError, Key, parse_key
from .music_theory import SCALE_INTERVALS

PITCH_CLASS_NAMES: tuple[str, ...] = (
    "C",
    "C#",
    "D",
    "D#",
    "E",
    "F",
    "F#",
    "G",
    "G#",
    "A",
    "A#",
    "B",
)

#: Canonical template names, in preference order when scores tie.
CHORD_TEMPLATES: tuple[str, ...] = (
    "",
    "m",
    "7",
    "maj7",
    "m7",
    "dim",
    "dim7",
    "m7b5",
    "aug",
    "sus2",
    "sus4",
    "6",
    "m6",
    "9",
    "maj9",
    "m9",
    "7sus4",
    "5",
)

#: Minimum share of the larger of (played, template) pitch classes that must
#: match before a window is labelled with a chord.
MIN_CONFIDENCE = 0.6

DEFAULT_WINDOW_BEATS = 4.0

_MINOR_LIKE = frozenset({"m", "m6", "m7", "m9", "m11", "m7b5", "dim", "dim7"})

_ROMAN = ("I", "II", "III", "IV", "V", "VI", "VII")


class ChordAnalysisError(ValueError):
    """Raised for an unusable window size or key."""


def analyze_notes(
    notes: list[dict[str, Any]],
    *,
    key: str | None = None,
    window_beats: float = DEFAULT_WINDOW_BEATS,
) -> dict[str, Any]:
    """Slice ``notes`` into beat windows and label each window's harmony."""
    if window_beats <= 0:
        raise ChordAnalysisError(f"window_beats must be > 0, got {window_beats}")
    parsed_key = _parse_key(key)
    windows = _group_windows(notes, window_beats)
    analyzed = [_analyze_window(window, parsed_key, window_beats) for window in windows]
    return {
        "summary": _summary(analyzed, parsed_key, window_beats=window_beats),
        "windows": analyzed,
    }


def _parse_key(key: str | None) -> Key | None:
    if key is None:
        return None
    try:
        return parse_key(key)
    except HarmonyError as exc:
        raise ChordAnalysisError(str(exc)) from exc


def _group_windows(
    notes: list[dict[str, Any]],
    window_beats: float,
) -> list[tuple[int, list[dict[str, Any]]]]:
    buckets: dict[int, list[dict[str, Any]]] = {}
    for note in notes:
        start = float(note["start_time"])
        index = int(start // window_beats)
        buckets.setdefault(index, []).append(note)
    return sorted(buckets.items())


def _analyze_window(
    window: tuple[int, list[dict[str, Any]]],
    key: Key | None,
    window_beats: float,
) -> dict[str, Any]:
    index, notes = window
    pitches = sorted(int(note["pitch"]) for note in notes)
    pitch_classes = sorted({pitch % 12 for pitch in pitches})
    match = _best_chord(pitch_classes, bass_pitch_class=pitches[0] % 12)
    return {
        "start_time": round(index * window_beats, 6),
        "end_time": round((index + 1) * window_beats, 6),
        "note_count": len(notes),
        "pitches": pitches,
        "pitch_classes": pitch_classes,
        "pitch_names": [PITCH_CLASS_NAMES[pitch] for pitch in pitch_classes],
        "chord": match,
        "roman_numeral": _roman_numeral(match, key),
        "outside_key": _outside_key(pitch_classes, key),
    }


def _best_chord(
    pitch_classes: list[int],
    *,
    bass_pitch_class: int,
) -> dict[str, Any] | None:
    if not pitch_classes:
        return None
    played = set(pitch_classes)
    best: tuple[tuple[float, float, int, int, str], int, str, float] | None = None
    for root, quality in product(range(12), CHORD_TEMPLATES):
        candidate = _score_candidate(
            played, root=root, quality=quality, bass_pitch_class=bass_pitch_class
        )
        if candidate is None:
            continue
        rank, confidence = candidate
        if best is None or rank > best[0]:
            best = (rank, root, quality, confidence)
    if best is None:
        return None
    _, best_root, best_quality, best_confidence = best
    return {
        "symbol": f"{PITCH_CLASS_NAMES[best_root]}{best_quality}",
        "root": PITCH_CLASS_NAMES[best_root],
        "quality": best_quality,
        "bass": PITCH_CLASS_NAMES[bass_pitch_class],
        "is_inversion": best_root != bass_pitch_class,
        "confidence": round(best_confidence, 3),
    }


def _score_candidate(
    played: set[int],
    *,
    root: int,
    quality: str,
    bass_pitch_class: int,
) -> tuple[tuple[float, float, int, int, str], float] | None:
    template = {(root + interval) % 12 for interval in CHORD_QUALITIES[quality]}
    matched = len(played & template)
    extra = len(played - template)
    missing = len(template - played)
    confidence = matched / max(len(played), len(template))
    if confidence < MIN_CONFIDENCE:
        return None
    rank = (
        matched - 0.5 * (extra + missing),
        confidence,
        int(root == bass_pitch_class),
        -len(template),
        quality,
    )
    return rank, confidence


def _roman_numeral(match: dict[str, Any] | None, key: Key | None) -> str | None:
    if match is None or key is None:
        return None
    root = PITCH_CLASS_NAMES.index(str(match["root"]))
    relative = (root - key.root_pitch_class) % 12
    scale = SCALE_INTERVALS[key.scale]
    if relative not in scale:
        return None
    numeral = _ROMAN[scale.index(relative)]
    quality = str(match["quality"])
    if quality == "dim":
        return f"{numeral.lower()}°"
    if quality == "dim7":
        return f"{numeral.lower()}°7"
    if quality in _MINOR_LIKE:
        return f"{numeral.lower()}{quality.removeprefix('m')}"
    return f"{numeral}{quality}"


def _outside_key(pitch_classes: list[int], key: Key | None) -> bool:
    if key is None:
        return False
    scale = SCALE_INTERVALS[key.scale]
    allowed = {(key.root_pitch_class + interval) % 12 for interval in scale}
    return any(pitch not in allowed for pitch in pitch_classes)


def _summary(
    windows: list[dict[str, Any]],
    key: Key | None,
    *,
    window_beats: float,
) -> dict[str, Any]:
    symbols = [str(window["chord"]["symbol"]) for window in windows if window["chord"]]
    return {
        "window_beats": window_beats,
        "window_count": len(windows),
        "chord_count": len(symbols),
        "distinct_chords": sorted(set(symbols)),
        "outside_key_window_count": sum(1 for window in windows if window["outside_key"]),
        "key": None if key is None else f"{key.root} {key.scale}",
    }
