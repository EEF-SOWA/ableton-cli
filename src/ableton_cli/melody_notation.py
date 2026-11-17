"""Melody notation compilers (compact and ABC subset) to notes-json.

Pure offline module: zero imports from client or commands.
"""

from __future__ import annotations

import re
from typing import Any

from .note_fields import NOTE_PITCH_MAX, NOTE_PITCH_MIN, NOTE_VELOCITY_MAX, NOTE_VELOCITY_MIN

_PITCH_CLASSES: dict[str, int] = {
    "c": 0,
    "d": 2,
    "e": 4,
    "f": 5,
    "g": 7,
    "a": 9,
    "b": 11,
}
_COMPACT_RE = re.compile(r"^([A-Ga-g][#b]?)(-?\d+)(?::(\d+)(\.?))?(?:@(\d+))?$")
_REST_RE = re.compile(r"^(?:r|~)(?::(\d+)(\.?))?$")
_ABC_KEY_ACCIDENTALS: dict[str, dict[str, int]] = {
    "c": {},
    "am": {},
    "g": {"f": 1},
    "em": {"f": 1},
    "d": {"f": 1, "c": 1},
    "bm": {"f": 1, "c": 1},
    "a": {"f": 1, "c": 1, "g": 1},
    "f#m": {"f": 1, "c": 1, "g": 1},
    "e": {"f": 1, "c": 1, "g": 1, "d": 1},
    "c#m": {"f": 1, "c": 1, "g": 1, "d": 1},
    "f": {"b": -1},
    "dm": {"b": -1},
    "bb": {"b": -1, "e": -1},
    "gm": {"b": -1, "e": -1},
    "eb": {"b": -1, "e": -1, "a": -1},
    "cm": {"b": -1, "e": -1, "a": -1},
    "ab": {"b": -1, "e": -1, "a": -1, "d": -1},
    "fm": {"b": -1, "e": -1, "a": -1, "d": -1},
}
_ABC_TOKEN_RE = re.compile(r"([_^=]?)([A-Ga-gz])([,']*)(\d*(?:/\d*)?)|\|")


class MelodySyntaxError(ValueError):
    """Raised when compact or ABC melody notation cannot be parsed."""


def _compact_duration(denom: str | None, dot: str | None) -> float:
    beats = 4.0 / int(denom) if denom else 1.0
    if beats <= 0:
        raise MelodySyntaxError("duration denominator must be > 0")
    return beats * (1.5 if dot else 1.0)


def _compact_note(
    tok: str, *, cursor: float, velocity: int, gate: float
) -> tuple[dict[str, Any], float]:
    note_match = _COMPACT_RE.match(tok)
    if note_match is None:
        raise MelodySyntaxError(f"invalid compact melody token: {tok!r}")
    name, oct_s, denom, dot, vel_s = note_match.groups()
    pc = _PITCH_CLASSES[name[0].lower()]
    if len(name) == 2:
        pc += 1 if name[1] == "#" else -1
    pitch = (int(oct_s) + 2) * 12 + pc
    if not (NOTE_PITCH_MIN <= pitch <= NOTE_PITCH_MAX):
        raise MelodySyntaxError(f"pitch out of MIDI range in {tok!r}")
    note_vel = velocity if vel_s is None else int(vel_s)
    if not (NOTE_VELOCITY_MIN <= note_vel <= NOTE_VELOCITY_MAX):
        raise MelodySyntaxError(f"velocity out of range in {tok!r}")
    dur = _compact_duration(denom, dot)
    note = {
        "pitch": pitch,
        "start_time": round(cursor, 6),
        "duration": round(dur * gate, 6),
        "velocity": note_vel,
        "mute": False,
    }
    return note, dur


def _parse_compact(text: str, *, velocity: int, gate: float) -> list[dict[str, Any]]:
    tokens = [tok for tok in text.replace("|", " ").split() if tok]
    if not tokens:
        raise MelodySyntaxError("melody must contain at least one note or rest")
    notes: list[dict[str, Any]] = []
    cursor = 0.0
    for tok in tokens:
        rest_match = _REST_RE.match(tok)
        if rest_match:
            cursor += _compact_duration(rest_match.group(1), rest_match.group(2))
            continue
        note, dur = _compact_note(tok, cursor=cursor, velocity=velocity, gate=gate)
        notes.append(note)
        cursor += dur
    return notes


def _parse_abc_unit_beats(raw_l: str) -> float:
    if "/" not in raw_l:
        raise MelodySyntaxError(f"invalid ABC L: header {raw_l!r}")
    num_s, den_s = raw_l.split("/", 1)
    num, den = int(num_s), int(den_s)
    if num <= 0 or den <= 0:
        raise MelodySyntaxError(f"invalid ABC L: header {raw_l!r}")
    return 4.0 * num / den


