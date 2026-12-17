from __future__ import annotations

from typing import Any

try:  # pragma: no cover - Live is only importable inside Ableton
    import Live  # type: ignore
except ImportError:
    Live = None  # type: ignore[assignment]


def midi_note_specification_class() -> Any:
    if Live is None:
        raise RuntimeError(
            "Live API is not available outside Ableton; "
            "inject a note specification factory for tests."
        )
    return Live.Clip.MidiNoteSpecification


def create_envelope_event(envelope: Any, time: float, value: float) -> None:
    """Add one breakpoint. Live 12.4 takes a single ``Live.Envelope.EnvelopeEvent``;
    the documented ``create_event(time, value)`` form is tried first."""
    try:
        envelope.create_event(time, value)
        return
    except TypeError:  # Boost.Python.ArgumentError subclasses TypeError
        if Live is None:
            raise
    event_class = Live.Envelope.EnvelopeEvent
    try:
        event = event_class(time, value)
    except TypeError:
        event = event_class()
        event.time = time
        event.value = value
    envelope.create_event(event)
