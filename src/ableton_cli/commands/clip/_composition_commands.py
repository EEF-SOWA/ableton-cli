from __future__ import annotations

from pathlib import Path
from typing import Annotated, Any

import typer

from ...harmony import VOICINGS, HarmonyError, parse_progression, progression_notes
from ...melody_notation import MelodySyntaxError, parse_melody
from .._params import ClipArgument, TrackArgument
from .._validation import invalid_argument, require_non_empty_string
from ._shared import execute_clip_command, resolve_client, validate_track_and_clip

_MODES = frozenset({"replace", "add"})


def _validate_mode(mode: str) -> str:
    parsed = require_non_empty_string("mode", mode, hint="Use --mode replace or add.").lower()
    if parsed not in _MODES:
        raise invalid_argument(
            message=f"mode must be replace or add, got {mode!r}",
            hint="Use --mode replace or add.",
        )
    return parsed


def _write_clip_notes(
    ctx: typer.Context, track: int, clip: int, notes: list[dict[str, object]], mode: str
) -> dict[str, object]:
    client = resolve_client(ctx)
    result = (
        client.replace_clip_notes(track, clip, notes, start_time=None, end_time=None, pitch=None)
        if mode == "replace"
        else client.add_notes_to_clip(track, clip, notes)
    )
    return result


def register_composition_commands(chords_app: typer.Typer, melody_app: typer.Typer) -> None:
    chords_app.command("set")(clip_chords_set)
    melody_app.command("set")(clip_melody_set)


def _build_chord_notes(
    *,
    progression: str,
    key: str | None,
    bars_per_chord: float,
    base_pitch: int,
    voicing: str,
    velocity: int,
    gate: float,
    rhythm: str | None,
) -> tuple[list[Any], list[dict[str, Any]]]:
    try:
        chords = parse_progression(progression, key=key)
        notes = progression_notes(
            chords,
            beats_per_chord=bars_per_chord * 4.0,
            base_pitch=base_pitch,
            voicing=voicing,
            velocity=velocity,
            gate=gate,
            rhythm=rhythm,
        )
    except HarmonyError as exc:
        raise invalid_argument(
            message=str(exc), hint="Check --progression, --key, --voicing, and --rhythm."
        ) from exc
    return chords, notes


def clip_chords_set(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    progression: Annotated[
        str, typer.Option("--progression", help="Chord symbols or roman numerals")
    ],
    key: Annotated[
        str | None, typer.Option("--key", help="Key for roman numerals, e.g. Am or F minor")
    ] = None,
    voicing: Annotated[
        str, typer.Option("--voicing", help=f"Voicing: {', '.join(VOICINGS)}")
    ] = "close",
    bars_per_chord: Annotated[float, typer.Option("--bars-per-chord", help="Bars per chord")] = 1.0,
    rhythm: Annotated[
        str | None, typer.Option("--rhythm", help="Hit pattern per chord, e.g. x~x~")
    ] = None,
    base_pitch: Annotated[int, typer.Option("--base-pitch", help="Target base MIDI pitch")] = 60,
    velocity: Annotated[int, typer.Option("--velocity", help="Note velocity (1-127)")] = 90,
    gate: Annotated[float, typer.Option("--gate", help="Gate fraction in (0.0, 1.0]")] = 0.98,
    mode: Annotated[str, typer.Option("--mode", help="Write mode: replace|add")] = "replace",
) -> None:
    def _run() -> dict[str, object]:
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        valid_mode = _validate_mode(mode)
        chords, notes = _build_chord_notes(
            progression=progression,
            key=key,
            bars_per_chord=bars_per_chord,
            base_pitch=base_pitch,
            voicing=voicing,
            velocity=velocity,
            gate=gate,
            rhythm=rhythm,
        )
        result = _write_clip_notes(ctx, valid_track, valid_clip, notes, valid_mode)
        return {**result, "note_count": len(notes), "chord_count": len(chords), "mode": valid_mode}

    execute_clip_command(
        ctx,
        command="clip chords set",
        args={
            "track": track,
            "clip": clip,
            "progression": progression,
            "key": key,
            "voicing": voicing,
            "mode": mode,
        },
        action=_run,
    )


def clip_melody_set(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    text: Annotated[str | None, typer.Option("--text", help="Inline melody notation text")] = None,
    file: Annotated[
        Path | None, typer.Option("--file", help="Path to melody notation file")
    ] = None,
    notation: Annotated[
        str, typer.Option("--notation", help="Notation format: compact|abc")
    ] = "compact",
    velocity: Annotated[int, typer.Option("--velocity", help="Note velocity (1-127)")] = 100,
    gate: Annotated[float, typer.Option("--gate", help="Gate fraction in (0.0, 1.0]")] = 1.0,
    mode: Annotated[str, typer.Option("--mode", help="Write mode: replace|add")] = "replace",
) -> None:
    def _run() -> dict[str, object]:
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        valid_mode = _validate_mode(mode)
        if (text is None) == (file is None):
            raise invalid_argument(
                message="Pass exactly one of --text or --file",
                hint="Provide inline --text or --file path.",
            )
        source = text if text is not None else _read_melody_file(file)
        try:
            notes = parse_melody(source, notation=notation, velocity=velocity, gate=gate)
        except MelodySyntaxError as exc:
            raise invalid_argument(
                message=str(exc), hint="Check melody syntax and --notation (compact|abc)."
            ) from exc
        result = _write_clip_notes(ctx, valid_track, valid_clip, notes, valid_mode)
        return {**result, "note_count": len(notes), "notation": notation, "mode": valid_mode}

    execute_clip_command(
        ctx,
        command="clip melody set",
        args={"track": track, "clip": clip, "notation": notation, "mode": mode},
        action=_run,
    )


def _read_melody_file(path: Path | None) -> str:
    assert path is not None
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        raise invalid_argument(
            message=f"melody file could not be read: {path}",
            hint="Pass a readable UTF-8 file path.",
        ) from exc
