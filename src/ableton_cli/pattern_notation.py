"""Mini-notation pattern compiler for note entry.

A small Strudel/TidalCycles-inspired grammar compiled to notes-json. Pure
offline compiler: zero imports from client/commands layers, feeds the
existing clip notes add / arrangement clip create notes-json paths.

Grammar (v2, EBNF)::

    pattern     = step , { WS , step } ;
    step        = element , { modifier } ;
    modifier    = ( "*" , int ) | euclid | chance ;
    euclid      = "(" , int , "," , int , [ "," , int ] , ")" ;
    chance      = "?" , [ float ] ;
    element     = rest | chord | group | alternation ;
    group       = "[" , pattern , "]" ;
    alternation = "<" , pattern , ">" ;
    chord       = note , { "," , note } ;
    note        = pitch , [ "@" , int ] ;
    pitch       = note_name | midi_number ;
    note_name   = letter , [ "#" | "b" ] , octave ;
    letter      = "a" | "b" | "c" | "d" | "e" | "f" | "g" ;
    octave      = [ "-" ] , digit , { digit } ;
    midi_number = digit , { digit } ;
    rest        = "~" ;

Octave convention matches Ableton Live's own display: C3 = MIDI 60.
"""

from __future__ import annotations

import random
from dataclasses import dataclass
from typing import Any

from .music_theory import bjorklund, rotate_pattern

_NOTE_LETTER_PITCH_CLASS: dict[str, int] = {
    "c": 0,
    "d": 2,
    "e": 4,
    "f": 5,
    "g": 7,
    "a": 9,
    "b": 11,
}
_OCTAVE_OFFSET = 2  # Ableton convention: C3 == MIDI 60.


class PatternSyntaxError(ValueError):
    """Raised for malformed pattern text; ``column`` is 1-based."""

    def __init__(self, message: str, column: int) -> None:
        super().__init__(message)
        self.column = column


@dataclass(frozen=True, slots=True)
class Rest:
    pass


@dataclass(frozen=True, slots=True)
class NoteEvent:
    pitch: int
    velocity: int | None = None


@dataclass(frozen=True, slots=True)
class Chord:
    notes: tuple[NoteEvent, ...]


@dataclass(frozen=True, slots=True)
class Repeat:
    node: PatternNode
    count: int


@dataclass(frozen=True, slots=True)
class Sequence:
    steps: tuple[PatternNode, ...]


@dataclass(frozen=True, slots=True)
class Alternation:
    steps: tuple[PatternNode, ...]


@dataclass(frozen=True, slots=True)
class Euclidean:
    node: PatternNode
    pulses: int
    steps: int
    rotation: int = 0


@dataclass(frozen=True, slots=True)
class Chance:
    node: PatternNode
    probability: float = 0.5


PatternNode = Rest | NoteEvent | Chord | Repeat | Sequence | Alternation | Euclidean | Chance


