"""Standard MIDI File (format 0) writer for clip notes.

Pure Python, no external dependencies, no client/commands imports.
"""

from pathlib import Path
from typing import Any

TICKS_PER_QUARTER = 480
TEMPO_RANGE = (20.0, 999.0)


class MidiExportError(ValueError):
    """Raised when notes or export options cannot form a valid SMF."""


def _vlq(value: int) -> bytes:
    if value < 0:  # a negative value never shifts down to 0
        raise MidiExportError(f"delta time must be >= 0, got {value}")
    out = [value & 0x7F]
    value >>= 7
    while value:
        out.append((value & 0x7F) | 0x80)
        value >>= 7
    return bytes(reversed(out))


def _track_bytes(events: list[tuple[int, int, bytes]]) -> bytes:
    events.sort(key=lambda item: (item[0], item[1]))
    track = bytearray()
    last_tick = 0
    for tick, _order, payload in events:
        track += _vlq(tick - last_tick) + payload
        last_tick = tick
    track += b"\x00\xff\x2f\x00"
    return bytes(track)


def export_midi(
    notes: list[dict[str, Any]],
    *,
    out_path: Path,
    bpm: float = 120.0,
    ticks_per_quarter: int = TICKS_PER_QUARTER,
) -> dict[str, Any]:
    """Write notes to a format-0 SMF file and return export metadata."""
    if not notes:
        raise MidiExportError("notes must not be empty")
    low, high = TEMPO_RANGE
    if not (low <= bpm <= high):
        raise MidiExportError(f"bpm must be in [{low:g}, {high:g}], got {bpm}")

    tempo_us = int(round(60_000_000 / bpm))
    events: list[tuple[int, int, bytes]] = [(0, 0, b"\xff\x51\x03" + tempo_us.to_bytes(3, "big"))]
    events.extend(_note_events(notes, ticks_per_quarter=ticks_per_quarter))

    track = _track_bytes(events)
    header = b"MThd" + (6).to_bytes(4, "big") + (0).to_bytes(2, "big")
    header += (1).to_bytes(2, "big") + ticks_per_quarter.to_bytes(2, "big")
    data = header + b"MTrk" + len(track).to_bytes(4, "big") + track

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(data)
    return {
        "out": str(out_path),
        "note_count": len(notes),
        "bpm": bpm,
        "ppq": ticks_per_quarter,
        "bytes": len(data),
    }


def _note_events(
    notes: list[dict[str, Any]],
    *,
    ticks_per_quarter: int,
) -> list[tuple[int, int, bytes]]:
    events: list[tuple[int, int, bytes]] = []
    for index, note in enumerate(notes):
        pitch = int(note["pitch"])
        start = int(round(float(note["start_time"]) * ticks_per_quarter))
        end = int(round((float(note["start_time"]) + float(note["duration"])) * ticks_per_quarter))
        if start < 0:
            raise MidiExportError(
                f"notes[{index}] start_time must be >= 0, got {note['start_time']}"
            )
        if end <= start:
            raise MidiExportError(f"notes[{index}] duration is shorter than one tick")
        velocity = max(1, min(127, int(note["velocity"])))
        events.append((start, 2, bytes([0x90, pitch, velocity])))
        events.append((end, 1, bytes([0x80, pitch, 0])))
    return events
