"""MIDI note field validation rules of the Remote Script.

The Rust CLI keeps its own copy (``NOTE_FIELD_SPECS`` in ``rust/app/src/notes.rs``).
``tests/test_rust_parity.py`` asserts the two stay identical.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

NoteFieldKind = Literal["int", "float", "bool"]


@dataclass(frozen=True, slots=True)
class NoteFieldSpec:
    name: str
    kind: NoteFieldKind
    required: bool
    minimum: float | None = None
    maximum: float | None = None
    exclusive_minimum: bool = False


NOTE_FIELD_SPECS: tuple[NoteFieldSpec, ...] = (
    NoteFieldSpec(name="pitch", kind="int", required=True, minimum=0, maximum=127),
    NoteFieldSpec(name="start_time", kind="float", required=True, minimum=0.0),
    NoteFieldSpec(
        name="duration", kind="float", required=True, minimum=0.0, exclusive_minimum=True
    ),
    NoteFieldSpec(name="velocity", kind="int", required=True, minimum=1, maximum=127),
    NoteFieldSpec(name="mute", kind="bool", required=True),
    # Live 12+ extended note API fields. Optional on input: when omitted, Live
    # applies its own defaults (probability=1.0, velocity_deviation=0.0,
    # release_velocity=64). Always present on output.
    NoteFieldSpec(name="probability", kind="float", required=False, minimum=0.0, maximum=1.0),
    NoteFieldSpec(
        name="velocity_deviation",
        kind="float",
        required=False,
        minimum=-127.0,
        maximum=127.0,
    ),
    NoteFieldSpec(name="release_velocity", kind="int", required=False, minimum=0, maximum=127),
)