class _Parser:
    def __init__(self, text: str) -> None:
        self._text = text
        self._pos = 0
        self._length = len(text)

    def parse(self) -> Sequence:
        self._skip_ws()
        steps: list[PatternNode] = []
        while self._pos < self._length:
            steps.append(self._parse_step())
            self._skip_ws()
        if not steps:
            raise PatternSyntaxError("pattern must contain at least one step", 1)
        return Sequence(tuple(steps))

    def _skip_ws(self) -> None:
        while self._pos < self._length and self._text[self._pos].isspace():
            self._pos += 1

    def _peek(self) -> str | None:
        return self._text[self._pos] if self._pos < self._length else None

    def _parse_step(self) -> PatternNode:
        node = self._parse_element()
        while (char := self._peek()) in ("*", "(", "?"):
            node = self._parse_suffix(node, char)
        return node

    def _parse_suffix(self, node: PatternNode, char: str) -> PatternNode:
        if char == "*":
            return self._parse_repeat_suffix(node)
        if char == "(":
            return self._parse_euclidean_suffix(node)
        return self._parse_chance_suffix(node)

    def _parse_repeat_suffix(self, node: PatternNode) -> PatternNode:
        self._pos += 1
        column = self._pos + 1
        count = self._parse_int()
        if count < 1:
            raise PatternSyntaxError(f"repeat count must be >= 1, got {count}", column)
        return Repeat(node, count)

    def _parse_euclidean_suffix(self, node: PatternNode) -> PatternNode:
        column = self._pos + 1
        self._pos += 1
        self._skip_ws()
        pulses = self._parse_int()
        self._consume_comma(column)
        steps = self._parse_int()
        rotation = 0
        self._skip_ws()
        if self._peek() == ",":
            self._pos += 1
            self._skip_ws()
            rotation = self._parse_int()
            self._skip_ws()
        if self._peek() != ")":
            raise PatternSyntaxError("expected ')' in euclidean modifier", self._pos + 1)
        self._pos += 1
        if steps < 1:
            raise PatternSyntaxError(f"euclidean steps must be >= 1, got {steps}", column)
        if not (0 <= pulses <= steps):
            raise PatternSyntaxError(
                f"euclidean pulses must be in [0, {steps}], got {pulses}", column
            )
        return Euclidean(node=node, pulses=pulses, steps=steps, rotation=rotation)

    def _consume_comma(self, column: int) -> None:
        self._skip_ws()
        if self._peek() != ",":
            raise PatternSyntaxError("expected ',' in euclidean modifier", column)
        self._pos += 1
        self._skip_ws()

    def _parse_chance_suffix(self, node: PatternNode) -> PatternNode:
        self._pos += 1
        column = self._pos + 1
        start = self._pos
        while self._pos < self._length and (
            self._text[self._pos].isdigit() or self._text[self._pos] == "."
        ):
            self._pos += 1
        if self._pos == start:
            return Chance(node=node, probability=0.5)
        try:
            probability = float(self._text[start : self._pos])
        except ValueError as exc:
            raise PatternSyntaxError("invalid probability value", column) from exc
        if not (0.0 <= probability <= 1.0):
            raise PatternSyntaxError(
                f"probability must be in [0.0, 1.0], got {probability}", column
            )
        return Chance(node=node, probability=probability)

    def _parse_element(self) -> PatternNode:
        column = self._pos + 1
        char = self._peek()
        if char is None:
            raise PatternSyntaxError("unexpected end of pattern", column)
        if char == "~":
            self._pos += 1
            return Rest()
        if char == "[":
            return Sequence(self._parse_delimited("]", column, "group"))
        if char == "<":
            return Alternation(self._parse_delimited(">", column, "alternation"))
        return self._parse_chord()

    def _parse_delimited(self, closing: str, column: int, label: str) -> tuple[PatternNode, ...]:
        opener = self._text[self._pos]
        self._pos += 1
        self._skip_ws()
        steps: list[PatternNode] = []
        while True:
            if self._pos >= self._length:
                raise PatternSyntaxError(f"unclosed '{opener}'", column)
            if self._text[self._pos] == closing:
                self._pos += 1
                break
            steps.append(self._parse_step())
            self._skip_ws()
        if not steps:
            raise PatternSyntaxError(f"empty {label} '{opener}{closing}'", column)
        return tuple(steps)

    def _parse_chord(self) -> PatternNode:
        notes = [self._parse_note()]
        while self._peek() == ",":
            self._pos += 1
            notes.append(self._parse_note())
        if len(notes) == 1:
            return notes[0]
        return Chord(tuple(notes))

    def _parse_note(self) -> NoteEvent:
        pitch = self._parse_pitch()
        velocity = None
        if self._peek() == "@":
            self._pos += 1
            column = self._pos + 1
            velocity = self._parse_int()
            if not (0 <= velocity <= 127):
                raise PatternSyntaxError(f"velocity out of range: {velocity}", column)
        return NoteEvent(pitch=pitch, velocity=velocity)

    def _parse_pitch(self) -> int:
        column = self._pos + 1
        char = self._peek()
        if char is None:
            raise PatternSyntaxError("expected a pitch", column)
        if char.isdigit():
            number = self._parse_int()
            if not (0 <= number <= 127):
                raise PatternSyntaxError(f"MIDI pitch out of range: {number}", column)
            return number
        return self._parse_note_name()

    def _parse_note_name(self) -> int:
        start = self._pos
        column = self._pos + 1
        char = self._peek()
        if char is None or char.lower() not in _NOTE_LETTER_PITCH_CLASS:
            raise PatternSyntaxError(f"invalid pitch at column {column}", column)
        pitch_class = _NOTE_LETTER_PITCH_CLASS[char.lower()]
        self._pos += 1
        if self._peek() in ("#", "b"):
            pitch_class += 1 if self._text[self._pos] == "#" else -1
            self._pos += 1
        octave_start = self._pos
        if self._peek() == "-":
            self._pos += 1
        while self._pos < self._length and self._text[self._pos].isdigit():
            self._pos += 1
        if self._pos == octave_start:
            raise PatternSyntaxError(f"missing octave at column {column}", column)
        octave = int(self._text[octave_start : self._pos])
        midi = (octave + _OCTAVE_OFFSET) * 12 + pitch_class
        if not (0 <= midi <= 127):
            raise PatternSyntaxError(
                f"pitch out of MIDI range: {self._text[start : self._pos]!r}", column
            )
        return midi

    def _parse_int(self) -> int:
        start = self._pos
        column = self._pos + 1
        if self._peek() == "-":
            self._pos += 1
        digits_start = self._pos
        while self._pos < self._length and self._text[self._pos].isdigit():
            self._pos += 1
        if self._pos == digits_start:
            raise PatternSyntaxError(f"expected an integer at column {column}", column)
        return int(self._text[start : self._pos])


def parse(pattern: str) -> Sequence:
    return _Parser(pattern).parse()


def _compile_note(
    node: NoteEvent, *, start: float, length: float, default_velocity: int, gate: float
) -> list[dict[str, Any]]:
    velocity = node.velocity if node.velocity is not None else default_velocity
    return [
        {
            "pitch": node.pitch,
            "start_time": round(start, 6),
            "duration": round(length * gate, 6),
            "velocity": velocity,
            "mute": False,
        }
    ]