def _parse_abc_duration(raw_dur: str, unit_beats: float) -> float:
    if not raw_dur:
        return unit_beats
    if "/" in raw_dur:
        num_s, den_s = raw_dur.split("/", 1)
        num = int(num_s) if num_s else 1
        den = int(den_s) if den_s else 2
        if den <= 0:
            raise MelodySyntaxError(f"invalid ABC duration {raw_dur!r}")
        return unit_beats * (num / den)
    return unit_beats * int(raw_dur)


def _abc_key_accidentals(raw_key: str) -> dict[str, int]:
    cleaned = raw_key.strip().lower().replace("major", "").replace("maj", "")
    cleaned = cleaned.replace("minor", "m").replace("min", "m").replace(" ", "")
    if cleaned not in _ABC_KEY_ACCIDENTALS:
        raise MelodySyntaxError(f"unsupported ABC key signature: {raw_key!r}")
    return dict(_ABC_KEY_ACCIDENTALS[cleaned])


def _split_abc_headers(text: str) -> tuple[float, dict[str, int], str]:
    headers, body_lines = _partition_abc_lines(text)
    unit_beats = 0.5
    key_acc: dict[str, int] = {}
    for field, val in headers:
        if field == "L":
            unit_beats = _parse_abc_unit_beats(val)
        if field == "K":
            key_acc = _abc_key_accidentals(val)
    return unit_beats, key_acc, " ".join(body_lines)


def _partition_abc_lines(text: str) -> tuple[list[tuple[str, str]], list[str]]:
    headers: list[tuple[str, str]] = []
    body_lines: list[str] = []
    for raw_line in text.splitlines():
        line = raw_line.split("%", 1)[0].strip()
        if not line:
            continue
        header = _abc_header_field(line)
        if header is None:
            body_lines.append(line)
        else:
            headers.append(header)
    return headers, body_lines


def _abc_header_field(line: str) -> tuple[str, str] | None:
    if not (len(line) >= 2 and line[1] == ":" and line[0].isalpha()):
        return None
    return line[0].upper(), line[2:].strip()


def _abc_note(
    match: re.Match[str],
    *,
    cursor: float,
    dur: float,
    key_acc: dict[str, int],
    bar_acc: dict[str, int],
    velocity: int,
    gate: float,
) -> dict[str, Any]:
    acc, letter, oct_mod, _dur_raw = match.groups()
    lower = letter.lower()
    if acc:
        bar_acc[lower] = {"^": 1, "_": -1, "=": 0}[acc]
    alt = bar_acc[lower] if lower in bar_acc else key_acc.get(lower, 0)
    base_oct = 5 if letter.islower() else 4
    octave = base_oct + oct_mod.count("'") - oct_mod.count(",")
    pitch = (octave + 1) * 12 + _PITCH_CLASSES[lower] + alt
    if not (NOTE_PITCH_MIN <= pitch <= NOTE_PITCH_MAX):
        raise MelodySyntaxError(f"ABC note out of MIDI range: {match.group(0)!r}")
    return {
        "pitch": pitch,
        "start_time": round(cursor, 6),
        "duration": round(dur * gate, 6),
        "velocity": velocity,
        "mute": False,
    }


def _parse_abc(text: str, *, velocity: int, gate: float) -> list[dict[str, Any]]:
    unit_beats, key_acc, body = _split_abc_headers(text)
    notes: list[dict[str, Any]] = []
    cursor = 0.0
    bar_acc: dict[str, int] = {}
    for match in _ABC_TOKEN_RE.finditer(body):
        if match.group(0) == "|":
            bar_acc.clear()
            continue
        _acc, letter, _oct_mod, dur_raw = match.groups()
        dur = _parse_abc_duration(dur_raw, unit_beats)
        if letter != "z":
            notes.append(
                _abc_note(
                    match,
                    cursor=cursor,
                    dur=dur,
                    key_acc=key_acc,
                    bar_acc=bar_acc,
                    velocity=velocity,
                    gate=gate,
                )
            )
        cursor += dur
    if not notes:
        raise MelodySyntaxError("ABC melody produced no notes")
    return notes


def parse_melody(
    text: str,
    *,
    notation: str = "compact",
    velocity: int = 100,
    gate: float = 1.0,
) -> list[dict[str, Any]]:
    """Compile compact or ABC melody text into notes-json dicts."""
    if not (NOTE_VELOCITY_MIN <= velocity <= NOTE_VELOCITY_MAX):
        raise MelodySyntaxError(f"velocity out of range: {velocity}")
    if not (0.0 < gate <= 1.0):
        raise MelodySyntaxError(f"gate must be in (0.0, 1.0], got {gate}")
    mode = notation.strip().lower()
    if mode == "compact":
        return _parse_compact(text, velocity=velocity, gate=gate)
    if mode == "abc":
        return _parse_abc(text, velocity=velocity, gate=gate)
    raise MelodySyntaxError(f"unsupported melody notation {notation!r}; use compact or abc")
