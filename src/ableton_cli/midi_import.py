"""Standard MIDI File (SMF format 0/1) parser for note import.

Pure Python, zero external dependencies, zero imports from client/commands.
Produces note dicts matching note_fields.
"""

from __future__ import annotations

import struct
from collections import defaultdict, deque
from pathlib import Path
from typing import Any


class MidiImportError(ValueError):
    """Raised when a Standard MIDI File cannot be parsed or selected."""


def _read_vlq(data: bytes, pos: int) -> tuple[int, int]:
    value = 0
    for _ in range(4):
        if pos >= len(data):
            raise MidiImportError("truncated variable-length quantity in MIDI track")
        byte = data[pos]
        pos += 1
        value = (value << 7) | (byte & 0x7F)
        if not (byte & 0x80):
            return value, pos
    raise MidiImportError("variable-length quantity exceeds 4 bytes")


def _validate_header(raw: bytes) -> tuple[int, int, int]:
    if len(raw) < 14 or raw[:4] != b"MThd":
        raise MidiImportError("not a valid Standard MIDI File (missing MThd header)")
    header_len = struct.unpack(">I", raw[4:8])[0]
    if header_len < 6 or len(raw) < 8 + header_len:
        raise MidiImportError("truncated MIDI header chunk")
    fmt, _track_count, division = struct.unpack(">HHH", raw[8:14])
    if fmt not in (0, 1):
        raise MidiImportError(f"unsupported MIDI format {fmt}; expected format 0 or 1")
    if division & 0x8000:
        raise MidiImportError("SMPTE timecode division is not supported; use PPQ MIDI files")
    if division <= 0:
        raise MidiImportError(f"MIDI PPQ division must be positive, got {division}")
    return fmt, division, 8 + header_len


def _parse_chunks(raw: bytes) -> tuple[int, int, list[bytes]]:
    fmt, division, pos = _validate_header(raw)
    tracks: list[bytes] = []
    while pos + 8 <= len(raw):
        tag = raw[pos : pos + 4]
        length = struct.unpack(">I", raw[pos + 4 : pos + 8])[0]
        end = pos + 8 + length
        if end > len(raw):
            raise MidiImportError("truncated MIDI chunk")
        if tag == b"MTrk":
            tracks.append(raw[pos + 8 : end])
        pos = end
    if not tracks:
        raise MidiImportError("MIDI file contains no MTrk track chunks")
    return fmt, division, tracks


def _record_note_off(
    stack: deque[tuple[int, int]] | None,
    tick: int,
    pitch: int,
    raw_notes: list[tuple[int, int, int, int]],
) -> None:
    if not stack:
        return
    start_tick, velocity = stack.popleft()
    if tick > start_tick:
        raw_notes.append((start_tick, tick, pitch, velocity))


def _consume_channel_event(
    data: bytes,
    pos: int,
    status: int,
    tick: int,
    active: dict[tuple[int, int], deque[tuple[int, int]]],
    raw_notes: list[tuple[int, int, int, int]],
) -> int:
    event_type = status & 0xF0
    channel = status & 0x0F
    param_count = 1 if event_type in (0xC0, 0xD0) else 2
    if pos + param_count > len(data):
        raise MidiImportError("truncated MIDI channel event")
    d1 = data[pos]
    d2 = data[pos + 1] if param_count == 2 else 0
    if event_type == 0x90 and d2 > 0:
        active[(channel, d1)].append((tick, d2))
    elif event_type == 0x80 or (event_type == 0x90 and d2 == 0):
        _record_note_off(active.get((channel, d1)), tick, d1, raw_notes)
    return pos + param_count


def _consume_meta_event(track_data: bytes, pos: int) -> tuple[int, bool]:
    if pos + 1 >= len(track_data):
        raise MidiImportError("truncated MIDI meta event")
    meta_type = track_data[pos + 1]
    meta_len, next_pos = _read_vlq(track_data, pos + 2)
    return next_pos + meta_len, meta_type == 0x2F


def _flush_unclosed(
    active: dict[tuple[int, int], deque[tuple[int, int]]],
    tick: int,
    raw_notes: list[tuple[int, int, int, int]],
) -> None:
    for (_channel, pitch), stack in active.items():
        _flush_stack(pitch, stack, tick, raw_notes)


def _flush_stack(
    pitch: int,
    stack: deque[tuple[int, int]],
    tick: int,
    raw_notes: list[tuple[int, int, int, int]],
) -> None:
    for start_tick, velocity in stack:
        if tick > start_tick:
            raw_notes.append((start_tick, tick, pitch, velocity))


def _parse_track_notes(track_data: bytes) -> list[tuple[int, int, int, int]]:
    pos = 0
    tick = 0
    running_status: int | None = None
    active: dict[tuple[int, int], deque[tuple[int, int]]] = defaultdict(deque)
    raw_notes: list[tuple[int, int, int, int]] = []

    while pos < len(track_data):
        delta, pos = _read_vlq(track_data, pos)
        tick += delta
        pos, running_status, finished = _consume_event(
            track_data, pos, tick, running_status, active, raw_notes
        )
        if finished:
            break

    _flush_unclosed(active, tick, raw_notes)
    return raw_notes


def _consume_event(
    track_data: bytes,
    pos: int,
    tick: int,
    running_status: int | None,
    active: dict[tuple[int, int], deque[tuple[int, int]]],
    raw_notes: list[tuple[int, int, int, int]],
) -> tuple[int, int | None, bool]:
    """Consume one MIDI event and return ``(pos, running_status, finished)``."""
    if pos >= len(track_data):
        raise MidiImportError("unexpected end of MIDI track")
    byte = track_data[pos]
    if byte == 0xFF:
        pos, is_eot = _consume_meta_event(track_data, pos)
        return pos, None, is_eot
    if byte in (0xF0, 0xF7):
        return _skip_sysex(track_data, pos), None, False
    if not (byte & 0x80) and running_status is None:
        raise MidiImportError("MIDI data byte without running status")
    status = byte if (byte & 0x80) else running_status
    if byte & 0x80:
        pos += 1
    pos = _consume_channel_event(track_data, pos, status, tick, active, raw_notes)
    return pos, status, False


def _skip_sysex(track_data: bytes, pos: int) -> int:
    length, after_header = _read_vlq(track_data, pos + 1)
    return after_header + length


def _select_tracks(track_count: int, midi_track: int | None) -> list[int]:
    if midi_track is None:
        return list(range(track_count))
    if not (0 <= midi_track < track_count):
        raise MidiImportError(f"midi_track index out of range: {midi_track} (0..{track_count - 1})")
    return [midi_track]


def parse_midi_file(path: Path, *, midi_track: int | None = None) -> dict[str, Any]:
    """Parse an SMF file and return metadata plus note dicts in beats."""
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise MidiImportError(f"MIDI file could not be read: {path}") from exc
    fmt, ppq, tracks = _parse_chunks(raw)
    selected = _select_tracks(len(tracks), midi_track)
    notes = [
        {
            "pitch": pitch,
            "start_time": round(start_tick / ppq, 6),
            "duration": round((end_tick - start_tick) / ppq, 6),
            "velocity": max(1, min(127, velocity)),
            "mute": False,
        }
        for idx in selected
        for start_tick, end_tick, pitch, velocity in _parse_track_notes(tracks[idx])
    ]
    notes.sort(key=lambda note: (note["start_time"], note["pitch"], note["velocity"]))
    return {
        "format": fmt,
        "ppq": ppq,
        "track_count": len(tracks),
        "selected_tracks": selected,
        "notes": notes,
    }