def _compile_euclid(
    node: Euclidean,
    *,
    start: float,
    length: float,
    default_velocity: int,
    gate: float,
    cycle_index: int,
    rng: random.Random,
) -> list[dict[str, Any]]:
    hits = rotate_pattern(bjorklund(node.steps, node.pulses), node.rotation)
    nodes = tuple(node.node if hit else Rest() for hit in hits)
    return _compile_sequence(
        nodes,
        start=start,
        step_length=length / node.steps,
        default_velocity=default_velocity,
        gate=gate,
        cycle_index=cycle_index,
        rng=rng,
    )


def _compile_composite(
    node: PatternNode,
    *,
    start: float,
    length: float,
    default_velocity: int,
    gate: float,
    cycle_index: int,
    rng: random.Random,
) -> list[dict[str, Any]]:
    if isinstance(node, Chord):
        return _compile_all(
            node.notes,
            start=start,
            length=length,
            default_velocity=default_velocity,
            gate=gate,
            cycle_index=cycle_index,
            rng=rng,
        )
    if isinstance(node, (Repeat, Sequence)):
        steps = (node.node,) * node.count if isinstance(node, Repeat) else node.steps
        return _compile_sequence(
            steps,
            start=start,
            step_length=length / len(steps),
            default_velocity=default_velocity,
            gate=gate,
            cycle_index=cycle_index,
            rng=rng,
        )
    if isinstance(node, Alternation):
        return _compile_node(
            node.steps[cycle_index % len(node.steps)],
            start=start,
            length=length,
            default_velocity=default_velocity,
            gate=gate,
            cycle_index=cycle_index,
            rng=rng,
        )
    if isinstance(node, Euclidean):
        return _compile_euclid(
            node,
            start=start,
            length=length,
            default_velocity=default_velocity,
            gate=gate,
            cycle_index=cycle_index,
            rng=rng,
        )
    if isinstance(node, Chance):
        if rng.random() >= node.probability:
            return []
        return _compile_node(
            node.node,
            start=start,
            length=length,
            default_velocity=default_velocity,
            gate=gate,
            cycle_index=cycle_index,
            rng=rng,
        )
    raise TypeError(f"Unknown pattern node: {node!r}")


def _compile_node(
    node: PatternNode,
    *,
    start: float,
    length: float,
    default_velocity: int,
    gate: float,
    cycle_index: int,
    rng: random.Random,
) -> list[dict[str, Any]]:
    if isinstance(node, Rest):
        return []
    if isinstance(node, NoteEvent):
        return _compile_note(
            node, start=start, length=length, default_velocity=default_velocity, gate=gate
        )
    return _compile_composite(
        node,
        start=start,
        length=length,
        default_velocity=default_velocity,
        gate=gate,
        cycle_index=cycle_index,
        rng=rng,
    )


def _compile_all(
    nodes: tuple[PatternNode, ...],
    *,
    start: float,
    length: float,
    default_velocity: int,
    gate: float,
    cycle_index: int,
    rng: random.Random,
) -> list[dict[str, Any]]:
    events: list[dict[str, Any]] = []
    for note in nodes:
        events.extend(
            _compile_node(
                note,
                start=start,
                length=length,
                default_velocity=default_velocity,
                gate=gate,
                cycle_index=cycle_index,
                rng=rng,
            )
        )
    return events


def _compile_sequence(
    steps: tuple[PatternNode, ...],
    *,
    start: float,
    step_length: float,
    default_velocity: int,
    gate: float,
    cycle_index: int,
    rng: random.Random,
) -> list[dict[str, Any]]:
    events: list[dict[str, Any]] = []
    for index, step in enumerate(steps):
        events.extend(
            _compile_node(
                step,
                start=start + index * step_length,
                length=step_length,
                default_velocity=default_velocity,
                gate=gate,
                cycle_index=cycle_index,
                rng=rng,
            )
        )
    return events


def compile_pattern(
    node: PatternNode,
    *,
    pattern_length: float = 4.0,
    default_velocity: int = 100,
    gate: float = 1.0,
    cycles: int = 1,
    rng: random.Random | None = None,
) -> list[dict[str, Any]]:
    if pattern_length <= 0:
        raise ValueError("pattern_length must be > 0")
    if not (0.0 < gate <= 1.0):
        raise ValueError("gate must be in (0.0, 1.0]")
    if cycles < 1:
        raise ValueError("cycles must be >= 1")
    active_rng = random.Random() if rng is None else rng
    cycle_length = pattern_length / cycles
    events: list[dict[str, Any]] = []
    for cycle_index in range(cycles):
        events.extend(
            _compile_node(
                node,
                start=cycle_index * cycle_length,
                length=cycle_length,
                default_velocity=default_velocity,
                gate=gate,
                cycle_index=cycle_index,
                rng=active_rng,
            )
        )
    events.sort(key=lambda event: (event["start_time"], event["pitch"]))
    return events
